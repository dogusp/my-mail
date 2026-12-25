//! What the targets share: reading all of a file, and the small file they change.

#![allow(dead_code)]

use std::io::Cursor;

use my_mail_ical::{Calendar, Contact};
use my_mail_mime::Mime;
use my_mail_pst::{ItemKind, Options, Pst, PstError, Step};

use crate::maker::outlook::{
    ADDRESS, APPOINTMENT, BERLIN, Change, Repetition, contact, day, exception, item_id, list,
    named, one_off, series, with_names, wrapped, zone, zone_rule,
};
use crate::maker::{Attachment, Coding, File, Folder, Layout, Message, Val, props, text, ticks};

/// Reads everything. As many messages are named as were counted, and what comes out is a message.
pub fn read_all(bytes: Vec<u8>) {
    let Ok(mut pst) = Pst::open(Cursor::new(bytes), Options::default()) else {
        return;
    };
    let Ok(contents) = pst.contents() else {
        return;
    };
    for folder in &contents.folders {
        let _ = contents.path(folder.id);
        let mut after = None;
        let mut count = 0;
        loop {
            let entry = match pst.next_message(folder.id, after) {
                Ok(Step::Message(entry)) => entry,
                Ok(Step::Pause(place)) => {
                    assert!(after.is_none_or(|after| after < place));
                    after = Some(place);
                    continue;
                }
                Ok(Step::End) => break,
                Err(PstError::TooMuchWork) => return,
                Err(error) => panic!("{error:?}"),
            };
            assert!(after.is_none_or(|after| after < entry.id));
            after = Some(entry.id);
            count += 1;
            let mut out = Vec::new();
            if let Ok(told) = pst.write_message(entry.id, &mut out) {
                assert_eq!(told.size, out.len() as u64);
                let mime = Mime::read(out).expect("a message");
                assert!(mime.message().header("MIME-Version").is_some());
            }
            let mut out = Vec::new();
            if let Ok(told) = pst.write_item(entry.id, &mut out) {
                assert_eq!(told.size, out.len() as u64);
                if told.kind == ItemKind::Calendar {
                    let calendar = Calendar::read(&out).expect("a calendar");
                    assert_eq!((calendar.series.len(), calendar.left_out()), (1, 0));
                } else {
                    assert_eq!(Contact::read_all(&out).expect("a card").len(), 1);
                }
            }
        }
        assert!(!contents.is_complete || count == folder.items);
    }
}

fn message(subject: &str) -> Message {
    Message {
        props: props([
            (0x001a, text("IPM.Note")),
            (0x0037, text(subject)),
            (0x0039, ticks(1_393_841_520_000)),
            (0x0e07, Val::I32(0x11)),
            (0x0042, text("Mara")),
            (0x0065, text("mara@example.com")),
            (0x1000, text("Hello")),
            (0x1013, Val::Bin(b"<p>Hello<img src=cid:a@b>".to_vec())),
        ]),
        recipients: vec![props([
            (0x0c15, Val::I32(1)),
            (0x3001, text("Alex")),
            (0x3003, text("alex@example.org")),
        ])],
        ..Message::default()
    }
}

/// A small file with one of everything.
pub fn small(layout: Layout) -> File {
    let file = Attachment {
        props: props([
            (0x3705, Val::I32(1)),
            (0x3707, text("a.png")),
            (0x3712, text("a@b")),
            (0x3701, Val::Fill(9000)),
        ]),
        ..Attachment::default()
    };
    let inner = Attachment {
        props: props([(0x3705, Val::I32(5)), (0x3001, text("Inner"))]),
        message: Some(Box::new(message("Inner"))),
        is_missing: false,
    };
    let mut first = message("First");
    first.attachments = vec![file, inner];
    let mut signed = message("Signed");
    signed
        .props
        .insert(0x001a, text("IPM.Note.SMIME.MultipartSigned"));
    signed.attachments = vec![Attachment {
        props: props([
            (0x3705, Val::I32(1)),
            (
                0x3701,
                Val::Bin(
                    b"Content-Type: multipart/signed; boundary=a\r\n\r\n--a\r\n\r\nb\r\n--a--\r\n"
                        .to_vec(),
                ),
            ),
        ]),
        ..Attachment::default()
    }];
    let mut made = File::new(layout, Coding::None).folders([Folder::new(0x500, "Inbox")
        .messages([first, signed])
        .folders([Folder::new(0x501, "Calendar")
            .class("IPF.Appointment")
            .messages(items())])]);
    made = with_names(made);
    made.page_entries = 5;
    made
}

/// Every Monday, but for one that is left out and one that is different.
fn weekly() -> Repetition {
    let mut weekly = Repetition::weekly();
    weekly.deleted = vec![day(7)];
    weekly.changes = vec![Change {
        start: day(15) + 600,
        end: day(15) + 660,
        original: day(14) + 600,
        subject: Some("Other"),
        has_body: true,
        ..Change::default()
    }];
    weekly
}

/// Whole values for [`with_packed`], each with the number that says which it is.
pub fn packed() -> Vec<(u8, Vec<u8>)> {
    let mut members = [1, 0, 0, 1, 0, 0, 0].map(u32::to_le_bytes).concat();
    for bytes in [
        wrapped(0xc3, &item_id(3)),
        one_off("Mara", "mara@example.com"),
        Vec::new(),
    ] {
        members.extend(
            u32::try_from(bytes.len())
                .expect("a small one")
                .to_le_bytes(),
        );
        members.extend(bytes);
    }
    let all = [
        weekly().pack(),
        zone_rule(BERLIN),
        zone("W. Europe Standard Time", BERLIN),
        Val::Bin(members),
    ];
    let bytes = all.into_iter().filter_map(|value| match value {
        Val::Bin(bytes) => Some(bytes),
        _ => None,
    });
    (0..).zip(bytes).collect()
}

/// A series with a time that is different, a contact, and a list with it.
fn items() -> Vec<Message> {
    let weekly = weekly();
    let mut series = series("Weekly", &weekly);
    let start = named(APPOINTMENT, 0x820d);
    let own = props([
        (start, crate::maker::outlook::at(day(15) + 540)),
        (0x1000, text("Its own")),
    ]);
    series.attachments = vec![exception(own, Vec::new(), Vec::new())];
    let members = vec![(
        wrapped(0xc3, &item_id(3)),
        one_off("Mara", "mara@example.com"),
    )];
    vec![
        series,
        contact("Mara", "Weber", "mara@example.com"),
        list("Hall", members),
    ]
}

/// A file with one item that has these bytes: what a series repeats by, how its clocks go, or who is in a list.
pub fn with_packed(which: u8, bytes: Vec<u8>) -> Vec<u8> {
    let mut item = series("Weekly", &Repetition::weekly());
    let own = |name| named(APPOINTMENT, name);
    match which % 4 {
        0 => item.props.insert(own(0x8216), Val::Bin(bytes)),
        1 => {
            item.props.remove(&own(0x8260));
            item.props.remove(&own(0x825e));
            item.props.insert(own(0x8233), Val::Bin(bytes))
        }
        2 => {
            item.props.insert(own(0x8233), zone_rule(BERLIN));
            item.props.insert(own(0x8260), Val::Bin(bytes))
        }
        _ => {
            item = list("Hall", Vec::new());
            item.props.insert(named(ADDRESS, 0x8064), Val::Bin(bytes))
        }
    };
    let folder = Folder::new(0x500, "Things").messages([item]);
    with_names(File::new(Layout::Unicode, Coding::None).folders([folder]))
        .make()
        .bytes
}

/// A file with one message that has this packed rich text.
pub fn with_rich_text(packed: Vec<u8>) -> Vec<u8> {
    let mut own = message("Rich");
    own.props.remove(&0x1000);
    own.props.remove(&0x1013);
    own.props.insert(0x1009, Val::Bin(packed));
    let folder = Folder::new(0x500, "Inbox").messages([own]);
    File::new(Layout::Unicode, Coding::None)
        .folders([folder])
        .make()
        .bytes
}
