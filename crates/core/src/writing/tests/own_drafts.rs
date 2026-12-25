//! Which encrypted messages are drafts of ours: what stands around one can be written by anybody, so what is inside has to agree.

use my_mail_compose::{Draft, DraftSignature, Fragment, Recipient, RecipientEntry, Sender};
use my_mail_mime::{Attached, FileContent, Outgoing, Seed, SentTime};
use my_mail_model::{AccountId, Subject, Timestamp};
use sha2::{Digest as _, Sha256};

use super::super::own_draft::{self, Closed};
use super::super::server_draft::Trouble;
use super::locks::{Locks, key};
use crate::protection::{NotProtected, Protects};

const ME: &str = "me1@example.com";

fn person(address: &str) -> Recipient {
    Recipient::new("", address.parse().unwrap())
}

fn message() -> Outgoing {
    let from = Sender {
        account: AccountId::from_bytes([7; 16]).unwrap(),
        address: person(ME),
    };
    let mut draft = Draft::new(from, DraftSignature::None);
    draft.to = [RecipientEntry::from(person("sam@example.com"))]
        .into_iter()
        .collect();
    draft.subject = Subject::new("Lunch");
    draft.written = Fragment::from_text("the vault opens at midnight");
    let body = draft.body();
    let time = SentTime::new(Timestamp::now(), 0);
    let none = |_: &_| Attached::File(FileContent::Bytes(Vec::new()));
    Outgoing::from_draft(&draft, body, time, Seed::random().unwrap(), none).unwrap()
}

/// The mark my-mail gives a message with this name: the first half of its SHA-256, without the brackets.
fn mark(message: &Outgoing) -> [u8; 16] {
    let id = message.message_id().unwrap();
    let id = id.as_str().trim_matches(['<', '>']).to_owned();
    let sum = Sha256::digest(id.as_bytes());
    std::array::from_fn(|at| sum[at])
}

fn with_key() -> Locks {
    let locks = Locks::default();
    locks.with(&[]);
    locks
}

async fn made(locks: &Locks, message: Outgoing, mark: [u8; 16]) -> String {
    let made = locks.draft(ME.to_owned(), message, mark, b"{}".to_vec());
    String::from_utf8(made.await.unwrap()).unwrap()
}

async fn closed(text: String) -> Closed {
    own_draft::read(text.into_bytes()).await.ok().unwrap()
}

/// The same without the line in which the mark stands outside.
fn without_mark(text: &str) -> String {
    let marked = |line: &&str| !line.starts_with("X-My-Mail-Draft");
    let lines: Vec<_> = text.split("\r\n").filter(marked).collect();
    lines.join("\r\n")
}

#[tokio::test]
async fn one_of_ours_is_opened_with_or_without_the_mark_where_a_server_may_drop_it() {
    let locks = with_key();
    let message = message();
    let own = mark(&message);
    let text = made(&locks, message, own).await;
    for may_lack_mark in [false, true] {
        let opened = closed(text.clone()).await.open(Some(&locks), may_lack_mark);
        assert!(opened.await.is_ok());
    }
    let bare = without_mark(&text);
    let opened = closed(bare.clone()).await.open(Some(&locks), true);
    assert!(opened.await.is_ok());
    let refused = closed(bare).await.open(Some(&locks), false).await;
    assert!(matches!(refused, Err(Trouble::Encrypted)));
}

#[tokio::test]
async fn a_mark_that_does_not_fit_makes_it_none_of_ours() {
    let locks = with_key();
    // The mark inside belongs to another message.
    let wrong = made(&locks, message(), [1; 16]).await;
    // And here the one outside does.
    let message = message();
    let own = mark(&message);
    let right = made(&locks, message, own).await;
    let line = right
        .split("\r\n")
        .find(|line| line.starts_with("X-My-Mail-Draft"));
    let outside = right.replacen(line.unwrap(), "X-My-Mail-Draft: 0011", 1);
    assert_ne!(right, outside);
    for text in [without_mark(&wrong), wrong, outside] {
        let refused = closed(text).await.open(Some(&locks), true).await;
        assert!(matches!(refused, Err(Trouble::Encrypted)));
    }
}

/// With the mark it is ours though it can't be opened, and it is said why.
#[tokio::test]
async fn why_one_of_ours_cannot_be_opened_is_told() {
    let locks = with_key();
    let message = message();
    let own = mark(&message);
    let text = made(&locks, message, own).await;
    let refused = closed(text.clone()).await.open(None, false).await;
    assert!(matches!(
        refused,
        Err(Trouble::Closed(NotProtected::NotHere))
    ));
    let refused = closed(without_mark(&text)).await.open(None, true).await;
    assert!(matches!(refused, Err(Trouble::Encrypted)));
    locks.state().shut.insert(key());
    for text in [without_mark(&text), text] {
        let refused = closed(text).await.open(Some(&locks), true).await;
        assert!(matches!(
            refused,
            Err(Trouble::Closed(NotProtected::Locked(its, _))) if its == key()
        ));
    }
}
