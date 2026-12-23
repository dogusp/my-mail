//! What the targets share: reading all of a file, and the small file they change.

#![allow(dead_code)]

use std::io::Cursor;

use my_mail_mime::Mime;
use my_mail_pst::{Options, Pst, PstError, Step};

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
        .folders([Folder::new(0x501, "Calendar").class("IPF.Appointment")])]);
    made.page_entries = 5;
    made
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
