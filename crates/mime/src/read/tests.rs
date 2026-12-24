use std::fmt::Write as _;

use my_mail_model::Importance;
use proptest::prelude::*;

use super::*;
use crate::TransferEncoding;

/// The text of a message in which nothing is protected.
trait OneText {
    fn body(&self) -> BodyText;
    fn html(&self) -> Option<String> {
        self.body().html
    }
    fn text(&self) -> Option<String> {
        self.body().text
    }
}

impl OneText for Content<'_> {
    fn body(&self) -> BodyText {
        match self.blocks.as_slice() {
            [] => BodyText::default(),
            [Block::Text(body)] => body.clone(),
            blocks => panic!("{} blocks", blocks.len()),
        }
    }
}

fn read(text: &str) -> Mime {
    let mime = Mime::read(text.replace('\n', "\r\n").into_bytes()).unwrap();
    check(&mime);
    mime
}

/// What holds for every message, whatever is in it.
fn check(mime: &Mime) {
    let mut paths = std::collections::HashSet::new();
    for part in mime.parts() {
        assert_eq!(
            [part.raw_header(), part.raw_body()].concat(),
            part.raw(),
            "{part:?}"
        );
        if let Some(path) = part.path() {
            assert!(paths.insert(path.clone()), "{path} twice");
            assert_eq!(mime.part(path).unwrap().raw(), part.raw());
        } else {
            assert!(part.is_multipart());
        }
        for child in part.children() {
            let around = part.raw().as_ptr_range();
            let inside = child.raw().as_ptr_range();
            assert!(around.start <= inside.start && inside.end <= around.end);
        }
        let _ = (part.protection(), part.file_name(), part.content_id());
    }
    let message = mime.message();
    let content = message.content();
    for file in &content.files {
        let part = mime.part(&file.path).unwrap();
        assert_eq!(part.decode().len() as u64, file.size);
    }
    let _ = (
        message.from(),
        message.to(),
        message.references(),
        message.date(),
    );
}

fn paths(mime: &Mime) -> Vec<String> {
    mime.parts()
        .map(|part| {
            let path = part.path().map(ToString::to_string).unwrap_or_default();
            format!("{path} {}", part.media_type())
        })
        .collect()
}

fn roles(content: &Content) -> Vec<(FileRole, String, String)> {
    content
        .files
        .iter()
        .map(|file| {
            (
                file.role,
                file.path.to_string(),
                file.name.as_str().to_owned(),
            )
        })
        .collect()
}

#[test]
fn a_plain_message_is_one_part() {
    let mime = read("From: a@example.com\nSubject: Hi\n\nHello\n");
    assert_eq!(paths(&mime), ["1 text/plain"]);
    let root = mime.message().root();
    assert_eq!(root.raw_body(), b"Hello\r\n");
    assert!(!root.is_damaged() && !mime.is_cut());
    let content = mime.message().content();
    assert_eq!(content.text().as_deref(), Some("Hello\r\n"));
    assert_eq!((content.html(), content.files.len()), (None, 0));
    assert_eq!(mime.bytes(), mime.message().raw());
    assert!(mime.into_bytes().ends_with(b"Hello\r\n"));
}

#[test]
fn what_is_no_message_is_told() {
    for bytes in [
        &b""[..],
        b"\x89PNG\r\n\x1a\n",
        b"just text",
        b"no header: \xff here",
    ] {
        assert_eq!(
            Mime::read(bytes.to_vec()).unwrap_err(),
            ReadError::NotAMessage
        );
    }
    // An empty header is one.
    let mime = Mime::read(b"\nbody".to_vec()).unwrap();
    assert_eq!(mime.message().content().text().as_deref(), Some("body"));
    // So is a header alone.
    let mime = Mime::read(b"Subject: x".to_vec()).unwrap();
    assert_eq!(mime.message().subject().as_str(), "x");
    assert!(!mime.message().root().is_damaged());
}

const NESTED: &str = "Content-Type: multipart/mixed; boundary=a

preamble
--a
Content-Type: multipart/alternative; boundary=\"b b\"

--b b
Content-Type: text/plain

one
--b b
Content-Type: text/html

<p>two
--b b--
epilogue
--a
Content-Type: message/rfc822

Subject: Inside
Content-Type: multipart/mixed; boundary=c

--c

three
--c
Content-Type: message/rfc822

Subject: Deeper

four
--c--
--a
Content-Type: application/pdf; name=x.pdf
Content-Transfer-Encoding: base64

aGVs
bG8=
--a--
";

#[test]
fn parts_have_the_numbers_of_imap() {
    let mime = read(NESTED);
    assert_eq!(
        paths(&mime),
        [
            " multipart/mixed",
            "1 multipart/alternative",
            "1.1 text/plain",
            "1.2 text/html",
            "2 message/rfc822",
            " multipart/mixed",
            "2.1 text/plain",
            "2.2 message/rfc822",
            "2.2.1 text/plain",
            "3 application/pdf",
        ]
    );
    let part = |path: &str| mime.part(&path.parse().unwrap()).unwrap();
    assert_eq!(part("1.1").raw(), b"Content-Type: text/plain\r\n\r\none");
    assert_eq!(
        part("1.1").raw_header(),
        b"Content-Type: text/plain\r\n\r\n"
    );
    assert!(part("1").raw().ends_with(b"--b b--\r\nepilogue"));
    assert_eq!(part("3").decode(), b"hello");
    assert_eq!(part("3").decoded_len(), 5);
    assert_eq!(part("2").message().unwrap().subject().as_str(), "Inside");
    assert_eq!(part("2").file_name().as_str(), "Inside.eml");
    assert!(part("2").raw_body().starts_with(b"Subject: Inside"));
    assert_eq!(
        part("2.2").message().unwrap().content().text().as_deref(),
        Some("four")
    );
    assert_eq!(part("2.1").parent().unwrap().children().len(), 2);
    assert!(part("1.1").message().is_none());
    assert!(mime.part(&"4".parse().unwrap()).is_none());
    assert!(mime.parts().all(|part| !part.is_damaged()));
    let content = mime.message().content();
    assert_eq!(content.text().as_deref(), Some("one"));
    assert_eq!(content.html().as_deref(), Some("<p>two"));
    assert_eq!(
        roles(&content),
        [
            (FileRole::Message, "2".to_owned(), "Inside.eml".to_owned()),
            (FileRole::Attachment, "3".to_owned(), "x.pdf".to_owned()),
        ]
    );
}

#[test]
fn a_part_fetched_alone_reads_the_same() {
    let mime = read(NESTED);
    for part in mime.parts() {
        let alone = Mime::read(part.raw().to_vec()).or_else(|_| {
            // A part without a header has only the empty line.
            Mime::read([b"\r\n", part.raw()].concat())
        });
        let alone = alone.unwrap();
        assert_eq!(alone.message().root().decode(), part.decode());
        assert_eq!(alone.message().root().media_type(), part.media_type());
    }
}

#[test]
fn a_digest_holds_messages() {
    let mime = read(
        "Content-Type: multipart/digest; boundary=d\n\n--d\n\nSubject: One\n\n1\n--d\n\nSubject: Two\n\n2\n--d--\n",
    );
    assert_eq!(
        paths(&mime),
        [
            " multipart/digest",
            "1 message/rfc822",
            "1.1 text/plain",
            "2 message/rfc822",
            "2.1 text/plain"
        ]
    );
    let names = roles(&mime.message().content());
    assert_eq!(names[1].2, "Two.eml");
}

#[test]
fn headers_are_read() {
    let mime = read(
        "From: =?utf-8?Q?J=C3=B6rg?= <joerg@example.com>
Sender: office@example.com
Reply-To: list@example.com
To: Team: a@example.com, B <b@example.com>;
To: c@example.com
Cc: d@example.com
Bcc: e@example.com
Subject: A long
 subject =?iso-8859-1?q?=FC?=
Date: Mon, 14 Dec 2026 09:58:00 +0300
Received: from x by y; Mon, 14 Dec 2026 09:59:00 +0300
Received: from a by b; Mon, 14 Dec 2026 09:58:30 +0300
Message-ID: <1@example.com>
In-Reply-To: Your message <0@example.com>
References: <a@example.com>
\t<0@example.com> <not an id@@ x> <
X-Priority: 1 (Highest)
List-Post: <https://example.com/post>, <mailto:list%40example.com?subject=x>
X-Own : value
Subject: another

x
",
    );
    let message = mime.message();
    let from = message.from().unwrap();
    assert_eq!(
        (from.name.as_str(), from.address.as_str()),
        ("Jörg", "joerg@example.com")
    );
    assert_eq!(
        message.sender().unwrap().address.as_str(),
        "office@example.com"
    );
    assert_eq!(message.reply_to().mailboxes.len(), 1);
    assert_eq!(message.to().mailboxes.len(), 3);
    assert_eq!(message.to().groups[0].members, 0..2);
    assert_eq!(message.cc().mailboxes.len(), 1);
    assert_eq!(message.bcc().mailboxes.len(), 1);
    assert_eq!(message.subject().as_str(), "A long subject ü");
    assert_eq!(message.date().unwrap().unix_millis(), 1_797_231_480_000);
    assert_eq!(
        message.received_at().unwrap().unix_millis(),
        1_797_231_540_000
    );
    assert_eq!(message.message_id().unwrap().as_str(), "<1@example.com>");
    assert_eq!(message.in_reply_to()[0].as_str(), "<0@example.com>");
    let references = message.references();
    assert_eq!(references.len(), 3);
    assert_eq!(references[1].as_str(), "<0@example.com>");
    assert_eq!(message.importance(), Importance::High);
    assert_eq!(
        message.list_post().unwrap().address.as_str(),
        "list@example.com"
    );
    assert_eq!(message.header("x-own").as_deref(), Some("value"));
    assert_eq!(message.header("x-other"), None);
    assert!(!message.has_several_from());
}

#[test]
fn a_header_can_be_missing_or_false() {
    let mime = read("X: y\nDate: never\nMessage-ID: 1@example.com\nPriority: non-urgent\n\n");
    let message = mime.message();
    assert!(message.from().is_none() && message.sender().is_none());
    assert!(message.subject().is_empty());
    assert!(message.date().is_none() && message.received_at().is_none());
    assert_eq!(message.message_id().unwrap().as_str(), "<1@example.com>");
    assert!(message.references().is_empty() && message.list_post().is_none());
    assert_eq!(message.importance(), Importance::Low);

    let mime =
        read("From: a@example.com\nFrom: b@example.com\nImportance: normal\nList-Post: NO\n\n");
    assert!(mime.message().has_several_from());
    assert_eq!(mime.message().from_all().mailboxes.len(), 2);
    assert_eq!(
        mime.message().from().unwrap().address.as_str(),
        "a@example.com"
    );
    assert_eq!(mime.message().importance(), Importance::Normal);
    assert!(mime.message().list_post().is_none());
}

#[test]
fn a_header_in_the_charset_of_the_text_is_read() {
    let bytes =
        b"Subject: \xcf\xf0\xe8\r\nContent-Type: text/plain; charset=windows-1251\r\n\r\n\xcf";
    let mime = Mime::read(bytes.to_vec()).unwrap();
    assert_eq!(mime.message().subject().as_str(), "При");
    assert_eq!(mime.message().content().text().as_deref(), Some("П"));
    let bytes = b"Content-Type: application/pdf; name=\"\xfcber.pdf\"\r\n\r\n";
    let mime = Mime::read(bytes.to_vec()).unwrap();
    assert_eq!(mime.message().root().file_name().as_str(), "über.pdf");
    let bytes = b"Content-Type: application/pdf; charset=koi8-r; name=\"\xf0.pdf\"\r\n\r\n";
    let mime = Mime::read(bytes.to_vec()).unwrap();
    assert_eq!(mime.message().root().file_name().as_str(), "П.pdf");
    assert_eq!(decode_header_text(b"=?utf-8?b?w7w=?=\r\n a\x01b"), "ü a b");
}

#[test]
fn a_broken_header_ends_where_the_text_begins() {
    let mime = read("Subject: x\nNo empty line here\nmore\n");
    let root = mime.message().root();
    assert_eq!(root.raw_body(), b"No empty line here\r\nmore\r\n");
    assert!(root.is_damaged());
    // Lines above the header.
    let mime = read("garbage\n more of it\nSubject: x\n\nbody");
    assert_eq!(mime.message().subject().as_str(), "x");
    let far = "garbage\n".repeat(20) + "Subject: x\n\nbody";
    assert_eq!(
        Mime::read(far.into_bytes()).unwrap_err(),
        ReadError::NotAMessage
    );
    // The line of an mbox file in front is no text.
    let mime =
        read("From a@example.com Sat Jan  3 01:05:34 1996\nSubject: x\n>From y\nTo: z\n\nbody\n");
    assert_eq!(mime.message().subject().as_str(), "x");
    assert_eq!(mime.message().to().mailboxes.len(), 1);
    assert_eq!(mime.message().content().text().as_deref(), Some("body\r\n"));
    // Unix line ends.
    let mime =
        Mime::read(b"Content-Type: multipart/mixed; boundary=a\n\n--a\n\nx\n--a--\n".to_vec());
    assert_eq!(
        mime.unwrap().message().content().text().as_deref(),
        Some("x")
    );
}

#[test]
fn a_broken_multipart_shows_what_is_there() {
    // The end is missing.
    let mime = read("Content-Type: multipart/mixed; boundary=a\n\n--a\n\none\n--a\n\ntwo\n");
    assert_eq!(
        mime.message().content().text().as_deref(),
        Some("one\r\ntwo\r\n")
    );
    let damaged = mime
        .parts()
        .map(|part| part.is_damaged())
        .collect::<Vec<_>>();
    assert_eq!(damaged, [true, false, true]);
    // The inner one has no end.
    let mime = read(
        "Content-Type: multipart/mixed; boundary=a\n\n--a\nContent-Type: multipart/mixed; boundary=b\n\n--b\n\none\n--a\n\ntwo\n--a--\n",
    );
    assert_eq!(paths(&mime).last().unwrap(), "2 text/plain");
    let damaged = mime
        .parts()
        .map(|part| part.is_damaged())
        .collect::<Vec<_>>();
    assert_eq!(damaged, [false, true, true, false]);
    // No boundary, one that never comes, and one that is too long.
    for parameter in [
        "",
        "; boundary=\"\"",
        "; boundary=b",
        &format!("; boundary={}", "b".repeat(300)),
    ] {
        let mime = read(&format!(
            "Content-Type: multipart/mixed{parameter}\n\n--a\ntext\n"
        ));
        assert_eq!(paths(&mime), ["1 text/plain"], "{parameter}");
        assert_eq!(
            mime.message().content().text().as_deref(),
            Some("--a\r\ntext\r\n")
        );
    }
    // Nothing between the lines of two of them.
    let mime = read(
        "Content-Type: multipart/mixed; boundary=a\n\n--a\nContent-Type: multipart/mixed; boundary=b\n\n--b\n--a\n\n--a--\n",
    );
    assert_eq!(
        paths(&mime),
        [
            " multipart/mixed",
            "1 multipart/mixed",
            "1.1 text/plain",
            "2 text/plain"
        ]
    );
    // A semicolon is missing.
    let mime = read("Content-Type: multipart/mixed\n\tboundary=\"a b\"\n\n--a b\n\nx\n--a b--\n");
    assert_eq!(mime.message().content().text().as_deref(), Some("x"));
    // A header cut by the boundary, and an empty part.
    let mime = read(
        "Content-Type: multipart/mixed; boundary=a\n\n--a\nContent-Type: text/html\n--a\nX: y\n\n--a--\n",
    );
    assert_eq!(
        mime.parts().nth(1).unwrap().raw(),
        b"Content-Type: text/html"
    );
    assert!(mime.parts().nth(1).unwrap().is_damaged());
    assert_eq!(mime.parts().nth(2).unwrap().raw(), b"X: y\r\n");
    assert_eq!(mime.parts().nth(2).unwrap().raw_body(), b"");
}

#[test]
fn boundaries_are_compared_whole() {
    let mime = read(
        "Content-Type: multipart/mixed; boundary=a\n\n--a\nContent-Type: multipart/mixed; boundary=ab\n\n--ab \t\n\n--abc\n--a b\n---a\n --a\n--ab--\n--a--\nend",
    );
    assert_eq!(
        paths(&mime),
        [" multipart/mixed", "1 multipart/mixed", "1.1 text/plain"]
    );
    let text = mime.message().content().text().unwrap();
    assert_eq!(text, "--abc\r\n--a b\r\n---a\r\n --a");
}

#[test]
fn limits_hold() {
    // Too deep.
    let mut text = String::new();
    for level in 0..MAX_DEPTH * 2 {
        let _ = write!(
            text,
            "Content-Type: multipart/mixed; boundary=b{level}\n\n--b{level}\n"
        );
    }
    let mime = read(&text);
    assert_eq!(mime.parts().count(), MAX_DEPTH);
    assert!(mime.is_cut());
    let mime = read(&"Content-Type: message/rfc822\n\n".repeat(1000));
    assert_eq!(mime.parts().count(), MAX_DEPTH);
    assert!(mime.is_cut());
    assert_eq!(
        mime.parts().last().unwrap().path().unwrap().numbers().len(),
        MAX_DEPTH
    );

    // Too many parts.
    let text = format!(
        "Content-Type: multipart/mixed; boundary=b\n\n{}",
        "--b\n\n".repeat(MAX_PARTS + 5)
    );
    let mime = Mime::read(text.into_bytes()).unwrap();
    assert_eq!(mime.parts().count(), MAX_PARTS);
    assert!(mime.is_cut());

    // Too many fields, and too long a header.
    let text = format!(
        "Subject: x\n{}To: late@example.com\n\nbody",
        "a:\n".repeat(MAX_HEADER_FIELDS)
    );
    let mime = Mime::read(text.into_bytes()).unwrap();
    assert!(mime.is_cut() && mime.message().to().mailboxes.is_empty());
    assert_eq!(mime.message().content().text().as_deref(), Some("body"));
    let text = format!(
        "X: y\nTo: a@example.com,\n {}\n\nbody",
        "b".repeat(MAX_HEADER_BYTES)
    );
    let mime = Mime::read(text.into_bytes()).unwrap();
    assert!(mime.is_cut() && mime.message().header("to").is_none());
    let text = format!(
        "Subject: x\nX: {}\n more\nTo: late@example.com\n\nbody",
        "a".repeat(MAX_HEADER_BYTES)
    );
    let mime = Mime::read(text.into_bytes()).unwrap();
    assert!(mime.is_cut() && mime.message().to().mailboxes.is_empty());
    assert_eq!(mime.message().subject().as_str(), "x");
    assert!(mime.message().header("x").is_none());
}

#[test]
fn a_long_text_is_cut() {
    let text = format!(
        "Content-Type: text/html\n\n{}",
        "é".repeat(MAX_BODY_BYTES / 2 + 1)
    );
    let mime = Mime::read(text.into_bytes()).unwrap();
    let content = mime.message().content();
    assert!(content.is_cut);
    assert_eq!(content.html().unwrap().len(), MAX_BODY_BYTES);
}

#[test]
fn the_text_and_the_files_are_told_apart() {
    let mixed = |parts: &[&str]| {
        let parts = parts
            .iter()
            .map(|part| format!("--m\n{part}\n"))
            .collect::<Vec<_>>()
            .concat();
        read(&format!(
            "Content-Type: multipart/mixed; boundary=m\n\n{parts}--m--\n"
        ))
    };
    // A mailing list adds a footer to HTML.
    let mime = mixed(&[
        "Content-Type: text/html\n\n<p>a",
        "Content-Type: text/plain\n\n--\n<list>",
    ]);
    let content = mime.message().content();
    assert_eq!(
        content.html().as_deref(),
        Some("<p>a<div>--<br>&lt;list&gt;</div>")
    );
    assert_eq!(content.text(), None);
    // A text with a name, or that says so, is a file.
    let mime = mixed(&[
        "\na",
        "Content-Type: text/plain; name=b.txt\n\nb",
        "Content-Disposition: attachment\n\nc",
        "Content-Type: text/csv\n\nd",
        "Content-Disposition: x-other\n\ne",
    ]);
    let content = mime.message().content();
    assert_eq!(content.text().as_deref(), Some("a"));
    assert_eq!(content.files.len(), 4);
    assert_eq!(content.files[1].name.as_str(), "attachment.txt");
    // Nothing but a file.
    let mime = read(
        "Content-Type: application/pdf\nContent-Disposition: attachment; filename=../a.pdf\n\nx",
    );
    let content = mime.message().content();
    assert_eq!((content.html(), content.text()), (None, None));
    assert_eq!(content.files[0].name.as_str(), "_a.pdf");
    // winmail.dat, by its type and by its name.
    let mime = mixed(&[
        "\na",
        "Content-Type: application/ms-tnef\n\nx",
        "Content-Type: application/octet-stream; name=WINMAIL.DAT\n\nx",
    ]);
    let content = mime.message().content();
    assert!(content.files.iter().all(|file| file.role == FileRole::Tnef));
    // Types that are none.
    let mime = mixed(&["Content-Type: text\n\na", "Content-Type: x y\n\nb"]);
    let content = mime.message().content();
    assert_eq!(content.text().as_deref(), Some("a"));
    assert_eq!(
        content.files[0].media_type,
        crate::MediaType::octet_stream()
    );
}

#[test]
fn a_picture_is_shown_or_a_file() {
    let png = "Content-Transfer-Encoding: base64\n\niVBORw0KGgo=";
    let message = |html: &str, parts: &str| {
        read(&format!(
            "Content-Type: multipart/related; boundary=r\n\n--r\nContent-Type: text/html\n\n{html}\n{parts}--r--\n"
        ))
    };
    let mime = message(
        "<img src=\"cid:a%40x\"><p style=\"background:url(CID:b)\">see cid: and acid:c",
        &[
            format!("--r\nContent-Type: image/png\nContent-ID: <a@x>\n{png}\n"),
            // Another type than its bytes, and marked as a file.
            format!("--r\nContent-Type: application/octet-stream; name=b.png\nContent-Disposition: attachment\nContent-ID: <b>\n{png}\n"),
            // Not shown.
            format!("--r\nContent-Type: image/png\nContent-ID: <c>\n{png}\n"),
            // Shown, but no picture we draw.
            "--r\nContent-Type: image/svg+xml\nContent-ID: <b>\n\n<svg/>\n".to_owned(),
        ]
        .concat(),
    );
    let content = mime.message().content();
    let roles = content
        .files
        .iter()
        .map(|file| file.role)
        .collect::<Vec<_>>();
    assert_eq!(
        roles,
        [
            FileRole::Inline,
            FileRole::Inline,
            FileRole::Attachment,
            FileRole::Attachment
        ]
    );
    assert_eq!(content.files[0].content_id.as_deref(), Some("a@x"));
    assert_eq!(content.files[0].name.as_str(), "attachment.png");
}

#[test]
fn versions_of_the_text_are_not_files() {
    let mime = read(
        "Content-Type: multipart/alternative; boundary=a\n\n--a\n\ntext\n--a\nContent-Type: text/x-amp-html\n\n<amp>\n--a\nContent-Type: text/html\n\n<p>\n--a\nContent-Type: text/calendar; method=REQUEST\n\nBEGIN:VCALENDAR\n--a--\n",
    );
    let content = mime.message().content();
    assert_eq!(content.text().as_deref(), Some("text"));
    assert_eq!(content.html().as_deref(), Some("<p>"));
    let roles = content
        .files
        .iter()
        .map(|file| file.role)
        .collect::<Vec<_>>();
    assert_eq!(roles, [FileRole::Alternative, FileRole::Calendar]);
    assert_eq!(content.calendar().unwrap().path.to_string(), "4");
    // Only HTML: there is no plain text that says the same.
    let mime = read(
        "Content-Type: multipart/alternative; boundary=a\n\n--a\nContent-Type: text/html\n\n<p>\n--a--\n",
    );
    let content = mime.message().content();
    assert_eq!(
        (content.html().as_deref(), content.text()),
        (Some("<p>"), None)
    );
    // Only text.
    let mime = read("Content-Type: multipart/alternative; boundary=a\n\n--a\n\nx\n--a--\n");
    let content = mime.message().content();
    assert_eq!(
        (content.html(), content.text().as_deref()),
        (None, Some("x"))
    );
}

#[test]
fn flowed_text_is_put_together() {
    let mime = read("Content-Type: text/plain; format=Flowed; delsp=yes\n\nab \nc\n");
    assert_eq!(mime.message().content().text().as_deref(), Some("abc\r\n"));
}

#[test]
fn an_encoded_message_is_a_file() {
    let mime = read(
        "Content-Type: message/rfc822\nContent-Transfer-Encoding: base64\n\nU3ViamVjdDogeAoKeQ==\n",
    );
    assert_eq!(paths(&mime), ["1 message/rfc822"]);
    let root = mime.message().root();
    assert!(root.message().is_none());
    assert_eq!(mime.message().content().files[0].role, FileRole::Message);
    let inside = Mime::read(root.decode()).unwrap();
    assert_eq!(inside.message().subject().as_str(), "x");
}

#[test]
fn protected_parts_are_found() {
    let signed = |signature: &str, more: &str| {
        read(&format!(
            "Content-Type: multipart/signed; micalg=pgp-sha256; boundary=s\n\n--s\nContent-Type: text/plain\n\nsigned \n\n--s\nContent-Type: {signature}\n\nx\n{more}--s--\n"
        ))
    };
    let mime = signed("application/pgp-signature", "");
    let Some(Protection::Signed {
        scheme,
        signed: part,
        signature,
        hash,
    }) = mime.message().protection()
    else {
        panic!("not signed");
    };
    assert_eq!((scheme, hash), (Scheme::OpenPgp, Some("pgp-sha256")));
    assert_eq!(part.raw(), b"Content-Type: text/plain\r\n\r\nsigned \r\n");
    assert_eq!(signature.decode(), b"x");
    assert_eq!(mime.message().content().files.len(), 0);
    let mime = signed("application/x-pkcs7-signature", "");
    assert!(matches!(
        mime.message().protection(),
        Some(Protection::Signed {
            scheme: Scheme::Smime,
            ..
        })
    ));
    // Not built as it should be.
    assert!(signed("text/plain", "").message().protection().is_none());
    assert!(
        signed("application/pgp-signature", "--s\n\nmore\n")
            .message()
            .protection()
            .is_none()
    );
    let mime = read(
        "Content-Type: multipart/signed; boundary=s\n\n--s\n\na\n--s\nContent-Type: application/pgp-signature\n\nx\n",
    );
    assert!(mime.message().protection().is_none());

    let mime = read(
        "Content-Type: multipart/encrypted; boundary=s\n\n--s\nContent-Type: application/pgp-encrypted\n\nVersion: 1\n--s\nContent-Type: application/octet-stream\n\ndata\n--s--\n",
    );
    let Some(Protection::PgpEncrypted { data }) = mime.message().protection() else {
        panic!("not encrypted");
    };
    assert_eq!(data.raw_body(), b"data");
    let content = mime.message().content();
    assert_eq!(content.blocks.len(), 1);
    assert_eq!(content.files.len(), 0);

    for (name, kind) in [
        ("enveloped-data", SmimeKind::Enveloped),
        ("authEnveloped-data", SmimeKind::AuthEnveloped),
        ("signed-data", SmimeKind::Signed),
        ("certs-only", SmimeKind::Certificates),
        ("compressed-data", SmimeKind::Compressed),
        ("x", SmimeKind::Unknown),
    ] {
        let mime = read(&format!(
            "Content-Type: application/pkcs7-mime; smime-type={name}\n\nx\n"
        ));
        assert!(
            matches!(mime.message().protection(), Some(Protection::Smime { kind: own, .. }) if own == kind)
        );
    }
    assert!(read("X: y\n\nz").message().protection().is_none());
}

#[test]
fn debug_output_shows_nothing_of_the_message() {
    let mime = read(
        "From: Mara <mara@example.com>\nContent-Type: application/pdf; name=mara.pdf\nContent-ID: <mara>\n\nmara",
    );
    let shown = format!(
        "{mime:?} {:?} {:?} {:?}",
        mime.message(),
        mime.message().root(),
        mime.message().content()
    );
    assert!(!shown.contains("mara"), "{shown}");
}

/// Pieces of messages, put together at random.
fn soup() -> impl Strategy<Value = Vec<u8>> {
    let piece = prop::sample::select(vec![
        "Content-Type: multipart/mixed; boundary=a\n",
        "Content-Type: multipart/alternative; boundary=b\n",
        "Content-Type: multipart/related; boundary=\"a\"\n",
        "Content-Type: multipart/digest; boundary=b\r\n",
        "Content-Type: multipart/signed; boundary=a\n",
        "Content-Type: message/rfc822\n",
        "Content-Type: text/html; charset=utf-7\n",
        "Content-Type: image/png; name*0*=utf-8''%C3\n",
        "Content-Transfer-Encoding: base64\n",
        "Content-Transfer-Encoding: quoted-printable\r\n",
        "Content-ID: <a>\n",
        "From: \"a\" <b@c>, (\n",
        "\n",
        "\r\n",
        "--a\n",
        "--b\r\n",
        "--a--\n",
        "--b--",
        " folded\n",
        "text=\n",
        "<img src=cid:a>",
        "\0\u{fffd}",
        ":",
    ]);
    prop::collection::vec(piece, 0..40).prop_map(|pieces| pieces.concat().into_bytes())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn any_message_is_read(bytes in soup()) {
        if let Ok(mime) = Mime::read(bytes.clone()) {
            check(&mime);
            for part in mime.parts() {
                let _ = part.text();
                if let Some(message) = part.message() {
                    let _ = message.content();
                }
            }
            prop_assert_eq!(mime.into_bytes(), bytes);
        }
    }
}

#[test]
fn encodings_are_named() {
    let mime = read(
        "Content-Type: multipart/mixed; boundary=a\nContent-Transfer-Encoding: base64\n\n--a\nContent-Transfer-Encoding: x-uuencode\n\nbegin 644 cat.txt\n#0V%T\n`\nend\n--a--\n",
    );
    assert_eq!(
        mime.message().root().transfer_encoding(),
        TransferEncoding::Identity
    );
    assert_eq!(mime.message().content().text().as_deref(), Some("Cat"));
}

#[test]
fn every_field_of_a_name_can_be_read() {
    let mime = read(
        "HP-Outer: Subject: [...]\nhp-outer: To: =?utf-8?q?M=C3=A1ra?=\n <mara@example.org>\nSubject: one\n\
         Content-Type: text/plain; charset=\"utf-8\"; hp=\"cipher\"\n\ntext\n",
    );
    let message = mime.message();
    let all: Vec<_> = message.headers("HP-Outer").collect();
    assert_eq!(all, ["Subject: [...]", "To: Mára <mara@example.org>"]);
    assert_eq!(message.headers("X-Other").count(), 0);
    assert_eq!(message.parameter("hp"), Some("cipher"));
    assert_eq!(message.parameter("other"), None);
    assert!(message.wrapped().is_none());
}

#[test]
fn a_message_in_a_wrapping_is_found() {
    let mime = read("Content-Type: message/rfc822\n\nSubject: inside\n\ntext\n");
    let inside = mime.message().wrapped().unwrap();
    assert_eq!(inside.subject().as_str(), "inside");
    // One among others is a file.
    let mime = read(
        "Content-Type: multipart/mixed; boundary=b\n\n--b\nContent-Type: message/rfc822\n\nSubject: inside\n\ntext\n--b--\n",
    );
    assert!(mime.message().wrapped().is_none());
}

/// The method and the text of every meeting in a message.
fn meetings(text: &str) -> Vec<(String, String)> {
    let mime = read(text);
    let content = mime.message().content();
    content
        .meetings()
        .map(|part| (part.method().to_owned(), part.text()))
        .collect()
}

#[test]
fn a_calendar_with_a_method_is_a_meeting() {
    let one = |head: &str| meetings(&format!("Content-Type: {head}\n\nBEGIN:VCALENDAR\n"));
    for head in [
        "text/calendar; method=REQUEST",
        "TEXT/Calendar; charset=UTF-8; component=vevent; METHOD=\"REQUEST\"",
        "text/calendar; method=REQUEST; name=photo.png",
        // Called an attachment, as in RFC 6047 4.3.
        "text/calendar; method=REQUEST\nContent-Disposition: attachment; filename=event.ics",
    ] {
        let found = one(head);
        assert_eq!(found.len(), 1, "{head}");
        assert_eq!(found[0].0, "REQUEST");
        assert_eq!(found[0].1.trim(), "BEGIN:VCALENDAR");
    }
    for head in [
        "text/calendar",
        "text/calendar; method=\"\"",
        "text/calendar; name=\"invite.ics\"",
        "application/ics; method=REQUEST; name=invite.ics",
        "text/plain; method=REQUEST; name=invite.ics",
    ] {
        assert_eq!(one(head), [], "{head}");
    }
}

/// What is missing could be who it is from, or that it is an attachment of another kind: nobody answers it.
#[test]
fn a_meeting_that_was_not_read_whole_is_none() {
    let with = |fields: usize| {
        let text = format!(
            "Content-Type: text/calendar; method=REQUEST\n{}\nBEGIN:VCALENDAR\n",
            "a:\n".repeat(fields)
        );
        meetings(&text).len()
    };
    assert_eq!(with(MAX_HEADER_FIELDS - 1), 1);
    assert_eq!(with(MAX_HEADER_FIELDS), 0);
}

#[test]
fn every_meeting_of_the_message_itself_is_found() {
    let part = |method: &str| format!("Content-Type: text/calendar; method={method}\n\n{method}\n");
    let attached = format!(
        "Content-Type: message/rfc822\n\nSubject: x\n{}",
        part("INSIDE")
    );
    let text = format!(
        "Content-Type: multipart/mixed; boundary=a\n\n--a\n{}--a\n{attached}--a\n{}--a--\n",
        part("REQUEST"),
        part("CANCEL")
    );
    let methods: Vec<_> = meetings(&text).into_iter().map(|found| found.0).collect();
    assert_eq!(methods, ["REQUEST", "CANCEL"]);
}

#[test]
fn a_meeting_is_read_in_its_encoding() {
    let found = meetings(
        "Content-Type: text/calendar; method=REPLY; charset=iso-8859-1\nContent-Transfer-Encoding: quoted-printable\n\nSUMMARY:B=FCro\n",
    );
    assert_eq!(found[0].1.trim(), "SUMMARY:Büro");
    let found = meetings(
        "Content-Type: text/calendar; method=REPLY\nContent-Transfer-Encoding: base64\n\nU1VNTUFSWTpCw7xybw==\n",
    );
    assert_eq!(found[0].1, "SUMMARY:Büro");
    let mime = read("Content-Type: text/calendar; method=REPLY\n\nSUMMARY:secret\n");
    let content = mime.message().content();
    let path = content.meetings().next().and_then(|part| part.path());
    assert_eq!(path, mime.message().root().path());
    assert!(path.is_some());
    let shown = format!("{:?}", content.meetings().collect::<Vec<_>>());
    assert!(!shown.contains("secret") && !shown.contains("SUMMARY"));
}

#[test]
fn a_meeting_that_is_signed_is_not_one_of_the_message_around_it() {
    let text = "Content-Type: multipart/signed; boundary=a; protocol=\"application/pgp-signature\"; micalg=pgp-sha256\n\n--a\nContent-Type: text/calendar; method=REQUEST\n\nx\n--a\nContent-Type: application/pgp-signature\n\ns\n--a--\n";
    assert!(read(text).message().protection().is_some());
    assert_eq!(meetings(text), []);
}

#[test]
fn what_servers_found_out_is_read_in_order() {
    let mime = read(
        "Authentication-Results: mx.example.com;\n dmarc=pass header.from=example.org\nauthentication-results: broken; dmarc\nReceived: x\nAuthentication-Results: other.example; spf=fail\n\ntext\n",
    );
    let servers: Vec<_> = mime
        .message()
        .authentication_results()
        .map(|said| said.server().to_owned())
        .collect();
    assert_eq!(servers, ["mx.example.com", "other.example"]);
}
