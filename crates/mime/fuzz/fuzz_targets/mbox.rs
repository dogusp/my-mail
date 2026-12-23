//! Any mbox file is read to its end, and written again it holds the same messages.
#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use my_mail_mime::{MboxReader, MboxWriter};
use my_mail_model::Timestamp;

/// The messages of a file, with LF for CRLF.
fn read(file: &[u8]) -> Vec<Vec<u8>> {
    let mut reader = MboxReader::new(Cursor::new(file)).expect("a position");
    let mut all = Vec::new();
    loop {
        let mut out = Vec::new();
        match reader.read_message(&mut out) {
            Ok(Some(_)) => all.push(out),
            _ => return all,
        }
    }
}

fuzz_target!(|file: &[u8]| {
    let messages = read(file);
    assert!(messages.iter().map(Vec::len).sum::<usize>() <= file.len());
    // A header alone gets the empty line at its end.
    let has_header =
        |message: &Vec<u8>| message.starts_with(b"\n") || message.windows(2).any(|w| w == b"\n\n");
    // A length is a claim about the bytes of this file.
    let has_length = file
        .to_ascii_lowercase()
        .windows(14)
        .any(|w| w == b"content-length");
    if !messages.iter().all(has_header) || has_length || file.contains(&b'\r') {
        return;
    }
    let mut writer = MboxWriter::new(Vec::new());
    for message in &messages {
        let date = Timestamp::from_unix_millis(0);
        writer
            .write_message(None, date, &mut message.as_slice())
            .expect("written");
    }
    let again = read(&writer.finish().expect("flushed"));
    assert_eq!(again.len(), messages.len());
    for (before, mut after) in messages.into_iter().zip(again) {
        // A last line without its end gets one.
        if !before.is_empty() && !before.ends_with(b"\n") {
            assert_eq!(after.pop(), Some(b'\n'));
        }
        assert_eq!(after, before);
    }
});
