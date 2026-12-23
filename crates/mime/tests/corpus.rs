//! Made-up messages as the programs people use write them, and some meant to do harm.

#![expect(clippy::unwrap_used, clippy::panic, reason = "the helpers of tests")]

use my_mail_mime::{
    Block, BodyText, Content, FileRole, MboxReader, MboxWriter, Mime, Protection, Scheme,
    decode_header_text,
};
use my_mail_model::{Importance, SafeFileName, Timestamp};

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

/// A message of the corpus with the line ends of mail.
fn load(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/corpus/{name}.eml", env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    for byte in std::fs::read(path).unwrap() {
        if byte == b'\n' {
            out.push(b'\r');
        }
        out.push(byte);
    }
    out
}

fn read(name: &str) -> Mime {
    Mime::read(load(name)).unwrap()
}

/// What of a message is a file: role, path, name and size.
fn files(mime: &Mime) -> Vec<(FileRole, String, String, u64)> {
    let content = mime.message().content();
    content
        .files
        .iter()
        .map(|file| {
            (
                file.role,
                file.path.to_string(),
                file.name.as_str().to_owned(),
                file.size,
            )
        })
        .collect()
}

fn one(role: FileRole, path: &str, name: &str, size: u64) -> (FileRole, String, String, u64) {
    (role, path.to_owned(), name.to_owned(), size)
}

fn is_whole(mime: &Mime) -> bool {
    !mime.is_cut() && mime.parts().all(|part| !part.is_damaged())
}

#[test]
fn outlook() {
    let mime = read("outlook");
    assert!(is_whole(&mime));
    let message = mime.message();
    assert_eq!(message.from().unwrap().name.as_str(), "Weber, Mara");
    let to = message.to().mailboxes;
    assert_eq!(to[1].name.as_str(), "Okafor, Ada");
    assert_eq!(message.cc().mailboxes[0].name.as_str(), "Jürgen Köhler");
    assert_eq!(
        message.subject().as_str(),
        "RE: Angebot für das neue Büro - Überarbeitete Fassung"
    );
    assert_eq!(message.importance(), Importance::High);
    assert_eq!(message.references().len(), 2);
    assert!(message.received_at().unwrap() > message.date().unwrap());
    let content = message.content();
    assert_eq!(content.text().as_deref(), Some("Schöne Grüße,\r\nMara\r\n"));
    assert!(content.html().unwrap().contains("Schöne Grüße,<br>"));
    assert_eq!(
        files(&mime),
        [
            one(FileRole::Inline, "1.2", "image001.png", 70),
            one(FileRole::Attachment, "2", "Übersicht.xlsx", 5),
        ]
    );
}

#[test]
fn gmail() {
    let mime = read("gmail");
    assert!(is_whole(&mime));
    let message = mime.message();
    assert_eq!(message.from().unwrap().name.as_str(), "Çağrı Yılmaz");
    assert_eq!(message.subject().as_str(), "Re: Toplantı notları 📝");
    let content = message.content();
    assert_eq!(
        content.text().as_deref(),
        Some("Teşekkürler!\r\n\r\n[image: plan.png]\r\n")
    );
    assert!(content.html().unwrap().contains("Teşekkürler!"));
    assert_eq!(
        files(&mime),
        [
            one(FileRole::Inline, "1.2", "plan.png", 70),
            one(FileRole::Attachment, "2", "Özet rapor.pdf", 9),
        ]
    );
}

#[test]
fn apple_mail() {
    let mime = read("apple-mail");
    assert!(is_whole(&mime));
    let content = mime.message().content();
    // The picture stands between two pieces of HTML.
    let html = content.html().unwrap();
    let places = ["Here they are", "cid:EXAMPLE", "Bye"].map(|text| html.find(text).unwrap());
    assert!(places.is_sorted());
    assert_eq!(
        content.text().as_deref(),
        Some("Here they are:\r\n\r\nBye\r\n")
    );
    let files = files(&mime);
    assert_eq!((files[0].0, files.len()), (FileRole::Inline, 1));
    // macOS wrote the letter as two characters.
    assert_eq!(files[0].2, "Fot\u{f3}.png");
}

#[test]
fn thunderbird() {
    let mime = read("thunderbird");
    assert!(is_whole(&mime));
    assert!(
        mime.message()
            .subject()
            .as_str()
            .ends_with("room on the third floor")
    );
    assert_eq!(
        mime.message().content().text().as_deref(),
        Some(
            "A paragraph that is longer than a line, – and so it is put on two of them.\r\n\r\n\
             > A quoted paragraph that is longer than a line.\r\n-- \r\nJonas"
        )
    );
    let name = "a very long file name that is cut in pieces by Thunderbird.log";
    assert_eq!(files(&mime), [one(FileRole::Attachment, "2", name, 5)]);
}

#[test]
fn a_mailing_list() {
    let mime = read("mailing-list");
    assert!(is_whole(&mime));
    let message = mime.message();
    assert_eq!(
        message.reply_to().mailboxes[0].address.as_str(),
        "jonas@example.com"
    );
    assert_eq!(
        message.list_post().unwrap().address.as_str(),
        "discuss@lists.example.org"
    );
    // The list put the signed message into its own.
    assert!(message.protection().is_none());
    let signed = mime.part(&"1".parse().unwrap()).unwrap();
    let Some(Protection::Signed {
        scheme,
        signed,
        hash,
        ..
    }) = signed.protection()
    else {
        panic!("not signed");
    };
    assert_eq!((scheme, hash), (Scheme::OpenPgp, Some("pgp-sha512")));
    assert!(signed.raw().ends_with(b"at the end =20\r\n"));
    // Its footer is nobody's text, and stands after the frame.
    let content = message.content();
    let [Block::Protected(part), Block::Text(footer)] = content.blocks.as_slice() else {
        panic!("{content:?}");
    };
    assert_eq!(part.path().unwrap().to_string(), "1");
    let footer = footer.text.as_deref().unwrap();
    assert!(footer.starts_with("____") && footer.ends_with("Discuss mailing list"));
    let inside = signed.read().unwrap();
    assert_eq!(
        inside.message().content().text().as_deref(),
        Some("It is out — with a space at the end  \r\n")
    );
}

#[test]
fn a_newsletter() {
    let mime = read("newsletter");
    let message = mime.message();
    assert_eq!(
        message.subject().as_str(),
        "☕ An offer for you, and for everybody you know ☕"
    );
    let content = message.content();
    assert!(
        content
            .html()
            .unwrap()
            .contains("<table><tr><td class=\"a\">Coffee ☕ €4</td>")
    );
    assert_eq!((content.text(), content.files.len()), (None, 0));
}

#[test]
fn a_bounce() {
    let mime = read("bounce");
    assert!(is_whole(&mime));
    let message = mime.message();
    assert_eq!(
        message.from().unwrap().name.as_str(),
        "Mail Delivery System"
    );
    assert!(message.content().text().unwrap().starts_with("I'm sorry"));
    let files = files(&mime);
    assert_eq!(
        (files[0].0, files[1].0),
        (FileRole::Report, FileRole::Message)
    );
    assert_eq!(
        (files[1].1.as_str(), files[1].2.as_str()),
        ("3", "Hello_.eml")
    );
    let inside = mime.part(&"3".parse().unwrap()).unwrap().message().unwrap();
    assert_eq!(inside.content().text().as_deref(), Some("Are you there?"));
    assert_eq!(
        mime.part(&"3.2".parse().unwrap())
            .unwrap()
            .text()
            .unwrap()
            .text,
        "<p>Are you there?"
    );
}

#[test]
fn an_invitation() {
    let mime = read("invitation");
    assert!(is_whole(&mime));
    let content = mime.message().content();
    assert_eq!(content.html().as_deref(), Some("<p>Planning</p>"));
    assert_eq!(content.text().as_deref(), Some("Planning with the team\n"));
    let calendar = content.calendar().unwrap();
    assert_eq!(calendar.path.to_string(), "1.3");
    let calendar = mime.part(&calendar.path).unwrap();
    assert_eq!(calendar.parameter("method"), Some("REQUEST"));
    assert_eq!(
        files(&mime)[1],
        one(FileRole::Calendar, "2", "invite.ics", 15)
    );
}

#[test]
fn an_old_exchange() {
    let mime = read("winmail");
    assert!(is_whole(&mime));
    assert_eq!(
        mime.message().date().unwrap().unix_millis(),
        1_796_144_400_000
    );
    assert_eq!(files(&mime), [one(FileRole::Tnef, "2", "winmail.dat", 6)]);
}

#[test]
fn signed_with_smime() {
    let mime = read("smime-signed");
    let Some(Protection::Signed {
        scheme,
        signed,
        signature,
        ..
    }) = mime.message().protection()
    else {
        panic!("not signed");
    };
    assert_eq!(scheme, Scheme::Smime);
    assert_eq!(signature.decode(), [0x30, 0x82, 1, 0, 0]);
    assert!(
        signed
            .raw()
            .starts_with(b"Content-Type: multipart/mixed; boundary=\"inner\"\r\n\r\n--inner")
    );
    assert!(signed.raw().ends_with(b"--inner--\r\n"));
    assert_eq!(files(&mime), []);
    let inside = signed.read().unwrap();
    let text = inside.message().content().text();
    assert_eq!(text.as_deref(), Some("Please sign.\r\n"));
    assert_eq!(
        files(&inside),
        [one(FileRole::Attachment, "2", "contract.pdf", 9)]
    );
}

#[test]
fn encrypted_with_openpgp() {
    let mime = read("pgp-encrypted");
    let Some(Protection::PgpEncrypted { data }) = mime.message().protection() else {
        panic!("not encrypted");
    };
    assert!(
        data.decode()
            .starts_with(b"-----BEGIN PGP MESSAGE-----\r\n")
    );
    let content = mime.message().content();
    assert!(matches!(content.blocks.as_slice(), [Block::Protected(_)]));
}

#[test]
fn other_charsets() {
    let mime = read("russian-8bit");
    let message = mime.message();
    assert_eq!(message.from().unwrap().name.as_str(), "Иван");
    assert_eq!(message.subject().as_str(), "Привет, мир");
    assert_eq!(message.content().text().as_deref(), Some("Как дела?\r\n"));
    let mime = read("japanese");
    assert_eq!(mime.message().subject().as_str(), "日本");
    assert_eq!(
        mime.message().content().text().as_deref(),
        Some("こんにちは\r\n")
    );
}

#[test]
fn names_that_mean_harm() {
    let mime = read("hostile-names");
    let message = mime.message();
    // The first counts, and that there is another is told.
    assert_eq!(
        message.from().unwrap().address.as_str(),
        "attacker@example.com"
    );
    assert!(message.has_several_from());
    let is_dangerous =
        |c: char| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '/' | '\\');
    assert!(!message.subject().as_str().contains(is_dangerous));
    for (_, _, name, _) in files(&mime) {
        assert!(
            !name.contains(is_dangerous) && !name.starts_with('.'),
            "{name}"
        );
    }
    assert_eq!(
        SafeFileName::new(&files(&mime)[0].2).extension(),
        Some("exe")
    );
}

#[test]
fn a_structure_that_means_harm() {
    let mime = read("hostile-structure");
    assert!(mime.parts().any(|part| part.is_damaged()));
    let paths = mime
        .parts()
        .filter_map(|part| part.path().map(ToString::to_string))
        .collect::<std::collections::HashSet<_>>();
    assert!(paths.contains("1.1"));
    let content = mime.message().content();
    assert!(content.text().unwrap().starts_with("one"));
}

#[test]
fn the_whole_corpus_goes_through_an_mbox_file() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
    let mut names = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| {
            entry
                .unwrap()
                .path()
                .file_stem()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned()
        })
        .collect::<Vec<_>>();
    names.sort();
    assert!(names.len() >= 15);
    let mut writer = MboxWriter::new(Vec::new());
    for name in &names {
        let mime = read(name);
        // Every part is where it says it is, byte for byte.
        for part in mime.parts() {
            assert!(
                mime.bytes()
                    .windows(part.raw().len().max(1))
                    .any(|w| w == part.raw())
                    || part.raw().is_empty()
            );
        }
        let date = Timestamp::from_unix_millis(0);
        writer
            .write_message(None, date, &mut load(name).as_slice())
            .unwrap();
    }
    let file = writer.finish().unwrap();
    let mut reader = MboxReader::new(std::io::Cursor::new(file)).unwrap();
    for name in &names {
        let mut out = my_mail_mime::CrlfWriter::new(Vec::new());
        assert!(reader.read_message(&mut out).unwrap().is_some());
        assert!(out.into_inner() == load(name), "{name}");
    }
    assert!(reader.read_message(&mut Vec::new()).unwrap().is_none());
}

#[test]
fn every_message_cut_anywhere_is_read() {
    for name in ["outlook", "mailing-list", "bounce", "hostile-structure"] {
        let bytes = load(name);
        for end in (0..bytes.len()).step_by(7) {
            if let Ok(mime) = Mime::read(bytes[..end].to_vec()) {
                let _ = (mime.message().content(), mime.message().protection());
            }
        }
    }
    assert_eq!(decode_header_text(b" =?utf-8?q?=C3=BC?="), "ü");
}
