//! Flags, moves, copies, deletions and new messages, and what is known when the connection is cut
//! at any moment.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::BTreeSet;

use tokio::io::AsyncWriteExt;

use common::{
    BARE, EVERYTHING, Fake, PLAIN, Trick, at, inbox, mail, named, next_size, numbers, uid, uids,
    validity,
};
use my_mail_imap::{
    Acted, ErrorKind, Feature, Flag, ImapError, Keyword, Moved, NewMessage, NewPlace, OldMessage,
    Uid,
};

#[tokio::test]
async fn flags_are_added_and_taken_away() {
    let fake = Fake::with_mails(PLAIN, 3);
    fake.inbox(|inbox| inbox.flag(1, "theirs", true));
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let flags = [Flag::Seen, Flag::Keyword(Keyword::forwarded())];
    let acted = connection
        .change_flags(at(&inbox), &uids([1, 3]), &flags, true)
        .await
        .unwrap();
    assert_eq!(acted.done, uids([1, 3]));
    assert!(acted.error.is_none() && acted.unknown.is_empty() && acted.left.is_empty());
    let has = |uid: u32| {
        fake.inbox(|inbox| {
            inbox
                .mails
                .iter()
                .find(|m| m.uid == uid)
                .unwrap()
                .flags
                .clone()
        })
    };
    assert_eq!(
        has(1),
        ["$Forwarded", "\\Seen", "theirs"].map(str::to_owned).into()
    );
    assert!(has(2).is_empty());
    connection
        .change_flags(at(&inbox), &uids([1]), &flags, false)
        .await
        .unwrap();
    assert_eq!(has(1), BTreeSet::from(["theirs".to_owned()]));
    assert!(
        connection
            .change_flags(at(&inbox), &uids([1]), &[], true)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn nothing_is_changed_where_nothing_may_be() {
    let fake = Fake::with_mails(PLAIN, 3);
    fake.inbox(|inbox| inbox.read_only = true);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let error = connection
        .change_flags(at(&inbox), &uids([1]), &[Flag::Seen], true)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
    let error = connection
        .move_messages(at(&inbox), &uids([1]), &named("Trash"))
        .await
        .unwrap_err();
    assert!(matches!(error, ImapError::ReadOnly));

    let fake = Fake::with_mails(PLAIN, 3);
    let mut connection = fake.connect().await;
    fake.trick(
        "SELECT",
        Trick::Say(
            "* 3 EXISTS\r\n* OK [UIDVALIDITY 7] x\r\n* OK [PERMANENTFLAGS (\\Seen known)] x\r\n{tag} OK [READ-WRITE] x\r\n"
                .to_owned(),
        ),
    );
    let word = |word: &str| [Flag::Keyword(Keyword::new(word).unwrap())];
    let error = connection
        .change_flags(at(&inbox), &uids([1]), &word("Work"), true)
        .await
        .unwrap_err();
    assert!(matches!(error, ImapError::NoKeywords));
    assert_eq!(fake.count("STORE"), 0);

    // Numbered anew: the UIDs name other messages now.
    let fake = Fake::with_mails(PLAIN, 3);
    fake.inbox(|inbox| inbox.validity = 8);
    let mut connection = fake.connect().await;
    let error = connection
        .delete_for_good(at(&inbox), &uids([1]))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::FolderRenumbered);
    assert_eq!(fake.inbox(|inbox| inbox.uids()), [1, 2, 3]);
}

#[tokio::test]
async fn a_move_tells_the_new_places() {
    for capabilities in [EVERYTHING, PLAIN, "IMAP4rev1 UIDPLUS", BARE] {
        let fake = Fake::with_mails(capabilities, 4);
        fake.folder("Archive", |archive| archive.next = 100);
        // Marked by another program, and none of our business.
        fake.inbox(|inbox| inbox.flag(4, "\\Deleted", true));
        let mut connection = fake.connect().await;
        let inbox = inbox();
        let moved = connection
            .move_messages(at(&inbox), &uids([1, 3, 9]), &named("Archive"))
            .await
            .unwrap();
        assert!(moved.error.is_none(), "{moved:?}");
        assert!(moved.copied.is_empty() && moved.unknown.is_empty() && moved.left.is_empty());
        assert_eq!(fake.folder("Archive", |archive| archive.uids()), [100, 101]);
        let place = |value| {
            Some(NewPlace {
                validity: validity(7),
                uid: uid(value),
            })
        };
        if connection.can(Feature::UidPlus) {
            assert_eq!(moved.done, [(uid(1), place(100)), (uid(3), place(101))]);
            assert_eq!(numbers(&moved.gone), [9]);
            assert_eq!(fake.inbox(|inbox| inbox.uids()), [2, 4]);
        } else {
            // The copies were looked at.
            assert_eq!(moved.done, [(uid(1), place(100)), (uid(3), place(101))]);
            assert_eq!(numbers(&moved.gone), [9]);
            // They cannot be removed without removing number 4 as well: marked they stay.
            assert_eq!(fake.inbox(|inbox| inbox.uids()), [1, 2, 3, 4]);
            let archive = named("Archive");
            let found = connection
                .find_message(at(&archive), "<m3@example.org>", None)
                .await
                .unwrap();
            assert_eq!(numbers(&found), [101]);
        }
    }
}

#[tokio::test]
async fn new_places_that_are_lies_are_not_passed_on() {
    let fake = Fake::with_mails(PLAIN, 3);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    connection.open(&inbox).await.unwrap();
    fake.trick(
        "UID MOVE",
        Trick::Say("* OK [COPYUID 7 1:2 50] x\r\n{tag} OK done\r\n".to_owned()),
    );
    let moved = connection
        .move_messages(at(&inbox), &uids([1, 2]), &named("Trash"))
        .await
        .unwrap();
    // Nor is it believed that they were moved: they are where they were.
    assert_eq!(moved.done, []);
    assert_eq!(moved.undone, uids([1, 2]));
}

/// A server says `OK` to a change of a message that left the folder a moment ago. It is not done, and never said to be.
#[tokio::test]
async fn what_is_not_there_any_more_is_gone_and_not_done() {
    for capabilities in [EVERYTHING, PLAIN, "IMAP4rev1 UIDPLUS", BARE] {
        let fake = Fake::with_mails(capabilities, 5);
        let mut connection = fake.connect().await;
        let inbox = inbox();
        connection.open(&inbox).await.unwrap();
        fake.inbox(|inbox| inbox.remove(2));
        for set in [true, false] {
            let flags = [Flag::Seen, Flag::Flagged];
            let acted = connection
                .change_flags(at(&inbox), &uids([1, 2]), &flags, set)
                .await
                .unwrap();
            assert_eq!((acted.done, acted.gone), (uids([1]), uids([2])));
            assert!(acted.error.is_none() && acted.unknown.is_empty());
        }
        let target = named("Archive");
        let only = uids([2]);
        let copied = connection
            .copy_messages(at(&inbox), &only, &target)
            .await
            .unwrap();
        let moved = connection
            .move_messages(at(&inbox), &only, &target)
            .await
            .unwrap();
        for one in [copied, moved] {
            assert!(one.done.is_empty(), "{capabilities} {one:?}");
            // With `UIDPLUS` the server would have said a number, and may have kept it to itself.
            assert_eq!(one.gone.union(&one.unknown), only);
        }
        let acted = connection
            .finish_move(at(&inbox), &uids([2, 3]))
            .await
            .unwrap();
        assert_eq!((acted.done, acted.gone), (uids([3]), uids([2])));
        if connection.can(Feature::UidPlus) {
            let acted = connection
                .delete_for_good(at(&inbox), &uids([2, 4]))
                .await
                .unwrap();
            assert_eq!((acted.done, acted.gone), (uids([4]), uids([2])));
        }
        assert!(connection.is_usable());
    }
}

/// One message that went a moment ago makes Dovecot refuse the whole command. The others are changed all the same.
#[tokio::test]
async fn one_that_went_does_not_keep_the_others_back() {
    let no = || Trick::Say("{tag} NO [EXPUNGEISSUED] some do not exist\r\n".to_owned());
    for capabilities in [EVERYTHING, "IMAP4rev1 MOVE", "IMAP4rev1 UIDPLUS", BARE] {
        let fake = Fake::with_mails(capabilities, 6);
        let mut connection = fake.connect().await;
        let inbox = inbox();
        connection.open(&inbox).await.unwrap();
        fake.inbox(|inbox| inbox.remove(2));
        fake.trick("UID STORE", no());
        let acted = connection
            .change_flags(at(&inbox), &uids(1..=3), &[Flag::Seen], true)
            .await
            .unwrap();
        assert_eq!((acted.done, acted.gone), (uids([1, 3]), uids([2])));
        assert!(acted.error.is_none());
        fake.trick(
            if connection.can(Feature::Move) {
                "UID MOVE"
            } else {
                "UID COPY"
            },
            no(),
        );
        let moved = connection
            .move_messages(at(&inbox), &uids(1..=3), &named("Archive"))
            .await
            .unwrap();
        assert!(moved.error.is_none() && moved.left.is_empty(), "{moved:?}");
        assert_eq!(moved.done.len(), 2);
        assert_eq!(moved.gone.union(&moved.unknown), uids([2]));
        assert_eq!(fake.folder("Archive", |archive| archive.uids()).len(), 2);
        // Where they are all there it is tried once more, and then it is a refusal.
        fake.trick("UID STORE", no());
        fake.trick("UID STORE", no());
        let acted = connection
            .change_flags(at(&inbox), &uids([4, 5]), &[Flag::Seen], true)
            .await
            .unwrap();
        assert!(acted.done.is_empty() && acted.error.is_some());
    }
}

/// A server that says less than it should is asked, and one that did less than it says is not believed.
#[tokio::test]
async fn ok_alone_is_looked_after() {
    let fake = Fake::with_mails(PLAIN, 4);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    // Not a word about the flags, and they are as they were.
    fake.trick("UID STORE", Trick::Say("{tag} OK done\r\n".to_owned()));
    let acted = connection
        .change_flags(at(&inbox), &uids([1]), &[Flag::Seen], true)
        .await
        .unwrap();
    assert_eq!((acted.done.len(), acted.undone), (0, uids([1])));
    // Shown with the old flags, whether it was done or not: the look decides.
    let old = "* 1 FETCH (UID 1 FLAGS ())\r\n".to_owned();
    fake.trick("UID STORE", Trick::Say(format!("{old}{{tag}} OK done\r\n")));
    let acted = connection
        .change_flags(at(&inbox), &uids([1]), &[Flag::Seen], true)
        .await
        .unwrap();
    assert_eq!((acted.done.len(), acted.undone), (0, uids([1])));
    fake.trick("UID STORE", Trick::Swap("\\Seen", ""));
    let acted = connection
        .change_flags(at(&inbox), &uids([1]), &[Flag::Seen], true)
        .await
        .unwrap();
    assert_eq!(acted.done, uids([1]));
    // Flags that were to go and did not.
    fake.trick("UID STORE", Trick::Say("{tag} OK done\r\n".to_owned()));
    let acted = connection
        .change_flags(at(&inbox), &uids([1, 2]), &[Flag::Seen], false)
        .await
        .unwrap();
    assert_eq!((acted.done, acted.undone), (uids([2]), uids([1])));
    // The look is not answered.
    fake.trick("UID STORE", Trick::Say("{tag} OK done\r\n".to_owned()));
    fake.trick("UID FETCH", Trick::Say("{tag} OK done\r\n".to_owned()));
    fake.trick("UID SEARCH", Trick::Say("{tag} OK done\r\n".to_owned()));
    let acted = connection
        .change_flags(at(&inbox), &uids([1]), &[Flag::Seen], true)
        .await
        .unwrap();
    assert_eq!(acted.unknown, uids([1]));
    // Another program took the mark away: nothing was removed.
    fake.trick("UID EXPUNGE", Trick::Say("{tag} OK done\r\n".to_owned()));
    let acted = connection
        .delete_for_good(at(&inbox), &uids([1]))
        .await
        .unwrap();
    assert_eq!((acted.done.len(), acted.marked), (0, uids([1])));
    let acted = connection
        .delete_for_good(at(&inbox), &uids([1]))
        .await
        .unwrap();
    assert_eq!(acted.done, uids([1]));
}

#[tokio::test]
async fn a_refused_move_moves_nothing() {
    let fake = Fake::with_mails(PLAIN, 3);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let moved = connection
        .move_messages(at(&inbox), &uids([1, 2]), &named("Nowhere"))
        .await
        .unwrap();
    assert_eq!(moved.left, uids([1, 2]));
    assert_eq!(moved.error.unwrap().kind(), ErrorKind::NotFound);
    assert!(
        connection
            .move_messages(at(&inbox), &uids([1]), &inbox)
            .await
            .is_err()
    );

    // Half of it was done, and the server said which half.
    fake.trick(
        "UID MOVE",
        Trick::Say(
            "* OK [COPYUID 7 1 50] x\r\n* 1 EXPUNGE\r\n{tag} NO [OVERQUOTA] full\r\n".to_owned(),
        ),
    );
    let moved = connection
        .move_messages(at(&inbox), &uids([1, 2]), &named("Trash"))
        .await
        .unwrap();
    assert_eq!((moved.done.len(), moved.left), (1, uids([2])));
    assert_eq!(moved.error.unwrap().kind(), ErrorKind::QuotaExceeded);
}

#[tokio::test]
async fn copies() {
    let fake = Fake::with_mails(PLAIN, 3);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let copied = connection
        .copy_messages(at(&inbox), &uids([2]), &named("Archive"))
        .await
        .unwrap();
    assert_eq!(copied.done.len(), 1);
    assert_eq!(fake.inbox(|inbox| inbox.uids()), [1, 2, 3]);
    assert_eq!(fake.folder("Archive", |archive| archive.uids()), [1]);
}

#[tokio::test]
async fn deleting_for_good_takes_exactly_what_was_named() {
    let fake = Fake::with_mails(PLAIN, 5);
    fake.inbox(|inbox| inbox.flag(5, "\\Deleted", true));
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let acted = connection
        .delete_for_good(at(&inbox), &uids([2, 3]))
        .await
        .unwrap();
    assert_eq!(acted.done, uids([2, 3]));
    assert_eq!(fake.inbox(|inbox| inbox.uids()), [1, 4, 5]);

    let fake = Fake::with_mails(BARE, 5);
    let mut connection = fake.connect().await;
    let error = connection
        .delete_for_good(at(&inbox), &uids([2]))
        .await
        .unwrap_err();
    assert!(matches!(error, ImapError::Unsupported(Feature::UidPlus)));
    assert_eq!((fake.count("STORE"), fake.count("EXPUNGE")), (0, 0));
}

#[tokio::test]
async fn long_changes_go_in_portions_and_stop_at_a_failure() {
    let fake = Fake::with_mails(PLAIN, 1_200);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    connection.open(&inbox).await.unwrap();
    fake.trick(
        "501:1000",
        // Only a refusal of principle says that nothing was changed.
        Trick::Say("{tag} NO [NOPERM] not yours\r\n".to_owned()),
    );
    let acted = connection
        .change_flags(at(&inbox), &uids(1..=1_200), &[Flag::Seen], true)
        .await
        .unwrap();
    assert_eq!((acted.done, acted.left), (uids(1..=500), uids(501..=1_200)));
    fake.trick("501:1000", Trick::Say("{tag} NO sorry\r\n".to_owned()));
    let acted = connection
        .change_flags(at(&inbox), &uids(1..=1_200), &[Flag::Seen], true)
        .await
        .unwrap();
    assert_eq!(
        (acted.unknown, acted.left),
        (uids(501..=1_000), uids(1_001..=1_200))
    );
}

fn check_acted(acted: &Acted, asked: &[u32]) {
    let mut all: Vec<u32> = [&acted.done, &acted.unknown, &acted.left]
        .into_iter()
        .flat_map(numbers)
        .collect();
    all.sort_unstable();
    assert_eq!(all, asked, "{acted:?}");
}

fn check_moved(moved: &Moved, asked: &[u32]) {
    let pairs = moved
        .done
        .iter()
        .chain(&moved.copied)
        .map(|(uid, _)| uid.get());
    let sets = [&moved.gone, &moved.undone, &moved.unknown, &moved.left]
        .into_iter()
        .flat_map(numbers);
    let mut all: Vec<u32> = pairs.chain(sets).collect();
    all.sort_unstable();
    assert_eq!(all, asked, "{moved:?}");
}

/// The connection is cut after every single byte the server hears, and after every one it says.
/// Whatever is reported as done was done, and whatever is reported as not done was not.
#[tokio::test]
async fn a_move_cut_anywhere_never_claims_what_is_not_so() {
    let inbox = inbox();
    for capabilities in [PLAIN, "IMAP4rev1 UIDPLUS", BARE] {
        for output in [false, true] {
            let mut size = 0;
            let mut unknown = 0;
            loop {
                let cut = next_size(&mut size);
                let fake = Fake::with_mails(capabilities, 4);
                if output {
                    fake.state().cut_output = Some(cut);
                } else {
                    fake.state().cut_input = Some(cut);
                }
                let Ok(mut connection) = fake.try_connect().await else {
                    continue;
                };
                let Ok(moved) = connection
                    .move_messages(at(&inbox), &uids([1, 3]), &named("Archive"))
                    .await
                else {
                    // Not begun.
                    assert!(fake.folder("Archive", |archive| archive.uids().is_empty()));
                    continue;
                };
                check_moved(&moved, &[1, 3]);
                let there: Vec<String> = fake.folder("Archive", |archive| {
                    archive
                        .mails
                        .iter()
                        .map(|mail| {
                            String::from_utf8_lossy(&mail.raw)
                                .lines()
                                .next()
                                .unwrap()
                                .to_owned()
                        })
                        .collect()
                });
                let is_there =
                    |uid: Uid| there.contains(&format!("Message-ID: <m{uid}@example.org>"));
                assert!(
                    moved
                        .done
                        .iter()
                        .chain(&moved.copied)
                        .all(|(uid, _)| is_there(*uid))
                );
                assert!(moved.left.iter().all(|uid| !is_there(uid)), "{moved:?}");
                for (old, _) in &moved.done {
                    let gone = fake.inbox(|inbox| {
                        inbox
                            .mails
                            .iter()
                            .all(|mail| mail.uid != old.get() || mail.flags.contains("\\Deleted"))
                    });
                    assert!(gone, "{moved:?}");
                }
                unknown += usize::from(!moved.unknown.is_empty());
                // Never more than one copy, and nobody else's messages touched.
                assert!(there.len() <= 2);
                assert!(fake.inbox(|inbox| inbox.uids().contains(&2)));
                if moved.error.is_none() && connection.is_usable() {
                    break;
                }
                // An honest server did what it said.
                assert!(moved.undone.is_empty(), "{moved:?}");
                assert!(moved.unknown.is_empty() || moved.error.is_some());
                if matches!(moved.error, Some(ImapError::OutcomeUnknown(_))) {
                    assert!(
                        !(moved.unknown.is_empty()
                            && moved.copied.is_empty()
                            && moved.done.is_empty())
                    );
                }
            }
            assert!(unknown > 0, "{capabilities} {output}");
        }
    }
}

#[tokio::test]
async fn a_move_that_stopped_halfway_can_be_finished() {
    let fake = Fake::with_mails("IMAP4rev1 UIDPLUS", 3);
    let mut connection = fake.connect().await;
    let inbox = inbox();
    fake.trick("UID STORE", Trick::Cut);
    let moved = connection
        .move_messages(at(&inbox), &uids([1, 2]), &named("Archive"))
        .await
        .unwrap();
    assert_eq!(moved.copied.len(), 2);
    assert_eq!(moved.error.unwrap().kind(), ErrorKind::OutcomeUnknown);
    let mut connection = fake.connect().await;
    let acted = connection
        .finish_move(at(&inbox), &uids([1, 2]))
        .await
        .unwrap();
    assert_eq!(acted.done, uids([1, 2]));
    assert_eq!(fake.inbox(|inbox| inbox.uids()), [3]);
    assert_eq!(fake.folder("Archive", |archive| archive.mails.len()), 2);
}

#[tokio::test]
async fn a_deletion_cut_anywhere_never_claims_what_is_not_so() {
    let inbox = inbox();
    for output in [false, true] {
        let mut size = 0;
        loop {
            let fake = Fake::with_mails(PLAIN, 3);
            let cut = Some(next_size(&mut size));
            if output {
                fake.state().cut_output = cut;
            } else {
                fake.state().cut_input = cut;
            }
            let Ok(mut connection) = fake.try_connect().await else {
                continue;
            };
            let Ok(acted) = connection.delete_for_good(at(&inbox), &uids([2])).await else {
                assert_eq!(fake.inbox(|inbox| inbox.uids()), [1, 2, 3]);
                continue;
            };
            check_acted(&acted, &[2]);
            let is_there = fake.inbox(|inbox| inbox.uids().contains(&2));
            if !acted.done.is_empty() {
                assert!(!is_there);
            }
            if !acted.left.is_empty() {
                assert!(is_there);
            }
            assert_eq!(
                fake.inbox(|inbox| inbox.uids().len()),
                if is_there { 3 } else { 2 }
            );
            if acted.error.is_none() {
                break;
            }
        }
    }
}

fn message<'a>(source: &'a mut &'static [u8], flags: &'a [Flag]) -> NewMessage<'a> {
    let size = source.len() as u64;
    NewMessage {
        source,
        size,
        flags,
        date: None,
    }
}

const DRAFT: &[u8] = b"Subject: draft\r\n\r\nHello\r\n";

#[tokio::test]
async fn a_message_is_added() {
    for capabilities in [EVERYTHING, PLAIN, BARE] {
        let fake = Fake::new(capabilities);
        let mut connection = fake.connect().await;
        let mut source = DRAFT;
        let flags = [Flag::Draft, Flag::Seen];
        let mut new = message(&mut source, &flags);
        new.date = Some(my_mail_model::Timestamp::from_unix_millis(0));
        let place = connection.append(&named("Drafts"), new).await.unwrap();
        assert_eq!(place.is_some(), connection.can(Feature::UidPlus));
        fake.folder("Drafts", |drafts| {
            assert_eq!(drafts.mails[0].raw, DRAFT);
            assert_eq!(drafts.mails[0].flags.len(), 2);
        });
        assert_eq!(
            fake.count("(\\Draft \\Seen) \"01-Jan-1970 00:00:00 +0000\""),
            1
        );
    }
}

#[tokio::test]
async fn a_message_that_cannot_be_added() {
    let fake = Fake::new(&format!("{PLAIN} APPENDLIMIT=10"));
    let mut connection = fake.connect().await;
    let mut source = DRAFT;
    let error = connection
        .append(&named("Drafts"), message(&mut source, &[]))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TooLarge);
    assert_eq!(fake.count("APPEND"), 0);

    let fake = Fake::new(PLAIN);
    let mut connection = fake.connect().await;
    let mut source = DRAFT;
    let error = connection
        .append(&named("Nowhere"), message(&mut source, &[]))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(connection.is_usable());

    // Not as long as was said, or with a NUL: the command is never completed.
    for (mut source, size) in [(DRAFT, 5_u64), (DRAFT, 500), (&b"a\0b"[..], 3)] {
        let mut connection = fake.connect().await;
        let new = NewMessage {
            source: &mut source,
            size,
            flags: &[],
            date: None,
        };
        let error = connection.append(&named("Drafts"), new).await.unwrap_err();
        assert!(
            matches!(error, ImapError::Source(_) | ImapError::InvalidInput(_)),
            "{error:?}"
        );
        assert!(!connection.is_usable());
        drop(connection);
        tokio::task::yield_now().await;
        assert!(fake.folder("Drafts", |drafts| drafts.mails.is_empty()));
    }
}

#[tokio::test]
async fn an_upload_cut_anywhere_is_unknown_only_when_it_was_complete() {
    for output in [false, true] {
        let mut size = 0;
        let mut unknown = 0;
        loop {
            let cut = next_size(&mut size);
            let fake = Fake::new(PLAIN);
            if output {
                fake.state().cut_output = Some(cut);
            } else {
                fake.state().cut_input = Some(cut);
            }
            let Ok(mut connection) = fake.try_connect().await else {
                continue;
            };
            let mut source = DRAFT;
            let result = connection
                .append(&named("Drafts"), message(&mut source, &[]))
                .await;
            let there = fake.folder("Drafts", |drafts| drafts.mails.len());
            match result {
                Ok(_) => {
                    assert_eq!(there, 1);
                    break;
                }
                Err(error) if error.kind() == ErrorKind::OutcomeUnknown => unknown += 1,
                Err(error) => assert_eq!(there, 0, "{error:?}"),
            }
        }
        assert!(unknown > 0);
    }
}

#[tokio::test]
async fn a_draft_is_replaced() {
    for capabilities in [EVERYTHING, PLAIN, BARE] {
        let fake = Fake::new(capabilities);
        let old = fake.folder("Drafts", |drafts| drafts.add(b"old"));
        let mut connection = fake.connect().await;
        let mut source = DRAFT;
        let drafts = named("Drafts");
        let replaced = connection
            .replace_message(at(&drafts), uid(old), message(&mut source, &[Flag::Draft]))
            .await
            .unwrap();
        assert_eq!(replaced.old, OldMessage::Removed);
        assert!(replaced.error.is_none());
        let left = fake.folder("Drafts", |drafts| {
            drafts
                .mails
                .retain(|mail| !mail.flags.contains("\\Deleted"));
            drafts.uids()
        });
        assert_eq!(left, [2]);
        assert_eq!(
            fake.count("UID REPLACE"),
            usize::from(connection.can(Feature::Replace))
        );
        if connection.can(Feature::UidPlus) {
            assert_eq!(replaced.place.unwrap().uid, uid(2));
        }
    }
    // The new one is safe, the old one is still there: said, not hidden.
    let fake = Fake::new(PLAIN);
    let old = fake.folder("Drafts", |drafts| drafts.add(b"old"));
    let mut connection = fake.connect().await;
    fake.trick("UID STORE", Trick::Cut);
    let mut source = DRAFT;
    let drafts = named("Drafts");
    let replaced = connection
        .replace_message(at(&drafts), uid(old), message(&mut source, &[]))
        .await
        .unwrap();
    assert_eq!(replaced.old, OldMessage::Left);
    assert!(replaced.error.is_some() && replaced.place.is_some());
}

/// Another device put a version of its own in the place of the old one: the new one stands beside it, and that nothing was replaced is said.
#[tokio::test]
async fn a_draft_whose_old_version_went_replaces_nothing() {
    for capabilities in [EVERYTHING, PLAIN, BARE] {
        let fake = Fake::new(capabilities);
        let old = fake.folder("Drafts", |drafts| drafts.add(b"old"));
        let mut connection = fake.connect().await;
        let drafts = named("Drafts");
        connection.open(&drafts).await.unwrap();
        fake.folder("Drafts", |drafts| {
            drafts.add(b"theirs");
            drafts.remove(old);
        });
        let mut source = DRAFT;
        let replaced = connection
            .replace_message(at(&drafts), uid(old), message(&mut source, &[Flag::Draft]))
            .await
            .unwrap();
        assert_eq!(replaced.old, OldMessage::Gone, "{capabilities}");
        assert!(replaced.error.is_none());
        assert_eq!(fake.folder("Drafts", |drafts| drafts.uids()), [2, 3]);
        assert_eq!(fake.count("UID REPLACE"), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn an_upload_may_take_longer_than_a_command() {
    let fake = Fake::new(PLAIN);
    let mut connection = fake.connect().await;
    let (mut source, mut writer) = tokio::io::duplex(1);
    tokio::spawn(async move {
        for byte in DRAFT {
            tokio::time::sleep(std::time::Duration::from_mins(2)).await;
            writer.write_all(&[*byte]).await.unwrap();
        }
    });
    let new = NewMessage {
        source: &mut source,
        size: DRAFT.len() as u64,
        flags: &[],
        date: None,
    };
    let before = tokio::time::Instant::now();
    connection.append(&named("Drafts"), new).await.unwrap();
    assert!(before.elapsed() > std::time::Duration::from_mins(15));
    assert_eq!(
        fake.folder("Drafts", |drafts| drafts.mails[0].raw.clone()),
        DRAFT
    );
}

fn ok() -> Trick {
    Trick::Say("{tag} OK done\r\n".to_owned())
}

/// The mail is there once, unmarked: as it was.
fn is_untouched(fake: &Fake, uid: u32) -> bool {
    fake.inbox(|inbox| {
        let mail = inbox.mails.iter().find(|mail| mail.uid == uid);
        mail.is_some_and(|mail| !mail.flags.contains("\\Deleted"))
    })
}

/// A server that says `OK` to a copy and copied nothing would otherwise have deleted the mail.
#[tokio::test]
async fn no_original_goes_before_its_copy_was_seen() {
    for capabilities in ["IMAP4rev1 UIDPLUS", BARE] {
        let fake = Fake::with_mails(capabilities, 3);
        let mut connection = fake.connect().await;
        let (inbox, archive) = (inbox(), named("Archive"));
        let lies = [
            "{tag} OK done\r\n",
            // A number where nothing is, and then one where somebody else's message is.
            "{tag} OK [COPYUID 7 1 60] done\r\n",
            "{tag} OK [COPYUID 7 1 1] done\r\n",
            "{tag} OK [COPYUID 8 1 1] done\r\n",
        ];
        fake.folder("Archive", |archive| archive.add(&mail(2)));
        for lie in lies {
            fake.trick("UID COPY", Trick::Say(lie.to_owned()));
            let moved = connection
                .move_messages(at(&inbox), &uids([1]), &archive)
                .await
                .unwrap();
            assert_eq!(moved.undone, uids([1]), "{lie} {moved:?}");
            check_moved(&moved, &[1]);
            assert!(is_untouched(&fake, 1));
        }
        assert_eq!(fake.count("UID STORE"), 0);
        // And one that was made is seen.
        let moved = connection
            .move_messages(at(&inbox), &uids([1]), &archive)
            .await
            .unwrap();
        assert_eq!(moved.done.len(), 1);
        assert_eq!(fake.folder("Archive", |archive| archive.uids()), [1, 2]);
    }
}

/// What arrives while a copy is made can carry the name of the mail that is copied.
#[tokio::test]
async fn a_stranger_s_twin_is_no_copy() {
    let mut other = mail(1);
    other.extend_from_slice(b"and more\r\n");
    // One of the name that is another, and two that are the same in everything where one was copied.
    for arrived in [vec![other], vec![mail(1), mail(1)]] {
        let fake = Fake::with_mails(BARE, 2);
        fake.folder("Archive", |archive| {
            for raw in &arrived {
                archive.add(raw);
            }
            // As if they had come after the copying began.
            archive.next = 1;
        });
        let mut connection = fake.connect().await;
        fake.trick("UID COPY", ok());
        let inbox = inbox();
        let moved = connection
            .move_messages(at(&inbox), &uids([1]), &named("Archive"))
            .await
            .unwrap();
        assert_eq!(moved.undone, uids([1]), "{moved:?}");
        assert!(is_untouched(&fake, 1));
        assert_eq!(fake.count("UID STORE"), 0);
    }
}

/// Two mails that are the same in everything: when both copies are there, both originals can go.
#[tokio::test]
async fn identical_mails_are_moved_when_all_their_copies_are_there() {
    let fake = Fake::with_mails(BARE, 1);
    fake.inbox(|inbox| {
        inbox.add(&mail(1));
        inbox.mails[1].received = inbox.mails[0].received.clone();
    });
    let mut connection = fake.connect().await;
    let inbox = inbox();
    let moved = connection
        .move_messages(at(&inbox), &uids([1, 2]), &named("Archive"))
        .await
        .unwrap();
    assert_eq!(moved.done, [(uid(1), None), (uid(2), None)]);
    assert!(!is_untouched(&fake, 1) && !is_untouched(&fake, 2));
    assert_eq!(fake.folder("Archive", |archive| archive.mails.len()), 2);
}

/// The copies cannot be looked at: then no original is touched.
#[tokio::test]
async fn a_look_that_fails_marks_nothing() {
    let fake = Fake::with_mails("IMAP4rev1 UIDPLUS", 2);
    fake.folder("Archive", |archive| archive.next = 50);
    let mut connection = fake.connect().await;
    fake.trick("UID FETCH 50 ", Trick::Cut);
    let inbox = inbox();
    let moved = connection
        .move_messages(at(&inbox), &uids([1]), &named("Archive"))
        .await
        .unwrap();
    assert_eq!(moved.unknown, uids([1]));
    assert!(moved.error.is_some());
    assert!(is_untouched(&fake, 1));
}

/// `OK` to a `MOVE` that moved nothing, with new numbers and without.
#[tokio::test]
async fn a_move_that_moved_nothing_is_not_done() {
    let lies = [
        "{tag} OK done\r\n",
        "* OK [COPYUID 7 1:2 50:51] x\r\n{tag} OK done\r\n",
        // One of them went.
        "* OK [COPYUID 7 1:2 50:51] x\r\n* 3 EXPUNGE\r\n{tag} OK done\r\n",
    ];
    for capabilities in [EVERYTHING, "IMAP4rev1 MOVE"] {
        for lie in lies {
            let fake = Fake::with_mails(capabilities, 3);
            let mut connection = fake.connect().await;
            fake.trick("UID MOVE", Trick::Say(lie.to_owned()));
            let inbox = inbox();
            let moved = connection
                .move_messages(at(&inbox), &uids([1, 2]), &named("Archive"))
                .await
                .unwrap();
            assert_eq!(moved.undone, uids([1, 2]), "{capabilities} {lie} {moved:?}");
            check_moved(&moved, &[1, 2]);
        }
    }
}

/// The new draft has to be seen before the old one goes, and that one has to be gone to be said to be.
#[tokio::test]
async fn a_draft_is_replaced_only_by_one_that_is_there() {
    let lies = [
        "{tag} OK done\r\n",
        "{tag} OK [APPENDUID 7 60] done\r\n",
        "{tag} OK [APPENDUID 7 1] done\r\n",
        "{tag} OK [APPENDUID 8 1] done\r\n",
    ];
    for capabilities in [PLAIN, BARE, EVERYTHING] {
        for lie in lies {
            let fake = Fake::with_mails(capabilities, 2);
            let mut connection = fake.connect().await;
            let what = if connection.can(Feature::Replace) {
                "UID REPLACE"
            } else {
                "APPEND"
            };
            // The whole message is taken, and nothing is kept of it.
            fake.trick(what, Trick::Say(lie.to_owned()));
            // As long as the old one.
            let mut source: &'static [u8] = mail(9).leak();
            let inbox = inbox();
            let replaced = connection
                .replace_message(at(&inbox), uid(1), message(&mut source, &[Flag::Draft]))
                .await;
            assert!(is_untouched(&fake, 1), "{capabilities} {lie}");
            if let Ok(replaced) = replaced {
                assert_eq!(replaced.old, OldMessage::Left, "{capabilities} {lie}");
            }
        }
    }
}
