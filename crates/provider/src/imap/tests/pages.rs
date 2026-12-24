//! What is new in a folder.

use std::time::Duration;

use super::common::{BARE, CONDSTORE, EVERYTHING, PLAIN, Trick, mail};
use super::*;
use crate::error::ErrorKind;

const LEVELS: [&str; 4] = [EVERYTHING, CONDSTORE, PLAIN, BARE];

#[tokio::test(start_paused = true)]
async fn a_large_folder_comes_newest_first_and_its_words_later() {
    for capabilities in LEVELS {
        let fake = Fake::with_mails(capabilities, 1_250);
        let (mailbox, mut holder, inbox) = ready(&fake).await;
        assert!(holder.page(&mailbox, &inbox).await.unwrap());
        assert_eq!(holder.messages.len(), 100);
        assert_eq!(holder.state()[0].0, 1_151);
        let words = |holder: &Holder| {
            holder
                .messages
                .values()
                .filter(|message| message.preview.as_str().starts_with("Hello number"))
                .count()
        };
        assert_eq!(words(&holder), 100);
        // 1150 more, five hundred a page.
        assert_eq!(holder.round(&mailbox, &inbox).await.unwrap(), 3);
        assert_eq!(holder.state(), truth(&fake));
        assert_eq!(words(&holder), 100);
        // The first look after it brings the rest of the words, and nothing else.
        holder.round(&mailbox, &inbox).await.unwrap();
        assert_eq!(words(&holder), 1_250);
        assert_eq!(holder.state(), truth(&fake));
        assert_eq!(holder.round(&mailbox, &inbox).await.unwrap(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_has_what_the_list_needs() {
    let fake = Fake::new(EVERYTHING);
    fake.inbox(|inbox| {
        let uid = inbox.add(
            b"Message-ID: <b@example.org>\r\nReferences: <r@example.org>\r\n\
              In-Reply-To: <a@example.org>\r\nSubject: =?utf-8?Q?Caf=C3=A9?=\r\n\
              From: Bo <bo@example.org>\r\nTo: Ann <ann@example.org>\r\nImportance: high\r\n\
              Content-Type: text/plain\r\n\r\nHello\r\n",
        );
        for flag in ["\\Seen", "\\Flagged", "Follow_up", "$label2", "$Forwarded"] {
            inbox.flag(uid, flag, true);
        }
    });
    let (mailbox, _, inbox) = ready(&fake).await;
    let page = mailbox.message_page(&inbox, None).await.unwrap();
    let [MessageNews::Whole(placed)] = page.news.as_slice() else {
        panic!("one message");
    };
    let message = &placed.message;
    assert_eq!(message.subject.as_str(), "Café");
    assert_eq!(message.from.as_ref().unwrap().label(), "Bo");
    assert_eq!(message.to.len(), 1);
    assert_eq!(message.preview.as_str(), "Hello");
    assert!(message.read && !message.draft && !message.has_attachments);
    assert_eq!(message.importance, my_mail_model::Importance::High);
    let mut names: Vec<&str> = message
        .categories
        .iter()
        .map(my_mail_model::CategoryName::as_str)
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["Follow up", "Work"]);
    assert_eq!(
        placed.internet_id.as_ref().unwrap().as_str(),
        "b@example.org"
    );
    assert_eq!(
        placed.references.to_line(),
        "<r@example.org> <a@example.org>"
    );
    assert_eq!(mailbox.capabilities().tags, Tags::Keywords);
    // Asked for by itself it is the same.
    let alone = mailbox.message(&message.server_id).await.unwrap().unwrap();
    assert_eq!(&alone, placed.as_ref());
}

/// Throws that are the same every time (`SplitMix64`).
pub(super) fn dice_of(seed: u64) -> impl FnMut(u32) -> u32 {
    let mut state = seed;
    move |sides| {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        u32::try_from((mixed >> 32) % u64::from(sides)).unwrap()
    }
}

/// Mail comes, goes, is read, flagged and marked as deleted, on servers that say more or less about it, while my-mail
/// is started anew, loses pages it had read, and loses its connection. In the end both have the same.
#[tokio::test(start_paused = true)]
async fn whatever_happens_both_have_the_same_in_the_end() {
    for (level, capabilities) in (0_u64..).zip(LEVELS) {
        for seed in 0..5_u64 {
            let mut dice = dice_of(seed + 100 * level);
            let fake = Fake::with_mails(capabilities, 150 + dice(700));
            let (mut mailbox, mut holder, inbox) = ready(&fake).await;
            let mut next = 5_000;
            for _ in 0..25 {
                for _ in 0..dice(6) {
                    let uids = fake.inbox(|inbox| inbox.uids());
                    let one = uids.get(dice(1_000) as usize % uids.len().max(1)).copied();
                    fake.inbox(|inbox| match (dice(6), one) {
                        (0, Some(uid)) => {
                            inbox.remove(uid);
                        }
                        (1, Some(uid)) => inbox.flag(uid, "\\Seen", dice(2) == 0),
                        (2, Some(uid)) => inbox.flag(uid, "Follow_up", dice(2) == 0),
                        (3, Some(uid)) => inbox.flag(uid, "\\Deleted", dice(3) > 0),
                        _ => {
                            for _ in 0..=dice(3) * dice(200) {
                                next += 1;
                                inbox.add(&mail(next));
                            }
                        }
                    });
                }
                match dice(8) {
                    0 => {
                        mailbox = super::mailbox(&fake).await;
                        mailbox.paths().renew(holder.paths.clone());
                    }
                    1 => {
                        // Read and never stored, or not even read.
                        let cursor = holder.cursor.clone();
                        let _ = mailbox.message_page(&inbox, cursor.as_ref()).await;
                    }
                    2 => {
                        fake.trick("FETCH", Trick::Cut);
                    }
                    _ => {}
                }
                // An error is another try later.
                let _ = holder.page(&mailbox, &inbox).await;
            }
            fake.state().tricks.clear();
            tokio::time::advance(Duration::from_hours(2)).await;
            holder.round(&mailbox, &inbox).await.unwrap();
            holder.round(&mailbox, &inbox).await.unwrap();
            assert_eq!(holder.state(), truth(&fake), "level {level}, seed {seed}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn flags_a_server_says_nothing_about_are_compared_and_told_once() {
    let fake = Fake::with_mails(PLAIN, 900);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    holder.round(&mailbox, &inbox).await.unwrap();
    fake.inbox(|inbox| inbox.flag(10, "\\Seen", true));
    fake.inbox(|inbox| inbox.flag(890, "\\Seen", true));
    let page = mailbox
        .message_page(&inbox, holder.cursor.as_ref())
        .await
        .unwrap();
    // The old one is found within the hour.
    assert_eq!(page.news.len(), 1);
    holder.store(&mailbox, page).await.unwrap();
    assert!(holder.state()[889].1);
    tokio::time::advance(Duration::from_mins(61)).await;
    let page = mailbox
        .message_page(&inbox, holder.cursor.as_ref())
        .await
        .unwrap();
    assert_eq!(page.news.len(), 1);
    holder.store(&mailbox, page).await.unwrap();
    assert_eq!(holder.state(), truth(&fake));
}

#[tokio::test(start_paused = true)]
async fn a_folder_numbered_anew_is_read_from_the_start() {
    for capabilities in LEVELS {
        let fake = Fake::with_mails(capabilities, 5);
        let (mailbox, mut holder, inbox) = ready(&fake).await;
        holder.round(&mailbox, &inbox).await.unwrap();
        let old = holder.messages.values().next().unwrap().server_id.clone();
        fake.inbox(|inbox| inbox.validity = 8);
        let error = mailbox
            .message_page(&inbox, holder.cursor.as_ref())
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::CursorExpired);
        // Its id says nothing now, and not that it is gone.
        let error = mailbox.message(&old).await.unwrap_err().into_error();
        assert_eq!(error.kind(), ErrorKind::CursorExpired);
        holder.cursor = None;
        holder.round(&mailbox, &inbox).await.unwrap();
        assert_eq!(holder.state(), truth(&fake));
        assert!(!holder.messages.contains_key(old.as_str()));
    }
}

#[tokio::test(start_paused = true)]
async fn a_cursor_nobody_can_read_starts_over() {
    let fake = Fake::with_mails(EVERYTHING, 2);
    let (mailbox, _, inbox) = ready(&fake).await;
    for text in ["none", "https://example.org/delta"] {
        let cursor = DeltaCursor::Done(text.parse().unwrap());
        let error = mailbox
            .message_page(&inbox, Some(&cursor))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::CursorExpired);
    }
}

#[tokio::test(start_paused = true)]
async fn a_message_the_server_cannot_read_keeps_no_other_out() {
    let fake = Fake::with_mails(EVERYTHING, 20);
    fake.state().refused_with = Some(7);
    let (mailbox, _, inbox) = ready(&fake).await;
    let page = mailbox.message_page(&inbox, None).await.unwrap();
    let whole = page
        .news
        .iter()
        .filter(|news| matches!(news, MessageNews::Whole(_)))
        .count();
    assert_eq!(whole, 19);
    let [half] = page
        .news
        .iter()
        .filter_map(|news| match news {
            MessageNews::Part { id, .. } => Some(id),
            _ => None,
        })
        .collect::<Vec<_>>()[..]
    else {
        panic!("one is told by its id alone");
    };
    // It is this one's trouble alone, so that the engine notes it for later.
    assert!(matches!(
        mailbox.message(half).await,
        Err(NewsError::Item(_))
    ));
}

#[tokio::test(start_paused = true)]
async fn a_server_that_always_miscounts_loses_nothing() {
    let fake = Fake::with_mails(PLAIN, 30);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    fake.state().miscounts = 1;
    fake.inbox(|inbox| {
        inbox.remove(4);
        inbox.add(&mail(31))
    });
    holder.round(&mailbox, &inbox).await.unwrap();
    // Not from the list, but asked for by its number when flags are compared.
    assert_eq!(holder.state(), truth(&fake));
}

#[tokio::test(start_paused = true)]
async fn news_are_a_sign_to_look() {
    let fake = Fake::with_mails(EVERYTHING, 2);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    holder.round(&mailbox, &inbox).await.unwrap();
    assert!(mailbox.capabilities().push);
    let waiting = mailbox.clone();
    let at = inbox.clone();
    let watch = tokio::spawn(async move { waiting.watch(&at, std::future::pending()).await });
    while fake.count("IDLE") == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    fake.inbox(|inbox| inbox.add(&mail(3)));
    fake.tell("* 3 EXISTS");
    let heard = watch.await.unwrap().unwrap().unwrap();
    assert_eq!(heard.folders, std::slice::from_ref(&inbox));
    holder.round(&mailbox, &inbox).await.unwrap();
    assert_eq!(holder.state(), truth(&fake));
    let stopped = mailbox.watch(&inbox, std::future::ready(())).await.unwrap();
    assert_eq!(stopped, None);
}
