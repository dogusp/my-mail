//! Any bytes are read without a panic, and every part is a piece of them: nothing is lost or made up.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_mime::{Block, Mime, Part, Protection, decode_header_text};

fuzz_target!(|bytes: &[u8]| {
    let _ = decode_header_text(bytes);
    let Ok(mime) = Mime::read(bytes.to_vec()) else {
        return;
    };
    for part in mime.parts() {
        assert_eq!([part.raw_header(), part.raw_body()].concat(), part.raw());
        if let Some(path) = part.path() {
            assert_eq!(mime.part(path).map(|part| part.raw()), Some(part.raw()));
        }
        assert_eq!(part.decode().len() as u64, part.decoded_len());
        let _ = (
            part.text(),
            part.file_name(),
            part.content_id(),
            part.protection(),
        );
        let around = part.raw().as_ptr_range();
        for child in part.children() {
            let inside = child.raw().as_ptr_range();
            assert!(around.start <= inside.start && inside.end <= around.end);
        }
        let Some(message) = part.message() else {
            continue;
        };
        let _ = message.content();
    }
    for part in mime.parts() {
        check_protection(&part);
    }
    let message = mime.message();
    let content = message.content();
    check_content(&mime);
    assert!(
        content
            .files
            .iter()
            .all(|file| mime.part(&file.path).is_some())
    );
    for text in [message.subject().as_str()]
        .into_iter()
        .chain(content.files.iter().map(|f| f.name.as_str()))
    {
        assert!(!text.contains(char::is_control));
    }
    let _ = (
        message.from(),
        message.sender(),
        message.reply_to(),
        message.to(),
        message.cc(),
    );
    let _ = (
        message.bcc(),
        message.list_post(),
        message.date(),
        message.received_at(),
    );
    let _ = (
        message.message_id(),
        message.in_reply_to(),
        message.references(),
    );
    let _ = (message.importance(), message.protection());
    let _ = message.authentication_results().count();
    assert!(content.meetings().all(|part| !part.method().is_empty()));
    let _ = content.meetings().map(|part| part.text()).count();
    assert_eq!(mime.into_bytes(), bytes);
});

/// Protected is only what is built as it should be, and a signature covers exactly what is read of it.
fn check_protection(part: &Part<'_>) {
    let Some(protection) = part.protection() else {
        return;
    };
    assert!(!part.is_damaged() && !part.is_cut());
    assert!(
        part.children()
            .all(|child| !child.is_damaged() && !child.is_cut())
    );
    let Protection::Signed {
        signed, signature, ..
    } = protection
    else {
        return;
    };
    let children = part
        .children()
        .map(|child| child.raw().as_ptr_range())
        .collect::<Vec<_>>();
    assert_eq!(
        children,
        [signed.raw().as_ptr_range(), signature.raw().as_ptr_range()]
    );
    // Alone between two lines with the boundary.
    let boundary = part
        .parameter("boundary")
        .expect("a multipart has one")
        .trim_end();
    let body = part.raw_body();
    let start = signed.raw().as_ptr() as usize - body.as_ptr() as usize;
    let line = body[..start].trim_ascii_end();
    assert!(line.ends_with(format!("--{boundary}").as_bytes()));
    let after = body[start + signed.raw().len()..].trim_ascii_start();
    assert!(after.starts_with(format!("--{boundary}").as_bytes()));
    let inside = signed.read().expect("the first layer");
    assert_eq!(inside.bytes(), signed.raw());
    assert_eq!(inside.message().root().raw(), signed.raw());
    let _ = inside.message().content();
}

/// The text and the files of a message are none of a protected part, and every part is somewhere.
fn check_content(mime: &Mime) {
    let message = mime.message();
    let content = message.content();
    for block in &content.blocks {
        let Block::Protected(path) = block else {
            continue;
        };
        let path = path.path().map_or(&[][..], |path| path.numbers());
        assert!(
            content
                .files
                .iter()
                .all(|file| !file.path.numbers().starts_with(path))
        );
    }
    if message
        .protection()
        .is_some_and(|own| matches!(own, Protection::Signed { .. }))
    {
        assert!(matches!(content.blocks.as_slice(), [Block::Protected(_)]));
    }
}
