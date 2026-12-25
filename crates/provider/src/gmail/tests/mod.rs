//! Against the fake Gmail of `crates/gmail`, with a holder that does with the news what the engine and the store do.

mod acting;
mod folders;
mod pages;
mod putting;
mod reading;
mod searching;

use std::collections::BTreeMap;
use std::time::Duration;

use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_gmail::{GmailConfig, MessageId, QuotaBudget, RetryPolicy};
use my_mail_model::{
    CategoryName, DeltaCursor, FlagStatus, Marks, Place, RemoteMessage, ServerId, Whereabouts,
};
use my_mail_store::Answer;

use super::*;
use crate::changes::Told;
use crate::error::ErrorKind;
use crate::sync::MessageNews;

/// A new start of my-mail: nothing is in memory.
pub(crate) fn mailbox(gmail: &FakeGmail) -> GmailMailbox {
    let config = GmailConfig::default()
        .with_endpoint(gmail.endpoint())
        .with_timeouts(Duration::from_secs(5), Duration::from_secs(5))
        // Nobody waits for the next minute.
        .with_budget(QuotaBudget::new(u32::MAX, 0))
        .with_retry(RetryPolicy::new(
            2,
            Duration::from_millis(1),
            Duration::from_millis(5),
        ));
    GmailMailbox::new(GmailClient::new(config, AnyTokens::new(gmail.tokens())).unwrap())
}

/// An answer that says when to come back.
fn later(status: u16, reason: &'static str, seconds: u64) -> Fault {
    Fault::Answer {
        status,
        reason,
        message: "Try again later".to_owned(),
        retry_after: Some(seconds),
    }
}

fn server(id: &MessageId) -> ServerId {
    id.as_str().parse().unwrap()
}

fn category(name: &str) -> CategoryName {
    CategoryName::new(name).unwrap()
}

/// How many requests had `what` in their `METHOD path`.
fn count(gmail: &FakeGmail, what: &str) -> usize {
    gmail
        .asked()
        .iter()
        .filter(|asked| format!("{} {}", asked.method, asked.path).contains(what))
        .count()
}

fn sorted(mut marks: Marks) -> Marks {
    marks
        .categories
        .sort_by(|one, other| one.as_str().cmp(other.as_str()));
    marks
}

fn marks_of(message: &RemoteMessage, place: &Whereabouts) -> Marks {
    let Whereabouts::Places(places) = place else {
        panic!("Gmail always says all places");
    };
    sorted(Marks {
        places: *places,
        unread: !message.read,
        flagged: message.flag == FlagStatus::Flagged,
        categories: message.categories.clone(),
    })
}

/// What Gmail has, with the names of its labels.
async fn truth(gmail: &FakeGmail) -> BTreeMap<ServerId, Marks> {
    let labels = mailbox(gmail).labels_now().await.unwrap();
    gmail
        .messages()
        .into_iter()
        .map(|message| {
            let on: Vec<my_mail_gmail::LabelId> = message
                .labels
                .iter()
                .filter_map(|label| my_mail_gmail::LabelId::new(label))
                .collect();
            (server(&message.id), sorted(labels.marks(&on)))
        })
        .collect()
}

/// What the store would have.
#[derive(Default)]
struct Holder {
    held: BTreeMap<ServerId, Marks>,
    cursor: Option<DeltaCursor>,
    /// While everything is read: what is beyond doubt by now.
    seen: Option<Vec<ServerId>>,
}

impl Holder {
    async fn fetch(&mut self, mailbox: &GmailMailbox, id: ServerId) -> Result<(), NewsError> {
        match mailbox.message(&id).await? {
            Some(placed) => {
                let marks = marks_of(&placed.message, &placed.place.unwrap());
                self.held.insert(id, marks);
            }
            None => {
                self.held.remove(&id);
            }
        }
        Ok(())
    }

    /// Reads and keeps one page, and says whether the round is over.
    async fn read(&mut self, mailbox: &GmailMailbox) -> Result<bool, NewsError> {
        let page = match mailbox.message_page(self.cursor.as_ref()).await {
            Ok(page) => page,
            Err(error) if error.kind() == ErrorKind::CursorExpired => {
                assert!(self.cursor.is_some(), "it cannot begin");
                // What is held stays.
                self.cursor = None;
                self.seen = None;
                return Ok(false);
            }
            Err(error) => return Err(error.into()),
        };
        if self.cursor.is_none() {
            self.seen = Some(Vec::new());
        }
        for news in page.news {
            let (id, sure) = match news {
                MessageNews::Whole(placed) => {
                    let id = placed.message.server_id.clone();
                    let marks = marks_of(&placed.message, placed.place.as_ref().unwrap());
                    self.held.insert(id.clone(), marks);
                    (id, true)
                }
                MessageNews::Removed(id) => {
                    self.held.remove(&id);
                    (id, true)
                }
                MessageNews::Fetch(id) => {
                    self.fetch(mailbox, id.clone()).await?;
                    (id, true)
                }
                MessageNews::Marked { id, on, off } => {
                    if let Some(marks) = self.held.get_mut(&id) {
                        marks.put(&on);
                        marks.take(&off);
                        *marks = sorted(marks.clone());
                    } else {
                        self.fetch(mailbox, id.clone()).await?;
                    }
                    (id, true)
                }
                MessageNews::Listed { id, marks } => {
                    let sure = if let Some(held) = self.held.get_mut(&id) {
                        let sure = marks.has_all(held);
                        held.put(&marks);
                        *held = sorted(held.clone());
                        sure
                    } else {
                        self.fetch(mailbox, id.clone()).await?;
                        true
                    };
                    (id, sure)
                }
                MessageNews::Part { .. } => panic!("Gmail says no parts"),
            };
            if let (true, Some(seen)) = (sure, &mut self.seen) {
                seen.push(id);
            }
        }
        let is_done = page.cursor.is_done();
        self.cursor = Some(page.cursor);
        if is_done && let Some(seen) = self.seen.take() {
            let doubtful = self.held.keys().filter(|id| !seen.contains(id));
            let told = mailbox.ask(doubtful.cloned().collect()).await?;
            for (id, told) in told {
                match told {
                    Told::Is(Answer::There(message, place)) => {
                        self.held.insert(id, marks_of(&message, &place));
                    }
                    Told::Is(Answer::Gone) => {
                        self.held.remove(&id);
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        Ok(is_done)
    }

    /// Reads until a round is over; how many pages that took.
    async fn round(&mut self, mailbox: &GmailMailbox) -> usize {
        for pages in 1..200 {
            if self.read(mailbox).await.unwrap() {
                return pages;
            }
        }
        panic!("the round does not end");
    }

    async fn assert_same(&self, gmail: &FakeGmail) {
        assert_eq!(self.held, truth(gmail).await);
    }
}

#[tokio::test]
async fn whatever_gives_the_tokens_is_asked() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let _ = mailbox.folder_round().await.unwrap();
    // One that Gmail does not take any more is refused to its giver, and the next is asked for.
    gmail.end_access_tokens();
    let _ = mailbox.folder_round().await.unwrap();
    gmail.end_sign_in();
    let error = mailbox.folder_round().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SignInAgain);
    assert!(!format!("{mailbox:?}").contains("made-up"));
    assert_eq!(mailbox.capabilities(), Capabilities::GMAIL);
}

#[tokio::test]
async fn the_addresses_are_those_the_user_may_send_from() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let own = mailbox.addresses().await.unwrap();
    assert!(own.iter().any(|one| one.as_str() == "ada@example.com"));
    // Without the permission to read the settings it is the account's own.
    gmail.fail(
        "settings/sendAs",
        1,
        Fault::status(403, "insufficientPermissions"),
    );
    let own = mailbox.addresses().await.unwrap();
    let own: Vec<&str> = own.iter().map(EmailAddress::as_str).collect();
    assert_eq!(own, ["ada@example.com"]);
    gmail.fail("settings/sendAs", 9, Fault::status(500, "backendError"));
    let error = mailbox.addresses().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
}

/// The list has nothing of a message but its headers.
#[tokio::test]
async fn the_list_says_what_is_signed_and_what_is_encrypted() {
    use my_mail_model::MessageProtection::{Encrypted, Signed};

    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    for (kind, protection) in [
        (
            "multipart/encrypted; protocol=\"application/pgp-encrypted\"",
            Some(Encrypted),
        ),
        (
            "Multipart/Signed; protocol=\"application/pgp-signature\"",
            Some(Signed),
        ),
        (
            "application/pkcs7-mime; smime-type=enveloped-data",
            Some(Encrypted),
        ),
        (
            "application/pkcs7-mime; smime-type=signed-data",
            Some(Signed),
        ),
        ("multipart/mixed", None),
        ("text/plain", None),
        ("nonsense", None),
    ] {
        let raw = format!(
            "From: bob@example.com\r\nSubject: Hello\r\nMIME-Version: 1.0\r\nContent-Type: {kind}; boundary=\"b\"\r\n\r\n\
             --b\r\nContent-Type: text/plain\r\n\r\nWords\r\n--b--\r\n"
        );
        let id = gmail.deliver(raw.as_bytes(), &["INBOX"]);
        let placed = mailbox.message(&server(&id)).await.unwrap().unwrap();
        assert_eq!(placed.message.protection, protection, "{kind}");
    }
}

#[tokio::test]
async fn one_message_is_read_as_it_is() {
    let gmail = FakeGmail::start().await;
    let trip = gmail.add_label("Trip/North");
    let id = gmail.deliver_text("Bob <bob@example.com>", "Hello", "Tom & Ada");
    gmail.relabel(&id, &["STARRED", trip.as_str(), "IMPORTANT"], &["UNREAD"]);
    let mailbox = mailbox(&gmail);
    let placed = mailbox.message(&server(&id)).await.unwrap().unwrap();
    let message = &placed.message;
    assert_eq!(message.subject.as_str(), "Hello");
    assert_eq!(
        message.from.as_ref().unwrap().address.as_str(),
        "bob@example.com"
    );
    assert_eq!(message.categories, [category("Trip/North")]);
    assert_eq!(message.flag, FlagStatus::Flagged);
    assert!(message.read && !message.draft && !message.has_attachments);
    assert!(message.conversation.is_some() && message.sent_at.is_some());
    let place = Whereabouts::Places([Place::Inbox].into_iter().collect());
    assert_eq!(placed.place, Some(place));

    // A label made since is looked up.
    let new = gmail.add_label("New");
    gmail.relabel(&id, &[new.as_str()], &[]);
    let placed = mailbox.message(&server(&id)).await.unwrap().unwrap();
    assert_eq!(placed.message.categories.len(), 2);

    // One message that Gmail fails to give says nothing about the others.
    gmail.fail(
        &format!("GET messages/{}", id.as_str()),
        9,
        Fault::status(500, "backendError"),
    );
    let failed = mailbox.message(&server(&id)).await;
    assert!(matches!(failed, Err(NewsError::Item(_))), "{failed:?}");
    for gone in ["18c9999999999999", "not an id of Gmail's"] {
        let Ok(gone) = gone.parse() else { continue };
        assert_eq!(mailbox.message(&gone).await.unwrap(), None);
    }
}
