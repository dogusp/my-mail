//! Servers that say too little, too much, or what is not so. What they leave out is never taken for
//! gone, done or empty.

#![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

mod common;

use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use common::{
    BARE, CONDSTORE, EVERYTHING, Fake, PASSWORD, PLAIN, Passwords, Trick, at, inbox, mail, named,
    uid, uids, validity,
};
use my_mail_imap::{
    Condition, Connection, ErrorKind, Flag, FolderChanges, FolderCheck, ImapError, KnownFolder,
    ModSeq, NewMessage, Query, Term, UidSet, WatchEnd,
};
use tokio::time::timeout;

async fn check(
    connection: &mut Connection,
    known: &UidSet,
    next: u32,
    modseq: Option<u64>,
) -> Result<FolderChanges, ImapError> {
    let check = connection
        .check_folder(KnownFolder {
            name: &inbox(),
            validity: validity(7),
            uid_next: Some(uid(next)),
            modseq: modseq.and_then(ModSeq::new),
            uids: known,
        })
        .await?;
    match check {
        FolderCheck::Changes(changes) => Ok(*changes),
        FolderCheck::Renumbered(_) => panic!("numbered anew"),
    }
}

/// `count` messages, of which a server looks at `limit` at once.
fn limited(capabilities: &str, count: u32, limit: usize, says_how_far: bool) -> Fake {
    let fake = Fake::with_mails(capabilities, count);
    fake.state().message_limit = Some((limit, says_how_far));
    fake
}

/// As `GreenMail`: `*` is known among the UIDs and not among the places.
#[tokio::test]
async fn a_list_is_asked_for_by_number_where_the_star_is_refused() {
    let fake = Fake::with_mails(PLAIN, 6);
    let mut connection = fake.connect().await;
    let bad = "{tag} BAD Search command not supported\r\n".to_owned();
    fake.trick("UID SEARCH 1:*", Trick::Say(bad.clone()));
    assert_eq!(
        connection.list_uids(at(&inbox())).await.unwrap(),
        uids(1..=6)
    );
    assert_eq!(fake.count("UID SEARCH 1:6"), 1);
    // Refused altogether it is an error, and no empty folder.
    fake.trick("UID SEARCH 1:*", Trick::Say(bad.clone()));
    fake.trick("UID SEARCH 1:6", Trick::Say(bad));
    let error = connection.list_uids(at(&inbox())).await.unwrap_err();
    assert!(matches!(error, ImapError::Refused(_)), "{error:?}");
}

#[tokio::test]
async fn a_folder_opened_without_its_size_is_not_empty() {
    for capabilities in [PLAIN, CONDSTORE, EVERYTHING] {
        let fake = Fake::with_mails(capabilities, 6);
        let mut connection = fake.connect().await;
        fake.trick(
            "SELECT",
            Trick::Say(
                "* OK [UIDVALIDITY 7] x\r\n* OK [UIDNEXT 7] x\r\n* OK [HIGHESTMODSEQ 16] x\r\n\
                 {tag} OK [READ-WRITE] ok\r\n"
                    .to_owned(),
            ),
        );
        let error = check(&mut connection, &uids(1..=6), 7, Some(16))
            .await
            .unwrap_err();
        assert!(matches!(error, ImapError::Protocol(_)), "{error:?}");
        assert!(connection.open_folder().is_none());
    }
}

#[tokio::test]
async fn a_list_cut_short_removes_nothing() {
    for answer in [
        "* SEARCH 4 5 6\r\n{tag} OK [MESSAGELIMIT 3 4] partial\r\n",
        "* SEARCH 4 5 6\r\n{tag} OK [MESSAGELIMIT 3] partial\r\n",
        "* SEARCH 4 5 6\r\n{tag} OK done\r\n",
        "{tag} OK done\r\n",
    ] {
        let fake = Fake::with_mails(PLAIN, 6);
        let mut connection = fake.connect().await;
        // One left and one came: the numbers alone show nothing wrong with what is known.
        fake.inbox(|inbox| {
            inbox.remove(6);
            inbox.add(&mail(9));
            inbox.remove(7);
        });
        fake.trick("UID SEARCH 1:*", Trick::Say(answer.to_owned()));
        let changes = check(&mut connection, &uids(1..=6), 7, None).await.unwrap();
        assert_eq!(changes.removed, uids([6]), "{answer}");
        assert!(changes.removed_complete);
        assert!(changes.arrived.is_empty());

        // And when it goes on like that, there is no result at all.
        for _ in 0..50 {
            fake.trick("UID SEARCH 1:*", Trick::Say(answer.to_owned()));
        }
        fake.trick(
            "UID SEARCH UID 1:3",
            Trick::Say("* SEARCH\r\n{tag} OK done\r\n".to_owned()),
        );
        for _ in 0..50 {
            fake.trick("UID SEARCH", Trick::Say("{tag} OK done\r\n".to_owned()));
        }
        let changes = check(&mut connection, &uids(1..=6), 7, None).await.unwrap();
        assert!(changes.removed.is_empty() && changes.arrived.is_empty());
        assert!(!changes.removed_complete);
        let error = connection.list_uids(at(&inbox())).await.unwrap_err();
        assert!(matches!(error, ImapError::Incomplete), "{error:?}");
        assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    }
}

#[tokio::test]
async fn a_limit_on_messages_is_paged_through() {
    for capabilities in [PLAIN, CONDSTORE, EVERYTHING, BARE] {
        for announced in [false, true] {
            for says_how_far in [false, true] {
                let capabilities = if announced {
                    format!("{capabilities} MESSAGELIMIT=3")
                } else {
                    capabilities.to_owned()
                };
                let what = format!("{capabilities} {says_how_far}");
                let fake = limited(&capabilities, 20, 3, says_how_far);
                let mut connection = fake.connect().await;
                let before = fake.inbox(|inbox| inbox.modseq);
                let inbox = inbox();
                let all = connection.list_uids(at(&inbox)).await.expect(&what);
                assert_eq!(all, uids(1..=20), "{what}");
                let newest = connection.newest_uids(at(&inbox), 7).await.unwrap();
                assert_eq!(newest, uids(14..=20), "{what}");
                assert!(fake.count("UID SEARCH") <= 7 + 3, "{what}");
                fake.inbox(|inbox| {
                    inbox.remove(2);
                    inbox.remove(11);
                    for number in 0..8 {
                        inbox.add(&mail(number));
                    }
                });
                let changes = check(&mut connection, &uids(1..=20), 21, Some(before))
                    .await
                    .expect(&what);
                assert_eq!(changes.removed, uids([2, 11]), "{what}");
                assert_eq!(changes.arrived, uids(21..=28), "{what}");
            }
        }
    }
}

#[tokio::test]
async fn a_search_by_words_is_paged_through() {
    let fake = limited(PLAIN, 20, 6, true);
    let mut connection = fake.connect().await;
    let query = Query {
        conditions: vec![Condition::Is(Term::Anywhere("Number 1".to_owned()))],
        newest: None,
    };
    let found = connection.search(at(&inbox()), &query).await.unwrap();
    assert_eq!(found, uids([1].into_iter().chain(10..=19)));

    // A server that says it stopped, and never gets any further, is not asked for ever.
    for _ in 0..3 {
        fake.trick(
            "UID SEARCH",
            Trick::Say("* SEARCH 20\r\n{tag} OK [MESSAGELIMIT 1 20] some\r\n".to_owned()),
        );
    }
    let error = connection.search(at(&inbox()), &query).await.unwrap_err();
    assert!(matches!(error, ImapError::Incomplete));
}

#[tokio::test]
async fn changed_flags_cut_short_are_not_all() {
    let fake = limited(&format!("{CONDSTORE} MESSAGELIMIT=2"), 6, 2, true);
    let mut connection = fake.connect().await;
    let before = fake.inbox(|inbox| inbox.modseq);
    fake.inbox(|inbox| {
        for number in 1..=6 {
            inbox.flag(number, "\\Seen", true);
        }
    });
    let changes = check(&mut connection, &uids(1..=6), 7, Some(before))
        .await
        .unwrap();
    assert_eq!((changes.flags.len(), changes.flags_complete), (6, true));

    // Without a word on how far it came, the flags have to be compared one by one.
    fake.state().message_limit = Some((2, false));
    let changes = check(&mut connection, &uids(1..=6), 7, Some(before))
        .await
        .unwrap();
    assert!(!changes.flags_complete);
    let left = uids(1..=6);
    let mut flags = connection.flags(at(&inbox()), &left).await.unwrap();
    for _ in 0..5 {
        assert!(flags.gone.is_empty());
        if flags.left.is_empty() {
            break;
        }
        let more = connection.flags(at(&inbox()), &flags.left).await.unwrap();
        flags.found.extend(more.found);
        flags.left = more.left;
    }
    assert_eq!(flags.found.len(), 6);
}

#[tokio::test]
async fn what_came_with_opening_may_be_cut_short_too() {
    // A change too large to read, and the server's own limit, both without a word on what is missing.
    let long = format!("{} ", "k".repeat(200)).repeat(6_000);
    for trick in [
        Trick::Swap("OK [READ-WRITE]", "OK [MESSAGELIMIT 1 6]"),
        Trick::First(format!("* 1 FETCH (UID 1 FLAGS ({}))\r\n", long.trim())),
    ] {
        let fake = Fake::with_mails(EVERYTHING, 6);
        let mut connection = fake.connect().await;
        let now = fake.inbox(|inbox| inbox.modseq);
        fake.trick("SELECT", trick);
        let known = uids(1..=6);
        let changes = check(&mut connection, &known, 7, Some(now)).await.unwrap();
        assert!(!changes.flags_complete);
        assert!(changes.removed.is_empty() && changes.arrived.is_empty());
        assert!(fake.count("UID SEARCH") > 0);
        // Usually nothing more is asked.
        let before = fake.count("UID SEARCH");
        let changes = check(&mut connection, &known, 7, Some(now)).await.unwrap();
        assert!(changes.flags_complete);
        assert_eq!(fake.count("UID SEARCH"), before);
    }
}

#[tokio::test]
async fn one_bad_message_does_not_keep_the_others_from_being_read() {
    for flags_only in [false, true] {
        let fake = Fake::with_mails(PLAIN, 40);
        let mut connection = fake.connect().await;
        let inbox = inbox();
        // Every command that includes message 17 is refused.
        fake.state().refused_with = Some(17);
        let (found, gone, unreadable, left) = if flags_only {
            let batch = connection.flags(at(&inbox), &uids(1..=41)).await.unwrap();
            let found: UidSet = batch.found.iter().map(|flags| flags.uid).collect();
            (found, batch.gone, batch.unreadable, batch.left)
        } else {
            let batch = connection
                .messages(at(&inbox), &uids(1..=41))
                .await
                .unwrap();
            let found: UidSet = batch.found.iter().map(|message| message.uid).collect();
            (found, batch.gone, batch.unreadable, batch.left)
        };
        assert_eq!(found, uids((1..=40).filter(|number| *number != 17)));
        assert_eq!((gone, unreadable), (uids([41]), uids([17])));
        assert!(left.is_empty());
        assert!(fake.count("UID FETCH") < 20);
    }
}

#[tokio::test]
async fn a_server_that_refuses_everything_is_an_error_after_a_few_tries() {
    let fake = Fake::with_mails(PLAIN, 300);
    let mut connection = fake.connect().await;
    for _ in 0..100 {
        fake.trick("UID FETCH", Trick::Say("{tag} NO no\r\n".to_owned()));
    }
    let error = connection
        .messages(at(&inbox()), &uids(1..=300))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    assert!(fake.count("UID FETCH") <= 31);

    // Not now: not asked a second time.
    let fake = Fake::with_mails(PLAIN, 300);
    let mut connection = fake.connect().await;
    let refusal = "{tag} NO [UNAVAILABLE] later\r\n";
    fake.trick("UID FETCH", Trick::Say(refusal.to_owned()));
    let error = connection
        .messages(at(&inbox()), &uids(1..=300))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
    assert_eq!(fake.count("UID FETCH"), 1);
}

#[tokio::test]
async fn what_is_described_badly_is_not_gone() {
    let long = format!("{} ", "k".repeat(200)).repeat(6_000);
    let long = long.trim();
    let header = "BODY[HEADER.FIELDS (DATE)] {2}\r\n\r\n";
    let inbox = inbox();

    // Flags beyond any reason, once and always.
    for times in [1, 2] {
        let fake = Fake::with_mails(PLAIN, 3);
        let mut connection = fake.connect().await;
        fake.trick(
            "(UID FLAGS)",
            Trick::Say(format!(
                "* 1 FETCH (UID 1 FLAGS ())\r\n* 2 FETCH (UID 2 FLAGS ({long}))\r\n{{tag}} OK\r\n"
            )),
        );
        if times == 2 {
            fake.trick(
                "UID FETCH 2:3",
                Trick::Say(format!(
                    "* 2 FETCH (UID 2 FLAGS ({long}))\r\n* 3 FETCH (UID 3 FLAGS ())\r\n{{tag}} OK\r\n"
                )),
            );
        }
        let batch = connection.flags(at(&inbox), &uids(1..=4)).await.unwrap();
        let expected = if times == 1 { uids([]) } else { uids([2]) };
        assert_eq!((batch.gone, batch.unreadable), (uids([4]), expected));
        assert_eq!(batch.found.len(), 4 - times);
    }

    // Without the headers that were asked for.
    let fake = Fake::with_mails(PLAIN, 2);
    let mut connection = fake.connect().await;
    let answer = format!(
        "* 1 FETCH (UID 1 FLAGS () {header})\r\n* 2 FETCH (UID 2 FLAGS () RFC822.SIZE 44)\r\n{{tag}} OK\r\n"
    );
    fake.trick("UID FETCH", Trick::Say(answer));
    fake.trick(
        "UID FETCH 2",
        Trick::Say("* 2 FETCH (UID 2 FLAGS () RFC822.SIZE 44)\r\n{tag} OK\r\n".to_owned()),
    );
    let batch = connection.messages(at(&inbox), &uids(1..=2)).await.unwrap();
    assert_eq!(batch.found.len(), 1);
    assert_eq!((batch.gone, batch.unreadable), (uids([]), uids([2])));

    // Neither described nor denied.
    fake.trick("UID FETCH", Trick::Say("{tag} OK\r\n".to_owned()));
    fake.trick("UID SEARCH", Trick::Say("{tag} OK\r\n".to_owned()));
    let batch = connection.messages(at(&inbox), &uids([1])).await.unwrap();
    assert_eq!((batch.gone, batch.unreadable), (uids([]), uids([1])));
}

#[tokio::test]
async fn a_folder_numbered_anew_in_the_middle_stops_every_change() {
    let anew = || Trick::First("* OK [UIDVALIDITY 99] anew\r\n".to_owned());
    let inbox = inbox();
    let archive = named("Archive");
    let is_renumbered =
        |error: Option<ImapError>| matches!(error, Some(ImapError::Renumbered { .. }));

    let fake = Fake::with_mails(PLAIN, 1_200);
    let mut connection = fake.connect().await;
    fake.trick("UID STORE 501:1000", anew());
    let acted = connection
        .delete_for_good(at(&inbox), &uids(1..=1_200))
        .await
        .unwrap();
    assert_eq!(acted.marked, uids(1..=500));
    assert_eq!(acted.unknown, uids(501..=1_000));
    assert_eq!(acted.left, uids(1_001..=1_200));
    assert!(acted.done.is_empty() && is_renumbered(acted.error));
    // Nothing more was sent with numbers that mean other messages now.
    assert_eq!((fake.count("UID STORE"), fake.count("EXPUNGE")), (2, 0));
    assert_eq!(fake.inbox(|inbox| inbox.mails.len()), 1_200);

    // Between two portions of the removal itself.
    let fake = Fake::with_mails(PLAIN, 1_200);
    let mut connection = fake.connect().await;
    fake.trick("UID EXPUNGE 1:500", anew());
    let acted = connection
        .delete_for_good(at(&inbox), &uids(1..=1_200))
        .await
        .unwrap();
    assert_eq!(acted.unknown, uids(1..=500));
    assert_eq!(acted.marked, uids(501..=1_200));
    assert!(acted.done.is_empty() && acted.left.is_empty());
    assert!(is_renumbered(acted.error));
    assert_eq!(fake.count("EXPUNGE"), 1);

    // A move, and one in steps.
    for capabilities in [PLAIN, "IMAP4rev1 UIDPLUS"] {
        let fake = Fake::with_mails(capabilities, 1_200);
        let mut connection = fake.connect().await;
        fake.trick(" 1:500 \"Archive\"", anew());
        let moved = connection
            .move_messages(at(&inbox), &uids(1..=1_200), &archive)
            .await
            .unwrap();
        assert_eq!(moved.unknown, uids(1..=500), "{capabilities}");
        assert_eq!(moved.left, uids(501..=1_200));
        assert!(moved.done.is_empty() && is_renumbered(moved.error));
        assert_eq!((fake.count("STORE"), fake.count("EXPUNGE")), (0, 0));
        assert_eq!(fake.folder("Archive", |archive| archive.mails.len()), 500);
    }
}

#[tokio::test]
async fn a_change_refused_halfway_is_not_undone() {
    let inbox = inbox();
    for (code, left) in [
        ("", false),
        ("[UNAVAILABLE] ", false),
        ("[OVERQUOTA] ", false),
        ("[NOPERM] ", true),
    ] {
        let fake = Fake::with_mails(PLAIN, 3);
        let mut connection = fake.connect().await;
        fake.trick(
            "UID STORE",
            Trick::Say(format!("{{tag}} NO {code}some were changed\r\n")),
        );
        let acted = connection
            .delete_for_good(at(&inbox), &uids(1..=3))
            .await
            .unwrap();
        let (unknown, not) = if left {
            (uids([]), uids(1..=3))
        } else {
            (uids(1..=3), uids([]))
        };
        assert_eq!((acted.unknown, acted.left), (unknown, not), "{code}");
        assert!(acted.marked.is_empty() && acted.error.is_some());
    }
    for (answer, marked) in [
        ("BAD busy", true),
        ("NO [NOPERM] no", true),
        ("NO no", false),
    ] {
        let fake = Fake::with_mails(PLAIN, 3);
        let mut connection = fake.connect().await;
        fake.trick("UID EXPUNGE", Trick::Say(format!("{{tag}} {answer}\r\n")));
        let acted = connection
            .delete_for_good(at(&inbox), &uids(1..=3))
            .await
            .unwrap();
        assert!(acted.done.is_empty() && acted.left.is_empty());
        let (is, is_not) = if marked {
            (&acted.marked, &acted.unknown)
        } else {
            (&acted.unknown, &acted.marked)
        };
        assert_eq!((is, is_not), (&uids(1..=3), &uids([])), "{answer}");
        // Doing it again finishes it.
        let acted = connection
            .delete_for_good(at(&inbox), &uids(1..=3))
            .await
            .unwrap();
        assert_eq!(acted.done, uids(1..=3));
        assert!(acted.marked.is_empty());
    }
}

/// Without `UIDPLUS` there is no way to remove certain messages only, and `EXPUNGE` in any form would
/// also take what other programs marked.
#[tokio::test]
async fn without_uidplus_nothing_is_ever_expunged() {
    let inbox = inbox();
    for capabilities in [BARE, "IMAP4rev1 MOVE"] {
        let fake = Fake::with_mails(capabilities, 4);
        fake.inbox(|inbox| inbox.flag(2, "\\Deleted", true));
        let mut connection = fake.connect().await;
        let moved = connection
            .move_messages(at(&inbox), &uids([1, 3]), &named("Archive"))
            .await
            .unwrap();
        assert_eq!(moved.done.len(), 2);
        assert!(moved.error.is_none(), "{:?}", moved.error);
        connection
            .finish_move(at(&inbox), &uids([4]))
            .await
            .unwrap();
        connection
            .change_flags(at(&inbox), &uids([4]), &[Flag::Seen], true)
            .await
            .unwrap();
        assert_eq!(fake.count("EXPUNGE"), 0);
        assert!(fake.inbox(|inbox| inbox.uids().contains(&2)));
    }
}

#[tokio::test(start_paused = true)]
async fn a_refused_password_is_not_sent_again_whatever_the_words() {
    // A client that takes it for something else waits for a free connection, for minutes.
    timeout(Duration::from_secs(20), refused_whatever_the_words())
        .await
        .expect("it waits for a connection instead of asking for the password");
}

async fn refused_whatever_the_words() {
    for text in [
        "Too many failed logins from this connection",
        "Login failed, connection limit for bad passwords",
    ] {
        let fake = Fake::with_mails(PLAIN, 3);
        let client = fake
            .client_with(Arc::new(Passwords::new(&[PASSWORD])))
            .await;
        let one = client.connection().await.unwrap();
        for _ in 0..50 {
            fake.trick("AUTHENTICATE", Trick::Say(format!("{{tag}} NO {text}\r\n")));
        }
        let error = client.connection().await.unwrap_err();
        assert!(matches!(error, ImapError::SignInRefused(_)), "{error:?}");
        assert_eq!(client.connection_limit(), 3);
        drop(one);
        client.reset();
        for _ in 0..5 {
            let error = client.connection().await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::SignInAgain);
        }
        assert_eq!(fake.count("AUTHENTICATE"), 2, "{text}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_sign_in_nobody_understands_is_not_tried_for_ever() {
    let fake = Fake::with_mails(PLAIN, 3);
    let client = fake.client().await;
    let bad = || Trick::Say("{tag} BAD what\r\n".to_owned());
    // One that works between them starts the count anew.
    for _ in 0..2 {
        fake.trick("AUTHENTICATE", bad());
        fake.trick("AUTHENTICATE", bad());
        assert!(client.connection().await.is_err());
        assert!(client.connection().await.is_err());
        drop(client.connection().await.unwrap());
        client.reset();
    }
    let before = fake.count("AUTHENTICATE");
    for _ in 0..50 {
        fake.trick("AUTHENTICATE", bad());
    }
    let mut last = None;
    for _ in 0..10 {
        last = client.connection().await.err();
    }
    assert!(matches!(last, Some(ImapError::SignInNeeded)));
    assert_eq!(fake.count("AUTHENTICATE") - before, 3);
}

#[tokio::test(start_paused = true)]
async fn a_wait_the_server_ends_at_once_is_not_repeated_at_once() {
    let fake = Fake::with_mails(PLAIN, 2);
    for _ in 0..1_000 {
        fake.trick(
            "IDLE",
            Trick::Say("+ idling\r\n{tag} OK done\r\n".to_owned()),
        );
    }
    let client = fake.client().await;
    let inbox = inbox();
    let watching = client.watch(at(&inbox), pending());
    assert!(timeout(Duration::from_secs(1), watching).await.is_err());
    assert_eq!(fake.count("IDLE"), 1);
    // The pause can be stopped.
    let stop = tokio::time::sleep(Duration::from_millis(200));
    let end = timeout(Duration::from_secs(5), client.watch(at(&inbox), stop)).await;
    assert_eq!(end.unwrap().unwrap(), WatchEnd::Stopped);
}

/// Its number of messages is always wrong, by one more or one less, or it is none at all.
#[tokio::test]
async fn a_server_that_always_miscounts_still_brings_new_mail_and_changes() {
    for capabilities in [PLAIN, CONDSTORE, EVERYTHING, BARE] {
        for error in [-1, 1, -100] {
            let what = format!("{capabilities} {error}");
            let fake = Fake::with_mails(capabilities, 6);
            fake.state().miscounts = error;
            let mut connection = fake.connect().await;
            let before = fake.inbox(|inbox| inbox.modseq);
            fake.inbox(|inbox| {
                // Two, so that no miscount here makes the sum right by accident.
                inbox.remove(2);
                inbox.remove(5);
                inbox.flag(3, "\\Seen", true);
                inbox.add(&mail(7));
                inbox.add(&mail(8));
            });
            let known = uids(1..=6);
            let changes = check(&mut connection, &known, 7, Some(before))
                .await
                .unwrap_or_else(|error| panic!("{what}: {error:?}"));
            assert_eq!(changes.arrived, uids([7, 8]), "{what}");
            // What is there is never said to be gone, and what is gone has to wait.
            assert!(changes.removed.is_empty(), "{what}");
            assert!(!changes.removed_complete, "{what}");
            if changes.flags_complete {
                assert!(changes.flags.iter().any(|flags| flags.uid == uid(3)));
            }
            // Asked for one by one, what is gone can be proven all the same.
            let flags = connection.flags(at(&inbox()), &known).await.unwrap();
            assert_eq!((flags.gone, flags.found.len()), (uids([2, 5]), 4), "{what}");
        }
    }
}

/// A line of 2 KB a second is slow and honest.
#[tokio::test(start_paused = true)]
async fn a_slow_line_uploads_and_a_crawling_one_is_told_apart() {
    let fake = Fake::new(PLAIN);
    let mut connection = fake.connect().await;
    let letter = vec![b'x'; 1_500_000];
    for (rest, is_fast_enough) in [(4, true), (20, false)] {
        fake.state().rests = Some(Duration::from_secs(rest));
        let mut source = letter.as_slice();
        let began = tokio::time::Instant::now();
        let message = NewMessage {
            source: &mut source,
            size: 1_500_000,
            flags: &[],
            date: None,
        };
        let result = connection.append(&named("Drafts"), message).await;
        if is_fast_enough {
            assert!(result.is_ok(), "{result:?}");
            assert!(began.elapsed() > Duration::from_mins(10));
        } else {
            // Its end never left, so it is certainly not there; and the next time would be no better.
            let error = result.unwrap_err();
            assert!(!matches!(
                error.kind(),
                ErrorKind::Offline | ErrorKind::OutcomeUnknown
            ));
            assert!(began.elapsed() < Duration::from_mins(30));
        }
        assert_eq!(fake.folder("Drafts", |drafts| drafts.mails.len()), 1);
    }
}
