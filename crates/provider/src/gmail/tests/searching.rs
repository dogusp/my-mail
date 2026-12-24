//! Finding messages at Gmail.

use jiff::civil::date;
use jiff::tz::TimeZone;
use my_mail_search::{Calendar, Places, Query, Weekday};

use super::search::words_of;
use super::*;
use crate::reading::{Found, Search};

fn calendar() -> Calendar {
    let now = date(2025, 12, 23)
        .at(12, 0, 0, 0)
        .to_zoned_datetime(TimeZone::UTC)
        .unwrap();
    Calendar::at(&now, Weekday::Monday)
}

fn words(text: &str) -> Vec<String> {
    let query = Query::parse(text);
    let places = Places {
        accounts: &[],
        folders: &[],
    };
    words_of(&Search {
        query: &query,
        places: &places,
        calendar: &calendar(),
    })
}

async fn found(mailbox: &GmailMailbox, text: &str, folder: Option<&str>) -> Vec<String> {
    subjects(&search(mailbox, text, folder).await.unwrap())
}

async fn search(
    mailbox: &GmailMailbox,
    text: &str,
    folder: Option<&str>,
) -> Result<Found, ProviderError> {
    let query = Query::parse(text);
    let places = Places {
        accounts: &[],
        folders: &[],
    };
    let calendar = calendar();
    let search = Search {
        query: &query,
        places: &places,
        calendar: &calendar,
    };
    let folder: Option<ServerId> = folder.map(|folder| folder.parse().unwrap());
    mailbox.search(search, folder.as_ref()).await
}

fn subjects(found: &Found) -> Vec<String> {
    let mut all: Vec<String> = found
        .messages
        .iter()
        .map(|one| one.message.subject.as_str().to_owned())
        .collect();
    all.sort();
    all
}

#[test]
fn a_query_is_said_in_gmails_words() {
    for (text, wanted) in [
        ("plan", &["plan"][..]),
        ("OR", &["or"]),
        ("\"the plan\"", &["\"the plan\""]),
        ("a-b", &["\"a-b\""]),
        ("-draft", &["-draft"]),
        ("from:bob", &["from:bob"]),
        ("from:bob from:eve plan", &["plan", "{from:bob from:eve}"]),
        ("-from:bob", &["-from:bob"]),
        ("to:bob@example.com", &["to:\"bob@example.com\""]),
        ("subject:\"in the\"", &["subject:\"in the\""]),
        ("has:attachment is:unread", &["has:attachment", "is:unread"]),
        ("is:flagged -is:read", &["is:starred", "-is:read"]),
        ("attachment:plan.pdf", &["filename:\"plan.pdf\""]),
        ("larger:1MB", &["larger:1048576"]),
        // Seconds, not days, which would be California's.
        ("before:2025-12-02", &["before:1764633600"]),
        ("after:2025-12-02", &["after:1764633599"]),
        ("-before:2025-12-02", &["after:1764633599"]),
        ("on:2025-12-02", &["after:1764633599", "before:1764720000"]),
        // Whoever asks looks at these himself.
        ("in:inbox category:Trip -larger:1MB", &[]),
        ("!!!", &[]),
        ("", &[]),
    ] {
        assert_eq!(words(text), wanted, "{text}");
    }
    let long = vec!["word"; 600].join(" ");
    let all = words(&long);
    assert!(
        all.len() > 200 && all.join(" ").len() <= 1_500,
        "{}",
        all.len()
    );
}

#[tokio::test]
async fn messages_are_found_wherever_they_are() {
    let gmail = FakeGmail::start().await;
    let inbox = gmail.deliver_text("bob@example.com", "Plan 1", "Hello");
    let spam = gmail.deliver_text("eve@example.com", "Plan 2", "Hello");
    gmail.relabel(&spam, &["SPAM"], &["INBOX"]);
    let archived = gmail.deliver_text("bob@example.com", "Plan 3", "Hello");
    gmail.relabel(&archived, &["STARRED"], &["INBOX", "UNREAD"]);
    gmail.deliver_text("bob@example.com", "Else", "Hello");
    let mailbox = mailbox(&gmail);
    assert_eq!(
        found(&mailbox, "subject:plan", None).await,
        ["Plan 1", "Plan 2", "Plan 3"]
    );
    assert_eq!(
        found(&mailbox, "subject:plan", Some("INBOX")).await,
        ["Plan 1"]
    );
    assert_eq!(
        found(&mailbox, "subject:plan", Some("SPAM")).await,
        ["Plan 2"]
    );
    assert_eq!(
        found(&mailbox, "subject:plan", Some("all-mail")).await,
        ["Plan 3"]
    );
    assert_eq!(
        found(&mailbox, "from:eve from:bob is:unread subject:plan", None).await,
        ["Plan 1", "Plan 2"]
    );
    assert_eq!(found(&mailbox, "-is:unread", None).await, ["Plan 3"]);
    let one = search(&mailbox, "subject:\"plan 1\"", None).await.unwrap();
    assert_eq!(one.messages[0].message.server_id, server(&inbox));
    assert!(!one.is_cut);

    // Nothing to ask: nothing is.
    let _ = gmail.take_asked();
    assert_eq!(
        search(&mailbox, "category:Trip", None).await.unwrap(),
        Found::default()
    );
    assert_eq!(gmail.asked(), []);
    let error = search(&mailbox, "plan", Some("Label_9")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[tokio::test]
async fn more_than_a_search_gives_is_said() {
    let gmail = FakeGmail::start().await;
    for number in 0..101 {
        gmail.deliver_text("bob@example.com", &format!("Plan {number}"), "Hello");
    }
    let mailbox = mailbox(&gmail);
    let found = search(&mailbox, "subject:plan", None).await.unwrap();
    assert_eq!((found.messages.len(), found.is_cut), (100, true));
}
