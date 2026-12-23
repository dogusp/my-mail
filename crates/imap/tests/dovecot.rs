//! The client against a real Dovecot on this computer. Not run by default:
//!
//! ```sh
//! podman pull docker.io/dovecot/dovecot:2.4.5
//! sh crates/imap/tests/dovecot/run.sh
//! ```
//!
//! The script starts the server in four configurations and runs this test against each. The end has to
//! be the same whatever the server announces.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::{named, uids};
use my_mail_imap::{
    Condition, Connection, Content, ErrorKind, Feature, Flag, FolderCheck, FolderRef, Greeted,
    IdleEnd, IdlePeriod, ImapError, ImapServer, KnownFolder, NewMessage, Query, Role, Security,
    SyncLevel, Term, UidSet,
};
use my_mail_net::{Credential, Host, NetError, TlsClient, Trust};

const ANN: &str = "ann@example.org";

async fn connect() -> Connection {
    assert_eq!(
        std::env::var("MY_MAIL_SERVERS").as_deref(),
        Ok("1"),
        "run tests/dovecot/run.sh"
    );
    let port = std::env::var("MY_MAIL_DOVECOT_PORT").map_or(31_993, |port| port.parse().unwrap());
    let host = Host::new("127.0.0.1").unwrap();
    let mut server = ImapServer::new(host, port, Security::Implicit);
    let tls = TlsClient::load().await.unwrap();
    let mut tries = 0;
    let greeted = loop {
        match Greeted::connect(&server, &tls).await {
            Ok(greeted) => break greeted,
            // Its own certificate, which nobody signed: pinned, as the user would.
            Err(ImapError::Net(NetError::Untrusted(untrusted))) => {
                server.trust = Trust::Pinned(untrusted.fingerprint);
            }
            Err(error) => {
                tries += 1;
                assert!(tries < 50, "no server: {error:?}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    };
    let credential = Credential::password(ANN, "made-up".into()).unwrap();
    greeted.sign_in(&credential).await.unwrap()
}

async fn add(connection: &mut Connection, folder: &str, text: &str, flags: &[Flag]) {
    let raw =
        format!("Message-ID: <{text}@example.org>\r\nSubject: {text}\r\n\r\nHello {text}\r\n");
    let mut source = raw.as_bytes();
    let new = NewMessage {
        source: &mut source,
        size: raw.len() as u64,
        flags,
        date: None,
    };
    connection.append(&named(folder), new).await.unwrap();
}

async fn check(
    connection: &mut Connection,
    folder: &str,
    known: Option<(&KnownFolder<'_>, SyncLevel)>,
) -> my_mail_imap::FolderChanges {
    let name = named(folder);
    let open = connection.open(&name).await.unwrap().clone();
    let none = UidSet::new();
    let first = KnownFolder {
        name: &name,
        validity: open.validity,
        uid_next: None,
        modseq: None,
        uids: &none,
    };
    let found = connection
        .check_folder(known.map_or(first, |(known, _)| *known))
        .await
        .unwrap();
    let FolderCheck::Changes(changes) = found else {
        panic!("numbered anew")
    };
    if let Some((_, level)) = known {
        assert_eq!(changes.level, level);
    }
    *changes
}

#[tokio::test]
#[ignore = "needs a Dovecot on this computer: tests/dovecot/run.sh"]
#[allow(clippy::too_many_lines, reason = "one story, each step on the last")]
async fn a_mailbox_from_the_first_folder_to_the_last_message() {
    let configuration = std::env::var("MY_MAIL_DOVECOT").unwrap_or_default();
    let mut connection = connect().await;
    let level = match configuration.as_str() {
        "no-qresync" => SyncLevel::CondStore,
        "no-condstore" => SyncLevel::Plain,
        _ => SyncLevel::QResync,
    };
    assert_eq!(connection.sync_level(), level);

    // Folders, with a name that needs encoding.
    let unique = format!("Entw\u{fc}rfe {}", std::process::id());
    connection
        .create_folder(&named(&unique), Some(Role::Drafts))
        .await
        .unwrap();
    let error = connection
        .create_folder(&named(&unique), None)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
    let folders = connection.folders().await.unwrap();
    assert!(folders.iter().any(|folder| folder.name == named(&unique)));
    let target = format!("{unique} 2");
    connection
        .create_folder(&named(&target), None)
        .await
        .unwrap();

    // Messages.
    for text in ["one", "two", "three", "four"] {
        add(&mut connection, &unique, text, &[Flag::Seen]).await;
    }
    let first = check(&mut connection, &unique, None).await;
    assert_eq!(first.arrived, uids(1..=4));
    let name = named(&unique);
    let folder = FolderRef {
        name: &name,
        validity: first.folder.validity,
    };
    let batch = connection.messages(folder, &first.arrived).await.unwrap();
    assert_eq!(batch.found.len(), 4);
    assert!(
        batch
            .found
            .iter()
            .all(|message| message.flags.seen && message.structure.is_ok())
    );
    let mut whole = Vec::new();
    connection
        .download(
            folder,
            common::uid(2),
            Content::Whole,
            0,
            100_000,
            &mut whole,
        )
        .await
        .unwrap();
    assert!(whole.ends_with(b"Hello two\r\n"));

    // Another program changes things.
    let mut other = connect().await;
    other
        .change_flags(folder, &uids([1]), &[Flag::Seen], false)
        .await
        .unwrap();
    add(&mut other, &unique, "five", &[]).await;
    let known = KnownFolder {
        name: &name,
        validity: first.folder.validity,
        uid_next: first.folder.uid_next,
        modseq: first.seen_up_to,
        uids: &first.arrived,
    };
    let second = check(&mut connection, &unique, Some((&known, level))).await;
    assert_eq!(second.arrived, uids([5]));
    if second.flags_complete {
        assert_eq!(second.flags.len(), 1);
        assert!(!second.flags[0].flags.seen);
    }

    // Moving and removing.
    let moved = connection
        .move_messages(folder, &uids([2, 3]), &named(&target))
        .await
        .unwrap();
    assert!(moved.error.is_none(), "{moved:?}");
    assert_eq!(moved.done.len(), 2);
    let left = connection.list_uids(folder).await.unwrap();
    assert!(left.contains(common::uid(4)));
    if connection.can(Feature::UidPlus) {
        assert!(moved.done.iter().all(|(_, place)| place.is_some()));
        assert_eq!(left, uids([1, 4, 5]));
        let acted = connection
            .delete_for_good(folder, &uids([1]))
            .await
            .unwrap();
        assert_eq!(acted.done, uids([1]));
        assert_eq!(connection.list_uids(folder).await.unwrap(), uids([4, 5]));
    } else {
        assert!(
            connection
                .delete_for_good(folder, &uids([1]))
                .await
                .is_err()
        );
        assert_eq!(connection.list_uids(folder).await.unwrap(), uids(1..=5));
    }

    // Searching, by words and by id.
    let query = Query {
        conditions: vec![Condition::Is(Term::Subject("five".to_owned()))],
        newest: None,
    };
    assert_eq!(connection.search(folder, &query).await.unwrap(), uids([5]));
    let found = connection
        .find_message(folder, "<five@example.org>", None)
        .await
        .unwrap();
    assert_eq!(found, uids([5]));

    // News.
    // What this connection did itself above may be told first; the new message must come all the same.
    let waiting = async {
        let mut told = Vec::new();
        loop {
            let end = connection
                .idle(folder, IdlePeriod::default(), std::future::pending())
                .await
                .unwrap();
            let IdleEnd::News(hints) = end else {
                panic!("waiting ended without news: {end:?}, after {told:?}");
            };
            let arrived = hints.arrived;
            told.push(hints);
            if arrived {
                break told;
            }
        }
    };
    let change = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        add(&mut other, &unique, "six", &[]).await;
    };
    let (told, ()) = tokio::time::timeout(Duration::from_mins(1), async {
        tokio::join!(waiting, change)
    })
    .await
    .unwrap();
    eprintln!("told while waiting: {told:?}");
    assert!(
        told.len() <= 2,
        "more than one round before the news: {told:?}"
    );

    for name in [&unique, &target] {
        connection.delete_folder(&named(name)).await.unwrap();
    }
    connection.close().await;
    other.close().await;
}
