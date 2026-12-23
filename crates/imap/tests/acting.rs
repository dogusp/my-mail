//! Flags, moves, copies, deletions and new messages, and what is known when the connection is cut
//! at any moment.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::BTreeSet;

use tokio::io::AsyncWriteExt;

use common::{
    BARE, EVERYTHING, Fake, PLAIN, Trick, at, inbox, named, next_size, numbers, uid, uids, validity,
};
use my_mail_imap::{
    Acted, ErrorKind, Feature, Flag, ImapError, Keyword, Moved, NewMessage, NewPlace, Uid,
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
            assert_eq!(moved.done.len(), 3);
            assert!(moved.done.iter().all(|(_, place)| place.is_none()));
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
    assert_eq!(moved.done, [(uid(1), None), (uid(2), None)]);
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
        Trick::Say("* OK [COPYUID 7 1 50] x\r\n{tag} NO [OVERQUOTA] full\r\n".to_owned()),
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
    let sets = [&moved.gone, &moved.unknown, &moved.left]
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
                assert_eq!(
                    moved.unknown.is_empty(),
                    !matches!(moved.error, Some(ImapError::OutcomeUnknown(_)))
                        || !moved.copied.is_empty()
                        || !moved.done.is_empty()
                );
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
        assert!(replaced.old_removed && replaced.error.is_none());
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
    assert!(!replaced.old_removed && replaced.error.is_some() && replaced.place.is_some());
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
