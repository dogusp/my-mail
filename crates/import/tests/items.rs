//! Calendars and contacts beside mail, or alone.
#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::fs;

use common::{look, now, open, options, put, title};
use my_mail_import::items::ItemKind;
use my_mail_import::{OpenError, ReadError, Record, Source, What};

fn event(uid: u32, title: &str) -> String {
    format!(
        "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20250303T100000Z\r\nDTEND:20250303T110000Z\r\nSUMMARY:{title}\r\nEND:VEVENT\r\n"
    )
}

fn calendar(inside: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//t\r\n{inside}END:VCALENDAR\r\n")
}

fn card(name: &str) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:{name}\r\nN:{name};;;;\r\nEND:VCARD\r\n")
}

const MAIL: &str = "From mara@example.com Mon Mar  3 10:12:00 2014\nSubject: one\n\ntext\n";

#[tokio::test]
async fn a_takeout_has_all_three() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    put(root, "Mail/All.mbox", MAIL);
    let task = "BEGIN:VTODO\r\nUID:9\r\nSUMMARY:Paint\r\nEND:VTODO\r\n";
    let events = format!("{}{}{task}", event(1, "Regatta"), event(2, "Dinner"));
    put(root, "Calendar/Club.ics", calendar(&events));
    put(root, "Calendar/Empty.ics", calendar(""));
    // Everybody is in one of the groups again.
    put(root, "Contacts/All/All.vcf", card("Ann") + &card("Ben"));
    put(root, "Contacts/Crew/Crew.vcf", card("Ann"));
    put(root, "Contacts/Ann.jpg", "a picture");
    put(root, "Calendar/broken.ics", "nothing");
    let mut source = open(&[root]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.entries.len(), 1);
    let own = |name: &str, kind, count| (name.to_owned(), kind, count);
    let shelves = [
        own("Club", ItemKind::Calendar, 2),
        own("Empty", ItemKind::Calendar, 0),
        own("All", ItemKind::Contacts, 1),
        own("Crew", ItemKind::Contacts, 1),
    ];
    assert_eq!(seen.shelves(), shelves);
    let mut left_out = seen.left_out();
    left_out.sort_by_key(|own| own.2.clone());
    assert_eq!(
        left_out,
        [
            (What::Files, Some(1), "Ann.jpg".to_owned()),
            (What::Tasks, Some(1), "Club".to_owned()),
            (What::Files, Some(1), "broken.ics".to_owned()),
        ]
    );

    let names = ["Regatta", "Dinner", "Ben", "Ann"];
    for (item, name) in seen.items.iter().zip(names) {
        assert_eq!(title(&mut source, *item).await, name);
    }
    // After a restart, wherever it lies by now.
    let record = serde_json::to_string(&seen.record).unwrap();
    let record: Record = serde_json::from_str(&record).unwrap();
    let mut again = Source::resume(record.clone(), options()).await.unwrap();
    // A file that came later changes no number.
    put(root, "Calendar/A.ics", calendar(&event(7, "Later")));
    for (item, name) in seen.items.iter().zip(names).rev() {
        assert_eq!(title(&mut again, *item).await, name);
    }
    for (shelf, at) in [(0, 2), (1, 0), (0, u64::MAX)] {
        let error = again.read_item(shelf, at, &now()).await;
        assert!(matches!(error, Err(ReadError::Damaged)), "{shelf} {at}");
    }
    let error = again.read_item(9, 0, &now()).await;
    assert!(matches!(error, Err(ReadError::Source(OpenError::Changed))));

    put(root, "Calendar/Club.ics", calendar(&event(1, "Regatta")));
    let error = Source::resume(record.clone(), options()).await;
    assert!(matches!(error, Err(OpenError::Changed)));
    let (shelf, at) = seen.items[0];
    let error = again.read_item(shelf, at, &now()).await;
    assert!(matches!(error, Err(ReadError::Source(OpenError::Changed))));
    fs::remove_file(root.join("Calendar/Club.ics")).unwrap();
    let error = Source::resume(record, options()).await;
    assert!(matches!(error, Err(OpenError::Missing)));
}

#[tokio::test]
async fn files_that_are_only_calendars_and_contacts() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    let one = put(root, "club.ics", calendar(&event(1, "Regatta")));
    // Named by somebody who did not know what it is, and in two bytes for a letter.
    let wide = format!("\u{feff}{}", card("Ann"));
    let wide: Vec<u8> = wide.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let two = put(root, "people.txt", wide);
    // What stands before the first contact hides it, but its name says enough.
    let three = put(root, "more.vcf", format!("hello\r\n{}", card("Ben")));
    let mut source = open(&[&one, &two, &three]).await;
    let seen = look(&mut source).await;
    assert!(seen.entries.is_empty() && seen.left_out().is_empty());
    let names = ["Regatta", "Ann", "Ben"];
    assert_eq!(seen.items.len(), names.len());
    let mut source = Source::resume(seen.record.clone(), options())
        .await
        .unwrap();
    for (item, name) in seen.items.iter().zip(names) {
        assert_eq!(title(&mut source, *item).await, name);
    }
    let nothing = put(root, "nothing.ics", "nothing at all");
    let error = Source::open(vec![nothing], options()).await;
    assert!(matches!(error, Err(OpenError::Unknown)));
}

/// More files than a program may have open are read, each when it is its turn, and only as it was.
#[tokio::test]
async fn many_files_of_contacts() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    for at in 0..1500 {
        put(root, &format!("{at:04}.vcf"), card(&format!("Person {at}")));
    }
    let mut source = open(&[root]).await;
    let seen = look(&mut source).await;
    assert_eq!(seen.items.len(), 1500);
    assert_eq!(seen.left_out(), []);
    for at in [0, 1499, 3, 3] {
        assert_eq!(
            title(&mut source, seen.items[at]).await,
            format!("Person {at}")
        );
    }
    put(root, "0005.vcf", card("Somebody else"));
    let (shelf, at) = seen.items[5];
    let error = source.read_item(shelf, at, &now()).await;
    assert!(matches!(error, Err(ReadError::Source(OpenError::Changed))));
    fs::remove_file(root.join("0006.vcf")).unwrap();
    let (shelf, at) = seen.items[6];
    let error = source.read_item(shelf, at, &now()).await;
    assert!(matches!(error, Err(ReadError::Source(OpenError::Missing))));
}
