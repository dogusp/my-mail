//! Searching: every message that matches is found, in every folder, and more only where the server cannot tell.

use my_mail_search::{Calendar, Places, Query};

use super::common::{EVERYTHING, Folder as Box_, PLAIN, Trick, mail};
use super::*;
use crate::error::ErrorKind;
use crate::reading::{Found, Search};

pub(super) async fn search(
    mailbox: &ImapMailbox,
    text: &str,
    folder: Option<&ServerId>,
) -> Result<Found, ProviderError> {
    let query = Query::parse(text);
    let places = Places {
        accounts: &[],
        folders: &[],
    };
    let now = "2026-03-10T12:00[UTC]".parse().unwrap();
    let calendar = Calendar::at(&now, jiff::civil::Weekday::Monday);
    let search = Search {
        query: &query,
        places: &places,
        calendar: &calendar,
    };
    mailbox.search(search, folder).await
}

/// The numbers in the subjects, sorted.
fn numbers(found: &Found) -> Vec<u32> {
    let mut all: Vec<u32> = found
        .messages
        .iter()
        .map(|placed| {
            let subject = placed.message.subject.as_str();
            subject.rsplit(' ').next().unwrap().parse().unwrap()
        })
        .collect();
    all.sort_unstable();
    all
}

#[tokio::test(start_paused = true)]
async fn every_folder_is_searched() {
    for capabilities in [EVERYTHING, PLAIN] {
        let fake = Fake::with_mails(capabilities, 3);
        fake.folder("Archive", |folder| folder.add(&mail(12)));
        fake.folder("Trash", |folder| folder.add(&mail(21)));
        fake.inbox(|inbox| {
            inbox.flag(3, "\\Seen", true);
            inbox.flag(2, "\\Deleted", true);
        });
        let (mailbox, holder, inbox) = ready(&fake).await;
        let all = search(&mailbox, "hello", None).await.unwrap();
        assert_eq!(numbers(&all), [1, 3, 12, 21]);
        assert!(!all.is_cut);
        assert!(
            all.messages[0]
                .message
                .preview
                .as_str()
                .starts_with("Hello")
        );
        let one = search(&mailbox, "subject:12", None).await.unwrap();
        assert_eq!(numbers(&one), [12]);
        assert_eq!(
            one.messages[0].place,
            Some(crate::sync::Whereabouts::Folder(holder.token("Archive")))
        );
        let there = search(&mailbox, "hello is:unread", Some(&inbox))
            .await
            .unwrap();
        assert_eq!(numbers(&there), [1]);
        let without = search(&mailbox, "hello -\"number 1\"", None).await.unwrap();
        assert_eq!(numbers(&without), [3, 21]);
        // Nothing the server can be asked.
        assert_eq!(
            search(&mailbox, "category:Red", None).await.unwrap(),
            Found::default()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn days_at_the_edge_are_found() {
    let fake = Fake::with_mails(EVERYTHING, 5);
    fake.inbox(|inbox| {
        for (mail, day) in inbox.mails.iter_mut().zip([1, 4, 5, 6, 9]) {
            mail.received = format!("{day:02}-Mar-2026 23:30:00 +0000");
        }
    });
    let (mailbox, _, _) = ready(&fake).await;
    let found = search(&mailbox, "on:2026-03-05", None).await.unwrap();
    assert_eq!(numbers(&found), [2, 3, 4]);
    let found = search(&mailbox, "after:2026-03-07", None).await.unwrap();
    assert_eq!(numbers(&found), [3, 4, 5]);
}

#[tokio::test(start_paused = true)]
async fn what_files_a_message_has_is_seen_here() {
    let fake = Fake::with_mails(EVERYTHING, 300);
    let with = |name: &str| {
        format!(
            "((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 5 1 NIL NIL NIL NIL)\
             (\"APPLICATION\" \"PDF\" (\"NAME\" \"{name}\") NIL NIL \"BASE64\" 5 NIL \
             (\"ATTACHMENT\" (\"FILENAME\" \"{name}\")) NIL NIL) \"MIXED\" (\"BOUNDARY\" \"x\") NIL NIL NIL)"
        )
    };
    fake.inbox(|inbox| {
        for (number, name) in [
            (2, "Report Q4.pdf"),
            (150, "=?utf-8?q?B=C3=BCt=C3=A7e?=.pdf"),
        ] {
            inbox.mails[number - 1].parts = Some(super::common::Parts {
                structure: with(name),
                sections: [("1".to_owned(), b"Hello".to_vec())].into(),
            });
        }
    });
    let (mailbox, _, _) = ready(&fake).await;
    let found = async |text: &str| numbers(&search(&mailbox, text, None).await.unwrap());
    assert_eq!(found("has:attachment").await, [2, 150]);
    assert_eq!(found("attachment:q4").await, [2]);
    assert_eq!(found("attachment:b\u{fc}t\u{e7}e hello").await, [150]);
    assert_eq!(found("has:attachment -attachment:q4").await, [150]);
}

#[tokio::test(start_paused = true)]
async fn the_newest_are_given_and_that_there_are_more_is_said() {
    let fake = Fake::with_mails(EVERYTHING, 260);
    let (mailbox, _, inbox) = ready(&fake).await;
    let found = search(&mailbox, "hello", Some(&inbox)).await.unwrap();
    assert!(found.is_cut);
    assert_eq!(numbers(&found), (61..=260).collect::<Vec<_>>());
    let found = search(&mailbox, "hello", None).await.unwrap();
    assert!(found.is_cut);
    assert_eq!(numbers(&found), (211..=260).collect::<Vec<_>>());
    assert!(!search(&mailbox, "subject:77", None).await.unwrap().is_cut);
    // Of many folders, the newest of all.
    for number in 0..5_u32 {
        let name = format!("F{number}");
        fake.state().folders.insert(name.clone(), Box_::new(""));
        fake.folder(&name, |folder| {
            for more in 0..50 {
                folder.add(&mail(1_000 * (number + 1) + more));
            }
            for mail in &mut folder.mails {
                mail.received = format!("0{}-Mar-2026 10:00:00 +0000", number + 2);
            }
        });
    }
    let (mailbox, _, _) = ready(&fake).await;
    let found = search(&mailbox, "hello", None).await.unwrap();
    assert_eq!(found.messages.len(), 200);
    assert!(found.is_cut);
}

#[tokio::test(start_paused = true)]
async fn a_folder_that_cannot_be_searched_is_told_of() {
    let fake = Fake::with_mails(EVERYTHING, 2);
    fake.folder("Archive", |folder| folder.add(&mail(3)));
    let (mailbox, _, inbox) = ready(&fake).await;
    fake.trick(
        "UID SEARCH",
        Trick::Say("{tag} NO [BADCHARSET (US-ASCII)] not such letters\r\n".to_owned()),
    );
    let found = search(&mailbox, "hello", None).await.unwrap();
    assert!(found.is_cut);
    // The archive comes first.
    assert_eq!(numbers(&found), [1, 2]);
    // The only one there is.
    fake.trick(
        "UID SEARCH",
        Trick::Say("{tag} NO [BADCHARSET (US-ASCII)] not such letters\r\n".to_owned()),
    );
    let error = search(&mailbox, "hello", Some(&inbox)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    fake.trick("UID SEARCH", Trick::Cut);
    let error = search(&mailbox, "hello", None).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Offline);
}
