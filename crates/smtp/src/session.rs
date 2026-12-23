//! The handing over of one message as a state machine: what to say next, what an answer means. No
//! input, output or clock of its own; [`crate::connection`] gives it a network.

use std::collections::VecDeque;

use crate::capabilities::Capabilities;
use crate::command;
use crate::content::MessageFacts;
use crate::envelope::Envelope;
use crate::error::{BadAnswer, Broken, NotSent, RefusedRecipient, SendError, Step, Unknown};
use crate::reply::{Answer, Kind, Reply};

/// How many commands go at once to a server with `PIPELINING`. Few enough that they and their
/// answers fit into the buffers on the way, so that neither side waits for the other to read
/// (RFC 2920, 3.1).
const GROUP: usize = 50;

/// What to do now.
#[derive(Debug)]
pub(crate) enum Next {
    /// Send these commands.
    Say(Vec<u8>),
    /// Wait for the answer to this step.
    Listen(Step),
    /// Every recipient was accepted and the server waits for the message.
    Message,
    /// It ends here.
    Over(NotSent),
}

#[derive(Clone, Copy)]
enum Due {
    Sender,
    Recipient(usize),
    Data,
}

impl Due {
    fn step(self) -> Step {
        match self {
            Self::Sender => Step::Sender,
            Self::Recipient(_) => Step::Recipient,
            Self::Data => Step::Data,
        }
    }
}

/// A message being handed over, up to the point where its bytes go.
pub(crate) struct Transaction<'a> {
    envelope: &'a Envelope,
    /// The `MAIL` command, until it is sent.
    sender: Option<Vec<u8>>,
    next_recipient: usize,
    group: usize,
    asked_for_data: bool,
    due: VecDeque<Due>,
    /// Whether the server took the sender, so that it holds something `RSET` has to clear.
    began: bool,
    accepted: usize,
    refused: Vec<RefusedRecipient>,
    refusal: Option<(Step, Reply)>,
}

impl<'a> Transaction<'a> {
    /// Checks what can be checked without asking the server.
    pub(crate) fn new(
        capabilities: &Capabilities,
        envelope: &'a Envelope,
        facts: MessageFacts,
    ) -> Result<Self, NotSent> {
        let address = envelope.international_address();
        let is_international = facts.is_international || address.is_some();
        if is_international && !capabilities.takes_international() {
            return Err(NotSent::NeedsInternational(address.cloned()));
        }
        // A server with SMTPUTF8 has to take 8-bit text too (RFC 6531, 3.1).
        if facts.is_8bit && !capabilities.takes_8bit() && !capabilities.takes_international() {
            return Err(NotSent::Needs8Bit);
        }
        if let Some(limit) = capabilities.max_message_len()
            && facts.len > limit
        {
            return Err(NotSent::TooLarge { limit });
        }
        let facts = MessageFacts {
            is_international,
            ..facts
        };
        Ok(Self {
            envelope,
            sender: Some(command::sender(&envelope.from, facts, capabilities.size)),
            next_recipient: 0,
            group: if capabilities.pipelining { GROUP } else { 1 },
            asked_for_data: false,
            due: VecDeque::new(),
            began: false,
            accepted: 0,
            refused: Vec::new(),
            refusal: None,
        })
    }

    /// What to do now. After [`Next::Say`] and [`Next::Listen`] it is asked again.
    pub(crate) fn next(&mut self) -> Next {
        if let Some(due) = self.due.front() {
            return Next::Listen(due.step());
        }
        if let Some((step, reply)) = self.refusal.take() {
            return Next::Over(NotSent::Refused { step, reply });
        }
        let commands = self.commands();
        if !commands.is_empty() {
            return Next::Say(commands);
        }
        // The server was asked for every recipient, so that the user hears about all of them at once.
        if !self.refused.is_empty() {
            return Next::Over(NotSent::Recipients {
                refused: std::mem::take(&mut self.refused),
                accepted: self.accepted,
            });
        }
        // `DATA` never goes with the others: once the server said 354, one refused recipient could no
        // longer keep the rest from getting the message.
        if !self.asked_for_data {
            self.asked_for_data = true;
            self.due.push_back(Due::Data);
            return Next::Say(command::DATA.to_vec());
        }
        // From here on the message is taken or refused as a whole, or the connection is over.
        self.began = false;
        Next::Message
    }

    fn commands(&mut self) -> Vec<u8> {
        let mut commands = Vec::new();
        if let Some(sender) = self.sender.take() {
            commands = sender;
            self.due.push_back(Due::Sender);
        }
        while self.due.len() < self.group
            && let Some(path) = self.envelope.to.get(self.next_recipient)
        {
            commands.extend_from_slice(&command::recipient(path));
            self.due.push_back(Due::Recipient(self.next_recipient));
            self.next_recipient += 1;
        }
        commands
    }

    /// Takes the answer [`Next::Listen`] waited for.
    pub(crate) fn take(&mut self, answer: Answer) -> Result<(), BadAnswer> {
        let due = self.due.pop_front().ok_or(BadAnswer::OutOfTurn)?;
        if answer.is_goodbye() {
            // It says so whatever was asked, and answers nothing else any more.
            self.due.clear();
            self.began = false;
            self.refusal
                .get_or_insert((due.step(), answer.into_reply()));
            return Ok(());
        }
        match (due, answer.kind()) {
            (Due::Sender, Kind::Yes) => self.began = true,
            (Due::Recipient(_), Kind::Yes) => self.accepted += 1,
            (Due::Recipient(index), Kind::No) => {
                let address = self.envelope.to[index].address.clone();
                let reply = answer.into_reply();
                self.refused.push(RefusedRecipient { address, reply });
            }
            (Due::Data, Kind::GoOn) => {}
            (Due::Sender | Due::Data, Kind::No) => {
                self.refusal = Some((due.step(), answer.into_reply()));
            }
            _ => return Err(BadAnswer::OutOfTurn),
        }
        Ok(())
    }

    /// Whether the server holds an envelope without a message, and `RSET` is due.
    pub(crate) fn began(&self) -> bool {
        self.began
    }
}

/// The server took the message and is responsible for it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    /// What it said; often the number of the message in its queue.
    pub reply: Reply,
}

/// What the answer to the whole message means. `end_left` says whether all of the message's end was
/// handed to the network, `more` is an answer that came right behind the first.
pub(crate) fn judge(
    answer: Answer,
    more: Option<&Answer>,
    end_left: bool,
) -> Result<Accepted, SendError> {
    let kind = answer.kind();
    // Two answers that say different things: one was sent before the end of the message was read,
    // and nothing tells which. A goodbye behind the answer is ordinary.
    let contradicted = more.is_some_and(|more| !more.is_goodbye() && more.kind() != kind);
    match kind {
        Kind::No if !contradicted => Err(NotSent::Refused {
            step: Step::Message,
            reply: answer.into_reply(),
        }
        .into()),
        // A yes to a message whose end did not all leave answers something else.
        Kind::Yes if !contradicted && end_left => Ok(Accepted {
            reply: answer.into_reply(),
        }),
        _ => Err(contradiction()),
    }
}

/// The server said two things that do not fit together: nobody knows.
pub(crate) fn contradiction() -> SendError {
    Unknown {
        cause: Some(Broken::BadAnswer(BadAnswer::OutOfTurn)),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reply::answer;

    const FACTS: MessageFacts = MessageFacts {
        len: 100,
        is_8bit: false,
        is_international: false,
    };

    fn capabilities(words: &str) -> Capabilities {
        let lines = words.replace(',', "\r\n250-");
        Capabilities::read(&answer(&format!("250-x\r\n250-{lines}\r\n250 END")))
    }

    fn envelope(recipients: usize) -> Envelope {
        let to: Vec<_> = (0..recipients)
            .map(|n| format!("r{n}@example.org").parse().unwrap())
            .collect();
        Envelope::new(&"me@example.org".parse().unwrap(), &to).unwrap()
    }

    /// Plays the server's answers and gives what was said, one entry for each time, and the end.
    fn play(words: &str, recipients: usize, answers: &[&str]) -> (Vec<String>, Next, bool) {
        let envelope = envelope(recipients);
        let mut transaction = Transaction::new(&capabilities(words), &envelope, FACTS).unwrap();
        let mut answers = answers.iter();
        let mut said = Vec::new();
        loop {
            match transaction.next() {
                Next::Say(bytes) => said.push(String::from_utf8(bytes).unwrap()),
                Next::Listen(_) => transaction
                    .take(answer(
                        answers.next().expect("an answer for every question"),
                    ))
                    .unwrap(),
                end => {
                    assert_eq!(answers.next(), None);
                    return (said, end, transaction.began());
                }
            }
        }
    }

    #[test]
    fn one_command_at_a_time_without_pipelining() {
        let (said, end, _) = play("SIZE 1000", 2, &["250 a", "250 b", "251 c", "354 d"]);
        assert_eq!(
            said,
            [
                "MAIL FROM:<me@example.org> SIZE=100\r\n",
                "RCPT TO:<r0@example.org>\r\n",
                "RCPT TO:<r1@example.org>\r\n",
                "DATA\r\n"
            ]
        );
        assert!(matches!(end, Next::Message));
    }

    #[test]
    fn everything_but_data_at_once_with_pipelining() {
        let (said, end, _) = play("PIPELINING", 2, &["250 a", "250 b", "250 c", "354 d"]);
        assert_eq!(said.len(), 2);
        assert_eq!(said[0].lines().count(), 3);
        assert_eq!(said[1], "DATA\r\n");
        assert!(matches!(end, Next::Message));

        let mut answers = vec!["250 x"; 121];
        answers.push("354 x");
        let (said, _, _) = play("PIPELINING", 120, &answers);
        let counts: Vec<_> = said.iter().map(|s| s.lines().count()).collect();
        assert_eq!(counts, [50, 50, 21, 1]);
    }

    #[test]
    fn one_refused_recipient_is_enough_and_all_are_heard() {
        for words in ["", "PIPELINING"] {
            let answers = ["250 a", "550 5.1.1 no", "250 b", "450 later"];
            let (said, end, began) = play(words, 3, &answers);
            assert!(!said.concat().contains("DATA"));
            assert!(began);
            let Next::Over(error) = end else { panic!() };
            assert!(!error.is_temporary());
            let NotSent::Recipients { refused, accepted } = error else {
                panic!()
            };
            let refused: Vec<_> = refused
                .iter()
                .map(|r| (r.address.as_str(), r.reply.code()))
                .collect();
            assert_eq!(refused, [("r0@example.org", 550), ("r2@example.org", 450)]);
            assert_eq!(accepted, 1);
        }
    }

    #[test]
    fn a_refused_sender_ends_it() {
        let refused = |end: Next| match end {
            Next::Over(NotSent::Refused { step, reply }) => (step, reply.code()),
            other => panic!("{other:?}"),
        };
        let (said, end, began) = play("", 3, &["550 no"]);
        assert_eq!(said.len(), 1);
        assert!(!began);
        assert_eq!(refused(end), (Step::Sender, 550));
        // The answers to what went with it are read and say nothing new.
        let (_, end, _) = play("PIPELINING", 2, &["451 no", "503 x", "503 x"]);
        assert_eq!(refused(end), (Step::Sender, 451));
        let (_, end, began) = play("", 1, &["250 a", "250 b", "552 5.3.4 no"]);
        assert_eq!(refused(end), (Step::Data, 552));
        assert!(began);
    }

    #[test]
    fn a_goodbye_ends_it_wherever_it_comes() {
        for (answers, step) in [
            (&["421 bye"][..], Step::Sender),
            (&["250 a", "550 no", "421 bye"], Step::Recipient),
            (&["250 a", "250 b", "250 c", "421 bye"], Step::Data),
        ] {
            let (_, end, began) = play("PIPELINING", 2, answers);
            let Next::Over(error) = end else { panic!() };
            assert!(error.is_temporary());
            assert!(!began);
            assert!(matches!(error, NotSent::Refused { step: s, .. } if s == step));
        }
        // What was refused before stays the reason.
        let (_, end, _) = play("PIPELINING", 2, &["550 no", "421 bye"]);
        assert!(matches!(end, Next::Over(NotSent::Refused { reply, .. }) if reply.code() == 550));
    }

    #[test]
    fn answers_that_do_not_fit_are_not_believed() {
        let envelope = envelope(1);
        for answers in [
            &["354 x"][..],
            &["250 x", "354 x"],
            &["250 x", "250 x", "250 x"],
        ] {
            let mut transaction =
                Transaction::new(&Capabilities::default(), &envelope, FACTS).unwrap();
            let mut last = Ok(());
            for text in answers {
                while let Next::Say(_) = transaction.next() {}
                last = transaction.take(answer(text));
            }
            assert_eq!(last, Err(BadAnswer::OutOfTurn), "{answers:?}");
        }
        let mut transaction = Transaction::new(&Capabilities::default(), &envelope, FACTS).unwrap();
        assert_eq!(transaction.take(answer("250 x")), Err(BadAnswer::OutOfTurn));
    }

    #[test]
    fn what_the_server_cannot_take_is_known_before_it_is_asked() {
        let check = |words: &str, to: &str, facts| {
            let envelope =
                Envelope::new(&"me@example.org".parse().unwrap(), [&to.parse().unwrap()]).unwrap();
            let mut transaction = Transaction::new(&capabilities(words), &envelope, facts)
                .inspect_err(|error| assert!(!error.is_temporary()))?;
            match transaction.next() {
                Next::Say(bytes) => Ok(String::from_utf8(bytes).unwrap()),
                other => panic!("{other:?}"),
            }
        };
        let (ann, jose) = ("ann@example.org", "josé@example.org");
        assert!(matches!(
            check("SIZE 99", ann, FACTS),
            Err(NotSent::TooLarge { limit: 99 })
        ));
        assert!(check("SIZE 100", ann, FACTS).is_ok());
        assert!(matches!(
            check("8BITMIME", jose, FACTS),
            Err(NotSent::NeedsInternational(Some(address))) if address.as_str() == jose
        ));
        // The parameter is for the envelope too, when the message itself is ASCII.
        let said = check("SMTPUTF8", jose, FACTS).unwrap();
        assert!(said.ends_with("> SMTPUTF8\r\n"));
        let eight = MessageFacts {
            is_8bit: true,
            ..FACTS
        };
        assert!(matches!(check("", ann, eight), Err(NotSent::Needs8Bit)));
        let said = check("8BITMIME", ann, eight).unwrap();
        assert!(said.ends_with("> BODY=8BITMIME\r\n"));
        let header = MessageFacts {
            is_international: true,
            ..eight
        };
        assert!(matches!(
            check("8BITMIME", ann, header),
            Err(NotSent::NeedsInternational(None))
        ));
        let said = check("SMTPUTF8", ann, header).unwrap();
        assert!(said.ends_with("> BODY=8BITMIME SMTPUTF8\r\n"));
    }

    #[test]
    fn the_last_answer_is_judged() {
        let judged = |first: &str, more: Option<&str>, end_left| match judge(
            answer(first),
            more.map(answer).as_ref(),
            end_left,
        ) {
            Ok(accepted) => format!("sent {}", accepted.reply),
            Err(SendError::NotSent(NotSent::Refused {
                step: Step::Message,
                ..
            })) => "not sent".to_owned(),
            Err(SendError::NotSent(error)) => panic!("{error:?}"),
            Err(SendError::Unknown(_)) => "unknown".to_owned(),
        };
        assert_eq!(judged("250 2.0.0 ok", None, true), "sent 250 2.0.0");
        assert_eq!(judged("252 ok", None, true), "sent 252");
        assert_eq!(judged("250 ok", None, false), "unknown");
        assert_eq!(judged("354 go", None, true), "unknown");
        for no in ["451 later", "554 no", "421 bye"] {
            assert_eq!(judged(no, None, true), "not sent");
            assert_eq!(judged(no, None, false), "not sent");
        }
        assert_eq!(judged("250 ok", Some("421 bye"), true), "sent 250");
        assert_eq!(judged("250 ok", Some("250 ok"), true), "sent 250");
        assert_eq!(judged("250 ok", Some("554 no"), true), "unknown");
        assert_eq!(judged("554 no", Some("250 ok"), true), "unknown");
        assert_eq!(judged("451 no", Some("554 no"), true), "not sent");
    }
}
