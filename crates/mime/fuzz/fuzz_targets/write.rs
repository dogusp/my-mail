//! Whatever is in a message, it is written in lines of ASCII ending in CRLF and reads back the same. Encrypted, its outside
//! holds nothing that was to be hidden, and the inside says what stands there.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_compose::Recipient;
use my_mail_mime::{
    Attached, Autocrypt, Cover, CoverOptions, FileContent, Html, MediaType, Mime, Outgoing,
    OutgoingFile, PlainText, Protected, Readers, Seed, SentTime, SubjectOutside, WriteOptions,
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

    // Encrypted for one person in Bcc: he and the subject are all that is told apart.
    let bcc = Recipient::new(next(), "b@example.com".parse().expect("an address"));
    message.bcc = vec![bcc.clone(), message.from.clone()];
    let options = CoverOptions {
        cover: Cover::Encrypted {
            subject: SubjectOutside::Hidden,
            readers: Readers::OneOfBcc(bcc.clone()),
        },
        is_international: false,
        autocrypt: Autocrypt::new(&format!("addr=a@example.com; {}", next())),
    };
    let covered = message.covered(&options).expect("covered");
    let mut inside = Vec::new();
    covered.write_payload(&mut inside).expect("written");
    let sealed = Protected::PgpEncrypted {
        data: FileContent::Bytes(
            b"-----BEGIN PGP MESSAGE-----\n\nwQED0gEB\n-----END PGP MESSAGE-----\n".to_vec(),
        ),
    };
    let mut out = Vec::new();
    covered.write(&sealed, &mut out).expect("written");
    for text in [&inside, &out] {
        assert!(text.is_ascii());
        for line in text.split_inclusive(|byte| *byte == b'\n') {
            let line = line.strip_suffix(b"\r\n").expect("CRLF");
            assert!(line.len() <= 998 && !line.contains(&b'\r'));
        }
    }
    let (inside, out) = (
        Mime::read(inside).expect("read"),
        Mime::read(out).expect("read"),
    );
    let (inside, out) = (inside.message(), out.message());
    assert_eq!(out.subject().as_str(), "[...]");
    assert_eq!(out.header("To"), None);
    assert_eq!(out.bcc().mailboxes.len(), 1);
    assert_eq!(&out.bcc().mailboxes[0].name, bcc.name());
    assert_eq!(inside.subject(), message.subject);
    assert_eq!(inside.to().mailboxes.len(), 2);
    assert_eq!(inside.bcc().mailboxes.len(), 1);
    // Date, From, Bcc, Subject, Message-ID, and the key.
    let told = 5 + usize::from(options.autocrypt.is_some());
    assert_eq!(inside.headers("HP-Outer").count(), told);
    let count = |name: &str| out.headers(name).count();
    assert_eq!(count("Autocrypt"), told - 5);
    assert_eq!(inside.parameter("hp"), Some("cipher"));
});
