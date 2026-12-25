//! Whole files through the real program: the same comes out as from the reader alone.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;
#[path = "../../pst/tests/maker/mod.rs"]
mod maker;

use std::io::Cursor;

use common::{READER, file, options, within};
use maker::{CODINGS, Coding, File, Folder, LAYOUTS, Layout, Message, Val, props, text, ticks};
use my_mail_pst::{FolderId, ItemKind, MessageError, MessageId, Pst, Step};
use my_mail_pst_helper::{Error, PstFile};

fn mail(subject: &str) -> Message {
    Message {
        props: props([
            (0x001a, text("IPM.Note")),
            (0x0037, text(subject)),
            (0x0e06, ticks(1_393_841_520_000)),
            (0x0e07, Val::I32(1)),
            (0x0042, text("Mara Weber")),
            (0x0064, text("SMTP")),
            (0x0065, text("mara@example.com")),
            (0x1000, text("Hello Alex,\r\nthe offer is attached.\r\n")),
        ]),
        ..Message::default()
    }
}

/// One whose number is known only when all of it was read.
fn with_file(subject: &str) -> Message {
    let mut message = mail(subject);
    message.attachments = vec![maker::Attachment {
        props: props([
            (0x3705, Val::I32(1)),
            (0x3707, text("offer.bin")),
            (0x3701, Val::Bin(vec![7; 200_000])),
        ]),
        ..maker::Attachment::default()
    }];
    message
}

/// Everything in a file, read here without a process.
fn alone(bytes: &[u8]) -> Vec<(MessageId, Option<Vec<u8>>)> {
    let mut pst = Pst::open(Cursor::new(bytes), my_mail_pst::Options::default()).unwrap();
    let mut all = Vec::new();
    for folder in pst.contents().unwrap().folders {
        let mut after = None;
        loop {
            match pst.next_message(folder.id, after).unwrap() {
                Step::Message(entry) => {
                    after = Some(entry.id);
                    let mut out = Vec::new();
                    let written = pst.write_message(entry.id, &mut out);
                    all.push((entry.id, written.ok().map(|_| out)));
                }
                Step::Pause(at) => after = Some(at),
                Step::End => break,
            }
        }
    }
    all
}

async fn apart(pst: &mut PstFile) -> Vec<(MessageId, Option<Vec<u8>>)> {
    let mut all = Vec::new();
    for folder in pst.contents().await.unwrap().folders {
        let mut after = None;
        loop {
            let list = pst.list(folder.id, after).await.unwrap();
            for item in list.items {
                let mut out = Cursor::new(Vec::new());
                let message = pst.write_message(item.id, &mut out).await;
                let message = message.ok().map(|message| {
                    assert_eq!(message.size, out.get_ref().len() as u64);
                    assert_eq!(message.date, item.date);
                    assert!(message.has_made_number && message.is_read && !message.is_draft);
                    out.into_inner()
                });
                all.push((item.id, message));
            }
            after = list.next;
            if after.is_none() {
                break;
            }
        }
    }
    all
}

#[test]
fn the_same_comes_out_in_every_layout() {
    within(60, || async {
        for layout in LAYOUTS {
            for coding in CODINGS {
                let messages = (0..700).map(|index| mail(&format!("Offer {index}")));
                let messages = messages.chain([with_file("One more")]);
                let made = File::new(layout, coding).folders([
                    Folder::new(0x500, "Inbox").messages(messages),
                    Folder::new(0x501, "Leer"),
                ]);
                let bytes = made.make().bytes;
                let expected = alone(&bytes);
                assert_eq!(expected.len(), 701);
                let mut pst = PstFile::open(file(&bytes), options(READER)).await.unwrap();
                assert!(apart(&mut pst).await == expected, "{layout:?} {coding:?}");
            }
        }
    });
}

#[test]
fn a_file_with_a_password() {
    within(20, || async {
        let mut made = File::new(Layout::Unicode, Coding::Permute)
            .folders([Folder::new(0x500, "Inbox").messages([mail("Offer")])]);
        made.store.insert(0x67ff, Val::I32(crc(b"geheim")));
        let bytes = made.make().bytes;
        let mut pst = PstFile::open(file(&bytes), options(READER)).await.unwrap();
        assert!(pst.about().has_password);
        assert!(matches!(
            pst.contents().await,
            Err(Error::File(my_mail_pst::PstError::PasswordNeeded))
        ));
        // Not the end of a folder.
        let list = pst.list(FolderId::from_number(0x500 << 5 | 2), None).await;
        assert!(matches!(
            list,
            Err(Error::File(my_mail_pst::PstError::PasswordNeeded))
        ));
        let mut out = Cursor::new(Vec::new());
        let id = MessageId::from_number(4);
        assert!(matches!(
            pst.write_message(id, &mut out).await,
            Err(Error::Message(MessageError::PasswordNeeded))
        ));
        assert!(!pst.unlock("falsch").await.unwrap());
        assert!(pst.unlock("geheim").await.unwrap());
        assert_eq!(pst.contents().await.unwrap().mail(), 1);
    });
}

/// The checksum of the format, bit by bit.
fn crc(bytes: &[u8]) -> i32 {
    let sum = bytes.iter().fold(0_u32, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 * (sum & 1))
        })
    });
    i32::from_le_bytes(sum.to_le_bytes())
}

#[test]
fn many_folders_and_long_names_come_in_pieces() {
    within(60, || async {
        let name = "ordner ".repeat(140);
        let folders = (0..3000).map(|index| Folder::new(0x500 + index, &name));
        let made = File::new(Layout::Unicode, Coding::None).folders(folders);
        let bytes = made.make().bytes;
        let mut pst = PstFile::open(file(&bytes), options(READER)).await.unwrap();
        let contents = pst.contents().await.unwrap();
        let alone = Pst::open(Cursor::new(&bytes), my_mail_pst::Options::default())
            .unwrap()
            .contents()
            .unwrap();
        assert!(contents == alone && contents.folders.len() >= 3000);
    });
}

#[test]
fn what_cannot_be_written_is_said() {
    within(20, || async {
        let mut task = mail("Task");
        task.props.insert(0x001a, text("IPM.Task"));
        let made = File::new(Layout::Unicode, Coding::None)
            .folders([Folder::new(0x500, "Inbox").messages([mail("Offer"), task])]);
        let bytes = made.make().bytes;
        let mut options = options(READER);
        let size = u64::try_from(alone(&bytes)[0].1.as_ref().unwrap().len()).unwrap();
        // In all as much as for one message and a half, over all processes.
        options.reading.limits.total = size * 3 / 2;
        let mut pst = PstFile::open(file(&bytes), options.clone()).await.unwrap();
        let folder = FolderId::from_number(0x500 << 5 | 2);
        let items = pst.list(folder, None).await.unwrap().items;
        assert_eq!(items[1].kind, ItemKind::Task);
        let mut out = Cursor::new(Vec::new());
        let error = pst.write_message(items[1].id, &mut out).await;
        assert!(matches!(
            error,
            Err(Error::Message(MessageError::NotMail(ItemKind::Task)))
        ));
        pst.write_message(items[0].id, &mut out).await.unwrap();
        // A process that is ended does not start the count again.
        // The answer can be there at once: until one call was really cut off.
        let mut was_dropped = false;
        for _ in 0..1000 {
            let call = pst.write_message(items[1].id, &mut out);
            was_dropped = tokio::time::timeout(std::time::Duration::ZERO, call)
                .await
                .is_err();
            if was_dropped {
                break;
            }
        }
        assert!(was_dropped);
        let error = pst.write_message(items[0].id, &mut out).await;
        assert!(matches!(
            error,
            Err(Error::Message(MessageError::TotalReached))
        ));
        let unknown = pst
            .write_message(MessageId::from_number(0x9999), &mut out)
            .await;
        assert!(matches!(
            unknown,
            Err(Error::Message(MessageError::Damaged(_)))
        ));

        options.reading.limits.message = 100;
        options.reading.limits.total = u64::MAX;
        let mut pst = PstFile::open(file(&bytes), options).await.unwrap();
        let error = pst.write_message(items[0].id, &mut out).await;
        assert!(matches!(error, Err(Error::Message(MessageError::TooLarge))));
    });
}

#[test]
fn appointments_and_contacts_come_out_too() {
    use maker::outlook::{Repetition, contact, series, with_names};
    within(60, || async {
        let mut mara = contact("Mara", "Weber", "mara@example.com");
        // An address file has no place for the room somebody sits in.
        mara.props.insert(0x3a19, text("Room 5"));
        let mut broken = series("Broken", &Repetition::weekly());
        // Nothing says when it is.
        broken.props.retain(|id, _| *id < 0x8000);
        let made = File::new(Layout::Unicode, Coding::Permute).folders([
            Folder::new(0x500, "Calendar")
                .class("IPF.Appointment")
                .messages([series("Weekly", &Repetition::weekly()), broken]),
            Folder::new(0x501, "Contacts")
                .class("IPF.Contact")
                .messages([mara, mail("Offer")]),
        ]);
        let bytes = with_names(made).make().bytes;
        let mut alone = Pst::open(Cursor::new(&bytes), my_mail_pst::Options::default()).unwrap();
        let mut pst = PstFile::open(file(&bytes), options(READER)).await.unwrap();
        let (mut kinds, mut lost) = (Vec::new(), 0);
        for folder in pst.contents().await.unwrap().folders {
            let listed = pst.list(folder.id, None).await.unwrap();
            for item in listed.items {
                let mut expected = Vec::new();
                let told = alone.write_item(item.id, &mut expected);
                let mut out = Cursor::new(Vec::new());
                let written = pst.write_item(item.id, &mut out).await;
                match (told, written) {
                    (Ok(told), Ok(written)) => {
                        assert_eq!((written.kind, written.size), (told.kind, told.size));
                        assert_eq!((written.kind, &written.losses), (item.kind, &told.losses));
                        assert!(expected == out.into_inner());
                        kinds.push(Some(written.kind));
                        lost += written.losses.len();
                    }
                    (
                        Err(MessageError::NoItem(_)),
                        Err(Error::Message(MessageError::NoItem(kind))),
                    ) => {
                        assert_eq!(kind, ItemKind::Mail);
                        kinds.push(Some(kind));
                    }
                    (
                        Err(MessageError::Damaged(_)),
                        Err(Error::Message(MessageError::Damaged(_))),
                    ) => kinds.push(None),
                    other => panic!("{other:?}"),
                }
            }
        }
        let expected = [
            Some(ItemKind::Calendar),
            None,
            Some(ItemKind::Contact),
            Some(ItemKind::Mail),
        ];
        assert_eq!((kinds, lost), (expected.to_vec(), 1));
    });
}
