//! One message after the other: what comes out of what Outlook keeps.

#![expect(clippy::unwrap_used, reason = "the helpers of tests")]

mod maker;
mod support;

use maker::{
    Attachment, Coding, File, Folder, LAYOUTS, Layout, Message, Props, Val, filling, props, text,
    ticks,
};
use my_mail_mime::{FileRole, Mime, Part, Protection, SmimeKind};
use my_mail_model::SafeFileName;
use my_mail_pst::{
    Body, Damage, Header, ItemKind, Loss, LossKind, MessageError, MessageId, Options, Output,
    Patch, Pst, Written,
};
use support::{DAY, Open, mail, next, open, read, recipient};

/// The name of a part that is a file.
trait Named {
    fn given_name(&self) -> Option<SafeFileName>;
}

impl Named for Part<'_> {
    fn given_name(&self) -> Option<SafeFileName> {
        self.disposition().map(|_| self.file_name())
    }
}

fn first() -> MessageId {
    MessageId::from_number(0x10000 << 5 | 4)
}

fn holding(message: Message) -> Open {
    let folder = Folder::new(0x500, "Inbox").messages([message]);
    open(
        File::new(Layout::Unicode, Coding::Permute)
            .folders([folder])
            .make()
            .bytes,
    )
}

/// Writes one message.
fn go(message: Message) -> (Written, Vec<u8>) {
    support::written(&mut holding(message), first())
}

/// One message with other properties; `None` takes one away.
fn with<const N: usize>(changes: [(u16, Option<Val>); N]) -> Message {
    let mut message = mail("Offer for the hall");
    for (id, value) in changes {
        match value {
            Some(value) => message.props.insert(id, value),
            None => message.props.remove(&id),
        };
    }
    message
}

fn header(message: &[u8]) -> String {
    let text = String::from_utf8(message.to_vec()).unwrap();
    text.split_once("\r\n\r\n").unwrap().0.to_owned() + "\r\n"
}

fn kinds(told: &Written) -> Vec<(LossKind, Option<&str>)> {
    told.losses
        .iter()
        .map(|loss| (loss.what, loss.name.as_deref()))
        .collect()
}

/// The text a reader shows: its HTML, or its plain text.
fn shown(mime: &Mime) -> (Option<String>, Option<String>) {
    let part = |kind: &str| {
        let part = mime
            .parts()
            .find(|part| part.media_type().as_str() == kind)?;
        Some(part.text()?.text)
    };
    (part("text/html"), part("text/plain"))
}

fn file(name: &str, data: Val) -> Attachment {
    Attachment {
        props: props([(0x3705, Val::I32(1)), (0x3707, text(name)), (0x3701, data)]),
        ..Attachment::default()
    }
}

#[test]
fn a_plain_message() {
    let (told, message) = go(mail("Offer for the hall"));
    let id = told.has_made_number.then(|| header(&message)).unwrap();
    let id = id
        .lines()
        .find_map(|line| line.strip_prefix("Message-ID: "))
        .unwrap()
        .to_owned();
    assert_eq!(
        String::from_utf8(message).unwrap(),
        format!(
            "Date: Mon, 03 Mar 2014 10:12:00 +0000\r\n\
             From: Mara Weber <mara@example.com>\r\n\
             To: Alex Novak <alex@example.org>\r\n\
             Subject: Offer for the hall\r\n\
             Message-ID: {id}\r\n\
             MIME-Version: 1.0\r\n\
             Content-Type: text/plain; charset=utf-8\r\n\
             Content-Transfer-Encoding: 7bit\r\n\
             \r\n\
             Hello Alex,\r\nthe offer is attached.\r\n"
        )
        .replace(", 03 Mar", ", 3 Mar")
    );
    assert!(id.ends_with("@example.com>"));
    assert_eq!(told.header, Header::Made);
    assert_eq!(told.body, Body::Plain);
    assert_eq!(told.date.unwrap().unix_millis(), DAY + 5000);
    assert_eq!(told.subject.as_deref(), Some("Offer for the hall"));
    assert!(told.is_read && !told.is_draft);
    assert_eq!(told.losses, []);
}

#[test]
fn the_same_message_is_the_same_every_time() {
    let one = go(mail("a")).1;
    assert_eq!(go(mail("a")).1, one);
    // A number of its own for each that is not the same.
    let id = |message: &[u8]| {
        read(message)
            .message()
            .message_id()
            .unwrap()
            .as_str()
            .to_owned()
    };
    let changes = [
        with([(0x0037, Some(text("a"))), (0x1000, Some(text("other")))]),
        with([(0x0037, Some(text("b")))]),
        with([(0x0037, Some(text("a"))), (0x0039, Some(ticks(DAY + 1)))]),
        with([(0x0037, Some(text("a"))), (0x0042, Some(text("Mara")))]),
    ];
    for changed in changes {
        assert_ne!(id(&go(changed).1), id(&one));
    }
}

#[test]
fn the_header_it_came_with_is_kept() {
    let kept = "Microsoft Mail Internet Headers Version 2.0\r\n\
                Received: from mx.example.org by example.com;\r\n\tMon, 3 Mar 2014 10:12:05 +0000\r\n\
                From: =?utf-8?q?M=C3=A4ra?= <mara@example.com>\r\nTo: alex@example.org\r\n\
                Subject: Offer\r\nDate: Mon, 3 Mar 2014 11:12:00 +0100\r\n\
                Message-ID: <1@example.com>\r\nMIME-Version: 1.0\r\n\
                Content-Type: multipart/mixed;\r\n\tboundary=\"x\"\r\nX-Spam: no\r\n\r\n";
    let (told, message) = go(with([(0x007d, Some(text(kept)))]));
    assert_eq!((told.header, told.has_made_number), (Header::Kept, false));
    let written = header(&message);
    let start = kept
        .split_once("\r\n")
        .unwrap()
        .1
        .split_once("MIME-Version")
        .unwrap()
        .0;
    assert!(written.starts_with(start), "{written}");
    assert!(written.contains("X-Spam: no\r\nMIME-Version: 1.0\r\nContent-Type: text/plain"));
    assert!(!written.contains("multipart"));
    // What was missing is added, and nothing else.
    let some = "From: mara@example.com\r\nReceived: x\r\n";
    let mut message = with([(0x007d, Some(text(some)))]);
    message
        .recipients
        .push(recipient(3, "Kim", "kim@example.net"));
    let (told, message) = go(message);
    assert_eq!((told.header, told.has_made_number), (Header::Kept, true));
    let written = header(&message);
    assert!(written.starts_with(some));
    for field in [
        "Date: Mon, 3 Mar 2014",
        "Subject: Offer for",
        "Message-ID: <",
        "Bcc: Kim <kim@example.net>",
    ] {
        assert!(written.contains(field), "{written}");
    }
    assert!(!written.contains("\r\nTo:"));
    // A rest of a header is none.
    for rest in [
        "X-A: b\r\n",
        "From: a@example.com\r\n",
        "no header at all",
        "\r\n",
    ] {
        assert_eq!(
            go(with([(0x007d, Some(text(rest)))])).0.header,
            Header::Made
        );
    }
}

#[test]
fn a_header_that_is_too_large_is_made_anew() {
    let many = format!(
        "From: a@example.com\r\nReceived: x\r\n{}",
        "X-A: b\r\n".repeat(150_000)
    );
    let (told, message) = go(with([(0x007d, Some(text(&many)))]));
    assert_eq!(told.header, Header::Made);
    read(&message);
    // One field that cannot be broken into lines is left out by name.
    let long = format!(
        "From: a@example.com\r\nReceived: x\r\nTo: alex@example.org\r\nX-Long:{}\r\n",
        "y".repeat(2000)
    );
    let (told, message) = go(with([(0x007d, Some(text(&long)))]));
    assert_eq!(kinds(&told), [(LossKind::Details, Some("X-Long"))]);
    assert!(!header(&message).contains("X-Long"));
}

#[test]
fn dates_from_where_they_are() {
    let never = Val::Time(0x0cb3_4557_a3dd_4000);
    let date = |told: &Written| told.date.map(my_mail_model::Timestamp::unix_millis);
    let (told, message) = go(with([(0x0039, None)]));
    assert_eq!(date(&told), Some(DAY + 5000));
    assert!(header(&message).contains("10:12:05"));
    let (told, _) = go(with([(0x0e06, Some(never.clone()))]));
    assert_eq!(date(&told), Some(DAY));
    let (told, message) = go(with([(0x0e06, None), (0x0039, Some(never))]));
    assert_eq!(date(&told), None);
    assert!(!header(&message).contains("Date:"));
    read(&message);
    let kept = "From: a@example.com\r\nDate: Mon, 3 Mar 2014 11:12:00 +0100\r\n";
    let (told, _) = go(with([
        (0x0e06, None),
        (0x0039, None),
        (0x007d, Some(text(kept))),
    ]));
    assert_eq!(date(&told), Some(DAY));
}

#[test]
fn everybody_is_named() {
    let mut message = with([
        (0x0c1a, Some(text("Office"))),
        (0x0c1e, Some(text("SMTP"))),
        (0x0c1f, Some(text("office@example.com"))),
        (0x0017, Some(Val::I32(2))),
        (0x0036, Some(Val::I32(3))),
        (0x1035, Some(text("<own@example.com>"))),
        (0x1042, Some(text("<before@example.com>"))),
        (
            0x1039,
            Some(text("<first@example.com> <before@example.com>")),
        ),
        (0x0037, Some(text("\u{1}\u{5}Re: Grüße"))),
    ]);
    message.recipients = vec![
        recipient(1, "Alex Novak", "alex@example.org"),
        recipient(2, "Kim, \"K\"", "kim@example.net"),
        recipient(3, "", "hidden@example.net"),
        recipient(0x1000_0001, "'Büro'", "büro@bücher.example"),
    ];
    let (told, message) = go(message);
    assert_eq!(told.losses, []);
    assert_eq!(told.subject.as_deref(), Some("Re: Grüße"));
    assert!(!told.has_made_number);
    let mime = read(&message);
    let view = mime.message();
    assert_eq!(view.subject().as_str(), "Re: Grüße");
    assert_eq!(view.from().unwrap().address.as_str(), "mara@example.com");
    assert_eq!(
        view.sender().unwrap().address.as_str(),
        "office@example.com"
    );
    assert_eq!(view.message_id().unwrap().as_str(), "<own@example.com>");
    let written = header(&message);
    for field in [
        "Importance: high\r\n",
        "Sensitivity: Company-Confidential\r\n",
        "In-Reply-To: <before@example.com>\r\n",
        "References: <first@example.com> <before@example.com>\r\n",
        "Cc: \"Kim, \\\"K\\\"\" <kim@example.net>\r\n",
        "Bcc: hidden@example.net\r\n",
    ] {
        assert!(written.contains(field), "{field}: {written}");
    }
}

#[test]
fn an_address_is_never_made_up() {
    let place = "/o=Example/ou=First/cn=Recipients/cn=mara";
    let exchange = |name: &str, more: Vec<(u16, Val)>| {
        let mut own = recipient(1, name, place);
        own.insert(0x3002, text("EX"));
        own.extend(more);
        own
    };
    let one_off = {
        let mut id = vec![0; 4];
        id.extend([
            0x81, 0x2b, 0x1f, 0xa4, 0xbe, 0xa3, 0x10, 0x19, 0x9d, 0x6e, 0, 0xdd, 1, 0xf, 0x54, 2,
        ]);
        id.extend([0, 0, 1, 0x90]);
        for part in ["Lee", "SMTP", "lee@example.net"] {
            id.extend(part.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        }
        id
    };
    let mut message = with([
        (0x0064, Some(text("EX"))),
        (0x0065, Some(text(place))),
        (0x5d02, Some(text("mara@example.com"))),
        (
            0x004f,
            Some(Val::Bin({
                let mut list = vec![1, 0, 0, 0, 0, 0, 0, 0];
                list.extend(u32::try_from(one_off.len()).unwrap().to_le_bytes());
                list.extend(&one_off);
                list
            })),
        ),
    ]);
    message.recipients = vec![
        exchange("Alex Novak", vec![(0x39fe, text("alex@example.org"))]),
        exchange("Lee", vec![(0x0fff, Val::Bin(one_off))]),
        exchange("Öz, Kim", vec![]),
        exchange("", vec![]),
    ];
    let (told, message) = go(message);
    assert_eq!(
        kinds(&told),
        [
            (LossKind::Address, Some("Öz, Kim")),
            (LossKind::Address, Some("mara"))
        ]
    );
    let written = header(&message);
    assert!(written.contains("From: Mara Weber <mara@example.com>\r\n"));
    assert!(written.contains("Reply-To: Lee <lee@example.net>\r\n"));
    let unfolded = written.replace("\r\n ", " ");
    assert!(
        unfolded.contains("To: Alex Novak <alex@example.org>, Lee <lee@example.net>, =?utf-8?"),
        "{unfolded}"
    );
    assert!(unfolded.contains("?=:;, mara:;\r\n"), "{unfolded}");
    assert!(!written.contains("invalid") && !written.contains("/o="));
    let mime = read(&message);
    assert_eq!(mime.message().to().mailboxes.len(), 2);

    // Nobody at all.
    let nobody = with([(0x0042, None), (0x0064, None), (0x0065, None)]);
    let nobody = Message {
        recipients: Vec::new(),
        ..nobody
    };
    let (_, message) = go(nobody);
    assert!(
        header(&message).contains("From: Unknown sender:;\r\n"),
        "{}",
        header(&message)
    );
    assert!(!header(&message).contains("\r\nTo:"));
    // Only a name.
    let (told, message) = go(with([(0x0064, None), (0x0065, None)]));
    assert_eq!(kinds(&told), [(LossKind::Address, Some("Mara Weber"))]);
    assert!(header(&message).contains("From: Mara Weber:;\r\n"));
}

#[test]
fn html_with_its_code_page_and_pictures() {
    let html =
        b"<html><body>Gr\xfc\xdfe <b>\xfe</b><img src=\"cid:bild%401\"></body></html>".to_vec();
    let mut message = with([
        (0x1013, Some(Val::Bin(html))),
        (0x3fde, Some(Val::I32(1254))),
        (0x1016, Some(Val::I32(3))),
    ]);
    let mut picture = file("bild.png", Val::Bin(b"\x89PNG\r\n\x1a\npicture".to_vec()));
    picture.props.insert(0x3712, text("<bild@1>"));
    picture.props.insert(0x370e, text("image/png"));
    let mut other = file("other.png", Val::Bin(b"\x89PNG\r\n\x1a\nother".to_vec()));
    other.props.insert(0x3712, text("other@1"));
    message.attachments = vec![picture, other];
    let (told, message) = go(message);
    assert_eq!((told.body, told.losses.len()), (Body::Html, 0));
    let mime = read(&message);
    let (html, plain) = shown(&mime);
    assert!(html.unwrap().contains("Grüße <b>ş</b>"));
    assert_eq!(
        plain.as_deref(),
        Some("Hello Alex,\r\nthe offer is attached.\r\n")
    );
    let content = mime.message().content();
    let roles = content
        .files
        .iter()
        .map(|file| (file.name.as_str(), file.role));
    assert_eq!(
        roles.collect::<Vec<_>>(),
        [
            ("bild.png", FileRole::Inline),
            ("other.png", FileRole::Attachment)
        ]
    );
    // Without plain text one is made.
    let (_, message) = go(with([
        (0x1000, None),
        (0x1013, Some(Val::Bin(b"<p>One</p><p>Two</p>".to_vec()))),
    ]));
    assert_eq!(shown(&read(&message)).1.unwrap().trim(), "One\r\nTwo");
}

/// Rich text as it is without packing.
fn rich(text: &str) -> Val {
    let mut bytes = u32::try_from(text.len() + 12)
        .unwrap()
        .to_le_bytes()
        .to_vec();
    bytes.extend(u32::try_from(text.len()).unwrap().to_le_bytes());
    bytes.extend(b"MELA\0\0\0\0");
    bytes.extend(text.bytes());
    Val::Bin(bytes)
}

#[test]
fn rich_text_gives_what_it_was_made_of() {
    let html = "{\\rtf1\\ansi\\fromhtml1 {\\*\\htmltag <p>}Gr\\'fc\\'dfe{\\*\\htmltag </p>}}";
    let (told, message) = go(with([(0x1000, None), (0x1009, Some(rich(html)))]));
    assert_eq!((told.body, told.losses.len()), (Body::HtmlInRichText, 0));
    let (html, plain) = shown(&read(&message));
    assert_eq!(html.unwrap().trim_end(), "<p>Grüße</p>");
    assert_eq!(plain.unwrap().trim_end(), "Grüße");

    let plain = "{\\rtf1\\ansi\\fromtext One\\par Two}";
    let (told, message) = go(with([(0x1000, None), (0x1009, Some(rich(plain)))]));
    assert_eq!((told.body, told.losses.len()), (Body::Plain, 0));
    assert_eq!(
        shown(&read(&message)),
        (None, Some("One\r\nTwo\r\n".to_owned()))
    );

    let own = "{\\rtf1\\ansi{\\b One}\\par Two}";
    let (told, message) = go(with([(0x1000, None), (0x1009, Some(rich(own)))]));
    assert_eq!((told.body, told.losses.len()), (Body::RichText, 0));
    let mime = read(&message);
    let part = mime
        .parts()
        .find(|part| part.given_name().is_some())
        .unwrap();
    assert_eq!(part.given_name().unwrap().as_str(), "message.rtf");
    assert_eq!(part.decode(), own.as_bytes());
    let plain = mime
        .parts()
        .find(|part| part.media_type().as_str() == "text/plain");
    assert_eq!(plain.unwrap().text().unwrap().text, "One\r\nTwo");

    // Plain text that says that it is the original needs none of it, and neither does HTML.
    let (told, _) = go(with([
        (0x1016, Some(Val::I32(1))),
        (0x1009, Some(rich(own))),
    ]));
    assert_eq!(told.body, Body::Plain);
    let (told, _) = go(with([
        (0x1013, Some(text("<p>a"))),
        (0x1009, Some(Val::Bin(b"junk".to_vec()))),
    ]));
    assert_eq!((told.body, told.losses.len()), (Body::Html, 0));
}

#[test]
fn a_text_that_is_lost_is_told() {
    let junk = || Some(Val::Bin(b"junk that is no rich text".to_vec()));
    let (told, _) = go(with([(0x1009, junk())]));
    assert_eq!(
        (told.body, kinds(&told)),
        (Body::Plain, vec![(LossKind::Look, None)])
    );
    let (told, message) = go(with([(0x1000, None), (0x1009, junk())]));
    assert_eq!(
        (told.body, kinds(&told)),
        (Body::None, vec![(LossKind::Text, None)])
    );
    read(&message);
    let (told, _) = go(with([(0x1013, Some(Val::Dangling(0x102)))]));
    assert_eq!(
        (told.body, kinds(&told)),
        (Body::Plain, vec![(LossKind::Look, None)])
    );
    let (told, _) = go(with([(0x1000, Some(Val::Dangling(0x1f)))]));
    assert_eq!(
        (told.body, kinds(&told)),
        (Body::None, vec![(LossKind::Text, None)])
    );
    // Without any there is nothing to tell.
    let (told, _) = go(with([(0x1000, None)]));
    assert_eq!((told.body, told.losses.len()), (Body::None, 0));
    // Packed text that ends early.
    let mut cut = rich("{\\rtf1\\ansi\\fromtext One}");
    if let Val::Bin(bytes) = &mut cut {
        bytes[4] += 9;
    }
    let (told, message) = go(with([(0x1000, None), (0x1009, Some(cut))]));
    assert_eq!(
        (told.body, kinds(&told)),
        (Body::Plain, vec![(LossKind::Text, None)])
    );
    assert!(shown(&read(&message)).1.unwrap().starts_with("One"));
}

#[test]
fn a_text_that_is_very_long() {
    let long = "x".repeat(17 * 1024 * 1024);
    let (told, message) = go(with([(0x1013, Some(Val::Bin(long.clone().into_bytes())))]));
    assert_eq!((told.body, told.losses.len()), (Body::Plain, 0));
    let mime = read(&message);
    let part = mime
        .parts()
        .find(|part| part.given_name().is_some())
        .unwrap();
    assert_eq!(part.given_name().unwrap().as_str(), "message.html");
    assert_eq!(part.decode(), long.as_bytes());
    let (told, message) = go(with([(0x1000, Some(Val::Str8(long.into_bytes())))]));
    assert_eq!(
        (told.body, kinds(&told)),
        (Body::Plain, vec![(LossKind::Text, None)])
    );
    assert!(message.len() > 16 * 1024 * 1024);
}

#[test]
fn files_of_every_size() {
    for layout in LAYOUTS {
        let sizes = [0, 1, 57, 3580, 3581, 8176, 8180, 65_512, 70_000, 9_000_000];
        let mut message = mail("Files");
        message.attachments = sizes
            .iter()
            .map(|size| {
                let name = format!("{size}.bin");
                // Small ones are in the heap, the others in nodes of their own.
                if *size < 10_000 {
                    file(&name, Val::Bin(filling(0, usize::try_from(*size).unwrap())))
                } else {
                    file(&name, Val::Fill(*size))
                }
            })
            .collect();
        let folder = Folder::new(0x500, "Inbox").messages([message]);
        let mut pst = open(
            File::new(layout, Coding::Cyclic)
                .folders([folder])
                .make()
                .bytes,
        );
        let (told, message) = support::written(&mut pst, first());
        assert_eq!(told.losses, []);
        let mime = read(&message);
        let files = mime
            .parts()
            .filter(|part| part.given_name().is_some())
            .collect::<Vec<_>>();
        assert_eq!(files.len(), sizes.len());
        for (part, size) in files.iter().zip(sizes) {
            assert_eq!(part.given_name().unwrap().as_str(), format!("{size}.bin"));
            assert!(
                part.decode() == filling(0, usize::try_from(size).unwrap()),
                "{size}"
            );
        }
    }
}

#[test]
fn files_of_every_kind() {
    let method = |number: i32, more: Vec<(u16, Val)>| {
        let mut own = props([(0x3705, Val::I32(number))]);
        own.extend(more);
        Attachment {
            props: own,
            ..Attachment::default()
        }
    };
    let data = || (0x3701, Val::Bin(b"data".to_vec()));
    let mut message = mail("Files");
    message.attachments = vec![
        method(
            1,
            vec![
                (0x3704, text("SHORT~1.PDF")),
                (0x3707, text("Long name.pdf")),
                data(),
            ],
        ),
        method(1, vec![(0x3704, text("SHORT.TXT")), data()]),
        method(1, vec![(0x3001, text("Shown.zip")), data()]),
        method(0, vec![data()]),
        method(
            1,
            vec![
                (0x3707, text("mail.eml")),
                (0x370e, text("message/rfc822")),
                data(),
            ],
        ),
        method(6, vec![data()]),
        method(
            7,
            vec![
                (0x3707, text("Plan.docx")),
                (0x370d, text("https://files.example.com/plan")),
            ],
        ),
        method(
            2,
            vec![
                (0x3707, text("Old.doc")),
                (0x3708, text("\\\\server\\old.doc")),
            ],
        ),
        method(4, vec![(0x3707, text("Copy.doc")), data()]),
        method(2, vec![(0x3707, text("Nowhere.doc"))]),
        method(1, vec![(0x3707, text("Gone.pdf"))]),
        method(
            1,
            vec![(0x3707, text("Broken.pdf")), (0x3701, Val::Dangling(0x102))],
        ),
        // Two with one name are two.
        method(1, vec![(0x3707, text("Gone.pdf"))]),
        Attachment {
            is_missing: true,
            ..file("Row only.pdf", Val::Bin(Vec::new()))
        },
    ];
    let (told, message) = go(message);
    let mime = read(&message);
    let files = mime.parts().filter(|part| part.given_name().is_some());
    let files = files.map(|part| {
        assert_eq!(part.decode(), b"data");
        (
            part.given_name().unwrap().as_str().to_owned(),
            part.media_type().as_str().to_owned(),
        )
    });
    let expected = [
        ("Long name.pdf", "application/pdf"),
        ("SHORT.TXT", "text/plain"),
        ("Shown.zip", "application/zip"),
        ("attachment", "application/octet-stream"),
        ("mail.eml", "application/octet-stream"),
        ("object.ole", "application/octet-stream"),
        ("Copy.doc", "application/msword"),
    ];
    let expected = expected.map(|(name, kind)| (name.to_owned(), kind.to_owned()));
    assert_eq!(files.collect::<Vec<_>>(), expected);
    assert_eq!(
        kinds(&told),
        [
            (LossKind::Link, Some("https://files.example.com/plan")),
            (LossKind::Link, Some("\\\\server\\old.doc")),
            (LossKind::Link, Some("Nowhere.doc")),
            (LossKind::File, Some("Gone.pdf")),
            (LossKind::File, Some("Broken.pdf")),
            (LossKind::File, Some("Gone.pdf")),
            (LossKind::File, Some("Row only.pdf")),
        ]
    );
    // The message says that it has files, and there are none.
    let (told, _) = go(with([(0x0e07, Some(Val::I32(0x11)))]));
    assert_eq!(kinds(&told), [(LossKind::File, None)]);
}

/// A message attached to another.
fn attached(message: Message, name: Option<&str>) -> Attachment {
    let mut own = props([(0x3705, Val::I32(5))]);
    if let Some(name) = name {
        own.insert(0x3001, text(name));
    }
    Attachment {
        props: own,
        message: Some(Box::new(message)),
        is_missing: false,
    }
}

#[test]
fn messages_in_messages() {
    let mut inner = mail("Inner");
    inner.attachments = vec![
        file("deep.bin", Val::Fill(100_000)),
        attached(mail("Innermost"), None),
    ];
    // The same message twice: the lines between their parts are not the same.
    let mut outer = mail("Outer");
    outer.attachments = vec![
        attached(inner.clone(), Some("First")),
        attached(inner, None),
    ];
    let (told, message) = go(outer);
    assert_eq!(told.losses, []);
    let mime = read(&message);
    let names = mime
        .parts()
        .filter_map(|part| Some(part.given_name()?.as_str().to_owned()));
    assert_eq!(
        names.collect::<Vec<_>>(),
        [
            "First.eml",
            "deep.bin",
            "Innermost.eml",
            "Inner.eml",
            "deep.bin",
            "Innermost.eml"
        ]
    );
    let subjects = mime
        .parts()
        .filter_map(|part| Some(part.message()?.subject().as_str().to_owned()));
    let subjects = subjects.collect::<Vec<_>>();
    assert_eq!(subjects.iter().filter(|own| *own == "Innermost").count(), 2);
    for part in mime.parts().filter(|part| {
        part.given_name()
            .is_some_and(|own| own.as_str() == "deep.bin")
    }) {
        assert!(part.decode() == filling(0, 100_000));
    }
    let ends = String::from_utf8(message).unwrap();
    let boundaries = ends
        .split("boundary=\"")
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap());
    let boundaries = boundaries.collect::<Vec<_>>();
    let different = boundaries.iter().collect::<std::collections::HashSet<_>>();
    assert_eq!((boundaries.len(), different.len()), (3, 3));
}

#[test]
fn messages_in_each_other_end_somewhere() {
    let mut message = mail("0");
    for depth in 1..20 {
        let mut outer = mail(&depth.to_string());
        outer.attachments = vec![attached(message, Some(&format!("in {depth}")))];
        message = outer;
    }
    let (told, message) = go(message);
    assert_eq!(kinds(&told), [(LossKind::Message, Some("in 3"))]);
    assert_eq!(
        read(&message)
            .parts()
            .filter(|part| part.message().is_some())
            .count(),
        16
    );
    // One whose object is not there.
    let mut outer = mail("a");
    outer.attachments = vec![attached(mail("b"), Some("b"))];
    outer.attachments[0].message = None;
    outer.attachments[0]
        .props
        .insert(0x3701, Val::Object(0x8004, 0));
    assert_eq!(kinds(&go(outer).0), [(LossKind::Message, Some("b"))]);
}

const SIGNED: &str = "MIME-Version: 1.0\r\nContent-Type: multipart/signed;\r\n protocol=\"application/pkcs7-signature\"; micalg=sha-256;\r\n boundary=\"b1\"\r\n\r\n\
    --b1\r\nContent-Type: text/plain\r\n\r\nGr\u{fc}\u{df}e  \r\n--b1\r\nContent-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\n\r\nMAA=\r\n--b1--\r\n";

fn protected(class: &str, data: Vec<u8>, more: Vec<(u16, Val)>) -> Message {
    let mut message = with([(0x001a, Some(text(class))), (0x1000, None)]);
    message.props.extend(more);
    let mut own = file("smime.p7m", Val::Bin(data));
    own.props.insert(0x370e, text("multipart/signed"));
    message.attachments = vec![own];
    message
}

#[test]
fn a_signed_message_is_not_changed() {
    let bytes = SIGNED
        .chars()
        .map(|c| u8::try_from(c).unwrap())
        .collect::<Vec<_>>();
    let (told, message) = go(protected(
        "IPM.Note.SMIME.MultipartSigned",
        bytes.clone(),
        vec![],
    ));
    assert_eq!((told.body, told.losses.len()), (Body::Original, 0));
    let mark = b"\r\n\r\n--b1";
    let at = |bytes: &[u8]| {
        bytes
            .windows(mark.len())
            .position(|own| own == mark)
            .unwrap()
    };
    assert_eq!(message[at(&message)..], bytes[at(&bytes)..]);
    let mime = Mime::read(message).unwrap();
    assert!(matches!(
        mime.message().protection(),
        Some(Protection::Signed { .. })
    ));
    assert_eq!(mime.message().subject().as_str(), "Offer for the hall");

    // In another message its bytes would not be ASCII, so there it is a file with the same bytes.
    let mut outer = mail("Outer");
    let ascii = SIGNED.replace("\u{fc}\u{df}", "ue");
    outer.attachments = vec![
        attached(
            protected("IPM.Note.SMIME.MultipartSigned", bytes.clone(), vec![]),
            Some("a"),
        ),
        attached(
            protected("IPM.Note.SMIME.MultipartSigned", ascii.into_bytes(), vec![]),
            Some("b"),
        ),
    ];
    let (told, message) = go(outer);
    assert_eq!(told.losses, []);
    assert!(message.is_ascii());
    let mime = read(&message);
    let files = mime.parts().filter(|part| {
        part.given_name()
            .is_some_and(|own| own.as_str().split('.').next_back() == Some("eml"))
    });
    let files = files
        .map(|part| (part.media_type().as_str().to_owned(), part.decode()))
        .collect::<Vec<_>>();
    assert_eq!(files[0].0, "application/octet-stream");
    assert!(files[0].1.ends_with(&bytes[at(&bytes)..]));
    assert_eq!(files[1].0, "message/rfc822");
}

#[test]
fn an_encrypted_message_is_not_changed() {
    let mut data = vec![
        0x30, 0x80, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x03,
    ];
    data.extend(filling(0, 5000));
    for (names, more) in [
        (vec![], vec![]),
        (
            vec![(
                [0x86, 3, 2, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46],
                "content-type".to_owned(),
                0x8003,
            )],
            vec![(
                0x8003,
                text("application/pkcs7-mime; smime-type=enveloped-data; name=x.p7m"),
            )],
        ),
    ] {
        let is_named = !names.is_empty();
        let folder =
            Folder::new(0x500, "Inbox").messages([protected("IPM.Note.SMIME", data.clone(), more)]);
        let mut made = File::new(Layout::Unicode, Coding::Permute).folders([folder]);
        made.names = names;
        let (told, message) = support::written(&mut open(made.make().bytes), first());
        assert_eq!((told.body, told.losses.len()), (Body::Original, 0));
        assert_eq!(header(&message).contains("name=x.p7m"), is_named);
        let mime = read(&message);
        assert!(matches!(
            mime.message().protection(),
            Some(Protection::Smime {
                kind: SmimeKind::Enveloped,
                ..
            })
        ));
        assert_eq!(mime.message().root().decode(), data);
    }
}

#[test]
fn what_only_says_that_it_is_signed_is_an_ordinary_message() {
    for (class, data) in [
        ("IPM.Note.SMIME.MultipartSigned", "no header"),
        ("IPM.Note.SMIME.MultipartSigned", "X: y\r\n\r\nno type"),
        ("IPM.Note.SMIME", "neither"),
    ] {
        let (told, message) = go(protected(class, data.as_bytes().to_vec(), vec![]));
        assert_eq!(told.body, Body::None, "{class}");
        let mime = read(&message);
        let part = mime
            .parts()
            .find(|part| part.given_name().is_some())
            .unwrap();
        assert_eq!(part.decode(), data.as_bytes());
    }
    // Two files are none of it.
    let mut two = protected("IPM.Note.SMIME", vec![1], vec![]);
    two.attachments.push(file("b", Val::Bin(vec![2])));
    assert_eq!(go(two).0.body, Body::None);
    // A text that says so of itself, with the class of an encrypted one.
    let bytes = SIGNED.replace("\u{fc}\u{df}", "ue").into_bytes();
    assert_eq!(
        go(protected("IPM.Note.SMIME", bytes, vec![])).0.body,
        Body::Original
    );
}

#[test]
fn reports_have_a_text() {
    let mut message = with([
        (0x001a, Some(text("REPORT.IPM.Note.NDR"))),
        (0x1000, None),
        (
            0x1001,
            Some(text("Your message did not reach some people.")),
        ),
    ]);
    message.recipients[0].insert(0x0c1b, text("550 5.1.1 unknown"));
    message.recipients.push(recipient(1, "", "kim@example.net"));
    let (told, message) = go(message);
    assert_eq!((told.body, told.losses.len()), (Body::Report, 0));
    assert_eq!(
        shown(&read(&message)).1.unwrap().trim_end(),
        "Your message did not reach some people.\r\n\r\nAlex Novak <alex@example.org>\r\n550 5.1.1 unknown\r\n\r\nkim@example.net"
    );
}

#[test]
fn invitations_come_as_mail_and_other_items_not_at_all() {
    let (told, message) = go(with([(0x001a, Some(text("IPM.Schedule.Meeting.Request")))]));
    assert_eq!(kinds(&told), [(LossKind::Meeting, None)]);
    read(&message);
    for (class, kind) in [
        ("IPM.Appointment", ItemKind::Calendar),
        ("IPM.Contact", ItemKind::Contact),
    ] {
        let mut pst = holding(with([(0x001a, Some(text(class)))]));
        let folder = pst.contents().unwrap().folders[0].id;
        let entry = next(&mut pst, folder, None).unwrap().unwrap();
        assert_eq!(entry.kind, kind);
        let told = pst.write_message(entry.id, &mut Vec::new());
        assert!(matches!(told, Err(MessageError::NotMail(own)) if own == kind));
    }
    // Nothing with this number, and a folder.
    let mut pst = holding(mail("a"));
    for number in [0x999 << 5 | 4, 0x500 << 5 | 2] {
        let told = pst.write_message(MessageId::from_number(number), &mut Vec::new());
        assert!(matches!(
            told,
            Err(MessageError::Damaged(Damage::MissingNode))
        ));
    }
}

#[test]
fn state_and_drafts() {
    let (told, _) = go(with([(0x0e07, Some(Val::I32(8)))]));
    assert!(!told.is_read && told.is_draft);
}

#[test]
fn how_important_and_how_private() {
    for (importance, sensitivity, field, other) in [
        (0, 1, Some("Importance: low"), Some("Sensitivity: Personal")),
        (1, 2, None, Some("Sensitivity: Private")),
        (2, 0, Some("Importance: high"), None),
        (9, 9, None, None),
    ] {
        let (_, message) = go(with([
            (0x0017, Some(Val::I32(importance))),
            (0x0036, Some(Val::I32(sensitivity))),
        ]));
        let written = header(&message);
        for (name, expected) in [("Importance:", field), ("Sensitivity:", other)] {
            let found = written.lines().find(|line| line.starts_with(name));
            assert_eq!(found, expected);
        }
    }
}

#[test]
fn many_files_and_too_many() {
    for layout in LAYOUTS {
        // More than one block of nodes, in each layout.
        let mut message = mail("Files");
        message.attachments = (0..1500_u32)
            .map(|number| {
                file(
                    &format!("{number}.bin"),
                    Val::Bin(number.to_le_bytes().to_vec()),
                )
            })
            .collect();
        let folder = Folder::new(0x500, "Inbox").messages([message]);
        let mut made = File::new(layout, Coding::None).folders([folder]);
        // Three levels of blocks do not exist, so the 4K pages need more nodes to have two.
        made.page_entries = 400;
        let (told, message) = support::written(&mut open(made.make().bytes), first());
        assert_eq!(told.losses, []);
        let mime = read(&message);
        let files = mime.parts().filter(|part| part.given_name().is_some());
        let numbers = files.map(|part| part.decode()).collect::<Vec<_>>();
        let expected = (0..1500_u32).map(|number| number.to_le_bytes().to_vec());
        assert_eq!(numbers, expected.collect::<Vec<_>>());
    }
    let mut message = mail("Files");
    message.attachments = (0..10_002).map(|_| file("a", Val::Bin(vec![1]))).collect();
    assert_eq!(kinds(&go(message).0), [(LossKind::File, None)]);
}

/// The number a message gets.
fn number(message: Message) -> String {
    let mime = read(&go(message).1);
    mime.message().message_id().unwrap().as_str().to_owned()
}

fn all_differ(numbers: &[String]) {
    let different = numbers.iter().collect::<std::collections::HashSet<_>>();
    assert_eq!(different.len(), numbers.len());
}

/// A file that is only a link.
fn link(place: &str) -> Attachment {
    Attachment {
        props: props([
            (0x3705, Val::I32(2)),
            (0x3707, text("a")),
            (0x370d, text(place)),
        ]),
        ..Attachment::default()
    }
}

#[test]
fn messages_that_differ_have_different_numbers() {
    let scan = |name: &str, data: &[u8]| {
        let mut message = mail("Scan");
        message.attachments = vec![file(name, Val::Bin(data.to_vec()))];
        message
    };
    let one = number(scan("scan.pdf", b"contract"));
    assert_eq!(number(scan("scan.pdf", b"contract")), one);
    let mut others = vec![
        number(scan("scan.pdf", b"passport")),
        number(scan("scan2.pdf", b"contract")),
        number(mail("Scan")),
    ];
    let mut message = scan("scan.pdf", b"contract");
    message.recipients[0] = recipient(1, "Alex Novak", "alex@example.net");
    others.push(number(message.clone()));
    message.recipients[0] = recipient(2, "Alex Novak", "alex@example.org");
    others.push(number(message));
    // The file of a message in a message counts as well, and what stands in that.
    for (subject, data) in [("a", b"contract"), ("a", b"passport"), ("b", b"passport")] {
        let mut inner = scan("scan.pdf", data);
        inner.props.insert(0x0037, text(subject));
        let mut outer = mail("Scan");
        outer.attachments = vec![attached(inner, Some("m"))];
        others.push(number(outer));
    }
    // So does what was signed.
    for data in [SIGNED, &SIGNED.replace("MAA=", "MAE=")] {
        let bytes = data.chars().map(|c| u8::try_from(c).unwrap()).collect();
        let (told, message) = go(protected("IPM.Note.SMIME.MultipartSigned", bytes, vec![]));
        assert_eq!(told.body, Body::Original);
        let field = message
            .split(|byte| *byte == b'\n')
            .find(|line| line.starts_with(b"Message-ID"));
        others.push(String::from_utf8(field.unwrap().to_vec()).unwrap());
    }
    others.push(one);
    all_differ(&others);
}

#[test]
fn what_is_in_an_attached_message_changes_the_number() {
    let mut others = Vec::new();
    let inner = |change: &dyn Fn(&mut Message)| {
        let mut inner = mail("a");
        change(&mut inner);
        let mut outer = mail("Scan");
        outer.attachments = vec![attached(inner, Some("m"))];
        number(outer)
    };
    others.push(inner(&|_| {}));
    others.push(inner(&|own| {
        own.recipients[0] = recipient(1, "Kim", "kim@example.net");
    }));
    others.push(inner(&|own| {
        own.recipients.push(recipient(1, "Kim", "kim@example.net"));
    }));
    others.push(inner(&|own| {
        own.recipients[0] = recipient(2, "Alex Novak", "alex@example.org");
    }));
    others.push(inner(&|own| {
        own.props.insert(0x1035, text("<1@example.com>"));
    }));
    others.push(inner(&|own| {
        own.props.insert(0x0017, Val::I32(2));
    }));
    others.push(inner(&|own| {
        own.props.insert(0x001a, text("IPM.Contact"));
    }));
    others.push(inner(&|own| {
        own.attachments = vec![link("//files/one.doc")];
    }));
    others.push(inner(&|own| {
        own.attachments = vec![link("//files/two.doc")];
    }));
    let mut outer = mail("Scan");
    outer.attachments = vec![Attachment {
        message: None,
        ..attached(mail("a"), Some("m"))
    }];
    others.push(number(outer));
    all_differ(&others);
}

#[test]
fn links_and_marks_change_the_number() {
    let mut others = vec![number(mail("Scan")), number(with([]))];
    // Links, also where their names in the list of losses are cut.
    let long = "l".repeat(300);
    for place in [
        "//files/one.doc",
        "//files/two.doc",
        &long,
        &format!("{long}m"),
    ] {
        let mut message = mail("Scan");
        message.attachments = vec![link(place)];
        others.push(number(message));
    }
    // Files and messages of which only the name is there.
    for name in ["one.pdf", "two.pdf"] {
        let mut message = mail("Scan");
        message.attachments = vec![Attachment {
            is_missing: true,
            ..file(name, Val::Bin(vec![1]))
        }];
        others.push(number(message.clone()));
        message.attachments = vec![Attachment {
            message: None,
            ..attached(mail("a"), Some(name))
        }];
        others.push(number(message));
    }
    // Two that look different and read the same.
    for look in ["b", "i"] {
        let look = rich(&format!("{{\\rtf1\\ansi{{\\{look} One}}\\par Two}}"));
        others.push(number(with([(0x1000, None), (0x1009, Some(look))])));
    }
    // How the message itself is marked, and what it answers.
    for (id, value) in [
        (0x0017, Val::I32(2)),
        (0x0036, Val::I32(2)),
        (0x1042, text("<1@example.com>")),
        (0x1039, text("<1@example.com>")),
        (
            0x007d,
            text("From: mara@example.com\r\nReceived: x\r\nX-A: 1\r\n"),
        ),
        (
            0x007d,
            text("From: mara@example.com\r\nReceived: x\r\nX-A: 2\r\n"),
        ),
    ] {
        others.push(number(with([(id, Some(value))])));
    }
    all_differ(&others);
    // The time it came does not: two copies of one message differ in it.
    let other = with([(0x0e06, Some(ticks(DAY + 99_000)))]);
    assert_eq!(number(other), number(with([])));
}

/// Remembers where the number was put, and puts it nowhere.
#[derive(Default)]
struct Forgets {
    bytes: Vec<u8>,
    patches: Vec<(u64, u64, Vec<u8>)>,
    is_broken: bool,
}

impl std::io::Write for Forgets {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.bytes.extend(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Output for Forgets {
    fn patch(&mut self, patch: Patch<'_>) -> std::io::Result<()> {
        if self.is_broken {
            return Err(std::io::Error::other("no way back"));
        }
        let own = (patch.at, patch.size, patch.bytes.to_vec());
        self.patches.push(own);
        Ok(())
    }
}

#[test]
fn the_number_comes_after_the_files() {
    let mut message = mail("Scan");
    message.attachments = vec![file("scan.pdf", Val::Fill(100_000))];
    let mut out = Forgets::default();
    let told = holding(message.clone())
        .write_message(first(), &mut out)
        .unwrap();
    assert!(told.has_made_number);
    let [(at, size, number)] = out.patches.as_slice() else {
        panic!("{:?}", out.patches);
    };
    assert_eq!(*size, out.bytes.len() as u64);
    // Until then there is no number that anybody would take for one.
    let empty = format!("\r\nMessage-ID: {}\r\n", " ".repeat(number.len()));
    assert!(String::from_utf8_lossy(&out.bytes).contains(&empty));
    assert!(read(&out.bytes).message().message_id().is_none());
    let at = usize::try_from(*at).unwrap();
    let mut whole = out.bytes.clone();
    whole[at..at + number.len()].copy_from_slice(number);
    assert_eq!(go(message.clone()).1, whole);
    let number = std::str::from_utf8(number).unwrap();
    let id = read(&whole).message().message_id().unwrap();
    assert_eq!(id.as_str(), number);

    // It is the same behind something else, and in another file with other neighbours.
    let folder = Folder::new(0x500, "Other").messages([mail("Before"), message.clone()]);
    let other = File::new(Layout::Ansi, Coding::Permute).folders([folder]);
    let mut pst = support::open(other.make().bytes);
    let mut out = std::io::Cursor::new(b"From \n".to_vec());
    out.set_position(6);
    let id = MessageId::from_number(0x10001 << 5 | 4);
    pst.write_message(id, &mut out).unwrap();
    assert_eq!(&out.get_ref()[6..], whole);

    // Without it there is no message.
    let mut out = Forgets {
        is_broken: true,
        ..Forgets::default()
    };
    let told = holding(message.clone()).write_message(first(), &mut out);
    assert!(matches!(told, Err(MessageError::Output(_))));

    // One with a number of its own, or without files, is ready as soon as it is written.
    message.props.insert(0x1035, text("<own@example.com>"));
    for message in [message, mail("No files")] {
        let mut out = Forgets::default();
        holding(message).write_message(first(), &mut out).unwrap();
        assert_eq!(out.patches, []);
        assert!(read(&out.bytes).message().message_id().is_some());
    }
}

#[test]
fn the_lines_between_parts_are_made_from_all_that_could_hold_them() {
    // A message that is attached as it came, two deep, in one that has its own number.
    let line = |data: &str| {
        let bytes = data.bytes().collect();
        let signed = protected("IPM.Note.SMIME.MultipartSigned", bytes, vec![]);
        let mut middle = mail("Middle");
        middle.attachments = vec![attached(signed, Some("m"))];
        let mut outer = with([(0x1035, Some(text("<own@example.com>")))]);
        outer.attachments = vec![attached(middle, Some("m"))];
        let (_, message) = go(outer);
        let text = String::from_utf8(message).unwrap();
        let start = text.find("boundary=").unwrap();
        text[start..].lines().next().unwrap().to_owned()
    };
    assert_eq!(line(SIGNED), line(SIGNED));
    assert_ne!(line(SIGNED), line(&SIGNED.replace("MAA=", "MAE=")));
}

#[test]
fn whom_answers_go_to_is_told_when_it_is_no_address() {
    let id = |kind: &str, address: &str| {
        let mut id = vec![0; 4];
        id.extend([
            0x81, 0x2b, 0x1f, 0xa4, 0xbe, 0xa3, 0x10, 0x19, 0x9d, 0x6e, 0, 0xdd, 1, 0xf, 0x54, 2,
        ]);
        id.extend([0, 0, 1, 0x90]);
        for part in ["Kim", kind, address] {
            id.extend(part.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        }
        id
    };
    let directory = {
        let mut id = vec![0; 4];
        id.extend([
            0xdc, 0xa7, 0x40, 0xc8, 0xc0, 0x42, 0x10, 0x1a, 0xb4, 0xb9, 8, 0, 0x2b, 0x2f, 0xe1,
            0x82,
        ]);
        id.extend([1, 0, 0, 0, 0, 0, 0, 0]);
        id.extend(b"/o=Example/cn=lee\0");
        id
    };
    let list = |count: u32, ids: &[Vec<u8>]| {
        let mut list = [count.to_le_bytes(), [0; 4]].concat();
        for id in ids {
            list.extend(u32::try_from(id.len()).unwrap().to_le_bytes());
            list.extend(id);
            list.resize(list.len().next_multiple_of(4), 0);
        }
        Some(Val::Bin(list))
    };
    let (told, message) = go(with([(0x004f, list(1, &[id("SMTP", "kim@example.net")]))]));
    assert_eq!(told.losses, []);
    assert!(header(&message).contains("Reply-To: Kim <kim@example.net>"));
    let some = [id("EX", "/o=Example/cn=kim"), directory, vec![1; 40]];
    let (told, message) = go(with([(0x004f, list(3, &some))]));
    assert_eq!(
        kinds(&told),
        [
            (LossKind::Address, None),
            (LossKind::Address, Some("Kim")),
            (LossKind::Address, Some("lee"))
        ]
    );
    assert!(!header(&message).contains("Reply-To"));
    // A list that is cut off.
    let (told, _) = go(with([(0x004f, list(2, &some[..1]))]));
    assert_eq!(
        kinds(&told),
        [(LossKind::Address, None), (LossKind::Address, Some("Kim"))]
    );
}

#[test]
fn who_is_missing_in_a_kept_header_is_told() {
    let kept = |rest: &str| {
        let text_of =
            format!("From: mara@example.com\r\nDate: Mon, 3 Mar 2014 10:12:00 +0000\r\n{rest}");
        let mut message = with([(0x007d, Some(text(&text_of)))]);
        message.recipients = vec![
            recipient(1, "Alex Novak", "alex@example.org"),
            recipient(2, "", "kim@example.net"),
            recipient(1, "Lee", "/o=Example/cn=lee"),
        ];
        let (told, _) = go(message);
        assert_eq!(told.header, Header::Kept);
        told
    };
    let all = kept("To: ALEX@example.org, Lee <lee@example.net>\r\nCc: kim@example.net\r\n");
    assert_eq!(all.losses, []);
    // Somebody without an address is there by another name when nobody is missing.
    let all = kept("To: alex@example.org, l.x@example.net\r\nCc: kim@example.net\r\n");
    assert_eq!(all.losses, []);
    let some = kept("To: kim@example.net\r\n");
    assert_eq!(
        kinds(&some),
        [
            (LossKind::People, Some("Alex Novak")),
            (LossKind::People, Some("Lee"))
        ]
    );
    let none = kept("");
    assert_eq!(kinds(&none).len(), 3);
    // Outlook has the letters of a domain, and the header what was sent.
    let to = |address: &str| {
        let text_of = format!(
            "From: mara@example.com\r\nDate: Mon, 3 Mar 2014 10:12:00 +0000\r\nTo: {address}\r\n"
        );
        let mut message = with([(0x007d, Some(text(&text_of)))]);
        message.recipients = vec![recipient(1, "Alex", "alex@b\u{fc}cher.example")];
        go(message).0.losses.len()
    };
    assert_eq!(to("Alex@xn--bcher-kva.example"), 0);
    assert_eq!(to("alex@bucher.example"), 1);
}

#[test]
fn a_sender_who_is_the_author_is_not_named_twice() {
    let sent_by = |address: &str| {
        let (_, message) = go(with([
            (0x5d02, Some(text("mara@b\u{fc}cher.example"))),
            (0x0065, Some(text("mara@b\u{fc}cher.example"))),
            (0x0c1e, Some(text("SMTP"))),
            (0x0c1f, Some(text(address))),
        ]));
        header(&message).contains("Sender:")
    };
    assert!(!sent_by("Mara@xn--bcher-kva.example"));
    assert!(sent_by("mara@bucher.example"));
}

#[test]
fn a_header_inside_another_message_is_ascii() {
    let kept = "From: M\u{e4}ra <mara@example.com>\r\nReceived: x\r\nTo: alex@example.org\r\nSubject: Gr\u{fc}\u{df}e\r\n";
    let inner = with([(0x007d, Some(text(kept)))]);
    let (told, message) = go(inner.clone());
    assert_eq!((told.header, message.is_ascii()), (Header::Kept, false));
    let mut outer = mail("Outer");
    outer.attachments = vec![attached(inner, Some("m"))];
    let (_, message) = go(outer);
    assert!(message.is_ascii());
    let mime = read(&message);
    let inner = mime.parts().find_map(|part| part.message()).unwrap();
    assert_eq!(inner.from().unwrap().address.as_str(), "mara@example.com");
}

#[test]
fn old_texts_in_a_code_page() {
    let turkish = |page: Option<i32>| {
        let mut message = with([
            (0x0037, Some(Val::Str8(b"\xddyi g\xfcnler".to_vec()))),
            (0x1000, Some(Val::Str8(b"\xfeimdi\0".to_vec()))),
        ]);
        if let Some(page) = page {
            message.props.insert(0x3ffd, Val::I32(page));
        }
        message
    };
    let folder = Folder::new(0x500, "Inbox").messages([turkish(None), turkish(Some(1254))]);
    let file = File::new(Layout::Ansi, Coding::Permute).folders([folder]);
    let second = MessageId::from_number(0x10001 << 5 | 4);
    let bytes = file.make().bytes;
    let subject = |pst: &mut Open, id| {
        let (told, message) = support::written(pst, id);
        assert!(shown(&read(&message)).1.unwrap().starts_with(
            if told.subject.as_deref() == Some("İyi günler") {
                "şimdi"
            } else {
                "þimdi"
            }
        ));
        told.subject.unwrap()
    };
    let mut pst = open(bytes.clone());
    assert_eq!(subject(&mut pst, second), "İyi günler");
    // It does not say, so western Europe is guessed, unless the caller knows better.
    assert_eq!(subject(&mut pst, first()), "Ýyi günler");
    let options = Options {
        code_page: Some(1254),
        ..Options::default()
    };
    let mut pst = Pst::open(std::io::Cursor::new(bytes), options).unwrap();
    assert_eq!(subject(&mut pst, first()), "İyi günler");
    let entry = next(&mut pst, pst_folder(), None).unwrap().unwrap();
    assert_eq!(entry.subject.as_deref(), Some("İyi günler"));
}

fn pst_folder() -> my_mail_pst::FolderId {
    my_mail_pst::FolderId::from_number(0x500 << 5 | 2)
}

#[test]
fn many_people_and_a_text_that_looks_like_a_stand_in() {
    let mut message = with([
        (0x1000, Some(text(&"QUJD".repeat(19)))),
        (0x1013, Some(text("<p>a"))),
    ]);
    message.recipients = (0..500)
        .map(|n| {
            recipient(
                1 + n % 3,
                &format!("Person {n}"),
                &format!("p{n}@example.com"),
            )
        })
        .collect();
    message.attachments = vec![file("a", Val::Bin(b"QUJD".repeat(19)))];
    let (told, message) = go(message);
    assert_eq!(told.losses, []);
    let mime = read(&message);
    assert_eq!(mime.message().to().mailboxes.len(), 167);
    assert_eq!(shown(&mime).1.unwrap().trim_end(), "QUJD".repeat(19));
}

#[test]
fn a_loss_can_be_compared() {
    let loss = Loss {
        what: LossKind::File,
        name: Some("a.pdf".to_owned()),
    };
    assert_eq!(loss.clone(), loss);
    assert_eq!(format!("{loss:?}"), "Loss(File)");
    let _: Props = props([]);
}
