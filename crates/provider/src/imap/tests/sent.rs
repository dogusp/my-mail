//! Whether a message left, by what Sent shows, and that a stranger's twin is never taken for ours.

use my_mail_model::{InternetId, Timestamp};

use super::common::{BARE, EVERYTHING, Trick, mail};
use super::*;
use crate::error::ErrorKind;

const NAME: &str = "9b1f2c7de04a4d518a6e3f70c2b5d8e1@example.org";
/// The date in the header, with the milliseconds my-mail knows and a header does not.
const WRITTEN: i64 = 1_798_099_200_250;
const DATE: &str = "Thu, 24 Dec 2026 08:00:00 +0000";

fn letter(date: &str, name: &str, body: &str) -> Vec<u8> {
    format!(
        "From: Ann <ann@example.org>\r\nSubject: Lunch\r\nDate: {date}\r\nMessage-ID: <{name}>\r\n\r\n{body}\r\n"
    )
    .into_bytes()
}

pub(super) fn ours() -> Vec<u8> {
    letter(DATE, NAME, "At one?")
}

pub(super) async fn look(
    mailbox: &ImapMailbox,
    folder: &ServerId,
    since: Option<FolderPosition>,
) -> Result<SentLook, ProviderError> {
    let sent = SentMessage {
        internet_id: &InternetId::new(&format!("<{NAME}>")).unwrap(),
        written_at: Timestamp::from_unix_millis(WRITTEN),
        size: ours().len() as u64,
        copy_size: ours().len() as u64 + 30,
        since,
    };
    mailbox.was_sent(folder, &sent).await
}

fn put(fake: &Fake, mails: &[Vec<u8>]) {
    fake.folder("Archive", |folder| {
        folder.mails.clear();
        for mail in mails {
            folder.add(mail);
        }
    });
}

/// With the server's own lines above it.
fn as_kept(added: usize) -> Vec<u8> {
    let mut kept = format!("X-Way: {}\r\n", "a".repeat(added)).into_bytes();
    kept.extend(ours());
    kept
}

#[tokio::test(start_paused = true)]
async fn a_copy_shows_that_it_was_sent_and_none_shows_nothing() {
    for capabilities in [EVERYTHING, BARE] {
        let fake = Fake::new(capabilities);
        fake.folder("Archive", |folder| folder.add(&mail(1)));
        let (mailbox, holder, _) = ready(&fake).await;
        let folder = holder.token("Archive");
        let since = mailbox.position(&folder).await.unwrap();
        assert_eq!((since.validity, since.next), (7, Some(2)));
        for since in [None, Some(since)] {
            put(&fake, &[mail(1)]);
            assert_eq!(
                look(&mailbox, &folder, since).await.unwrap(),
                SentLook::Nothing
            );
            for kept in [ours(), as_kept(20), as_kept(900)] {
                fake.folder("Archive", |folder| folder.mails.truncate(1));
                let uid = fake.folder("Archive", |folder| folder.add(&kept));
                let at = format!("{folder}.7.{uid}").parse().unwrap();
                assert_eq!(
                    look(&mailbox, &folder, since).await.unwrap(),
                    SentLook::Copy(at)
                );
            }
        }
    }
}

/// A message can carry this name only if somebody read ours, so it was sent. Which one is ours is another question.
#[tokio::test(start_paused = true)]
async fn a_stranger_s_twin_is_never_taken_for_our_copy() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    let shorter = letter(DATE, NAME, "");
    let later = letter("Thu, 24 Dec 2026 08:00:01 +0000", NAME, "At one?");
    let undated = letter("soon", NAME, "At one?");
    for (mails, seen) in [
        // Beside ours.
        (vec![ours(), ours()], SentLook::Somewhere),
        (vec![ours(), as_kept(20)], SentLook::Somewhere),
        (vec![later.clone(), ours()], SentLook::Somewhere),
        // In its place.
        (vec![shorter], SentLook::Somewhere),
        (vec![as_kept(70_000)], SentLook::Somewhere),
        (vec![later], SentLook::Unsure),
        (vec![undated], SentLook::Unsure),
        // A name that only holds ours.
        (
            vec![letter(DATE, &format!("x{NAME}"), "At one?")],
            SentLook::Nothing,
        ),
    ] {
        put(&fake, &mails);
        assert_eq!(look(&mailbox, &folder, None).await.unwrap(), seen);
        let there = fake.folder("Archive", |folder| folder.mails.len());
        assert_eq!(there, mails.len());
    }
    // Neither is a draft, or what was deleted.
    for (flag, seen) in [
        ("\\Draft", SentLook::Unsure),
        ("\\Deleted", SentLook::Nothing),
    ] {
        put(&fake, &[ours()]);
        fake.folder("Archive", |folder| {
            let uid = folder.uids()[0];
            folder.flag(uid, flag, true);
        });
        assert_eq!(look(&mailbox, &folder, None).await.unwrap(), seen, "{flag}");
    }
}

/// One the server has and cannot describe may be a second copy, or the only one.
#[tokio::test(start_paused = true)]
async fn one_that_cannot_be_described_leaves_a_doubt() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    // It gives the name of the last one, and when it is to describe it, says something about no message, however often it is asked.
    for (count, described, seen) in [
        (2, "* 2 FETCH (UID 2", SentLook::Somewhere),
        (1, "* 1 FETCH (UID 3", SentLook::Unsure),
    ] {
        put(&fake, &vec![ours(); count]);
        for _ in 0..6 {
            fake.trick("RFC822.SIZE", Trick::Swap(described, "* 9 FETCH (X 9"));
        }
        assert_eq!(look(&mailbox, &folder, None).await.unwrap(), seen);
        fake.state().tricks.clear();
    }
    // One of which not even the name can be had, though the search finds it.
    put(&fake, &vec![ours(); 2]);
    fake.trick(
        "HEADER.FIELDS (MESSAGE-ID)",
        Trick::Swap("* 2 FETCH (UID 5", "* 9 FETCH (X 9"),
    );
    let error = look(&mailbox, &folder, None).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ServiceUnavailable);
}

#[tokio::test(start_paused = true)]
async fn a_search_that_is_behind_and_a_folder_numbered_anew_hide_nothing() {
    let fake = Fake::new(BARE);
    fake.folder("Archive", |folder| folder.add(&mail(1)));
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    let since = mailbox.position(&folder).await.unwrap();
    fake.folder("Archive", |folder| folder.add(&ours()));
    let behind = Trick::Say("* SEARCH\r\n{tag} OK done\r\n".to_owned());
    for since in [Some(since), None] {
        fake.trick("HEADER Message-ID", behind.clone());
        assert!(matches!(
            look(&mailbox, &folder, since).await.unwrap(),
            SentLook::Copy(_)
        ));
    }
    fake.folder("Archive", |folder| {
        folder.validity = 9;
        folder.mails.remove(0);
        folder.mails[0].uid = 1;
        folder.next = 2;
    });
    // The number noted before means nothing now.
    mailbox.client().reset();
    let at = format!("{folder}.9.1").parse().unwrap();
    assert_eq!(
        look(&mailbox, &folder, Some(since)).await.unwrap(),
        SentLook::Copy(at)
    );
}

#[tokio::test(start_paused = true)]
async fn a_look_that_fails_says_so() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    put(&fake, &[ours()]);
    for _ in 0..3 {
        fake.trick("HEADER Message-ID", Trick::Cut);
    }
    let error = look(&mailbox, &folder, None).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Offline);
    fake.state().tricks.clear();
    assert!(matches!(
        look(&mailbox, &folder, None).await.unwrap(),
        SentLook::Copy(_)
    ));
}
