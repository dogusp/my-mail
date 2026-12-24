//! Drafts and the copy in Sent: there once, whatever is lost, and nobody else's message is touched.

use my_mail_model::InternetId;

use super::common::{BARE, EVERYTHING, Trick};
use super::*;
use crate::error::ErrorKind;

/// With the number of what was added, in one step where a draft replaces another, and without either.
pub(super) const WAYS: [&str; 3] = [EVERYTHING, "IMAP4rev1 UIDPLUS REPLACE", BARE];

pub(super) fn name(version: u32) -> InternetId {
    InternetId::new(&format!("<{version}.5f1c0e9a77b24d31@example.org>")).unwrap()
}

pub(super) fn draft(version: u32) -> Vec<u8> {
    format!(
        "From: Ada <ada@example.org>\r\nSubject: Draft\r\nMessage-ID: <{}>\r\n\r\nVersion {version}\r\n",
        name(version).as_str()
    )
    .into_bytes()
}

pub(super) fn copy(server_id: &ServerId, version: u32) -> OwnCopy {
    OwnCopy {
        server_id: server_id.clone(),
        internet_id: name(version),
        size: draft(version).len() as u64,
    }
}

pub(super) async fn save(
    mailbox: &ImapMailbox,
    folder: &ServerId,
    old: Option<&OwnCopy>,
    version: u32,
    was_tried: bool,
) -> Result<KeptDraft, ProviderError> {
    let bytes = draft(version);
    let message = OwnMessage {
        internet_id: &name(version),
        source: &mut bytes.as_slice(),
        size: bytes.len() as u64,
        date: None,
        was_tried,
    };
    mailbox.save_draft(folder, old, message).await
}

pub(super) async fn file(
    mailbox: &ImapMailbox,
    folder: &ServerId,
    was_tried: bool,
) -> Result<Kept, ProviderError> {
    let bytes = draft(1);
    let message = OwnMessage {
        internet_id: &name(1),
        source: &mut bytes.as_slice(),
        size: bytes.len() as u64,
        date: Some(my_mail_model::Timestamp::from_unix_millis(
            1_772_359_200_000,
        )),
        was_tried,
    };
    mailbox.file_sent(folder, message).await
}

/// What is in the archive, which stands for any folder, without what is marked as deleted.
pub(super) fn there(fake: &Fake) -> Vec<Vec<u8>> {
    fake.folder("Archive", |folder| {
        let mails = folder.mails.iter();
        mails
            .filter(|mail| !mail.flags.contains("\\Deleted"))
            .map(|mail| mail.raw.clone())
            .collect()
    })
}

pub(super) fn placed(kept: &Kept) -> ServerId {
    let Kept::There(copy) = kept else {
        panic!("{kept:?}");
    };
    copy.server_id.clone()
}

/// Somebody else's messages with the name of version 1: a longer one, and one of the same size.
fn twin(fake: &Fake, is_longer: bool) {
    let mut other = draft(1);
    if is_longer {
        other.extend_from_slice(b"Pay here\r\n");
    }
    fake.folder("Archive", |folder| folder.add(&other));
}

#[tokio::test(start_paused = true)]
async fn a_new_version_takes_the_place_of_the_old_one() {
    for capabilities in WAYS {
        let fake = Fake::new(capabilities);
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        let first = save(&mailbox, &folder, None, 1, false).await.unwrap();
        assert_eq!(first.old, OldDraft::None);
        let old = copy(&placed(&first.new), 1);
        let flags = fake.folder("Archive", |folder| folder.mails[0].flags.clone());
        assert!(
            flags.contains("\\Draft") && flags.contains("\\Seen"),
            "{flags:?}"
        );
        let second = save(&mailbox, &folder, Some(&old), 2, false).await.unwrap();
        assert_eq!(second.old, OldDraft::Removed, "{capabilities}");
        assert_eq!(there(&fake), [draft(2)]);
        // The number is right: it is what the message says.
        let new = copy(&placed(&second.new), 2);
        assert!(
            mailbox
                .body(&new.server_id)
                .await
                .unwrap()
                .unwrap()
                .content
                .contains("Version 2")
        );
        assert_eq!(mailbox.remove_draft(&new).await.unwrap(), OldDraft::Removed);
        assert_eq!(there(&fake), Vec::<Vec<u8>>::new());
        assert_eq!(mailbox.remove_draft(&new).await.unwrap(), OldDraft::Gone);
    }
}

#[tokio::test(start_paused = true)]
async fn whatever_answer_is_lost_there_is_one_copy() {
    for capabilities in WAYS {
        for trick in [Trick::Cut, Trick::DoAndCut] {
            let fake = Fake::new(capabilities);
            let (mailbox, holder, _) = ready(&fake).await;
            let folder = holder.token("Archive");
            let old = save(&mailbox, &folder, None, 1, false).await.unwrap();
            let old = copy(&placed(&old.new), 1);
            let command = if capabilities.contains(" REPLACE") {
                "UID REPLACE"
            } else {
                "APPEND"
            };
            fake.trick(command, trick);
            let error = save(&mailbox, &folder, Some(&old), 2, false)
                .await
                .unwrap_err();
            assert!(
                matches!(error.kind(), ErrorKind::OutcomeUnknown | ErrorKind::Offline),
                "{error}"
            );
            // After a new start too.
            let again = super::mailbox(&fake).await;
            again.paths().renew(holder.paths.clone());
            let saved = save(&again, &folder, Some(&old), 2, true).await.unwrap();
            assert!(matches!(saved.new, Kept::There(_)));
            assert!(
                matches!(saved.old, OldDraft::Removed | OldDraft::Gone),
                "{saved:?}"
            );
            assert_eq!(there(&fake), [draft(2)], "{capabilities}");
        }
        for trick in [Trick::Cut, Trick::DoAndCut] {
            let fake = Fake::new(capabilities);
            let (mailbox, holder, _) = ready(&fake).await;
            let folder = holder.token("Archive");
            fake.trick("APPEND", trick);
            file(&mailbox, &folder, false).await.unwrap_err();
            for _ in 0..2 {
                placed(&file(&mailbox, &folder, true).await.unwrap());
            }
            assert_eq!(there(&fake), [draft(1)]);
        }
    }
}

/// The search of a server can be behind: what arrived a moment ago is found among the newest.
#[tokio::test(start_paused = true)]
async fn an_upload_the_search_does_not_know_yet_is_found() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    placed(&file(&mailbox, &folder, false).await.unwrap());
    fake.trick(
        "HEADER Message-ID",
        Trick::Say("* ESEARCH (TAG \"{tag}\") UID\r\n{tag} OK done\r\n".to_owned()),
    );
    placed(&file(&mailbox, &folder, true).await.unwrap());
    assert_eq!(there(&fake).len(), 1);
}

/// A server that writes a line on top of what it keeps: the copy is known by what the server shows, and drafts do not pile up.
#[tokio::test(start_paused = true)]
async fn a_server_that_changes_the_size_is_understood() {
    for capabilities in WAYS.into_iter().chain(["IMAP4rev1 UIDPLUS"]) {
        let fake = Fake::new(capabilities);
        fake.state().adds = b"X-Kept-By: example.org\r\n".to_vec();
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        let mut old = None;
        for version in 1..=3 {
            let saved = save(&mailbox, &folder, old.as_ref(), version, false)
                .await
                .unwrap();
            let Kept::There(copy) = saved.new else {
                panic!("{capabilities}: {saved:?}");
            };
            let lies = there(&fake);
            assert_eq!(lies.len(), 1, "{capabilities}: {version} {:?}", saved.old);
            assert_eq!(copy.size, lies[0].len() as u64);
            assert!(copy.size > draft(version).len() as u64);
            assert_eq!(
                mailbox.is_there(&copy).await.unwrap(),
                StillThere::There(copy.clone())
            );
            old = Some(copy);
        }
        // Without its number, by name and size: ours is known only by the size it has there.
        let copy = old.unwrap();
        let sent = draft(3).len() as u64;
        let look = async |size| mailbox.find_own(&folder, &copy.internet_id, size).await;
        assert_eq!(look(sent).await.unwrap(), OwnLook::Unsure);
        assert_eq!(look(copy.size).await.unwrap(), OwnLook::There(copy.clone()));
        assert_eq!(
            mailbox.remove_draft(&copy).await.unwrap(),
            OldDraft::Removed
        );
        assert_eq!(there(&fake).len(), 0);
        // In Sent the server's own copy may come just then, so without the number a doubt stays.
        let filed = file(&mailbox, &folder, false).await.unwrap();
        let has_number = capabilities.contains("UIDPLUS") || capabilities == EVERYTHING;
        assert_eq!(matches!(filed, Kept::There(_)), has_number, "{filed:?}");
        assert_eq!(filed == Kept::Unseen, !has_number);
    }
}

/// An upload without an answer is looked for without another one.
#[tokio::test(start_paused = true)]
async fn an_upload_is_looked_for_alone() {
    for capabilities in WAYS {
        let fake = Fake::new(capabilities);
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        let size = draft(1).len() as u64;
        let look = async || mailbox.find_own(&folder, &name(1), size).await.unwrap();
        for (trick, is_there) in [(Trick::Cut, false), (Trick::DoAndCut, true)] {
            fake.trick("APPEND", trick);
            save(&mailbox, &folder, None, 1, false).await.unwrap_err();
            let before = there(&fake);
            match look().await {
                OwnLook::There(found) => {
                    assert!(is_there);
                    assert_eq!((found.internet_id, found.size), (name(1), size));
                }
                seen => assert_eq!((seen, is_there), (OwnLook::Nothing, false)),
            }
            assert_eq!(there(&fake), before);
        }
        // The search does not know it yet.
        let last = fake.folder("Archive", |folder| folder.uids());
        fake.state()
            .not_searchable
            .insert("Archive".to_owned(), last.into_iter().collect());
        assert!(matches!(look().await, OwnLook::There(_)));
        for is_longer in [true, false] {
            twin(&fake, is_longer);
            assert_eq!(look().await, OwnLook::Unsure);
        }
        fake.folder("Archive", |folder| folder.mails.clear());
        twin(&fake, true);
        assert_eq!(look().await, OwnLook::Unsure);
    }
}

#[tokio::test(start_paused = true)]
async fn a_copy_is_there_or_gone_or_nobody_can_tell() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    let Kept::There(copy) = save(&mailbox, &folder, None, 1, false).await.unwrap().new else {
        panic!("it is not there");
    };
    let look = async || mailbox.is_there(&copy).await.unwrap();
    assert_eq!(look().await, StillThere::There(copy.clone()));
    // Another version beside it, and a stranger's twin, are nothing to it.
    twin(&fake, true);
    assert_eq!(look().await, StillThere::There(copy.clone()));
    // Marked as deleted, which is how a server without more deletes.
    fake.folder("Archive", |folder| {
        folder.mails.truncate(1);
        folder.flag(1, "\\Deleted", true);
    });
    assert_eq!(look().await, StillThere::Gone);
    fake.folder("Archive", |folder| folder.flag(1, "\\Deleted", false));
    assert_eq!(look().await, StillThere::There(copy.clone()));
    // Under its number the server shows something else.
    let ours = fake.folder("Archive", |folder| {
        std::mem::replace(&mut folder.mails[0].raw, draft(2))
    });
    assert_eq!(look().await, StillThere::CannotTell);
    // Numbered anew: found by its name, or not, which then proves nothing.
    fake.folder("Archive", |folder| {
        folder.validity = 9;
        folder.mails[0].uid = 5;
        folder.mails[0].raw = ours;
        folder.next = 6;
    });
    let mailbox = super::mailbox(&fake).await;
    mailbox.paths().renew(holder.paths.clone());
    let look = async || mailbox.is_there(&copy).await.unwrap();
    let StillThere::There(moved) = look().await else {
        panic!("it is not found");
    };
    assert_ne!(moved.server_id, copy.server_id);
    fake.folder("Archive", |folder| folder.mails.clear());
    assert_eq!(look().await, StillThere::CannotTell);
    assert_eq!(mailbox.is_there(&moved).await.unwrap(), StillThere::Gone);
    let elsewhere = OwnCopy {
        server_id: "AAMk-graph".parse().unwrap(),
        ..copy.clone()
    };
    assert_eq!(
        mailbox.is_there(&elsewhere).await.unwrap(),
        StillThere::CannotTell
    );
    fake.state().folders.remove("Archive");
    let mailbox = super::mailbox(&fake).await;
    mailbox.paths().renew(holder.paths.clone());
    assert_eq!(mailbox.is_there(&moved).await.unwrap(), StillThere::Gone);
}

#[tokio::test(start_paused = true)]
async fn a_strangers_twin_makes_it_unsure_and_nothing_changes() {
    for capabilities in WAYS {
        let fake = Fake::new(capabilities);
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        // Alone, with another size.
        twin(&fake, true);
        assert_eq!(file(&mailbox, &folder, true).await.unwrap(), Kept::Unsure);
        let saved = save(&mailbox, &folder, None, 1, false).await.unwrap();
        assert_eq!(saved.new, Kept::Unsure);
        // Beside ours, and two that are the same.
        for is_longer in [true, false] {
            fake.folder("Archive", |folder| folder.mails.clear());
            placed(&file(&mailbox, &folder, false).await.unwrap());
            twin(&fake, is_longer);
            let before = there(&fake);
            assert_eq!(file(&mailbox, &folder, true).await.unwrap(), Kept::Unsure);
            assert_eq!(there(&fake), before);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_old_draft_that_is_not_ours_any_more_stays() {
    for capabilities in WAYS {
        let fake = Fake::new(capabilities);
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        // Its number, and somebody else's text.
        twin(&fake, true);
        let old = copy(&format!("{folder}.7.1").parse().unwrap(), 1);
        let saved = save(&mailbox, &folder, Some(&old), 2, false).await.unwrap();
        assert_eq!(saved.old, OldDraft::NotOurs);
        assert_eq!(there(&fake).len(), 2);
        assert_eq!(mailbox.remove_draft(&old).await.unwrap(), OldDraft::NotOurs);
        // It was sent or deleted elsewhere.
        fake.folder("Archive", |folder| folder.remove(1));
        let saved = save(&mailbox, &folder, Some(&old), 3, false).await.unwrap();
        assert_eq!(saved.old, OldDraft::Gone);
        assert_eq!(there(&fake), [draft(2), draft(3)]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_draft_in_a_folder_numbered_anew_is_found() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    let first = save(&mailbox, &folder, None, 1, false).await.unwrap();
    let old = copy(&placed(&first.new), 1);
    fake.folder("Archive", |folder| {
        folder.validity = 9;
        folder.mails[0].uid = 5;
        folder.next = 6;
    });
    let mailbox = super::mailbox(&fake).await;
    mailbox.paths().renew(holder.paths.clone());
    let saved = save(&mailbox, &folder, Some(&old), 2, false).await.unwrap();
    assert_eq!(saved.old, OldDraft::Removed);
    assert_eq!(there(&fake), [draft(2)]);
}

#[tokio::test(start_paused = true)]
async fn a_full_mailbox_keeps_the_old_draft() {
    let fake = Fake::new(BARE);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    let first = save(&mailbox, &folder, None, 1, false).await.unwrap();
    let old = copy(&placed(&first.new), 1);
    fake.trick(
        "APPEND",
        Trick::Say("{tag} NO [OVERQUOTA] it is full\r\n".to_owned()),
    );
    let error = save(&mailbox, &folder, Some(&old), 2, false)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::QuotaExceeded);
    assert_eq!(there(&fake), [draft(1)]);
}

/// The server says that it took the message, and it is nowhere: nothing goes because of it, and nothing is said to be there.
#[tokio::test(start_paused = true)]
async fn what_was_taken_and_is_not_there_replaces_nothing() {
    for capabilities in WAYS {
        for lie in [
            "{tag} OK done\r\n",
            "{tag} OK [APPENDUID 7 60] done\r\n",
            "{tag} OK [APPENDUID 7 1] done\r\n",
        ] {
            let fake = Fake::new(capabilities);
            let (mailbox, holder, _) = ready(&fake).await;
            let (folder, other) = (holder.token("Archive"), holder.token("Trash"));
            let old = save(&mailbox, &folder, None, 1, false).await.unwrap();
            let old = copy(&placed(&old.new), 1);
            let command = if capabilities.contains(" REPLACE") {
                "UID REPLACE"
            } else {
                "APPEND"
            };
            fake.trick(command, Trick::Say(lie.to_owned()));
            let saved = save(&mailbox, &folder, Some(&old), 2, false).await.unwrap();
            assert_eq!(saved.new, Kept::Unseen, "{capabilities} {lie}");
            assert_eq!(saved.old, OldDraft::Left, "{capabilities} {lie}");
            assert_eq!(there(&fake), [draft(1)]);
            // Into another folder, and without an old one.
            fake.trick("APPEND", Trick::Say(lie.to_owned()));
            let saved = save(&mailbox, &other, Some(&old), 2, false).await.unwrap();
            assert_eq!((saved.new, saved.old), (Kept::Unseen, OldDraft::Left));
            fake.trick("APPEND", Trick::Say(lie.to_owned()));
            let filed = file(&mailbox, &other, false).await.unwrap();
            assert_eq!(filed, Kept::Unseen);
            assert_eq!(there(&fake), [draft(1)]);
            // The next time it works.
            let saved = save(&mailbox, &folder, Some(&old), 2, true).await.unwrap();
            assert_eq!(saved.old, OldDraft::Removed);
            assert_eq!(there(&fake), [draft(2)]);
        }
    }
}

/// What was just found or written is never removed, however it is called.
#[tokio::test(start_paused = true)]
async fn the_same_draft_saved_again_stays() {
    for capabilities in WAYS {
        for was_tried in [false, true] {
            let fake = Fake::new(capabilities);
            let (mailbox, holder, _) = ready(&fake).await;
            let folder = holder.token("Archive");
            let first = save(&mailbox, &folder, None, 1, false).await.unwrap();
            let old = copy(&placed(&first.new), 1);
            let again = save(&mailbox, &folder, Some(&old), 1, was_tried)
                .await
                .unwrap();
            assert_eq!(again.new, first.new, "{capabilities}");
            assert_eq!(again.old, OldDraft::Same);
            assert_eq!(there(&fake), [draft(1)]);
            // The folder is numbered anew, and `old` has the number from before.
            fake.folder("Archive", |folder| {
                folder.validity = 9;
                folder.mails[0].uid = 5;
                folder.next = 6;
            });
            mailbox.client().reset();
            let again = save(&mailbox, &folder, Some(&old), 1, was_tried)
                .await
                .unwrap();
            assert_eq!(placed(&again.new), format!("{folder}.9.5").parse().unwrap());
            assert_eq!(again.old, OldDraft::Same);
            assert_eq!(there(&fake), [draft(1)]);
        }
    }
}

/// The new one was there and goes before the old one was removed: then the old one is all there is.
#[tokio::test(start_paused = true)]
async fn an_old_draft_stays_when_the_new_one_went() {
    for capabilities in WAYS {
        let fake = Fake::new(capabilities);
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        let first = save(&mailbox, &folder, None, 1, false).await.unwrap();
        let old = copy(&placed(&first.new), 1);
        // From an earlier attempt, so it is found and not written; another program removes it right after.
        fake.folder("Archive", |folder| folder.add(&draft(2)));
        // It is described for the last time.
        let last = fake.count("RFC822.SIZE") + 2;
        let watcher = fake.clone();
        let removes = tokio::spawn(async move {
            while watcher.count("RFC822.SIZE") < last {
                tokio::task::yield_now().await;
            }
            watcher.folder("Archive", |folder| folder.remove(2));
        });
        let saved = save(&mailbox, &folder, Some(&old), 2, true).await.unwrap();
        removes.await.unwrap();
        assert_eq!(there(&fake), [draft(1)], "{capabilities}: {saved:?}");
        assert_eq!((saved.new, saved.old), (Kept::Unseen, OldDraft::Left));
    }
}

/// What no search can carry can't be asked for, and that is not "nothing is there".
#[tokio::test(start_paused = true)]
async fn a_name_that_cannot_be_asked_for_is_a_doubt() {
    for capabilities in WAYS {
        let fake = Fake::new(capabilities);
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        let foreign = InternetId::new("gr\u{fc}n@example.org").unwrap();
        let seen = mailbox.find_own(&folder, &foreign, 10).await.unwrap();
        assert_eq!(seen, OwnLook::Unsure, "{capabilities}");
    }
}
