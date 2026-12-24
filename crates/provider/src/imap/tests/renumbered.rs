//! What is in a folder whose numbers changed.

use super::common::{BARE, EVERYTHING};
use super::*;

#[tokio::test(start_paused = true)]
async fn a_folder_is_given_in_parts_under_its_new_numbers() {
    for capabilities in [EVERYTHING, BARE] {
        let fake = Fake::with_mails(capabilities, 1_100);
        let (mailbox, _, inbox) = ready(&fake).await;
        fake.inbox(|inbox| {
            inbox.validity = 8;
            inbox.flag(1_099, "\\Deleted", true);
            // No Message-ID: nothing to recognise it by.
            inbox.add(b"Subject: x\r\n\r\nx\r\n");
        });
        let mut before = None;
        let mut sizes = Vec::new();
        let mut all = Vec::new();
        loop {
            let part = mailbox.renumbered(&inbox, before).await.unwrap();
            assert_eq!(part.numbering, format!("{inbox}.8."));
            assert_eq!(part.every, format!("{inbox}."));
            sizes.push(part.found.len());
            for one in part.found {
                let at = MessageAt::read(&one.server_id).unwrap();
                assert!(one.server_id.as_str().starts_with(&part.numbering));
                assert!(before.is_none_or(|before| at.uid.get() < before));
                assert!(one.size > 0);
                all.push((at.uid.get(), one));
            }
            match part.next {
                Some(next) => before = Some(next),
                None => break,
            }
        }
        // The one without a name and the one marked as deleted are left out.
        assert_eq!(sizes, [498, 500, 101]);
        // The same as the pages say of them, or none would be found again.
        let page = mailbox.message_page(&inbox, None).await.unwrap();
        let mut compared = 0;
        for news in page.news {
            let placed = match news {
                MessageNews::Whole(placed) => placed,
                MessageNews::Removed(id) => {
                    assert!(all.iter().all(|(_, one)| one.server_id != id));
                    continue;
                }
                other => panic!("{other:?} in the first page"),
            };
            let id = &placed.message.server_id;
            let Some((_, one)) = all.iter().find(|(_, one)| one.server_id == *id) else {
                assert_eq!(placed.internet_id, None);
                continue;
            };
            assert_eq!(Some(&one.internet_id), placed.internet_id.as_ref());
            assert_eq!(one.received_at, placed.message.received_at);
            assert_eq!(Some(one.size), placed.message.size);
            compared += 1;
        }
        assert_eq!(compared, 98);
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_is_below_the_first_number() {
    let fake = Fake::with_mails(EVERYTHING, 3);
    let (mailbox, _, inbox) = ready(&fake).await;
    for (before, count) in [(None, 3), (Some(3), 2), (Some(1), 0), (Some(0), 0)] {
        let part = mailbox.renumbered(&inbox, before).await.unwrap();
        assert_eq!((part.found.len(), part.next), (count, None));
    }
}
