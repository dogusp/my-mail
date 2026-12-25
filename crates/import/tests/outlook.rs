//! Outlook files through the same door, with the real program behind it.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;
#[path = "../../pst/tests/maker/mod.rs"]
mod maker;

use std::fs::File as DiskFile;
use std::io::Write as _;

use common::{DAY, everything, look, now, open, options, put, read, title};
use maker::outlook::{appointment, contact, with_names};
use maker::{Coding, File, Folder, Layout, Message, Val, props, text, ticks};
use my_mail_import::items::ItemKind;
use my_mail_import::{Kind, OpenError, Options, ReadError, Record, Source, Step, What, Why};
use my_mail_model::Timestamp;

fn mail(subject: &str, class: &str) -> Message {
    Message {
        props: props([
            (0x001a, text(class)),
            (0x0037, text(subject)),
            (0x0e06, ticks(DAY)),
            (0x0e07, Val::I32(1)),
            (0x0e08, Val::I32(1234)),
            (0x0042, text("Mara Weber")),
            (0x0064, text("SMTP")),
            (0x0065, text("mara@example.com")),
            (0x1000, text("Hello Alex,\r\nthe offer is attached.\r\n")),
        ]),
        ..Message::default()
    }
}

fn note(subject: &str) -> Message {
    mail(subject, "IPM.Note")
}

fn made() -> Vec<u8> {
    let mut inbox = Folder::new(0x500, "Inbox").messages((0..700).map(|_| note("Offer")));
    inbox = inbox.messages([mail("Task", "IPM.Task"), note("Last")]);
    inbox.folders = vec![Folder::new(0x501, "Rome").messages([note("One")])];
    let mut calendar = Folder::new(0x502, "Calendar")
        .class("IPF.Appointment")
        .messages([mail("Meeting", "IPM.Appointment")]);
    calendar.folders = vec![Folder::new(0x503, "Mail about it").messages([note("Two")])];
    let contacts = Folder::new(0x504, "Contacts").class("IPF.Contact");
    let twin = Folder::new(0x505, "INBOX");
    File::new(Layout::Unicode, Coding::Permute)
        .folders([inbox, calendar, contacts, twin])
        .make()
        .bytes
}

#[tokio::test]
async fn it_is_a_source_like_any_other() {
    let folder = tempfile::tempdir().unwrap();
    let path = put(folder.path(), "old-mail.pst", made());
    let before = everything(folder.path());
    let mut source = open(&[&path]).await;
    assert_eq!(source.kind(), Kind::Outlook);
    assert!(!source.has_password());
    let seen = look(&mut source).await;
    let folders = seen.folders();
    let count = |name: &str| {
        let folder = folders.iter().find(|(own, _)| own == name);
        folder.unwrap_or_else(|| panic!("{folders:?}")).1
    };
    assert_eq!(count("Inbox"), 701);
    assert_eq!(count("Inbox|Rome"), 1);
    // A calendar is there only for the mail below it.
    assert_eq!(count("Calendar"), 0);
    assert_eq!(count("Calendar|Mail about it"), 1);
    assert_eq!(count("INBOX (2)"), 0);
    assert!(!folders.iter().any(|(name, _)| name.contains("Contacts")));
    assert_eq!(seen.left_out(), [(What::Tasks, Some(1), String::new())]);
    assert!(seen.done == seen.of && seen.of == 705);

    let shelves = [
        ("Calendar".to_owned(), ItemKind::Calendar, 1),
        ("Contacts".to_owned(), ItemKind::Contacts, 0),
    ];
    assert_eq!(seen.shelves(), shelves);

    let sum = seen.overview.sum_of(|_| true);
    assert_eq!((sum.messages, sum.bytes), (703, 703 * 1234));
    assert_eq!(sum.first, Some(Timestamp::from_unix_millis(DAY)));
    let first = read(&mut source, &seen.entries[0]).await;
    assert!(first.0.number.is_some() && first.0.state.is_read);
    assert_eq!(first.0.date.unix_millis(), DAY);
    assert!(first.2.windows(14).any(|bytes| bytes == b"Subject: Offer"));

    // After a restart.
    let record = seen.record.clone();
    let record = serde_json::to_string(&record).unwrap();
    let record = serde_json::from_str::<Record>(&record).unwrap();
    drop(source);
    let mut source = Source::resume(record.clone(), options()).await.unwrap();
    assert_eq!(read(&mut source, &seen.entries[0]).await, first);
    assert_eq!(everything(folder.path()), before);

    // An item that is not mail, one that is not there, and a place to write that is none.
    let out = tempfile::tempfile().unwrap();
    let mut key = seen.entries[0].key;
    key.at = u64::MAX;
    let error = source.read(key, &out).await;
    assert!(matches!(error, Err(ReadError::Damaged)));
    key.at = 0x9999;
    let error = source.read(key, &out).await;
    assert!(matches!(error, Err(ReadError::Damaged)));
    let full = DiskFile::open(&path).unwrap();
    let error = source.read(seen.entries[0].key, &full).await;
    assert!(matches!(error, Err(ReadError::Output(_))));

    // Touched, in the time between two runs.
    let mut file = DiskFile::options().append(true).open(&path).unwrap();
    let was = file.metadata().unwrap().modified().unwrap();
    file.set_modified(std::time::UNIX_EPOCH).unwrap();
    let error = Source::resume(record.clone(), options()).await.unwrap_err();
    assert!(matches!(error, OpenError::Changed));
    file.set_modified(was).unwrap();
    Source::resume(record.clone(), options()).await.unwrap();

    // Outlook wrote into it meanwhile.
    file.write_all(b"more").unwrap();
    let error = source.read(seen.entries[1].key, &out).await;
    assert!(matches!(error, Err(ReadError::Source(OpenError::Changed))));
    let error = Source::resume(record, options()).await.unwrap_err();
    assert!(matches!(error, OpenError::Changed));
}

#[tokio::test]
async fn appointments_and_contacts_come_out_of_it_too() {
    let folder = tempfile::tempdir().unwrap();
    let calendar = Folder::new(0x502, "Calendar")
        .class("IPF.Appointment")
        .messages([appointment("Regatta"), mail("Task", "IPM.Task")]);
    let contacts = Folder::new(0x504, "Contacts")
        .class("IPF.Contact")
        .messages([contact("Mara", "Weber", "mara@example.com")]);
    let inbox = Folder::new(0x500, "Inbox").messages([appointment("Lost here")]);
    let file = File::new(Layout::Unicode, Coding::Permute).folders([calendar, contacts, inbox]);
    let path = put(folder.path(), "old.pst", with_names(file).make().bytes);
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    assert_eq!(
        seen.shelves(),
        [
            ("Calendar".to_owned(), ItemKind::Calendar, 1),
            ("Contacts".to_owned(), ItemKind::Contacts, 1),
        ]
    );
    // What lies in a folder of another kind is named.
    let left_out = seen.left_out();
    assert!(left_out.contains(&(What::Tasks, Some(1), String::new())));
    assert!(left_out.contains(&(What::Calendar, Some(1), String::new())));
    let names = ["Regatta", "Mara Weber"];
    for (item, name) in seen.items.iter().zip(names) {
        assert_eq!(title(&mut source, *item).await, name);
    }
    drop(source);
    let mut source = Source::resume(seen.record.clone(), options())
        .await
        .unwrap();
    assert_eq!(title(&mut source, seen.items[1]).await, "Mara Weber");
    let error = source.read_item(0, u64::MAX, &now()).await;
    assert!(matches!(error, Err(ReadError::Damaged)));
    // Somebody wrote into it.
    DiskFile::options()
        .append(true)
        .open(&path)
        .unwrap()
        .write_all(b"more")
        .unwrap();
    let (shelf, at) = seen.items[0];
    let error = source.read_item(shelf, at, &now()).await;
    assert!(matches!(error, Err(ReadError::Source(OpenError::Changed))));
}

#[tokio::test]
async fn a_message_without_a_date_and_with_losses() {
    let folder = tempfile::tempdir().unwrap();
    let mut undated = note("Undated");
    undated.props.remove(&0x0e06);
    // Larger than the file it is in.
    undated.props.insert(0x0e08, Val::I32(i32::MAX));
    undated.props.remove(&0x0065);
    undated.props.remove(&0x0064);
    let made = File::new(Layout::Unicode, Coding::None)
        .folders([Folder::new(0x500, "Inbox").messages([undated])]);
    let path = put(folder.path(), "a.pst", made.make().bytes);
    let mut source = open(&[&path]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.entries[0].date, None);
    assert_eq!(
        seen.entries[0].size,
        std::fs::metadata(&path).unwrap().len()
    );
    let (message, losses, _) = read(&mut source, &seen.entries[0]).await;
    let changed = std::fs::metadata(&path).unwrap().modified().unwrap();
    assert_eq!(message.date, Timestamp::from(changed));
    let losses = losses.iter().map(|loss| loss.what).collect::<Vec<_>>();
    assert!(losses.contains(&Why::Date), "{losses:?}");
    assert!(
        losses.iter().any(|what| matches!(what, Why::Outlook(_))),
        "{losses:?}"
    );
}

#[tokio::test]
async fn a_password_is_asked_for() {
    let folder = tempfile::tempdir().unwrap();
    let mut made = File::new(Layout::Unicode, Coding::None)
        .folders([Folder::new(0x500, "Inbox").messages([note("One")])]);
    // The checksum of "geheim" as the format has it.
    let sum = b"geheim".iter().fold(0_u32, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 * (sum & 1))
        })
    });
    let sum = i32::from_le_bytes(sum.to_le_bytes());
    made.store.insert(0x67ff, Val::I32(sum));
    let path = put(folder.path(), "a.pst", made.make().bytes);
    let mut source = open(&[&path]).await;
    assert!(source.has_password());
    let error = source.look().next().await.err().unwrap();
    assert!(matches!(error, OpenError::PasswordNeeded));
    assert!(!source.unlock("falsch").await.unwrap());
    assert!(source.unlock("geheim").await.unwrap());
    let seen = look(&mut source).await;
    assert_eq!(seen.entries.len(), 1);
    let record = seen.record.clone();
    let mut source = Source::resume(record, options()).await.unwrap();
    let out = tempfile::tempfile().unwrap();
    let error = source.read(seen.entries[0].key, &out).await;
    assert!(matches!(
        error,
        Err(ReadError::Source(OpenError::PasswordNeeded))
    ));
    source.unlock("geheim").await.unwrap();
    read(&mut source, &seen.entries[0]).await;
}

#[tokio::test]
async fn what_cannot_be_opened() {
    let folder = tempfile::tempdir().unwrap();
    let file = || {
        File::new(Layout::Unicode, Coding::None)
            .folders([Folder::new(0x500, "Inbox").messages([note("One")])])
    };
    let mut copy = file();
    copy.client = *b"SO";
    let copy = put(folder.path(), "a.ost", copy.make().bytes);
    let error = Source::open(vec![copy], options()).await.unwrap_err();
    assert!(matches!(error, OpenError::WorkingCopy));
    let mut protected = file();
    protected.version = Some(37);
    let protected = put(folder.path(), "b.pst", protected.make().bytes);
    let error = Source::open(vec![protected], options()).await.unwrap_err();
    assert!(matches!(error, OpenError::Protected), "{error:?}");
    let sound = put(folder.path(), "c.pst", file().make().bytes);
    let both = vec![sound.clone(), sound.clone()];
    let error = Source::open(both, options()).await.unwrap_err();
    assert!(matches!(error, OpenError::OnlyAlone));
    // The package has no second program.
    let error = Source::open(vec![sound.clone()], Options::default()).await;
    assert!(matches!(error, Err(OpenError::NotHere(_))));
    let options = Options {
        message: 100,
        ..options()
    };
    let mut source = Source::open(vec![sound], options).await.unwrap();
    let seen = look(&mut source).await;
    let out = tempfile::tempfile().unwrap();
    let error = source.read(seen.entries[0].key, &out).await;
    assert!(matches!(error, Err(ReadError::TooLarge)));
}

#[tokio::test]
async fn a_program_that_gives_less_than_there_is() {
    let folder = tempfile::tempdir().unwrap();
    for script in ["!BDN early", "!BDN dies"] {
        let path = put(folder.path(), "a.pst", script);
        let options = Options {
            program: Some(env!("CARGO_BIN_EXE_import-test-liar").into()),
            ..options()
        };
        let mut source = Source::open(vec![path], options).await.unwrap();
        let seen = look(&mut source).await;
        assert_eq!(seen.entries.len(), 2);
        assert_eq!(seen.left_out(), [(What::Rest, Some(98), String::new())]);
        // The second one comes only in a new process, after a longer beginning of the old one.
        for entry in &seen.entries {
            let (_, _, bytes) = read(&mut source, entry).await;
            assert_eq!(bytes, b"Subject: x\r\n\r\ntext");
        }
    }
}

#[tokio::test]
async fn a_file_that_is_written_during_the_look() {
    let folder = tempfile::tempdir().unwrap();
    let path = put(folder.path(), "a.pst", made());
    let mut source = open(&[&path]).await;
    let mut going = source.look();
    assert!(matches!(going.next().await, Ok(Step::Found(_))));
    let mut file = DiskFile::options().append(true).open(&path).unwrap();
    file.write_all(b"more").unwrap();
    let error = loop {
        match going.next().await {
            Ok(Step::Found(_)) => {}
            Ok(Step::End(_)) => panic!("nobody noticed"),
            Err(error) => break error,
        }
    };
    assert!(matches!(error, OpenError::Changed));
    assert!(matches!(going.next().await, Err(OpenError::Over)));
}
