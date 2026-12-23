//! The conversation with a server as a state machine: bytes in, events out, no input, output or
//! clock of its own. [`crate::connection`] gives it a network.
//!
//! One command runs at a time. That costs little here and leaves no doubt which answer belongs to
//! which command.

use std::collections::VecDeque;

use secrecy::zeroize::Zeroizing;

use crate::capability::{Capabilities, Feature};
use crate::command::{Command, Step};
use crate::lexer::{Frame, Framer, Malformed};
use crate::response::{self, Code, Response, Status, StatusLine, Untagged};

/// Something the server said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Event {
    /// The first words of the connection.
    Greeting(StatusLine),
    /// Data, asked for or not.
    Data(Untagged),
    /// A message whose description was too large; it was passed over.
    Skipped,
    /// The server waits: more of the command may be sent.
    GoOn,
    /// The server's question in an interactive command.
    Question(Vec<u8>),
    /// The command is over.
    Done(StatusLine),
}

/// What may be sent now.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outgoing {
    /// These bytes; `last` when they complete the command.
    Bytes {
        bytes: Zeroizing<Vec<u8>>,
        last: bool,
    },
    /// So many bytes from the command's source.
    Upload(u64),
}

struct Running {
    tag: String,
    steps: VecDeque<Step>,
    interactive: bool,
    answers: usize,
    most_answers: usize,
}

/// The state of one connection.
pub(crate) struct Session {
    framer: Framer,
    greeted: bool,
    capabilities: Option<Capabilities>,
    utf8_enabled: bool,
    last_tag: u32,
    running: Option<Running>,
    /// What the server said when it closed the connection.
    goodbye: Option<StatusLine>,
}

impl Session {
    /// A connection on which the server speaks first.
    pub(crate) fn new() -> Self {
        Self {
            framer: Framer::default(),
            greeted: false,
            capabilities: None,
            utf8_enabled: false,
            last_tag: 0,
            running: None,
            goodbye: None,
        }
    }

    /// The same connection after `STARTTLS`: nothing said before counts any more.
    pub(crate) fn after_starttls() -> Self {
        Self {
            greeted: true,
            ..Self::new()
        }
    }

    /// What the server announced, if it did.
    pub(crate) fn capabilities(&self) -> Option<&Capabilities> {
        self.capabilities.as_ref()
    }

    /// Forgets the capabilities: signing in changes them.
    pub(crate) fn forget_capabilities(&mut self) {
        self.capabilities = None;
    }

    pub(crate) fn can(&self, feature: Feature) -> bool {
        self.capabilities
            .as_ref()
            .is_some_and(|capabilities| capabilities.can(feature))
    }

    /// Whether folder names and strings are UTF-8.
    pub(crate) fn utf8(&self) -> bool {
        self.utf8_enabled
            || self
                .capabilities
                .as_ref()
                .is_some_and(Capabilities::is_rev2_only)
    }

    /// What the server said when it closed the connection.
    pub(crate) fn goodbye(&self) -> Option<&StatusLine> {
        self.goodbye.as_ref()
    }

    /// Gives a command. The caller made sure that none runs.
    pub(crate) fn start(&mut self, command: Command) {
        debug_assert!(self.running.is_none(), "one command at a time");
        self.last_tag = self.last_tag.wrapping_add(1);
        let tag = format!("A{}", self.last_tag);
        self.framer.expect_literals(command.expects.literal);
        self.running = Some(Running {
            interactive: command.interactive,
            answers: 0,
            most_answers: command.expects.answers,
            steps: command.into_steps(&tag, self.can(Feature::LiteralMinus)),
            tag,
        });
    }

    /// What may be sent now; nothing while the server has to speak.
    pub(crate) fn outgoing(&mut self) -> Option<Outgoing> {
        let steps = &mut self.running.as_mut()?.steps;
        if matches!(steps.front(), Some(Step::Wait)) {
            return None;
        }
        match steps.pop_front()? {
            Step::Send(bytes) => Some(Outgoing::Bytes {
                bytes,
                last: steps.is_empty(),
            }),
            Step::Upload(size) => Some(Outgoing::Upload(size)),
            Step::Wait => None,
        }
    }

    /// Takes bytes from the front of `input` until something was said. Returns how many it took;
    /// without an event, all of them.
    pub(crate) fn take(&mut self, input: &[u8]) -> Result<(usize, Option<Event>), Malformed> {
        let mut used = 0;
        while used < input.len() {
            let (more, frame) = self.framer.take(&input[used..])?;
            used += more;
            if let Some(frame) = frame
                && let Some(event) = self.frame(frame)?
            {
                return Ok((used, Some(event)));
            }
        }
        Ok((used, None))
    }

    fn frame(&mut self, frame: Frame) -> Result<Option<Event>, Malformed> {
        let response = match frame {
            Frame::Answer(pieces) => response::parse(&pieces, self.utf8())?,
            Frame::Skipped => {
                self.count()?;
                return Ok(self.greeted.then_some(Event::Skipped));
            }
        };
        if !self.greeted {
            let Response::Untagged(Untagged::Status(line)) = response else {
                return Err(Malformed("no greeting"));
            };
            if !matches!(line.status, Status::Ok | Status::PreAuth | Status::Bye) {
                return Err(Malformed("no greeting"));
            }
            self.greeted = true;
            self.note(&line);
            return Ok(Some(Event::Greeting(line)));
        }
        match response {
            Response::GoOn(words) => {
                self.count()?;
                let Some(running) = &mut self.running else {
                    return Ok(None);
                };
                if matches!(running.steps.front(), Some(Step::Wait)) {
                    running.steps.pop_front();
                    return Ok(Some(Event::GoOn));
                }
                // One that nobody waits for means nothing.
                Ok(running.interactive.then_some(Event::Question(words)))
            }
            Response::Tagged(tag, line) => {
                if self.running.take().is_none_or(|running| running.tag != tag) {
                    return Err(Malformed("a result nobody waits for"));
                }
                self.note(&line);
                Ok(Some(Event::Done(line)))
            }
            Response::Untagged(data) => {
                self.count()?;
                match &data {
                    Untagged::Status(line) => {
                        self.note(line);
                        if line.status == Status::Bye {
                            self.goodbye = Some(line.clone());
                        }
                    }
                    Untagged::Capability(capabilities) => {
                        self.capabilities = Some(capabilities.clone());
                    }
                    Untagged::Enabled(names) => {
                        self.utf8_enabled |= names
                            .iter()
                            .any(|name| matches!(name.as_str(), "UTF8=ACCEPT" | "IMAP4REV2"));
                    }
                    Untagged::Unknown => {
                        tracing::trace!("an answer my-mail does not know was passed over");
                    }
                    _ => {}
                }
                Ok(Some(Event::Data(data)))
            }
        }
    }

    fn note(&mut self, line: &StatusLine) {
        if let Some(Code::Capability(capabilities)) = &line.code {
            self.capabilities = Some(capabilities.clone());
        }
    }

    fn count(&mut self) -> Result<(), Malformed> {
        if let Some(running) = &mut self.running {
            running.answers += 1;
            if running.answers > running.most_answers {
                return Err(Malformed("the answers do not end"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn events(session: &mut Session, input: &[u8], step: usize) -> Result<Vec<Event>, Malformed> {
        let mut found = Vec::new();
        for portion in input.chunks(step) {
            let mut at = 0;
            while at < portion.len() {
                let (used, event) = session.take(&portion[at..])?;
                at += used;
                found.extend(event);
            }
        }
        Ok(found)
    }

    fn greeted(text: &str) -> Session {
        let mut session = Session::new();
        let input = format!("{text}\r\n");
        assert_eq!(
            events(&mut session, input.as_bytes(), 1000).unwrap().len(),
            1
        );
        session
    }

    fn sent(session: &mut Session) -> Option<(String, bool)> {
        match session.outgoing()? {
            Outgoing::Bytes { bytes, last } => {
                Some((String::from_utf8(bytes.to_vec()).unwrap(), last))
            }
            Outgoing::Upload(size) => Some((format!("<{size}>"), false)),
        }
    }

    #[test]
    fn the_server_speaks_first() {
        let session = greeted("* OK [CAPABILITY IMAP4rev1 IDLE] hello");
        assert!(session.can(Feature::Idle));
        for wrong in [
            "* CAPABILITY IMAP4rev1",
            "A1 OK",
            "+ x",
            "* NO x",
            "HTTP/1.1 400 Bad Request",
            "220 smtp",
        ] {
            let input = format!("{wrong}\r\n");
            assert!(
                events(&mut Session::new(), input.as_bytes(), 1000).is_err(),
                "{wrong}"
            );
        }
        let mut full = Session::new();
        let found = events(&mut full, b"* BYE too many\r\n", 3).unwrap();
        assert!(matches!(&found[0], Event::Greeting(line) if line.status == Status::Bye));
    }

    #[test]
    fn a_command_with_a_literal_waits() {
        let mut session = greeted("* OK hi");
        session.start(
            Command::new("CREATE", false)
                .string("ü".as_bytes())
                .unwrap(),
        );
        assert_eq!(
            sent(&mut session),
            Some(("A1 CREATE {2}\r\n".to_owned(), false))
        );
        assert_eq!(sent(&mut session), None);
        assert_eq!(
            events(&mut session, b"* 3 EXISTS\r\n+ go\r\n", 2).unwrap(),
            [Event::Data(Untagged::Exists(3)), Event::GoOn]
        );
        assert_eq!(sent(&mut session), Some(("ü\r\n".to_owned(), true)));
        assert_eq!(sent(&mut session), None);
        assert!(matches!(
            &events(&mut session, b"A1 OK done\r\n", 2).unwrap()[0],
            Event::Done(_)
        ));
        // Refused before the literal was sent: it is not sent any more.
        session.start(
            Command::new("CREATE", false)
                .string("ü".as_bytes())
                .unwrap(),
        );
        sent(&mut session);
        events(&mut session, b"A2 NO no\r\n", 99).unwrap();
        assert_eq!(sent(&mut session), None);
    }

    #[test]
    fn a_result_for_another_command_ends_it() {
        let mut session = greeted("* OK hi");
        assert!(events(&mut session, b"A1 OK\r\n", 99).is_err());
        session.start(Command::new("NOOP", false));
        assert!(events(&mut session, b"A2 OK\r\n", 99).is_err());
    }

    #[test]
    fn endless_answers_end() {
        let mut session = greeted("* OK hi");
        session.start(Command::new("NOOP", false));
        let error = events(&mut session, &b"* 1 EXISTS\r\n".repeat(1_001), 4096).unwrap_err();
        assert_eq!(error, Malformed("the answers do not end"));
        let mut session = greeted("* OK hi");
        session.start(Command::new("NOOP", false));
        assert!(events(&mut session, &b"+ go\r\n".repeat(1_001), 4096).is_err());
    }

    #[test]
    fn questions_are_for_interactive_commands_only() {
        let mut session = greeted("* OK hi");
        session.start(Command::new("NOOP", false));
        assert_eq!(
            events(&mut session, b"+ what\r\nA1 OK\r\n", 99)
                .unwrap()
                .len(),
            1
        );
        session.start(Command::new("IDLE", false).interactive());
        assert_eq!(
            events(&mut session, b"+ idling\r\n", 99).unwrap(),
            [Event::Question(b"idling".to_vec())]
        );
    }

    #[test]
    fn utf_8_is_switched_on() {
        let mut session = greeted("* OK [CAPABILITY IMAP4rev1 UTF8=ACCEPT] hi");
        assert!(!session.utf8());
        events(&mut session, b"* ENABLED utf8=accept\r\n", 99).unwrap();
        assert!(session.utf8());
        assert!(greeted("* OK [CAPABILITY IMAP4rev2] hi").utf8());
        let mut secured = Session::after_starttls();
        assert!(!secured.utf8() && secured.capabilities().is_none());
        events(&mut secured, b"* BYE closing\r\n", 99).unwrap();
        assert_eq!(secured.goodbye().unwrap().status, Status::Bye);
        secured.forget_capabilities();
    }

    proptest! {
        #[test]
        fn portions_make_no_difference(
            lines in proptest::collection::vec(prop_oneof![
                Just("* 1 FETCH (UID 1 BODY[] {5}\r\na\r\nb)\r\n)\r\n"), Just("A1 OK x\r\n"),
                Just("* OK [CLOSED] {9}\r\n"), Just("* LIST () NIL {1}\r\nä\r\n"), Just("+ \r\n"),
                Just("* SEARCH 1 2\r\n"), Just("* X {2}\r\n"),
            ], 0..12),
            step in 1_usize..30,
        ) {
            let input = lines.concat();
            let run = |step| {
                let mut session = Session::after_starttls();
                session.start(Command::new("NOOP", false));
                events(&mut session, input.as_bytes(), step)
            };
            prop_assert_eq!(run(step), run(usize::MAX));
        }
    }
}
