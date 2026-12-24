//! What waited in the outbox of an earlier version goes on after the upgrade, and goes once.
//!
//! `databases/202bc34-outbox.db.gz` was written by the hub and the store of commit 202bc34 (schema 22): three mails were sent without a connection. One was
//! being sent when my-mail was killed, one was queued, and of one the time to undo ran. Its people are made up.
//!
//! `databases/202bc34-mailbox.db.gz` is of the same version, with two accounts and everything a mail in the outbox can be: unsure, sent or deleted by
//! another device, cut off, queued and held, and two drafts; most of them with a file.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::time::Duration;

use my_mail_store::DraftRow;
use my_mail_sync::Connectivity;

use super::super::*;
use super::support::{Bench, Tokens};

const DATABASE: &[u8] = include_bytes!("databases/202bc34-outbox.db.gz");
const MAILBOX: &[u8] = include_bytes!("databases/202bc34-mailbox.db.gz");

fn unpacked(packed: &[u8]) -> Vec<u8> {
    let mut database = Vec::new();
    flate2::read::GzDecoder::new(packed)
        .read_to_end(&mut database)
        .unwrap();
    database
}

/// What went, by the text, which the test's mails have for themselves.
fn went(bench: &Bench, text: &str) -> usize {
    let sent = bench.graph.sent();
    sent.iter().filter(|mail| mail.html.contains(text)).count()
}

#[tokio::test]
async fn what_waited_in_the_outbox_goes_once_after_the_upgrade() {
    let database = unpacked(DATABASE);
    let version = u32::from_be_bytes(database[60..64].try_into().unwrap());
    assert_eq!(version, 22, "it is as it was then");
    let mut bench = Bench::over(&database, &[]).await;
    let rows = bench.store.drafts().await.unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row.parcels.is_empty()));
    let cut_off = rows.iter().find(|row| row.server.is_some()).unwrap();
    // The request to send it never came: it is a draft there still.
    let copy = cut_off.server.as_ref().unwrap().id.as_str().to_owned();
    bench.graph.put(&copy, "<p>It was cut off</p>", true, &[]);

    bench.network.send_replace(Connectivity::Online);
    bench
        .until("what waited is sent", async || {
            bench.store.drafts().await.unwrap().len() == 1
        })
        .await;
    bench.outbox(|state| *state == OutboxState::Unsure).await;
    // Nothing goes later either, nor at the next start.
    tokio::time::sleep(Duration::from_millis(300)).await;
    bench.stop().await;
    bench.start();
    bench.outbox(|state| *state == OutboxState::Unsure).await;
    assert_eq!(went(&bench, "It was queued"), 1);
    assert_eq!(went(&bench, "It was held"), 1);
    assert_eq!(
        went(&bench, "It was cut off"),
        0,
        "only the user may say that it goes again"
    );
    bench.stop().await;
}

/// The files of the mails in [`MAILBOX`], by the subject.
const FILES: [(&str, &str, &[u8]); 6] = [
    ("draft there", "there.bin", &[7; 70_000]),
    ("draft here", "here.txt", b"only here"),
    ("cut off", "cut.txt", b"cut off file"),
    ("queued one", "queued.txt", b"queued one"),
    ("queued two", "queued.txt", b"queued two"),
    ("held one", "held.txt", b"held file"),
];

/// The copies [`FILES`] have on the disk, by the names the database has for them.
fn copies(database: &[u8]) -> Vec<(String, &'static [u8])> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    std::fs::write(&path, database).unwrap();
    let database = rusqlite::Connection::open(path).unwrap();
    let name = "SELECT stored FROM draft_files AS f JOIN drafts AS d ON d.id = f.draft_id \
                WHERE d.fields ->> 'subject' = ?1";
    let stored = |subject: &str| database.query_one(name, [subject], |row| row.get(0));
    FILES
        .iter()
        .map(|(subject, _, bytes)| (stored(subject).unwrap(), *bytes))
        .collect()
}

/// What went, with its files, by its subject.
fn all_that_went(bench: &Bench) -> BTreeMap<String, Vec<(String, Vec<u8>)>> {
    let mut all = BTreeMap::new();
    for mail in bench.graph.sent() {
        let files = mail.files.into_iter().map(|file| (file.name, file.bytes));
        let before = all.insert(mail.subject.clone(), files.collect());
        assert_eq!(before, None, "{} went twice", mail.subject);
    }
    all
}

fn with_files(subjects: &[&str]) -> BTreeMap<String, Vec<(String, Vec<u8>)>> {
    let files = |subject: &str| {
        let own = FILES.iter().filter(|file| file.0 == subject);
        own.map(|(_, name, bytes)| ((*name).to_owned(), bytes.to_vec()))
            .collect()
    };
    let named = subjects.iter();
    named
        .map(|subject| ((*subject).to_owned(), files(subject)))
        .collect()
}

fn subject(row: &DraftRow) -> String {
    let fields: serde_json::Value = serde_json::from_str(&row.fields).unwrap();
    fields["subject"].as_str().unwrap().to_owned()
}

/// The server as it was. No request to send came to it, but that of another device.
fn serve_as_it_was(bench: &Bench, rows: &[DraftRow]) {
    bench.graph.count_on_from(85);
    for row in rows {
        let (Some(copy), text) = (&row.server, subject(row)) else {
            continue;
        };
        let own = FILES.iter().filter(|file| file.0 == text);
        let files: Vec<_> = own.map(|(_, name, bytes)| (*name, *bytes)).collect();
        let html = format!("<p>{text}</p>");
        bench.graph.put(copy.id.as_str(), &html, true, &files);
        bench.graph.elsewhere(|mails| {
            let mail = mails.get_mut(copy.id.as_str()).unwrap();
            mail.subject = text.clone();
            for (there, here) in mail.files.iter_mut().zip(&row.files) {
                here.server_id
                    .as_ref()
                    .unwrap()
                    .as_str()
                    .clone_into(&mut there.id);
            }
            mail.is_draft = text != "sent elsewhere";
            mail.is_gone = text == "deleted elsewhere";
        });
    }
}

#[tokio::test]
async fn every_state_of_the_outbox_in_two_accounts_is_what_it_was_after_the_upgrade() {
    let database = unpacked(MAILBOX);
    assert_eq!(
        database[60..64],
        22_u32.to_be_bytes(),
        "it is as it was then"
    );
    let mut bench = Bench::over(&database, &copies(&database)).await;
    let accounts = bench.store.accounts().await.unwrap();
    bench
        .mailboxes
        .send_modify(|all| all.push((accounts[1].id, Tokens::default())));
    let rows = bench.store.drafts().await.unwrap();
    let ids: BTreeMap<_, _> = rows.iter().map(|row| (subject(row), row.id)).collect();
    assert_eq!((rows.len(), ids.len()), (10, 10));

    serve_as_it_was(&bench, &rows);
    let went = ["held one", "queued one", "queued two"];
    bench.network.send_replace(Connectivity::Online);
    bench
        .until("what waited is sent", async || {
            bench.store.drafts().await.unwrap().len() == 7
        })
        .await;
    assert_eq!(all_that_went(&bench), with_files(&went));
    // Nothing goes later either, nor at the next start. Everything else is what it was.
    tokio::time::sleep(Duration::from_millis(300)).await;
    bench.stop().await;
    bench.start();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut states = BTreeMap::new();
    for row in bench.store.drafts().await.unwrap() {
        let state = row.outbox.as_ref().map(|item| item.state.clone());
        states.insert(subject(&row), state);
    }
    let wanted = [
        ("cut off", Some("unknown:1")),
        ("deleted elsewhere", Some("failed:deleted_elsewhere")),
        ("draft here", None),
        ("draft there", None),
        ("sent elsewhere", Some("failed:sent_elsewhere")),
        ("unsure one", Some("unknown:1")),
        ("unsure two", Some("unknown:1")),
    ]
    .map(|(text, state)| (text.to_owned(), state.map(str::to_owned)));
    assert_eq!(states, BTreeMap::from(wanted));
    assert_eq!(all_that_went(&bench), with_files(&went));

    // Only what the user says of them moves them.
    for text in ["unsure one", "cut off", "sent elsewhere"] {
        let draft = ids[text];
        bench.send(WritingCommand::SendAgain { draft });
    }
    bench.send(WritingCommand::WasSent {
        draft: ids["unsure two"],
    });
    let compose = bench.next_compose();
    bench.send(WritingCommand::TakeBack {
        draft: ids["deleted elsewhere"],
        compose,
    });
    assert!(
        bench
            .content(compose)
            .await
            .body
            .contains("deleted elsewhere")
    );
    for text in ["draft there", "draft here"] {
        let compose = bench.next_compose();
        let start = Start::Draft(ids[text]);
        bench.send(WritingCommand::Open { compose, start });
        assert!(bench.content(compose).await.body.contains(text));
        let has_file = |state: &DraftState| {
            state.files.len() == 1 && state.files[0].progress == FileProgress::Ready
        };
        bench.state(compose, has_file).await;
    }
    bench
        .until("they are gone", async || {
            bench.store.drafts().await.unwrap().len() == 4
        })
        .await;
    let went = [&went[..], &["cut off", "unsure one"]].concat();
    assert_eq!(all_that_went(&bench), with_files(&went));
    bench.stop().await;
}
