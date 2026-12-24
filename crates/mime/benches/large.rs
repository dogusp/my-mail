//! Reading and writing a message with a file of 50 MB, and messages built to take long.
//!
//! `cargo bench -p my-mail-mime --bench large`, on Linux: it reads the memory from `/proc`.

#![expect(clippy::expect_used, reason = "a benchmark, not library code")]

use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write as _};
use std::time::Instant;

use my_mail_compose::Recipient;
use my_mail_mime::{
    Attached, FileContent, Html, MAX_PARTS, MboxReader, MboxWriter, MediaType, Mime, Outgoing,
    OutgoingFile, PlainText, Seed, SentTime, WriteOptions,
};
use my_mail_model::{SafeFileName, Timestamp};

const SIZE: usize = 50_000_000;

/// The most memory the process has had, in MB.
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let number = line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
    number.unwrap_or_default() / 1024
}

fn measure<T>(name: &str, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = work();
    let mut out = io::stdout();
    let took = start.elapsed().as_secs_f64() * 1000.0;
    writeln!(out, "{name:<52}{took:>9.1} ms   peak {:>4} MB", peak()).expect("a terminal");
    result
}

fn main() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("large.bin");
    let mut bytes = Vec::with_capacity(SIZE);
    let mut state = 1_u32;
    while bytes.len() < SIZE {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        bytes.extend(state.to_le_bytes());
    }
    std::fs::write(&path, &bytes).expect("a file");
    drop(bytes);

    let address = "mara@example.com".parse().expect("an address");
    let time = SentTime::new(Timestamp::from_unix_millis(0), 0);
    let mut message = Outgoing::new(
        Recipient::new("Mara", address),
        time,
        Seed::from_bytes([1; 32]),
    );
    message.text = PlainText("Hello".to_owned());
    message.html = Some(Html("<p>Hello</p>".to_owned()));
    message.files = vec![OutgoingFile {
        name: SafeFileName::new("large.bin"),
        media_type: MediaType::octet_stream(),
        content_id: None,
        content: Attached::File(FileContent::File {
            path,
            size: SIZE as u64,
            sha256: None,
        }),
    }];
    let mail = folder.path().join("large.eml");
    measure("write 50 MB from a file into a file", || {
        let mut out = BufWriter::new(File::create(&mail).expect("a file"));
        message
            .write(&WriteOptions::default(), &mut out)
            .expect("written");
        out.flush().expect("written");
    });
    let mbox = folder.path().join("large.mbox");
    measure("write it into an mbox file", || {
        let mut writer = MboxWriter::new(BufWriter::new(File::create(&mbox).expect("a file")));
        let mut source = BufReader::new(File::open(&mail).expect("a file"));
        writer
            .write_message(None, Timestamp::from_unix_millis(0), &mut source)
            .expect("written");
        writer.finish().expect("written");
    });
    measure("read it from the mbox file", || {
        let mut reader =
            MboxReader::new(BufReader::new(File::open(&mbox).expect("a file"))).expect("a file");
        reader
            .read_message(&mut io::sink())
            .expect("read")
            .expect("a message");
    });
    let bytes = measure("load it", || std::fs::read(&mail).expect("a file"));
    let mime = measure("read its structure", || {
        Mime::read(bytes).expect("a message")
    });
    let content = measure("its text and files", || mime.message().content());
    measure("decode the file piece by piece", || {
        let part = mime.part(&content.files[0].path).expect("the file");
        part.decode_to(&mut io::sink()).expect("decoded");
    });
    drop(mime);

    hostile();
}

/// Shapes that take long when something is looked at again and again.
fn hostile() {
    let many = SIZE / 10;
    let shapes: [(&str, String); 18] = [
        ("50 MB of one line", format!("X: y\n\n{}", "a".repeat(SIZE))),
        (
            "5 million empty lines in a multipart",
            multipart(&"\n".repeat(many)),
        ),
        (
            "5 MB of almost boundaries",
            multipart(&"--a-\n".repeat(many / 5)),
        ),
        ("5 MB of parts", multipart(&"--a\n\n".repeat(many / 5))),
        ("5 MB of fields", "a:\n".repeat(many / 3)),
        (
            "a subject of 1 MB of starts of words",
            format!("Subject: {}\n\n", "=?".repeat(500_000)),
        ),
        (
            "addresses: 1 MB of quotes",
            format!("To: {}\n\n", "\"\\".repeat(500_000)),
        ),
        (
            "addresses: 1 MB of parentheses",
            format!("To: {}\n\n", "(".repeat(1_000_000)),
        ),
        (
            "addresses: 1 MB of @",
            format!("To: {}\n\n", "@".repeat(1_000_000)),
        ),
        (
            "addresses: 1 MB of <",
            format!("To: {}\n\n", "<".repeat(1_000_000)),
        ),
        (
            "references: 1 MB",
            format!("References: {}\n\n", "<a@b>".repeat(200_000)),
        ),
        ("a parameter in 1 MB of pieces", {
            let mut text = "Content-Type: a/b".to_owned();
            for piece in 0..60_000 {
                let _ = write!(text, "; name*{piece}*=%41");
            }
            text + "\n\n"
        }),
        (
            "HTML: 5 MB of cid:",
            format!("Content-Type: text/html\n\n{}", "=cid:".repeat(many / 5)),
        ),
        ("uuencode: 5 MB of lengths without lines", {
            let header = "Content-Transfer-Encoding: x-uuencode";
            format!("{header}\n\nbegin 644 a\n{}", "M\n".repeat(many / 2))
        }),
        ("signed parts to the limit", {
            let part = "--a\nContent-Type: multipart/signed; boundary=s\n\n--s\n\nx\n--s\nContent-Type: application/pgp-signature\n\nx\n--s--\n";
            multipart(&(part.repeat(3000) + "--a--"))
        }),
        ("nested to the limit, 5 MB", nested(many)),
        (
            "UTF-7: 5 MB",
            format!(
                "Content-Type: text/plain; charset=utf-7\n\n{}",
                "+AGE-".repeat(many / 5)
            ),
        ),
        (
            "flowed: 5 MB",
            format!(
                "Content-Type: text/plain; format=flowed\n\n{}",
                "> a \n".repeat(many / 5)
            ),
        ),
    ];
    for (name, text) in shapes {
        measure(name, || {
            let mime = Mime::read(text.into_bytes()).expect("a message");
            assert!(mime.parts().count() <= MAX_PARTS);
            let message = mime.message();
            let _ = (
                message.content(),
                message.subject(),
                message.to(),
                message.references(),
            );
            let _ = mime
                .parts()
                .map(|part| part.file_name())
                .collect::<Vec<_>>();
        });
    }
}

fn multipart(body: &str) -> String {
    format!("Content-Type: multipart/mixed; boundary=a\n\n{body}")
}

fn nested(size: usize) -> String {
    let mut text = String::new();
    for level in 0..70 {
        let _ = write!(
            text,
            "Content-Type: multipart/mixed; boundary=b{level}\n\n--b{level}\n"
        );
    }
    text + "\n" + &"--b\n".repeat(size / 4)
}
