//! Invitations in mail at a mail server, where nobody but my-mail judges them.

use std::fmt::Write as _;

use my_mail_meeting_mail::MeetingMail;
use my_mail_model::DraftId;
use my_mail_store::NewMeetingOrder;
use tokio::sync::oneshot;

use super::*;
use crate::accounts::tests::imap_server;
use crate::protection::Marked;
use crate::reading::view::{InvitationNote, InvitationState};
use crate::writing::{self, MeetingTask, NotQueued, OrderNews, OrderState};

fn event(id: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:{id}\r\n\
         DTSTAMP:20261210T080000Z\r\nDTSTART:20991217T130000Z\r\nDTEND:20991217T140000Z\r\n\
         SUMMARY:Q1 planning\r\nORGANIZER;CN=Priya:mailto:priya@example.com\r\n\
         ATTENDEE;RSVP=TRUE:mailto:me1@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// A mail with these calendars beside its text.
pub(super) fn mail(calendars: &[String]) -> Vec<u8> {
    let mut mail = "From: Priya Raman <priya@example.com>\r\nSubject: Plans\r\n\
        Message-ID: <i@example.com>\r\nMIME-Version: 1.0\r\n\
        Content-Type: multipart/alternative; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nCome\r\n"
        .to_owned();
    for calendar in calendars {
        mail += "--b\r\nContent-Type: text/calendar; method=REQUEST\r\n\r\n";
        mail += calendar;
    }
    (mail + "--b--\r\n").into_bytes()
}

/// How a server describes such a mail.
fn parts(raw: &[u8]) -> imap_server::Parts {
    let raw = String::from_utf8(raw.to_vec()).unwrap();
    let mut structure = String::new();
    let mut sections = std::collections::BTreeMap::new();
    for (at, part) in raw
        .split("--b")
        .skip(1)
        .filter(|part| *part != "--\r\n")
        .enumerate()
    {
        let (header, text) = part.split_once("\r\n\r\n").unwrap();
        let text = text.strip_suffix("\r\n").unwrap();
        let (kind, parameters) = match header.split_once("method=") {
            Some((_, method)) => ("CALENDAR", format!("(\"METHOD\" \"{method}\")")),
            None => ("PLAIN", "NIL".to_owned()),
        };
        write!(
            structure,
            "(\"TEXT\" \"{kind}\" {parameters} NIL NIL \"7BIT\" {} 3 NIL NIL NIL NIL)",
            text.len()
        )
        .unwrap();
        sections.insert((at + 1).to_string(), text.as_bytes().to_vec());
    }
    structure = format!("({structure} \"ALTERNATIVE\" (\"BOUNDARY\" \"b\") NIL NIL NIL)");
    imap_server::Parts {
        structure,
        sections,
    }
}

impl Bench {
    /// The account's mail is at a server that has `raw` in its inbox, from now on.
    pub(super) async fn at_a_server(&mut self, raw: &[u8]) -> (imap_server::Fake, MessageId) {
        let fake = imap_server::Fake::new("IMAP4rev1 UIDPLUS");
        let uid = fake.inbox(|inbox| {
            let uid = inbox.add(raw);
            inbox.mails[0].parts = Some(parts(raw));
            uid
        });
        let tokens = Tokens {
            server: Some(Spot::of(&fake).await),
            // Those that were given to the account before stay.
            dav: self.tokens().dav,
            google: self.tokens().google,
            ..Tokens::default()
        };
        self.stop().await;
        let account = self.account();
        self.mailboxes.send_modify(|boxes| boxes[0].1 = tokens);
        self.restart_after_stop();
        let paths = HashMap::from([("inbox".parse().unwrap(), "m2f:t:INBOX".to_owned())]);
        let client = self.clients.mailbox(account, &self.tokens()).unwrap();
        client.paths().unwrap().renew(paths);
        let validity = fake.inbox(|inbox| inbox.validity);
        // The list says what the mail does.
        let text = String::from_utf8_lossy(raw);
        let mut from = text.lines().filter_map(|line| line.strip_prefix("From: "));
        let (name, address) = from.next_back().unwrap().split_once(" <").unwrap();
        let from = person(name, address.trim_end_matches('>'));
        let message = self
            .message(&format!("inbox.{validity}.{uid}"), |message| {
                message.from = Some(from);
            })
            .await;
        (fake, message)
    }

    pub(super) async fn invitation(&mut self, id: MessageId) -> Invitation {
        self.find(|event| match event {
            ReadingEvent::Invitation {
                message,
                invitation,
            } if message == id => Some(*invitation),
            _ => None,
        })
        .await
    }
}

#[tokio::test]
async fn an_invitation_at_a_mail_server_has_a_card_also_without_the_server() {
    let mut bench = Bench::new().await;
    let (fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    bench.open(id);
    let card = bench.invitation(id).await;
    assert_eq!(
        (card.state, card.title.as_str()),
        (InvitationState::Open, "Q1 planning")
    );
    assert!(card.notes.is_empty() && !card.can_answer);
    let before = fake.state().commands.len();
    bench.restart().await;
    bench.open(id);
    assert_eq!(bench.invitation(id).await, card);
    assert_eq!(fake.state().commands.len(), before);
    // Nothing answers it: neither by itself nor by a press that the card doesn't offer.
    bench.send(ReadingCommand::AnswerInvitation {
        message: id,
        answer: InvitationAnswer::Accepted,
        propose: None,
        comment: String::new(),
    });
    let again = bench.invitation(id).await;
    assert_eq!(again, card);
    assert_eq!(bench.store.pending_answers().await.unwrap(), []);
    // And what is kept is still the mail.
    let (body, _) = bench.store.body(id).await.unwrap().unwrap();
    assert!(body.meeting.unwrap().contains("BEGIN:VCALENDAR"));
}

#[tokio::test]
async fn an_invitation_under_a_false_name_says_so_and_asks_nothing() {
    let mut bench = Bench::new().await;
    let raw = mail(&[event("a")]);
    let raw = String::from_utf8(raw).unwrap();
    let forged = raw.replace("From: Priya", "From: Eve <eve@example.net>\r\nFrom: Priya");
    let (_fake, id) = bench.at_a_server(forged.as_bytes()).await;
    bench.open(id);
    let card = bench.invitation(id).await;
    assert!(matches!(
        card.notes.as_slice(),
        [InvitationNote::SenderFailed {
            is_there: false,
            ..
        }]
    ));
    assert!(!card.can_answer);
}

#[tokio::test]
async fn several_invitations_are_told_as_files() {
    let mut bench = Bench::new().await;
    let (_fake, id) = bench
        .at_a_server(&mail(&[event("a"), event("b"), event("c")]))
        .await;
    bench.open(id);
    let (mut count, mut files) = (None, None);
    while count.is_none() || files.is_none() {
        match bench.event().await {
            ReadingEvent::SeveralInvitations {
                message,
                count: said,
                ..
            } if message == id => {
                count = Some(said);
            }
            ReadingEvent::Attachments { attachments, .. } => files = Some(attachments.files.len()),
            ReadingEvent::Invitation { .. } => panic!("none has a card"),
            _ => {}
        }
    }
    assert_eq!((count, files), (Some(3), Some(3)));
}

#[tokio::test]
async fn an_invitation_that_could_not_be_had_is_asked_for_again() {
    let mut bench = Bench::new().await;
    let (fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    let no = || imap_server::Trick::Say("{tag} NO not now\r\n".to_owned());
    fake.trick("BODY.PEEK[2]", no());
    fake.trick("BODY.PEEK[]", no());
    bench.open(id);
    // The text is shown all the same.
    let BodyState::Text(text) = bench.body(id).await else {
        panic!("a text");
    };
    assert_eq!(text.text.trim_end(), "Come");
    assert!(bench.store.body(id).await.unwrap().is_none());
    bench.open(id);
    assert_eq!(bench.invitation(id).await.title, "Q1 planning");
}

// ----- Answers that go by mail -----

/// What the writing hub does with the answers, as far as this hub sees it.
struct Writer {
    tasks: mpsc::UnboundedReceiver<writing::Input>,
    keys: u32,
}

/// An answer that was handed over.
struct Handed {
    mail: MeetingMail,
    title: String,
    order: NewMeetingOrder,
    agreed: Option<Marked>,
    done: oneshot::Sender<Result<DraftId, NotQueued>>,
}

impl Writer {
    /// It is there from now on.
    fn beside(bench: &Bench) -> Self {
        let (writer, tasks) = mpsc::unbounded_channel();
        bench.inputs.send(Input::Writer(writer)).unwrap();
        Self { tasks, keys: 0 }
    }

    async fn next(&mut self) -> Handed {
        let task = tokio::time::timeout(Duration::from_secs(60), self.tasks.recv()).await;
        let Some(writing::Input::Meeting(MeetingTask::Answer {
            account,
            mail,
            title,
            reply,
            agreed,
            done,
        })) = task.unwrap()
        else {
            panic!("an answer");
        };
        self.keys += 1;
        let order = NewMeetingOrder {
            account,
            key: format!("key {}", self.keys),
            fields: "{}".to_owned(),
            order: "the mail".to_owned(),
            reply: Some(reply),
            state: "queued".to_owned(),
            queued_at: Timestamp::now(),
        };
        Handed {
            mail: *mail,
            title,
            order,
            agreed,
            done,
        }
    }

    /// Takes the next one, in place of `before`.
    async fn takes(&mut self, bench: &Bench, before: Option<DraftId>) -> (MeetingMail, DraftId) {
        let handed = self.next().await;
        let id = bench.store.queue_meeting(handed.order, before).await;
        let id = id.unwrap();
        handed.done.send(Ok(id)).unwrap();
        (handed.mail, id)
    }
}

fn tells(bench: &Bench, draft: DraftId, state: OrderState) {
    let news = OrderNews { draft, state };
    bench.inputs.send(Input::Order(news)).unwrap();
}

fn says(id: MessageId, answer: InvitationAnswer) -> ReadingCommand {
    ReadingCommand::AnswerInvitation {
        message: id,
        answer,
        propose: None,
        comment: String::new(),
    }
}

fn draft_of(card: &Invitation) -> Option<DraftId> {
    card.by_mail.as_ref().unwrap().draft
}

#[tokio::test]
async fn an_answer_is_handed_to_the_writing_hub_and_the_card_follows_it() {
    let mut bench = Bench::new().await;
    let (_fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    let mut writer = Writer::beside(&bench);
    bench.open(id);
    let card = bench.invitation(id).await;
    assert!(card.can_answer && card.can_propose && card.answer.is_none());
    let by_mail = card.by_mail.unwrap();
    assert_eq!(by_mail.to.unwrap().label(), "Priya");
    assert_eq!(by_mail.from.unwrap().as_str(), "me1@example.com");
    bench.send(ReadingCommand::AnswerInvitation {
        message: id,
        answer: InvitationAnswer::Tentative,
        propose: None,
        comment: "I may be late.".to_owned(),
    });
    // It can't be pressed twice while it is made.
    let card = bench.invitation(id).await;
    assert_eq!(card.progress, AnswerProgress::Sending);
    assert!(!card.can_answer);
    let handed = writer.next().await;
    assert_eq!(handed.title, "Q1 planning");
    let mail = &handed.mail;
    assert_eq!(mail.to.len(), 1);
    assert_eq!(mail.to[0].address().as_str(), "priya@example.com");
    assert_eq!(mail.from.address().as_str(), "me1@example.com");
    assert!(mail.calendar.contains("METHOD:REPLY") && mail.calendar.contains("TENTATIVE"));
    assert!(mail.text.contains("I may be late."));
    let answers = mail.thread.in_reply_to.as_ref().unwrap();
    assert_eq!(answers.as_str().trim_matches(['<', '>']), "i@example.com");
    let draft = bench.store.queue_meeting(handed.order, None).await.unwrap();
    handed.done.send(Ok(draft)).unwrap();
    let card = bench
        .card(|card| card.progress != AnswerProgress::Sending)
        .await;
    assert_eq!(card.answer, Some(InvitationAnswer::Tentative));
    assert_eq!(draft_of(&card), Some(draft));

    let until = Timestamp::now();
    let held = OrderState::Held { until };
    let delayed = OrderState::Waits { delayed: true };
    let refused = OrderState::Failed(my_mail_compose::FailureReason::Refused);
    let is_failed = |progress: &AnswerProgress| matches!(progress, AnswerProgress::Failed(_));
    tells(&bench, draft, held);
    let waiting = AnswerProgress::Waiting {
        until,
        delayed: false,
    };
    assert_eq!(bench.invitation(id).await.progress, waiting);
    tells(&bench, draft, delayed);
    let card = bench.invitation(id).await;
    assert!(matches!(
        card.progress,
        AnswerProgress::Waiting { delayed: true, .. }
    ));
    assert!(card.can_answer);
    tells(&bench, draft, OrderState::Unsure);
    assert_eq!(bench.invitation(id).await.progress, AnswerProgress::Unknown);
    tells(&bench, draft, refused);
    let card = bench.invitation(id).await;
    assert!(is_failed(&card.progress) && draft_of(&card) == Some(draft));
    tells(&bench, draft, OrderState::Sending);
    assert!(!bench.invitation(id).await.can_answer);
    bench.store.delete_draft(draft).await.unwrap();
    tells(&bench, draft, OrderState::Over);
    assert_eq!(bench.find(is_sent).await, InvitationAnswer::Tentative);
    let card = bench.invitation(id).await;
    assert_eq!(card.progress, AnswerProgress::None);
    assert_eq!(card.answer, Some(InvitationAnswer::Tentative));
    assert!(card.can_answer && draft_of(&card).is_none());
    // The same after a restart.
    bench.restart().await;
    let _writer = Writer::beside(&bench);
    bench.open(id);
    let card = bench.invitation(id).await;
    assert_eq!(card.answer, Some(InvitationAnswer::Tentative));
}

#[tokio::test]
async fn an_answer_that_was_taken_back_was_never_given() {
    let mut bench = Bench::new().await;
    let (_fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    let mut writer = Writer::beside(&bench);
    bench.open(id);
    bench.invitation(id).await;
    bench.send(says(id, InvitationAnswer::Declined));
    let (_, draft) = writer.takes(&bench, None).await;
    let card = bench.card(|card| card.answer.is_some()).await;
    // Declined, the meeting is in no calendar it could leave.
    assert_eq!(card.state, InvitationState::Open);
    bench.store.take_meeting_back(draft).await.unwrap();
    tells(&bench, draft, OrderState::Over);
    let card = bench.card(|card| card.answer.is_none()).await;
    assert!(card.can_answer);
    assert_eq!(card.progress, AnswerProgress::None);
}

/// Of two answers the organiser takes the later one, also when both were given in the same second.
#[tokio::test]
async fn a_second_answer_is_later_than_the_first() {
    let mut bench = Bench::new().await;
    let (_fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    let mut writer = Writer::beside(&bench);
    bench.open(id);
    bench.invitation(id).await;
    let mut last = None;
    let mut before = None;
    for answer in [
        InvitationAnswer::Accepted,
        InvitationAnswer::Declined,
        InvitationAnswer::Accepted,
    ] {
        bench.send(says(id, answer));
        let (_, draft) = writer.takes(&bench, before).await;
        bench
            .card(|card| card.answer == Some(answer) && draft_of(card) == Some(draft))
            .await;
        let account = bench.account();
        let known = bench.store.meeting_replies(account, "a".to_owned()).await;
        let known = known.unwrap();
        assert_eq!(known.len(), 1);
        assert!(last < Some(known[0].stamped_at));
        last = Some(known[0].stamped_at);
        before = Some(draft);
    }
}

#[tokio::test]
async fn a_changed_time_is_asked_about_again() {
    let mut bench = Bench::new().await;
    let (_fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    let mut writer = Writer::beside(&bench);
    bench.open(id);
    bench.invitation(id).await;
    bench.send(says(id, InvitationAnswer::Accepted));
    let (_, draft) = writer.takes(&bench, None).await;
    bench.card(|card| card.answer.is_some()).await;
    bench.store.delete_draft(draft).await.unwrap();
    // What was accepted was another time.
    let changed = "UPDATE meeting_replies SET about = 'another time'";
    let path = bench.store.path().to_owned();
    let database = rusqlite::Connection::open(path).unwrap();
    assert_eq!(database.execute(changed, []).unwrap(), 1);
    drop(database);
    tells(&bench, draft, OrderState::Over);
    let card = bench.card(|card| card.answer.is_none()).await;
    assert!(card.can_answer);
}

#[tokio::test]
async fn what_the_outbox_does_not_take_is_said_and_can_be_pressed_again() {
    let mut bench = Bench::new().await;
    let (_fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    let mut writer = Writer::beside(&bench);
    bench.open(id);
    bench.invitation(id).await;
    bench.send(says(id, InvitationAnswer::Accepted));
    let handed = writer.next().await;
    let refused = NotQueued::Problem(Problem::no_account());
    handed.done.send(Err(refused)).unwrap();
    let card = bench.card(over).await;
    assert_eq!(card.progress, AnswerProgress::Failed(Problem::no_account()));
    assert!(card.can_answer && card.answer.is_none() && draft_of(&card).is_none());
    // It ends in the middle: nothing was taken either.
    bench.send(says(id, InvitationAnswer::Accepted));
    drop(writer.next().await.done);
    let card = bench.card(over).await;
    assert!(matches!(card.progress, AnswerProgress::Failed(_)));
    bench.send(says(id, InvitationAnswer::Accepted));
    let (_, draft) = writer.takes(&bench, None).await;
    let card = bench.card(|card| draft_of(card) == Some(draft)).await;
    assert_eq!(card.answer, Some(InvitationAnswer::Accepted));
}

#[tokio::test]
async fn another_time_goes_with_the_answer_or_nothing_does() {
    let mut bench = Bench::new().await;
    let (_fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    let mut writer = Writer::beside(&bench);
    bench.open(id);
    bench.invitation(id).await;
    let hour = 3_600_000;
    let now = Timestamp::now().unix_millis();
    let at = |hours: i64| Timestamp::from_unix_millis(now + hours * hour);
    let proposes = |answer, start, end| ReadingCommand::AnswerInvitation {
        message: id,
        answer,
        propose: Some((start, end)),
        comment: String::new(),
    };
    for (command, problem) in [
        (
            proposes(InvitationAnswer::Accepted, at(1), at(2)),
            Problem::no_proposals(),
        ),
        (
            proposes(InvitationAnswer::Declined, at(2), at(1)),
            Problem::no_proposals(),
        ),
        (
            proposes(InvitationAnswer::Declined, at(-1), at(1)),
            Problem::proposal_passed(),
        ),
    ] {
        bench.send(command);
        let card = bench.invitation(id).await;
        assert_eq!(card.progress, AnswerProgress::Failed(problem));
        assert!(card.answer.is_none() && card.can_answer);
    }
    bench.send(proposes(InvitationAnswer::Tentative, at(1), at(2)));
    let (mail, _) = writer.takes(&bench, None).await;
    assert!(mail.calendar.contains("METHOD:COUNTER"));
    let card = bench.card(|card| card.answer.is_some()).await;
    assert_eq!(card.proposed, Some((at(1), at(2))));
}

/// The press is the user's: my-mail ends only once the outbox has it.
#[tokio::test]
async fn an_answer_that_is_being_made_is_waited_for() {
    let mut bench = Bench::new().await;
    let (_fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    let mut writer = Writer::beside(&bench);
    bench.open(id);
    bench.invitation(id).await;
    bench.send(says(id, InvitationAnswer::Accepted));
    let store = bench.store.clone();
    let takes = async {
        let handed = writer.next().await;
        let id = store.queue_meeting(handed.order, None).await.unwrap();
        handed.done.send(Ok(id)).unwrap();
    };
    tokio::join!(bench.stop(), takes);
    let known = store.meeting_replies(bench.account(), "a".to_owned()).await;
    assert_eq!(known.unwrap().len(), 1);
}

/// Whom the hub is told about; the writing hub knows who is marked.
fn priya() -> Marked {
    Marked {
        people: vec![Person {
            name: DisplayName::new("Priya"),
            address: ClaimedAddress::new("priya@example.com"),
        }],
        is_certain: true,
    }
}

/// Nothing was given and nothing goes: the card is as before, and all the user wrote comes back with the question. The second yes takes
/// it along again.
#[tokio::test]
async fn an_answer_to_somebody_marked_comes_back_as_a_question() {
    let mut bench = Bench::new().await;
    let (_fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    let mut writer = Writer::beside(&bench);
    bench.open(id);
    bench.invitation(id).await;
    let hour = 3_600_000;
    let now = Timestamp::now().unix_millis();
    let at = |hours: i64| Timestamp::from_unix_millis(now + hours * hour);
    let (given, other_time) = (InvitationAnswer::Tentative, Some((at(1), at(2))));
    bench.send(ReadingCommand::AnswerInvitation {
        message: id,
        answer: given,
        propose: other_time,
        comment: "I may be late.".to_owned(),
    });
    let handed = writer.next().await;
    assert_eq!(handed.agreed, None);
    handed.done.send(Err(NotQueued::Marked(priya()))).unwrap();
    let asked = bench
        .find(|event| match event {
            ReadingEvent::AnswerAsks {
                message,
                answer,
                propose,
                comment,
                marked,
            } => Some((message, answer, propose, comment, marked)),
            _ => None,
        })
        .await;
    let note = "I may be late.".to_owned();
    assert_eq!(asked, (id, given, other_time, note.clone(), priya()));
    let card = bench.invitation(id).await;
    assert_eq!(card.progress, AnswerProgress::None);
    assert!(card.can_answer && card.answer.is_none() && draft_of(&card).is_none());
    let known = bench.store.meeting_replies(bench.account(), "a".to_owned());
    assert_eq!(known.await.unwrap(), [] as [my_mail_store::MeetingReply; 0]);

    bench.send(ReadingCommand::AnswerReadably {
        message: id,
        answer: given,
        propose: other_time,
        comment: note,
        agreed: priya(),
    });
    let handed = writer.next().await;
    assert_eq!(handed.agreed, Some(priya()));
    assert!(handed.mail.text.contains("I may be late."));
    assert!(handed.mail.calendar.contains("METHOD:COUNTER"));
    let draft = bench.store.queue_meeting(handed.order, None).await.unwrap();
    handed.done.send(Ok(draft)).unwrap();
    let card = bench.card(|card| card.answer.is_some()).await;
    assert_eq!((card.answer, draft_of(&card)), (Some(given), Some(draft)));
}

/// my-mail is closed while the answer is made, and it turns out that it asks something: nothing is stored that could go later.
#[tokio::test]
async fn a_question_nobody_can_see_any_more_sends_nothing() {
    let mut bench = Bench::new().await;
    let (_fake, id) = bench.at_a_server(&mail(&[event("a")])).await;
    let mut writer = Writer::beside(&bench);
    bench.open(id);
    bench.invitation(id).await;
    bench.send(says(id, InvitationAnswer::Accepted));
    let store = bench.store.clone();
    let asks = async {
        let handed = writer.next().await;
        handed.done.send(Err(NotQueued::Marked(priya()))).unwrap();
    };
    tokio::join!(bench.stop(), asks);
    let known = store.meeting_replies(bench.account(), "a".to_owned()).await;
    assert_eq!(known.unwrap(), [] as [my_mail_store::MeetingReply; 0]);
    assert_eq!(
        store.drafts().await.unwrap(),
        [] as [my_mail_store::DraftRow; 0]
    );
}
