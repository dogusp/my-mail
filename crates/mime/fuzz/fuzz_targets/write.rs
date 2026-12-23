//! Whatever is in a message, it is written in lines of ASCII ending in CRLF and reads back the same.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_compose::Recipient;
use my_mail_mime::{
    Attached, FileContent, Html, MediaType, Mime, Outgoing, OutgoingFile, PlainText, Seed,
    SentTime, WriteOptions,
};
use my_mail_model::{SafeFileName, Subject, Timestamp};

fuzz_target!(|text: &str| {
    // The fields, one after the other.
    let mut fields = text.split('\u{1}').chain(std::iter::repeat(""));
    let mut next = || fields.next().unwrap_or_default();
    let address = "a@example.com".parse().expect("an address");
    let time = SentTime::new(Timestamp::from_unix_millis(0), 0);
    let mut message = Outgoing::new(
        Recipient::new(next(), address),
        time,
        Seed::from_bytes([7; 32]),
    );
    message.to = vec![message.from.clone(); 2];
    message.subject = Subject::new(next());
    message.text = PlainText(next().to_owned());
    message.html = Some(Html(next().to_owned()));
    let name = SafeFileName::new(next());
    let content = next().as_bytes().to_vec();
    message.files = vec![OutgoingFile {
        media_type: MediaType::of_file_name(name.as_str()),
        name,
        content_id: None,
        content: Attached::File(FileContent::Bytes(content.clone())),
    }];
    let mut out = Vec::new();
    message
        .write(&WriteOptions::default(), &mut out)
        .expect("written");
    assert!(out.is_ascii());
    for line in out.split_inclusive(|byte| *byte == b'\n') {
        let line = line.strip_suffix(b"\r\n").expect("CRLF");
        assert!(line.len() <= 998 && !line.contains(&b'\r'));
    }
    let mime = Mime::read(out).expect("a message");
    assert!(mime.parts().all(|part| !part.is_damaged()));
    let read = mime.message();
    assert_eq!(read.subject(), message.subject);
    assert_eq!(read.to().mailboxes.len(), 2);
    assert_eq!(&read.to().mailboxes[1].name, message.from.name());
    let file = read.content().files.remove(0);
    assert_eq!(file.name, message.files[0].name);
    assert_eq!(
        mime.part(&file.path).map(|part| part.decode()),
        Some(content)
    );
});
