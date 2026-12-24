//! Invitations in mail at a mail server, where nobody but my-mail judges them.

use std::fmt::Write as _;

use super::*;
use crate::accounts::tests::imap_server;
use crate::reading::view::{InvitationNote, InvitationState};

fn event(id: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:{id}\r\n\
         DTSTAMP:20261210T080000Z\r\nDTSTART:20261217T130000Z\r\nDTEND:20261217T140000Z\r\n\
         SUMMARY:Q1 planning\r\nORGANIZER;CN=Priya:mailto:priya@example.com\r\n\
         ATTENDEE;RSVP=TRUE:mailto:me1@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// A mail with these calendars beside its text.
fn mail(calendars: &[String]) -> Vec<u8> {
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
        let (kind, parameters) = if header.contains("calendar") {
            ("CALENDAR", "(\"METHOD\" \"REQUEST\")")
        } else {
            ("PLAIN", "NIL")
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
    async fn at_a_server(&mut self, raw: &[u8]) -> (imap_server::Fake, MessageId) {
        let fake = imap_server::Fake::new("IMAP4rev1 UIDPLUS");
        let uid = fake.inbox(|inbox| {
            let uid = inbox.add(raw);
            inbox.mails[0].parts = Some(parts(raw));
            uid
        });
        let tokens = Tokens {
            server: Some(Spot::of(&fake).await),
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
        let message = self
            .message(&format!("inbox.{validity}.{uid}"), |_| {})
            .await;
        (fake, message)
    }

    async fn invitation(&mut self, id: MessageId) -> Invitation {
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
