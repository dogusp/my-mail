//! What is signed or encrypted is never mixed with what is not.

#![expect(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

use std::fmt::Write as _;

use my_mail_mime::{
    Block, Content, FileRole, MAX_HEADER_BYTES, MAX_LAYERS, Mime, Protection, ReadError, SignedPart,
};
use proptest::prelude::*;

fn read(text: &str) -> Mime {
    Mime::read(text.replace('\n', "\r\n").into_bytes()).unwrap()
}

/// `part` with a signature beside it.
fn signed(part: &str) -> String {
    format!(
        "Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; boundary=sig\n\n--sig\n{part}\n--sig\nContent-Type: application/pgp-signature; name=signature.asc\n\nx\n--sig--"
    )
}

fn mixed(boundary: &str, parts: &[&str]) -> String {
    let mut text = format!("Content-Type: multipart/mixed; boundary={boundary}\n\n");
    for part in parts {
        let _ = write!(text, "--{boundary}\n{part}\n");
    }
    text + &format!("--{boundary}--")
}

/// The blocks as words: the plain text, the HTML, or the number of a protected part in brackets.
fn blocks(content: &Content<'_>) -> Vec<String> {
    content
        .blocks
        .iter()
        .map(|block| match block {
            Block::Text(body) => body.html.clone().or(body.text.clone()).unwrap(),
            Block::Protected(part) => part
                .path()
                .map_or_else(|| "[all]".to_owned(), |path| format!("[{path}]")),
            _ => panic!("another block"),
        })
        .collect()
}

/// The signed part at the first frame.
fn first_signed(mime: &Mime) -> SignedPart<'_> {
    let content = mime.message().content();
    let part = content.blocks.iter().find_map(|block| match block {
        Block::Protected(part) => Some(*part),
        _ => None,
    });
    match part.unwrap().protection() {
        Protection::Signed { signed, .. } => signed,
        other => panic!("{other:?}"),
    }
}

#[test]
fn text_around_a_signed_part_is_no_part_of_it() {
    let mime = read(&mixed("m", &["\nbefore", &signed("\nsigned"), "\nafter"]));
    assert!(mime.message().protection().is_none());
    let content = mime.message().content();
    assert_eq!(blocks(&content), ["before", "[2]", "after"]);
    assert_eq!(content.files.len(), 0);
    let inside = first_signed(&mime).read().unwrap();
    assert_eq!(blocks(&inside.message().content()), ["signed"]);

    // The same as HTML, where all would have become one page.
    let html = |text: &str| format!("Content-Type: text/html\n\n{text}");
    let mime = read(&mixed(
        "m",
        &[&html("<!--"), &signed(&html("<p>signed")), &html("-->")],
    ));
    assert_eq!(blocks(&mime.message().content()), ["<!--", "[2]", "-->"]);
    let whole = read(&signed(&html("<p>signed")));
    assert_eq!(blocks(&whole.message().content()), ["[all]"]);
}

#[test]
fn a_signed_version_of_the_text_hides_no_other() {
    let text = format!(
        "Content-Type: multipart/alternative; boundary=a\n\n--a\n\nunsigned\n--a\n{}\n--a--\n",
        signed("Content-Type: text/html\n\n<p>signed")
    );
    assert_eq!(
        blocks(&read(&text).message().content()),
        ["unsigned", "[2]"]
    );
}

#[test]
fn a_frame_in_a_frame_is_that_of_its_own_message() {
    // Number 2 is a signed part inside and another one outside.
    let inner = mixed("in", &["\na", &signed("\ninner")]);
    let mime = read(&mixed("out", &[&signed(&inner), &signed("\nouter")]));
    let inside = first_signed(&mime).read().unwrap();
    assert_eq!(blocks(&inside.message().content()), ["a", "[2]"]);
    let innermost = first_signed(&inside).read().unwrap();
    assert_eq!(blocks(&innermost.message().content()), ["inner"]);
}

#[test]
fn a_picture_beside_a_signed_part_is_not_shown_in_it() {
    let picture = "Content-Type: image/gif\nContent-ID: <q>\n\nGIF89a";
    let page = signed("Content-Type: text/html\n\n<img src=\"cid:q\">");
    let mime = read(&mixed("m", &[&page, picture]));
    assert_eq!(mime.message().content().files[0].role, FileRole::Attachment);
    let inside = first_signed(&mime).read().unwrap();
    assert_eq!(inside.message().content().files.len(), 0);
}

#[test]
fn what_is_around_a_signed_part_does_not_change_it() {
    // So deep that the parts of the signed one are not read where it stands.
    let inner = mixed(
        "in",
        &[
            &mixed("deeper", &["\ntext"]),
            "Content-Type: application/pdf; name=a.pdf\n\npdf",
        ],
    );
    let mut text = signed(&inner);
    for level in 0..61 {
        text = mixed(&format!("wrap{level}"), &[&text]);
    }
    let mime = read(&text);
    let inside = first_signed(&mime).read().unwrap();
    assert!(!inside.is_cut());
    let content = inside.message().content();
    assert_eq!(blocks(&content), ["text"]);
    assert_eq!(content.files[0].role, FileRole::Attachment);

    // The charset of the text around it renames no file in it.
    let part = "Content-Type: application/pdf; name=\"NAME.pdf\"\n\nx";
    let text = mixed("m; charset=koi8-r", &[&signed(part)]).replace("--m; charset=koi8-r", "--m");
    let text = text.replace('\n', "\r\n").into_bytes();
    let at = text.windows(4).position(|w| w == b"NAME").unwrap();
    let bytes = [&text[..at], b"\xfcber", &text[at + 4..]].concat();
    let mime = Mime::read(bytes).unwrap();
    let inside = first_signed(&mime).read().unwrap();
    assert_eq!(inside.message().root().file_name().as_str(), "über.pdf");
    let path = first_signed(&mime).path().unwrap().clone();
    assert_eq!(mime.part(&path).unwrap().file_name().as_str(), "über.pdf");
}

#[test]
fn a_guess_is_not_protected() {
    let is_protected = |text: &str| {
        let mime = read(text);
        let is = mime.message().protection().is_some();
        assert_eq!(
            mime.message()
                .content()
                .blocks
                .iter()
                .any(|b| matches!(b, Block::Protected(_))),
            is
        );
        is
    };
    let good = signed("X: y\n\nsigned");
    assert!(is_protected(&good));
    let large = "z".repeat(MAX_HEADER_BYTES);
    for (from, to) in [
        // The header of the whole has no end.
        ("boundary=sig\n\n", "boundary=sig\ngarbage\n".to_owned()),
        // That of the signed part, and of the signature.
        ("X: y\n\n", "X: y\ngarbage\n\n".to_owned()),
        ("asc\n\nx", "asc\nx".to_owned()),
        // The end is missing.
        ("--sig--", String::new()),
        // Some of a header was not read.
        ("boundary=sig\n\n", format!("boundary=sig\nY: {large}\n\n")),
        ("X: y\n\n", format!("X: y\nY: {large}\n\n")),
        // What it says it is does not go with the signature.
        (
            "application/pgp-signature\"",
            "application/pkcs7-signature\"".to_owned(),
        ),
        ("application/pgp-signature\"", "x\"".to_owned()),
    ] {
        let text = good.replacen(from, &to, 1);
        assert_ne!(text, good);
        assert!(!is_protected(&text), "{}", &to[..to.len().min(40)]);
    }
    // In capitals, and not said at all.
    assert!(is_protected(&good.replacen(
        "application/pgp-signature\"",
        "Application/PGP-Signature\"",
        1
    )));
    assert!(is_protected(&good.replacen(
        " protocol=\"application/pgp-signature\";",
        "",
        1
    )));
}

#[test]
fn nothing_hides_in_an_encrypted_part() {
    let encrypted = |version: &str, more: &str| {
        read(&format!(
            "Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=e\n\n--e\n{version}\n--e\nContent-Type: application/octet-stream\n\ndata\n{more}--e--\n"
        ))
    };
    let version = "Content-Type: application/pgp-encrypted\n\nVersion: 1\n";
    let mime = encrypted(version, "");
    assert!(matches!(
        mime.message().protection(),
        Some(Protection::PgpEncrypted { .. })
    ));
    assert_eq!(mime.message().content().files.len(), 0);
    // What is no OpenPGP message is a list of files.
    for (version, more, files) in [
        ("Content-Type: application/pdf; name=a.pdf\n\nx", "", 2),
        (
            "Content-Type: application/pgp-encrypted; name=a.exe\n\nMZ",
            "",
            2,
        ),
        (version, "--e\nContent-Type: application/pdf\n\nx\n", 3),
    ] {
        let mime = encrypted(version, more);
        assert!(mime.message().protection().is_none());
        let content = mime.message().content();
        assert_eq!(content.files.len(), files);
        assert!(
            content
                .files
                .iter()
                .all(|file| file.role == FileRole::Attachment)
        );
    }
    let other =
        read("Content-Type: application/pkcs7-mime; smime-type=certs-only; name=a.p7c\n\nx");
    assert_eq!(other.message().content().files.len(), 1);
}

#[test]
fn layers_have_an_end() {
    let mut text = signed("\ninnermost");
    for level in 0..MAX_LAYERS {
        text = signed(&text)
            .replace("sig\"", "x\"")
            .replace("=sig", &format!("=s{level}"));
        text = text.replace("--sig", &format!("--s{level}"));
    }
    let mut mime = read(&text);
    for _ in 0..MAX_LAYERS {
        mime = first_signed(&mime).read().unwrap();
    }
    assert_eq!(first_signed(&mime).read().unwrap_err(), ReadError::TooDeep);
    assert_eq!(
        mime.read_inside(Vec::new()).unwrap_err(),
        ReadError::TooDeep
    );
    // What was decrypted may have no header.
    let inside = read("X: y\n\n").read_inside(b"\r\ntext".to_vec()).unwrap();
    assert_eq!(blocks(&inside.message().content()), ["text"]);
    let inside = read("X: y\n\n").read_inside(b"only text".to_vec()).unwrap();
    assert_eq!(blocks(&inside.message().content()), ["only text"]);
}

#[test]
fn everybody_a_message_is_from_is_known() {
    for (from, address, count) in [
        (
            "boss@bank.example, evil@attacker.example",
            "boss@bank.example",
            2,
        ),
        (
            "\"boss@bank.example\", <evil@attacker.example>",
            "evil@attacker.example",
            2,
        ),
        ("Team: a@example.com, b@example.com;", "a@example.com", 2),
        ("a@example.com\nFrom: b@example.com", "a@example.com", 2),
        ("\nFrom: b@example.com", "b@example.com", 1),
    ] {
        let mime = read(&format!("From: {from}\n\n"));
        let message = mime.message();
        assert_eq!(message.from().unwrap().address.as_str(), address, "{from}");
        assert_eq!(message.from_all().mailboxes.len(), count);
        assert!(message.has_several_from());
    }
    let mime = read("From: \"Weber, Mara\" <mara@example.com> (Office)\n\n");
    assert!(!mime.message().has_several_from());
    let mime = read("From: Mara\n\n");
    assert_eq!(mime.message().from().unwrap().name.as_str(), "Mara");
}

#[test]
fn nothing_that_came_is_out_of_sight() {
    let related = |html: &str, header: &str| {
        let html = format!("Content-Type: text/html\n\n{html}");
        let file = format!("{header}\nContent-ID: <q>\n\nGIF89a");
        let text = mixed("r", &[&html, &file]).replace("multipart/mixed", "multipart/related");
        read(&text).message().content().files.remove(0).role
    };
    let shown = "<img src=\"cid:q\">";
    assert_eq!(related(shown, "Content-Type: image/gif"), FileRole::Inline);
    for (html, header) in [
        (
            "<!-- cid:q --><!-- \"cid:q\" -->",
            "Content-Type: image/gif",
        ),
        ("<p title=\"cid:q\">", "Content-Type: image/gif"),
        (shown, "Content-Type: application/hta; name=invoice.hta"),
        (shown, "Content-Type: image/gif; name=invoice.hta"),
        (shown, "Content-Type: text/html; name=a.gif"),
    ] {
        assert_eq!(
            related(html, header),
            FileRole::Attachment,
            "{html} {header}"
        );
    }

    // The plain text is not all the HTML says, so it is not offered as the text, but listed.
    let versions = "Content-Type: multipart/alternative; boundary=a\n\n--a\n\nplain\n--a\nContent-Type: text/html\n\n<p>1\n--a--";
    let mime = read(&mixed("m", &[versions, "Content-Type: text/html\n\n<p>2"]));
    let content = mime.message().content();
    assert_eq!(blocks(&content), ["<p>1<p>2"]);
    assert_eq!(content.files[0].role, FileRole::Alternative);
    assert_eq!(content.files[0].path.to_string(), "1.1");
}

proptest! {
    /// Whatever stands around a signed part, its bytes and its text are the same, and none of the other
    /// text is in it.
    #[test]
    fn a_signed_part_is_the_same_everywhere(
        before in prop::collection::vec("[a-z <>!-]{1,20}", 0..3),
        after in prop::collection::vec("[a-z <>!-]{1,20}", 0..3),
        is_html in any::<bool>(),
    ) {
        let kind = if is_html { "Content-Type: text/html\n\n" } else { "\n" };
        let part = format!("{kind}SIGNED");
        let frame = signed(&part);
        let all = before.iter().chain(&after).map(|text| format!("{kind}{text}")).collect::<Vec<_>>();
        let (first, last) = all.split_at(before.len());
        let parts = first.iter().map(String::as_str)
            .chain([frame.as_str()])
            .chain(last.iter().map(String::as_str))
            .collect::<Vec<_>>();
        let mime = read(&mixed("m", &parts));
        let signed = first_signed(&mime);
        let bytes = part.replace('\n', "\r\n").into_bytes();
        prop_assert_eq!(signed.raw(), bytes);
        prop_assert_eq!(blocks(&signed.read().unwrap().message().content()), ["SIGNED"]);
        let blocks = blocks(&mime.message().content());
        prop_assert!(blocks.iter().all(|block| !block.contains("SIGNED")));
        prop_assert_eq!(blocks.len(), 1 + usize::from(!before.is_empty()) + usize::from(!after.is_empty()));
    }
}
