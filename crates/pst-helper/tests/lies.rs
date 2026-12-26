//! What my-mail makes of a program that dies, waits and lies (`helpers/linux/liar.rs`).
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::io::Cursor;
use std::time::Instant;

use common::{liar, within};
use my_mail_confine::Error as Ended;
use my_mail_pst::{FolderId, MessageError, MessageId, PstError};
use my_mail_pst_helper::{Cause, Error, Lie, Message, PstFile};

async fn read(pst: &mut PstFile, id: u32) -> Result<(Message, String), Error> {
    // Behind what is there already.
    let mut out = Cursor::new(b"before".to_vec());
    out.set_position(6);
    let message = pst
        .write_message(MessageId::from_number(id), &mut out)
        .await?;
    assert_eq!(out.position(), 6 + message.size);
    let end = usize::try_from(out.position()).unwrap();
    let text = String::from_utf8(out.into_inner()[..end].to_vec()).unwrap();
    Ok((message, text))
}

fn lie(error: Error) -> Lie {
    match error {
        Error::Stopped(Cause::Lied(lie)) => lie,
        other => panic!("{other:?}"),
    }
}

#[test]
fn it_goes_on_after_the_message_that_ended_it() {
    within(60, || async {
        let mut pst = liar("").await.unwrap();
        assert_eq!(pst.contents().await.unwrap().folders.len(), 1);
        for id in [2, 2, 3, 9, 8, 10] {
            let since = Instant::now();
            let error = read(&mut pst, id).await.err().unwrap();
            match (id, &error) {
                (2 | 8, Error::Stopped(Cause::Ended(Ended::Died(_))))
                | (3 | 10, Error::Stopped(Cause::Ended(Ended::TimedOut(_))))
                | (9, Error::Stopped(Cause::Ended(Ended::Panicked(_)))) => {}
                _ => panic!("{id}: {error:?}"),
            }
            assert!(!error.to_string().contains("text of a message"));
            assert!(
                since.elapsed().as_secs() < 10,
                "{id}: {:?}",
                since.elapsed()
            );
            let (message, text) = read(&mut pst, 1).await.unwrap();
            assert_eq!(text, "beforeX: number\n\ntext");
            assert!(message.has_made_number && message.is_read && !message.is_draft);
            assert_eq!(message.date.unwrap().unix_millis(), 1000);
        }
        pst.close().await;
    });
}

#[test]
fn a_message_is_not_blamed_for_the_one_before_it() {
    within(20, || async {
        let mut pst = liar("").await.unwrap();
        read(&mut pst, 1).await.unwrap();
        // This one dies only in a process that has worked before.
        let (_, text) = read(&mut pst, 6).await.unwrap();
        assert_eq!(text, "beforeX: number\n\ntext");
    });
}

#[test]
fn lies_end_the_process_and_cost_one_message() {
    within(30, || async {
        let mut pst = liar("").await.unwrap();
        for (id, expected) in [
            (4, Lie::Size),
            (5, Lie::Patch),
            (11, Lie::NoAnswer),
            (12, Lie::OutOfPlace),
        ] {
            assert_eq!(lie(read(&mut pst, id).await.err().unwrap()), expected);
        }
        let error = read(&mut pst, 7).await.err().unwrap();
        assert!(
            matches!(error, Error::Stopped(Cause::Ended(Ended::TooMuch))),
            "{error:?}"
        );
        // An honest no costs nothing.
        let error = read(&mut pst, 13).await.err().unwrap();
        assert!(matches!(error, Error::Message(MessageError::TooLarge)));
        assert_eq!(
            read(&mut pst, 14).await.unwrap().1,
            "beforeX:       \n\ntext"
        );
    });
}

#[test]
fn a_list_gives_all_before_the_message_that_ends_it() {
    within(30, || async {
        let mut pst = liar("").await.unwrap();
        let folder = FolderId::from_number(10);
        let (mut after, mut found) = (None, Vec::new());
        let error = loop {
            match pst.list(folder, after).await {
                Ok(list) => {
                    found.extend(list.items.iter().map(|item| item.id.number()));
                    after = list.next;
                }
                Err(error) => break error,
            }
        };
        assert!(matches!(
            error,
            Error::Stopped(Cause::Ended(Ended::Died(_)))
        ));
        assert_eq!(found, (1..=13).collect::<Vec<_>>());
        // The other folders are still there.
        let list = pst.list(FolderId::from_number(40), None).await.unwrap();
        assert!(list.items.is_empty() && list.next.is_none());
        let after = Some(MessageId::from_number(4));
        let circle = pst.list(FolderId::from_number(20), after).await;
        assert_eq!(lie(circle.err().unwrap()), Lie::Order);
        let slow = pst.list(FolderId::from_number(30), None).await;
        let is_slow = matches!(slow, Err(Error::Stopped(Cause::Ended(Ended::TimedOut(_)))));
        assert!(is_slow, "{slow:?}");
    });
}

#[test]
fn a_list_that_creeps_ends() {
    within(60, || async {
        for folder in [60, 70] {
            let mut pst = liar("").await.unwrap();
            let (mut after, mut found, mut steps) = (None, 0, 0);
            let error = loop {
                match pst.list(FolderId::from_number(folder), after).await {
                    Ok(list) => {
                        found += list.items.len();
                        after = list.next;
                        assert!(after.is_some());
                    }
                    Err(error) => break error,
                }
                steps += 1;
            };
            assert_eq!(lie(error), Lie::TooMany);
            let expected = if folder == 60 {
                (0, 10_000)
            } else {
                (1000, 1000)
            };
            assert_eq!((found, steps), expected);
            // Asked for the folders anew, it counts anew.
            pst.contents().await.unwrap();
            pst.list(FolderId::from_number(folder), None).await.unwrap();
        }
    });
}

#[test]
fn a_list_goes_on_in_new_processes() {
    within(60, || async {
        let mut pst = liar("").await.unwrap();
        let (mut after, mut found) = (None, 0);
        loop {
            let list = pst.list(FolderId::from_number(90), after).await.unwrap();
            found += list.items.len();
            after = list.next;
            if after.is_none() {
                break;
            }
        }
        assert_eq!(found, 20);
    });
}

#[test]
fn time_is_counted_for_each_message_alone_and_all_of_it() {
    within(60, || async {
        let is_late = |error: Option<Error>| {
            matches!(
                error,
                Some(Error::Stopped(Cause::Ended(Ended::TimedOut(_))))
            )
        };
        // One that took too long is not asked for again: it had its time.
        let mut pst = liar("").await.unwrap();
        read(&mut pst, 1).await.unwrap();
        assert!(is_late(read(&mut pst, 15).await.err()));
        read(&mut pst, 15).await.unwrap();

        // What comes slowly has no more time than what does not come. A large message could take longer.
        let mut options = common::options(common::LIAR);
        options.question = std::time::Duration::from_millis(700);
        options.reading.limits.message = 200 * 1024 * 1024;
        let mut pst = PstFile::open(common::file(b"x"), options.clone())
            .await
            .unwrap();
        let since = Instant::now();
        assert!(is_late(read(&mut pst, 10).await.err()));
        assert!(since.elapsed().as_secs() < 8, "{:?}", since.elapsed());

        // The time for going through a large file is there once: 6 seconds here, of which each takes more than one.
        let mut pst = PstFile::open(common::file(&vec![b' '; 32 << 20]), options)
            .await
            .unwrap();
        read(&mut pst, 16).await.unwrap();
        let mut count = 1;
        let error = loop {
            match read(&mut pst, 16).await {
                Ok(_) => count += 1,
                Err(error) => break error,
            }
            assert!(count < 8);
        };
        assert!(is_late(Some(error)));
    });
}

#[test]
fn a_file_that_always_ends_it_is_given_up() {
    within(60, || async {
        let mut pst = liar("").await.unwrap();
        for count in 1..50 {
            let error = read(&mut pst, 2).await.err().unwrap();
            assert!(matches!(error, Error::Stopped(_)), "{count}: {error:?}");
        }
        for id in [2, 1] {
            let error = read(&mut pst, id).await.err().unwrap();
            assert!(matches!(error, Error::GivenUp));
        }
        // One that works in between starts the count again.
        let mut pst = liar("").await.unwrap();
        for _ in 0..2 {
            for _ in 0..30 {
                read(&mut pst, 2).await.err().unwrap();
            }
            read(&mut pst, 1).await.unwrap();
        }
    });
}

#[test]
fn it_can_end_before_the_first_message() {
    within(60, || async {
        for script in ["open-dies", "open-waits", "open-lies"] {
            let error = liar(script).await.err().unwrap();
            assert!(matches!(error, Error::Stopped(_)), "{script}: {error:?}");
        }
        for script in ["contents-dies", "contents-waits", "contents-lies"] {
            let error = liar(script).await.unwrap().contents().await.err().unwrap();
            assert!(matches!(error, Error::Stopped(_)), "{script}: {error:?}");
        }
        // It worked once, so it is tried a few times, and not for ever.
        for script in ["prepare-dies", "prepare-lies"] {
            let mut pst = liar(script).await.unwrap();
            pst.contents().await.unwrap();
            read(&mut pst, 1).await.unwrap();
            read(&mut pst, 2).await.err().unwrap();
            let error = read(&mut pst, 1).await.err().unwrap();
            assert!(matches!(error, Error::GivenUp), "{script}: {error:?}");
        }
    });
}

#[test]
fn the_password_is_given_again_to_the_next_process() {
    within(20, || async {
        let mut pst = liar("password").await.unwrap();
        assert!(pst.about().has_password);
        assert!(!pst.unlock("wrong").await.unwrap());
        assert!(!pst.unlock(&"x".repeat(1001)).await.unwrap());
        assert!(pst.unlock("right").await.unwrap());
        read(&mut pst, 2).await.err().unwrap();
        read(&mut pst, 1).await.unwrap();
        // The right one is not in what a log shows.
        assert!(!format!("{pst:?}").contains("right"));
        let mut pst = liar("password unlock-dies").await.unwrap();
        assert!(matches!(pst.unlock("right").await, Err(Error::Stopped(_))));
    });
}

#[test]
fn a_call_that_is_dropped_ends_the_process_and_the_next_one_goes_on() {
    within(20, || async {
        let mut pst = liar("").await.unwrap();
        let time = std::time::Duration::from_millis(100);
        let dropped = tokio::time::timeout(time, read(&mut pst, 3)).await;
        assert!(dropped.is_err());
        read(&mut pst, 1).await.unwrap();
    });
}

#[test]
fn nothing_is_read_without_the_right_program() {
    within(20, || async {
        for program in ["/nowhere/my-mail-pst", "/bin/true"] {
            let options = common::options(program);
            let error = PstFile::open(common::file(b"x"), options).await.err();
            assert!(matches!(error, Some(Error::NotHere(_))), "{error:?}");
        }
        // The one beside this test is not there.
        let options = my_mail_pst_helper::Options::default();
        let error = PstFile::open(common::file(b"x"), options).await.err();
        assert!(matches!(error, Some(Error::NotHere(Ended::Start(_)))));
        // Only a file that cannot be written is handed over.
        let file = tempfile::tempfile().unwrap();
        let error = PstFile::open(file, common::options(common::LIAR))
            .await
            .err();
        assert!(matches!(error, Some(Error::NotHere(Ended::UnfitFile))));
        let error = PstFile::open(common::file(b"x"), common::options(common::READER))
            .await
            .err();
        assert!(matches!(
            error,
            Some(Error::File(PstError::CutOff | PstError::NotPst))
        ));
    });
}

/// A disk that is full.
struct Full;

impl tokio::io::AsyncWrite for Full {
    fn poll_write(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
        _: &[u8],
    ) -> std::task::Poll<std::io::Result<usize>> {
        std::task::Poll::Ready(Err(std::io::ErrorKind::StorageFull.into()))
    }
    fn poll_flush(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
    fn poll_shutdown(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::task::Poll::Ready(Ok(()))
    }
}

impl tokio::io::AsyncSeek for Full {
    fn start_seek(self: std::pin::Pin<&mut Self>, _: std::io::SeekFrom) -> std::io::Result<()> {
        Ok(())
    }
    fn poll_complete(
        self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<std::io::Result<u64>> {
        std::task::Poll::Ready(Ok(0))
    }
}

#[test]
fn a_full_disk_is_not_the_fault_of_the_file() {
    within(20, || async {
        let mut pst = liar("").await.unwrap();
        for _ in 0..60 {
            let error = pst
                .write_message(MessageId::from_number(1), &mut Full)
                .await;
            let Err(Error::Message(MessageError::Output(error))) = error else {
                panic!("{error:?}");
            };
            assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
        }
        read(&mut pst, 1).await.unwrap();
    });
}

#[test]
fn an_item_that_is_said_to_be_a_message_is_none() {
    within(20, || async {
        let mut pst = liar("").await.unwrap();
        let mut out = std::io::Cursor::new(Vec::new());
        let error = pst.write_item(MessageId::from_number(1), &mut out).await;
        assert!(matches!(error, Err(Error::Stopped(_))), "{error:?}");
        // The next question goes to another process.
        read(&mut pst, 1).await.unwrap();
    });
}

/// An appointment goes into the memory of my-mail: it ends long before a message would.
#[test]
fn an_item_without_an_end_is_not_taken_into_the_memory() {
    within(60, || async {
        let mut options = common::options(common::LIAR);
        options.reading.limits.message = 4 << 30;
        let mut pst = PstFile::open(common::file(b"x"), options).await.unwrap();
        let mut out = Cursor::new(Vec::new());
        let error = pst.write_item(MessageId::from_number(7), &mut out).await;
        assert_eq!(lie(error.err().unwrap()), Lie::TooMany);
        assert!(out.get_ref().len() as u64 <= my_mail_pst::MAX_ITEM_BYTES);
        read(&mut pst, 1).await.unwrap();
    });
}

/// How much may come out in all is not left to the program.
#[test]
fn more_than_may_come_out_in_all_ends_it() {
    within(30, || async {
        let with_total = |total| {
            let mut options = common::options(common::LIAR);
            options.reading.limits.total = total;
            PstFile::open(common::file(b"x"), options)
        };
        let is_total = |result: Result<(Message, String), Error>| {
            matches!(result, Err(Error::Message(MessageError::TotalReached)))
        };
        let mut pst = with_total(1_000_000).await.unwrap();
        read(&mut pst, 14).await.unwrap();
        let mut out = Cursor::new(Vec::new());
        let error = pst
            .write_message(MessageId::from_number(17), &mut out)
            .await;
        assert!(matches!(
            error,
            Err(Error::Message(MessageError::TotalReached))
        ));
        assert!(out.get_ref().len() < 1_000_000);
        // Nothing is asked for after that, not even a small one; the folders are still there.
        assert!(is_total(read(&mut pst, 14).await));
        assert_eq!(pst.contents().await.unwrap().folders.len(), 1);

        // Exactly as much as may, and one byte less: each has fifteen.
        for (total, count) in [(30, 2), (29, 1)] {
            let mut pst = with_total(total).await.unwrap();
            for _ in 0..count {
                read(&mut pst, 14).await.unwrap();
            }
            assert!(is_total(read(&mut pst, 14).await), "{total}");
        }
    });
}
