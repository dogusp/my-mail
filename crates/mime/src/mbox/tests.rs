use std::io::Cursor;

use proptest::prelude::*;

use super::*;
use crate::CrlfWriter;

fn read(file: &[u8]) -> Vec<(MboxEntry, String)> {
    let mut reader = MboxReader::new(Cursor::new(file)).unwrap();
    let mut all = Vec::new();
    loop {
        let mut out = Vec::new();
        let Some(entry) = reader.read_message(&mut out).unwrap() else {
            assert_eq!(reader.position(), file.len() as u64);
            return all;
        };
        assert_eq!(entry.size, out.len() as u64);
        all.push((entry, String::from_utf8(out).unwrap()));
    }
}

fn texts(file: &str) -> Vec<String> {
    read(file.as_bytes())
        .into_iter()
        .map(|(_, text)| text)
        .collect()
}

const LINE: &str = "From ann@example.com Wed Jan  3 01:05:34 1996\n";

#[test]
fn messages_are_read_one_by_one() {
    let file = format!(
        "\n{LINE}Subject: 1\n\n>From me\n>>From you\n> From\n\nFrom now on\n\n{LINE}Subject: 2\n\n\n{LINE}Subject: 3\n"
    );
    let all = read(file.as_bytes());
    assert_eq!(
        all[0].1,
        "Subject: 1\n\nFrom me\n>From you\n> From\n\nFrom now on\n"
    );
    assert_eq!(all[1].1, "Subject: 2\n\n");
    assert_eq!(all[2].1, "Subject: 3\n");
    assert_eq!(all[0].0.sender, "ann@example.com");
    assert_eq!(all[0].0.date.unwrap().unix_millis(), 820_631_134_000);
    assert!(!format!("{:?}", all[0].0).contains("ann"));
}

#[test]
fn the_line_before_a_message_has_many_forms() {
    for (line, sender) in [
        ("From - Wed Jan 03 01:05:34 1996", ""),
        (
            "From MAILER-DAEMON Wed Jan  3 01:05:34 1996",
            "MAILER-DAEMON",
        ),
        (
            "From \"a b\"@example.com Wed Jan  3 01:05:34 +0000 1996",
            "\"a b\"@example.com",
        ),
        ("From 1234@xxx Wed Jan 03 01:05:34 +0000 1996", "1234@xxx"),
        (
            "From a@example.com Wed, 3 Jan 1996 01:05:34 +0000",
            "a@example.com",
        ),
    ] {
        let all = read(format!("{line}\r\nX: y\r\n\r\nz\r\n\r\n{line}\r\nX: y\r\n").as_bytes());
        assert_eq!(all.len(), 2, "{line}");
        assert_eq!(all[0].0.sender, sender);
        assert_eq!(
            all[0].0.date.unwrap().unix_millis(),
            820_631_134_000,
            "{line}"
        );
        assert_eq!(all[0].1, "X: y\r\n\r\nz\r\n");
    }
    // Without the empty line before it, only a whole date is believed.
    assert_eq!(
        texts(&format!("{LINE}X: y\n\nz\n{LINE}X: y\n\nz\n")).len(),
        2
    );
    assert_eq!(
        texts(&format!("{LINE}X: y\n\nz\nFrom 10:30 on in 1996\n")).len(),
        1
    );
    let all = read(b"From\x20\nX: y\n");
    assert_eq!((all[0].0.sender.as_str(), all[0].0.date), ("", None));
}

#[test]
fn a_length_is_believed_when_it_is_true() {
    let body = "From now on\n\nFrom me\n>From a\n";
    let length = body.len();
    let file = format!("{LINE}Content-Length: {length}\n\n{body}\n{LINE}X: y\n\nz\n");
    let all = texts(&file);
    assert_eq!(all[0], format!("Content-Length: {length}\n\n{body}"));
    assert_eq!(all[1], "X: y\n\nz\n");
    // The last message, and one that has nothing in it.
    let file = format!("{LINE}content-length: 0\n\n\n{LINE}Content-Length: 3\n\n>F\n");
    assert_eq!(
        texts(&file),
        ["content-length: 0\n\n", "Content-Length: 3\n\n>F\n"]
    );
    // False ones.
    for length in ["1", "7", "99999", "18446744073709551615", "x", "-1"] {
        let file = format!("{LINE}Content-Length: {length}\n\n>From a\n\n{LINE}X: y\n");
        assert_eq!(
            texts(&file),
            [
                format!("Content-Length: {length}\n\nFrom a\n"),
                "X: y\n".to_owned()
            ]
        );
    }
}

#[test]
fn a_length_does_not_hide_a_message() {
    let hidden = format!("one\n\n{LINE}Subject: hidden\n\ntwo\n");
    let length = hidden.len();
    let first = format!("Content-Length: {length}\n\none\n");
    let expected = [first.as_str(), "Subject: hidden\n\ntwo\n", "X: y\n\nz\n"];
    // Up to another message, and up to the end.
    let file = format!("{LINE}Content-Length: {length}\n\n{hidden}\n{LINE}X: y\n\nz\n");
    assert_eq!(texts(&file), expected);
    let file = format!("{LINE}Content-Length: {length}\n\n{hidden}");
    assert_eq!(texts(&file), expected[..2]);
    // Right after the header.
    let hidden = format!("{LINE}Subject: hidden\n");
    let file = format!("{LINE}Content-Length: {}\n\n{hidden}", hidden.len());
    assert_eq!(texts(&file).len(), 2);
}

#[test]
fn whatever_follows_a_line_that_begins_a_message_it_is_not_hidden() {
    for next in [
        ">From x\n",
        "From nobody\n",
        "\n",
        "",
        "no field\n",
        "X: y\n",
    ] {
        let hidden = format!("one\n\n{LINE}{next}two\n");
        for end in ["", "\nFrom b Wed Jan  3 01:05:34 1996\nX: y\n"] {
            let file = format!("{LINE}Content-Length: {}\n\n{hidden}{end}", hidden.len());
            let all = read(file.as_bytes());
            assert_eq!(all.len(), 2 + usize::from(!end.is_empty()), "{next:?}");
            assert!(all[0].1.ends_with("\n\none\n") && all[1].1.contains("two\n"));
            assert!(all[0].0.is_uncertain && !all[1].0.is_uncertain);
        }
    }
}

#[test]
fn a_line_that_may_begin_a_message_is_told() {
    let text = "one\n\nFrom nobody\nSubject: x\n\ntwo\n";
    for length in [String::new(), format!("Content-Length: {}\n", text.len())] {
        let all = read(format!("{LINE}X: y\n{length}\n{text}").as_bytes());
        assert_eq!(all.len(), 1);
        assert!(all[0].0.is_uncertain && all[0].1.ends_with(text));
    }
    // Ordinary text.
    for text in [
        "one\n\nFrom now on\nall is well\n",
        "one\nFrom x\nSubject: y\n",
    ] {
        let all = read(format!("{LINE}X: y\n\n{text}").as_bytes());
        assert!(!all[0].0.is_uncertain);
    }
}

#[test]
fn what_is_no_mbox_is_told() {
    assert_eq!(read(b"").len(), 0);
    assert_eq!(read(b"\n \n").len(), 0);
    let mut reader = MboxReader::new(Cursor::new(b"Subject: x\n\ny")).unwrap();
    assert!(matches!(
        reader.read_message(&mut Vec::new()),
        Err(MboxError::NotMbox)
    ));
}

#[test]
fn a_failure_is_told() {
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::StorageFull))
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::Error::from(io::ErrorKind::StorageFull))
        }
    }
    let file = format!("{LINE}X: y\n");
    let mut reader = MboxReader::new(Cursor::new(file)).unwrap();
    assert!(matches!(
        reader.read_message(&mut Full),
        Err(MboxError::Write(_))
    ));
    let now = Timestamp::from_unix_millis(0);
    let mut writer = MboxWriter::new(Full);
    assert!(matches!(
        writer.write_message(None, now, &mut &b"x"[..]),
        Err(MboxError::Write(_))
    ));
    assert!(matches!(writer.finish(), Err(MboxError::Write(_))));
}

/// Without a CR before the CRLF that ends a line: that one is lost.
fn without_odd_ends(body: &str) -> String {
    let lines = body.split("\r\n").map(|line| line.trim_end_matches('\r'));
    lines.collect::<Vec<_>>().join("\r\n")
}

fn written(messages: &[&[u8]]) -> Vec<u8> {
    let mut writer = MboxWriter::new(Vec::new());
    for message in messages {
        let date = Timestamp::from_unix_millis(820_631_134_000);
        writer
            .write_message(Some("ann@example.com"), date, &mut &**message)
            .unwrap();
    }
    writer.finish().unwrap()
}

#[test]
fn messages_are_written() {
    let file = written(&[b"X: y\r\n\r\nFrom a\r\n>From b\r\n\rc", b"X: z\n"]);
    assert_eq!(
        String::from_utf8(file).unwrap(),
        format!("{LINE}X: y\n\n>From a\n>>From b\n\rc\n\n{LINE}X: z\n\n")
    );
    let mut writer = MboxWriter::new(Vec::new());
    for sender in [None, Some(""), Some("a b\nFrom x"), Some("é@example.com")] {
        writer
            .write_message(
                sender,
                Timestamp::from_unix_millis(i64::MIN),
                &mut &b"X: y\n"[..],
            )
            .unwrap();
    }
    let file = String::from_utf8(writer.finish().unwrap()).unwrap();
    assert_eq!(
        file.matches("From MAILER-DAEMON Thu Jan  1 00:00:00 1970\n")
            .count(),
        4
    );
}

#[test]
fn long_lines_go_through_in_pieces() {
    for length in [PIECE - 1, PIECE, PIECE + 1, 3 * PIECE] {
        let line = "a".repeat(length);
        let message = format!("X: y\r\n\r\n{line}\r\n{line}From b\r\nFrom {line}\r\n");
        let file = written(&[message.as_bytes(), message.as_bytes()]);
        let all = read(&file);
        assert_eq!(all.len(), 2);
        for (_, text) in all {
            assert_eq!(text, message.replace("\r\n", "\n"));
        }
    }
}

proptest! {
    #[test]
    fn what_is_written_is_read(
        bodies in prop::collection::vec("([ab>\\r]|From |>From |\r\n|From a Wed Jan  3 01:05:34 1996){0,30}", 1..4),
    ) {
        let messages = bodies
            .iter()
            .map(|body| format!("X: y\r\n\r\n{}\r\n", without_odd_ends(body)).into_bytes())
            .collect::<Vec<_>>();
        let file = written(&messages.iter().map(Vec::as_slice).collect::<Vec<_>>());
        let mut reader = MboxReader::new(Cursor::new(file)).unwrap();
        for message in &messages {
            let mut out = CrlfWriter::new(Vec::new());
            prop_assert!(reader.read_message(&mut out).unwrap().is_some());
            prop_assert_eq!(out.into_inner(), message.clone());
        }
        prop_assert!(reader.read_message(&mut Vec::new()).unwrap().is_none());
    }

    #[test]
    fn any_file_is_read(text in "(From a Wed Jan  3 01:05:34 1996\n|Content-Length: [0-9]{1,2}\n|[a\n\r>]|From ){0,40}") {
        let mut reader = MboxReader::new(Cursor::new(text.as_bytes())).unwrap();
        let mut total = 0;
        while let Ok(Some(entry)) = reader.read_message(&mut io::sink()) {
            total += entry.size;
        }
        prop_assert!(total <= text.len() as u64);
    }
}
