//! Messages that are signed or encrypted: what stands inside and outside.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::*;
use crate::write::sealed::tests::enveloped;
use crate::write::sealed::{AUTH_ENVELOPED, ENVELOPED};
use crate::{MessageView, Protection, Scheme};

/// A key for one reader and a message, each of its version alone.
const ARMOUR: &str = "-----BEGIN PGP MESSAGE-----\n\nwQED0gEB\n-----END PGP MESSAGE-----\n";
const KEY: &str = "addr=mara@example.com; keydata= bWFyYQ== bWFyYQ==";

fn encrypted(subject: SubjectOutside, readers: Readers) -> CoverOptions {
    CoverOptions {
        cover: Cover::Encrypted { subject, readers },
        is_international: false,
        autocrypt: None,
    }
}

fn hidden(readers: Readers) -> CoverOptions {
    encrypted(SubjectOutside::Hidden, readers)
}

fn signed(with_bcc: bool) -> CoverOptions {
    CoverOptions {
        cover: Cover::Signed { with_bcc },
        ..hidden(Readers::ToAndCc)
    }
}

fn payload(covered: &Covered<'_>) -> String {
    let mut out = Vec::new();
    covered.write_payload(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    check(&text);
    text
}

/// The message around `body`.
fn around(covered: &Covered<'_>, body: &Protected) -> String {
    let mut out = Vec::new();
    covered.write(body, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    check(&text);
    text
}

fn bytes(text: &str) -> FileContent {
    FileContent::Bytes(text.into())
}

fn sealed() -> Protected {
    Protected::PgpEncrypted {
        data: bytes(ARMOUR),
    }
}

fn smime_signed(entity: &str) -> Protected {
    Protected::SmimeSigned {
        entity: bytes(entity),
        signature: vec![1, 2, 3],
        hash: Hash::Sha256,
    }
}

/// The inside, and the message as it goes out.
fn both(message: &Outgoing, options: &CoverOptions) -> (String, String) {
    let covered = message.covered(options).unwrap();
    let inside = payload(&covered);
    let body = match options.cover {
        Cover::Signed { .. } => smime_signed(&inside),
        Cover::Encrypted { .. } => sealed(),
    };
    (inside, around(&covered, &body))
}

fn header(text: &str) -> &str {
    text.split_once("\r\n\r\n").unwrap().0
}

fn in_one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn all(message: MessageView<'_>, name: &str) -> Vec<String> {
    message.headers(name).map(|one| in_one_line(&one)).collect()
}

/// A message with everything that can stand in a header.
fn full() -> Outgoing {
    let mut message = outgoing();
    message.reply_to = vec![person("Desk", "desk@example.com")];
    message.cc = vec![person("Pia", "pia@example.com")];
    message.bcc = vec![
        person("Ben", "ben@example.com"),
        person("Ida", "ida@example.com"),
    ];
    message.subject = Subject::new("Grüße aus Rom");
    message.thread = ThreadHeaders {
        in_reply_to: Some("<one@example.com>".parse().unwrap()),
        references: vec!["<one@example.com>".parse().unwrap()],
    };
    message.importance = Importance::High;
    message.html = Some(Html("<p>Hello</p>".to_owned()));
    message.files = vec![file("a.pdf", b"pdf")];
    message
}

#[test]
fn an_encrypted_message_says_inside_what_stood_outside() {
    let (inside, outside) = both(&outgoing(), &hidden(Readers::ToAndCc));
    assert_eq!(
        inside,
        "Date: Mon, 14 Dec 2026 09:58:00 +0300\r\n\
         From: Mara Weber <mara@example.com>\r\n\
         To: Jonas <jonas@example.com>\r\n\
         Subject: Plans\r\n\
         Message-ID: <abababababababababababababababab@example.com>\r\n\
         HP-Outer: Date: Mon, 14 Dec 2026 09:58:00 +0300\r\n\
         HP-Outer: From: Mara Weber <mara@example.com>\r\n\
         HP-Outer: To: Jonas <jonas@example.com>\r\n\
         HP-Outer: Subject: [...]\r\n\
         HP-Outer: Message-ID: <abababababababababababababababab@example.com>\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: text/plain; charset=utf-8; hp=\"cipher\"\r\n\
         Content-Transfer-Encoding: 7bit\r\n\
         \r\n\
         Hello\r\n"
    );
    assert!(outside.starts_with(
        "Date: Mon, 14 Dec 2026 09:58:00 +0300\r\n\
         From: Mara Weber <mara@example.com>\r\n\
         To: Jonas <jonas@example.com>\r\n\
         Subject: [...]\r\n\
         Message-ID: <abababababababababababababababab@example.com>\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/encrypted;"
    ));
}

#[test]
fn a_signed_message_says_the_same_inside_and_never_who_is_in_bcc() {
    for with_bcc in [false, true] {
        let (inside, outside) = both(&full(), &signed(with_bcc));
        assert!(!inside.contains("HP-Outer") && !inside.contains("[...]"));
        assert!(!inside.to_lowercase().contains("bcc") && !inside.contains("ben@"));
        assert_eq!(outside.contains("ben@example.com"), with_bcc);
        let (inside, outside) = (read(&inside), read(&outside));
        for name in [
            "Date",
            "From",
            "Reply-To",
            "To",
            "Cc",
            "Subject",
            "Message-ID",
            "In-Reply-To",
            "References",
            "Importance",
            "X-Priority",
        ] {
            let own = all(inside.message(), name);
            assert_eq!(own.len(), 1, "{name}");
            assert_eq!(own, all(outside.message(), name));
        }
        assert_eq!(inside.message().parameter("hp"), Some("clear"));
    }
}

#[test]
fn the_subject_is_hidden_or_said() {
    for (subject, expected) in [
        (SubjectOutside::Hidden, "[...]"),
        (SubjectOutside::Readable, "Grüße aus Rom"),
    ] {
        let (inside, outside) = both(&full(), &encrypted(subject, Readers::ToAndCc));
        let (inside, outside) = (read(&inside), read(&outside));
        assert_eq!(outside.message().subject().as_str(), expected);
        assert_eq!(inside.message().subject().as_str(), "Grüße aus Rom");
        let outer = all(inside.message(), "HP-Outer");
        assert!(outer.contains(&format!("Subject: {expected}")));
        // Encrypted is encrypted, also when nothing is hidden.
        assert_eq!(inside.message().parameter("hp"), Some("cipher"));
    }
    let mut message = outgoing();
    message.subject = Subject::default();
    let options = encrypted(SubjectOutside::Readable, Readers::ToAndCc);
    let (inside, outside) = both(&message, &options);
    assert!(inside.contains("\r\nHP-Outer: Subject: \r\n"));
    assert!(outside.contains("\r\nSubject:\r\n"));
}

#[test]
fn whoever_is_in_bcc_is_named_to_nobody_else() {
    let message = full();
    let (inside, outside) = both(&message, &hidden(Readers::ToAndCc));
    for text in [&inside, &outside] {
        assert!(!text.to_lowercase().contains("bcc"));
        assert!(!text.contains("ben@") && !text.contains("ida@"));
    }

    let ben = Readers::OneOfBcc(message.bcc[0].clone());
    let (inside, outside) = both(&message, &hidden(ben));
    assert!(!inside.contains("ida@"));
    let own = read(&inside);
    assert_eq!(own.message().to().mailboxes.len(), 1);
    assert_eq!(own.message().cc().mailboxes.len(), 1);
    assert_eq!(all(own.message(), "Bcc"), ["Ben <ben@example.com>"]);
    let outer = all(own.message(), "HP-Outer");
    assert!(outer.contains(&"Bcc: Ben <ben@example.com>".to_owned()));
    assert!(
        !outer
            .iter()
            .any(|one| one.starts_with("To:") || one.starts_with("Cc:"))
    );
    // A server that sends it to everybody in the header sends it to him alone.
    assert!(header(&outside).contains("\r\nBcc: Ben <ben@example.com>\r\n"));
    for other in [
        "\r\nTo:",
        "\r\nCc:",
        "jonas@",
        "pia@",
        "ida@",
        "undisclosed",
    ] {
        assert!(!outside.contains(other), "{other}");
    }

    let stranger = Readers::OneOfBcc(message.to[0].clone());
    let refused = message.covered(&hidden(stranger));
    assert!(matches!(refused, Err(WriteError::NotInBcc)));
}

/// What is noted with a draft is for its writer alone.
#[test]
fn the_note_of_a_draft_stands_inside_only() {
    let note: Vec<u8> = (0..=255).cycle().take(3000).collect();
    let (inside, outside) = both(
        &full(),
        &hidden(Readers::OwnDraft {
            mark: Some([1; 16]),
            note: Some(note.clone()),
        }),
    );
    assert!(!outside.to_lowercase().contains("note"));
    assert!(inside.lines().all(|line| line.len() <= 80));
    let own = read(&inside);
    let told = own.message().header("x-my-mail-note").unwrap();
    let told: String = told.split_whitespace().collect();
    assert_eq!(STANDARD.decode(told).unwrap(), note);
    let outer = all(own.message(), "HP-Outer").join("\n");
    assert!(outer.contains("X-My-Mail-Draft") && !outer.contains("Note"));

    // Without one nothing is said of it.
    let without = Readers::OwnDraft {
        mark: None,
        note: None,
    };
    let (inside, _) = both(&full(), &hidden(without));
    assert!(!inside.contains("X-My-Mail"));
}

#[test]
fn an_own_draft_keeps_bcc_and_its_mark() {
    let draft = |mark| hidden(Readers::OwnDraft { mark, note: None });
    let (inside, outside) = both(&full(), &draft(Some([0x1f; 16])));
    assert_eq!(read(&inside).message().bcc().mailboxes.len(), 2);
    assert!(outside.contains(&format!("\r\nX-My-Mail-Draft: {}\r\n", "1f".repeat(16))));
    assert!(outside.contains("\r\nTo: Jonas") && outside.contains("\r\nCc: Pia"));
    assert!(!outside.to_lowercase().contains("bcc") && !outside.contains("ben@"));

    // With nobody but in Bcc nothing is made up about it.
    let mut message = full();
    (message.to, message.cc) = (vec![], vec![]);
    let (inside, outside) = both(&message, &draft(None));
    assert!(!inside.contains("undisclosed") && !outside.contains("undisclosed"));
    assert!(!outside.contains("X-My-Mail-Draft"));
    let (inside, outside) = both(&message, &hidden(Readers::ToAndCc));
    assert!(inside.contains("undisclosed") && outside.contains("undisclosed"));
}

#[test]
fn the_own_key_goes_with_it() {
    let mut options = hidden(Readers::ToAndCc);
    options.autocrypt = Autocrypt::new(KEY);
    let (inside, outside) = both(&outgoing(), &options);
    let (inside, outside) = (read(&inside), read(&outside));
    assert_eq!(all(outside.message(), "Autocrypt"), [KEY]);
    assert_eq!(all(inside.message(), "Autocrypt"), [KEY]);
    assert!(all(inside.message(), "HP-Outer").contains(&format!("Autocrypt: {KEY}")));

    // The key of another address would tell that the user has it.
    options.autocrypt = Autocrypt::new(&KEY.replace("mara@", "private@"));
    let mut message = outgoing();
    let result = message.covered(&options);
    assert!(matches!(result, Err(WriteError::KeyOfAnother)));
    message.from = person("", "mara@bücher.example");
    let own = KEY.replace("mara@example.com", "Mara@xn--bcher-kva.example");
    options.autocrypt = Autocrypt::new(&own);
    assert!(options.autocrypt.is_some() && message.covered(&options).is_ok());
}

#[test]
fn a_key_that_is_none_is_no_header() {
    let long = format!("addr=a@example.com; keydata={}", "a".repeat(600));
    let large = format!("addr=a@example.com; keydata={}", " abc".repeat(5000));
    for evil in [
        "",
        "keydata=YQ==",
        "addr=a@example.com",
        "addr=a@example.com; keydata=YQ==\r\nBcc: b@example.com",
        "addr=a@example.com; keydata=\u{1}",
        "addr=a@bücher.example; keydata=YQ==",
        &long,
        &large,
    ] {
        assert_eq!(Autocrypt::new(evil), None, "{evil}");
    }
    assert_eq!(format!("{:?}", Autocrypt::new(KEY)), "Some(Autocrypt(..))");
}

#[test]
fn a_body_protected_in_another_way_is_not_written() {
    let message = full();
    let secret = message.covered(&hidden(Readers::ToAndCc)).unwrap();
    let open = message.covered(&signed(false)).unwrap();
    let entity = payload(&secret);
    let pgp_signed = Protected::PgpSigned {
        entity: bytes(&entity),
        signature: ARMOUR.to_owned(),
        hash: Hash::Sha256,
    };
    let smime = Protected::SmimeEncrypted {
        data: FileContent::Bytes(vec![1]),
        is_authenticated: true,
    };
    let mut out = Vec::new();
    for (covered, body) in [
        (&secret, &smime_signed(&entity)),
        (&secret, &pgp_signed),
        (&open, &sealed()),
        (&open, &smime),
    ] {
        let result = covered.write(body, &mut out);
        assert!(
            matches!(result, Err(WriteError::OtherProtection)),
            "{body:?}"
        );
    }
    for (covered, body) in [
        (&secret, &pgp_signed),
        (&secret, &sealed()),
        (&secret, &smime),
        (&open, &smime_signed(&entity)),
    ] {
        let result = covered.write_signed(body, &mut out);
        assert!(
            matches!(result, Err(WriteError::OtherProtection)),
            "{body:?}"
        );
    }
    assert_eq!(out, b"");
    assert_eq!(format!("{secret:?}"), "Covered { is_encrypted: true, .. }");
}

/// The boundary of a layer, which must not stand in what is in it. Our own reader would still find its way; others
/// would end the signed part there.
fn check_boundary(layer: MessageView<'_>, content: &str) {
    let boundary = layer.parameter("boundary").unwrap();
    assert!(!content.contains(boundary), "{boundary} is used twice");
}

/// With a file the text is a multipart, and each signature one around it: their boundaries must differ.
#[test]
fn layers_are_told_apart() {
    let message = full();
    let covered = message.covered(&signed(false)).unwrap();
    let entity = payload(&covered);
    let mime = read(&around(&covered, &smime_signed(&entity)));
    let Some(Protection::Signed { signed: part, .. }) = mime.message().protection() else {
        panic!("not signed");
    };
    assert_eq!(part.raw(), entity.as_bytes());
    check_boundary(mime.message(), &entity);

    // S/MIME, signed and then encrypted.
    let options = encrypted(SubjectOutside::Readable, Readers::ToAndCc);
    let covered = message.covered(&options).unwrap();
    let entity = payload(&covered);
    let mut whole = Vec::new();
    covered
        .write_signed(&smime_signed(&entity), &mut whole)
        .unwrap();
    // As if it were encrypted, and to be found again.
    let body = Protected::SmimeEncrypted {
        data: FileContent::Bytes(enveloped(AUTH_ENVELOPED, b"readers", &whole)),
        is_authenticated: true,
    };
    let mime = read(&around(&covered, &body));
    let Some(Protection::Smime { data, .. }) = mime.message().protection() else {
        panic!("not encrypted");
    };
    let data = data.decode();
    assert!(data.ends_with(&whole));
    let inner = Mime::read(data[data.len() - whole.len()..].to_vec()).unwrap();
    let Some(Protection::Signed {
        scheme,
        signed: part,
        ..
    }) = inner.message().protection()
    else {
        panic!("not signed inside");
    };
    assert_eq!((scheme, part.raw()), (Scheme::Smime, entity.as_bytes()));
    check_boundary(inner.message(), &entity);
    let own = part.read().unwrap();
    assert_eq!(own.message().subject().as_str(), "Grüße aus Rom");
    assert_eq!(own.message().parameter("hp"), Some("cipher"));
    let content = own.message().content();
    assert_eq!(content.files.len(), 1);
    assert_eq!(content.html().as_deref(), Some("<p>Hello</p>"));
}

#[test]
fn a_file_alone_says_what_it_is_part_of() {
    let picture = file("a.png", PNG);
    let mut out = Vec::new();
    let entity = Entity::File(&picture).meant_as("cipher", &outgoing().seed);
    entity.write(&mut out, true).unwrap();
    let mime = Mime::read(out).unwrap();
    assert_eq!(mime.message().parameter("hp"), Some("cipher"));
    assert_eq!(mime.message().content().files.len(), 1);
}

#[test]
fn the_longest_id_still_fits_its_line() {
    let long = format!("<{}@example.com>", "a".repeat(978));
    let mut message = outgoing();
    message.thread.in_reply_to = Some(long.parse().unwrap());
    message.thread.references = vec![long.parse().unwrap(); 2];
    let (inside, _) = both(&message, &hidden(Readers::ToAndCc));
    let mime = read(&inside);
    assert!(all(mime.message(), "HP-Outer").contains(&format!("In-Reply-To: {long}")));
}

#[test]
fn international_addresses_need_a_server_for_them_here_too() {
    let mut message = outgoing();
    message.to = vec![person("", "jörg@example.com")];
    let mut options = hidden(Readers::ToAndCc);
    let result = message.covered(&options);
    assert!(matches!(result, Err(WriteError::NeedsInternationalServer)));
    options.is_international = true;
    let covered = message.covered(&options).unwrap();
    assert!(payload(&covered).contains("HP-Outer: To: jörg@example.com\r\n"));
}

#[test]
fn protected_bodies_hold_the_bytes_that_were_signed() {
    let mut message = outgoing();
    message.html = Some(Html("<p>x".to_owned()));
    let mut entity = Vec::new();
    message.write_entity(&mut entity).unwrap();
    assert!(write(&message).as_bytes().ends_with(&entity));
    let entity = payload(&message.covered(&signed(false)).unwrap()).into_bytes();
    let armour = "-----BEGIN PGP SIGNATURE-----\n\nabc\n-----END PGP SIGNATURE-----\n";
    let protect = |body: &Protected| {
        let options = if body.is_encrypted() {
            encrypted(SubjectOutside::Readable, Readers::ToAndCc)
        } else {
            signed(false)
        };
        read(&around(&message.covered(&options).unwrap(), body))
    };
    let held = FileContent::Bytes(entity.clone());
    for hash in [Hash::Sha256, Hash::Sha384, Hash::Sha512] {
        let smime = protect(&Protected::SmimeSigned {
            entity: held.clone(),
            signature: vec![1, 2, 3],
            hash,
        });
        let pgp = protect(&Protected::PgpSigned {
            entity: held.clone(),
            signature: armour.to_owned(),
            hash,
        });
        for (mime, own) in [(smime, Scheme::Smime), (pgp, Scheme::OpenPgp)] {
            let Some(Protection::Signed {
                scheme,
                signed,
                signature,
                hash: name,
            }) = mime.message().protection()
            else {
                panic!("not signed");
            };
            assert_eq!(scheme, own);
            assert_eq!(signed.raw(), entity);
            check_boundary(mime.message(), str::from_utf8(&entity).unwrap());
            assert!(name.unwrap().ends_with(hash.size()));
            if own == Scheme::Smime {
                assert_eq!(signature.decode(), [1, 2, 3]);
            } else {
                assert_eq!(signature.decode(), armour.replace('\n', "\r\n").as_bytes());
            }
            let inside = signed.read().unwrap();
            assert_eq!(inside.message().content().html().as_deref(), Some("<p>x"));
            assert_eq!(mime.message().subject().as_str(), "Plans");
        }
    }
    let mime = protect(&Protected::PgpEncrypted {
        data: bytes(ARMOUR),
    });
    assert!(matches!(
        mime.message().protection(),
        Some(Protection::PgpEncrypted { .. })
    ));
    for is_authenticated in [true, false] {
        let kind = if is_authenticated {
            AUTH_ENVELOPED
        } else {
            ENVELOPED
        };
        let sealed = enveloped(kind, b"readers", &entity);
        let mime = protect(&Protected::SmimeEncrypted {
            data: FileContent::Bytes(sealed.clone()),
            is_authenticated,
        });
        let Some(Protection::Smime { kind, data }) = mime.message().protection() else {
            panic!("not encrypted");
        };
        assert_eq!(kind == crate::SmimeKind::AuthEnveloped, is_authenticated);
        assert_eq!(data.decode(), sealed);
    }
    for data in [&b"\x01"[..], "é".as_bytes(), &[b'a'; 999]] {
        let body = Protected::PgpEncrypted {
            data: FileContent::Bytes(data.to_vec()),
        };
        let options = encrypted(SubjectOutside::Hidden, Readers::ToAndCc);
        let covered = message.covered(&options).unwrap();
        let result = covered.write(&body, &mut Vec::new());
        assert!(matches!(result, Err(WriteError::NotEncrypted)));
        assert_eq!(format!("{body:?}"), "PgpEncrypted");
        let body = Protected::PgpSigned {
            entity: held.clone(),
            signature: String::from_utf8_lossy(data).into_owned(),
            hash: Hash::Sha256,
        };
        let covered = message.covered(&signed(false)).unwrap();
        let result = covered.write(&body, &mut Vec::new());
        assert!(matches!(result, Err(WriteError::NotArmoured)));
    }
}

/// Whatever went wrong before: what everybody can read doesn't go out as encrypted, and not a byte of it does.
#[test]
fn readable_text_does_not_go_out_as_encrypted() {
    let text = "Content-Type: text/plain\r\n\r\nthe secret text\r\n";
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("body");
    std::fs::write(&path, text).unwrap();
    let in_a_file = FileContent::File {
        path,
        size: text.len() as u64,
        sha256: None,
    };
    let key = ARMOUR.replace("MESSAGE", "PUBLIC KEY BLOCK");
    let message = outgoing();
    let covered = message.covered(&hidden(Readers::ToAndCc)).unwrap();
    for data in [bytes(text), in_a_file, bytes(&key), bytes("")] {
        for body in [
            Protected::PgpEncrypted { data: data.clone() },
            Protected::SmimeEncrypted {
                data: data.clone(),
                is_authenticated: true,
            },
        ] {
            let mut out = Vec::new();
            let result = covered.write(&body, &mut out);
            assert!(matches!(result, Err(WriteError::NotEncrypted)), "{body:?}");
            assert_eq!(out, b"");
        }
    }
}

/// The fields of a header, each in one line.
fn fields(text: &str) -> Vec<String> {
    let mut fields = Vec::<String>::new();
    for line in header(text).split("\r\n") {
        match fields.last_mut() {
            Some(last) if line.starts_with(' ') => last.push_str(line),
            _ => fields.push(line.to_owned()),
        }
    }
    fields.iter().map(|one| in_one_line(one)).collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Whatever stands in it, nothing that is hidden stands outside, and the inside says exactly what does.
    #[test]
    fn nothing_hidden_stands_outside(
        subject in "\\PC{0,80}",
        names in prop::collection::vec("\\PC{0,30}", 5),
        text in "(\\PC|\n){0,60}",
        file_name in "\\PC{0,30}",
        counts in (0..3_usize, 0..3_usize, 1..3_usize),
        is_hidden in any::<bool>(),
        which in 0..3_usize,
    ) {
        // Words of their own, which are found again wherever they come out.
        let list = |name: &str, count: usize| {
            let one = |at: usize| person(&names[at], &format!("{name}{at}@{name}.example"));
            (0..count).map(one).collect::<Vec<_>>()
        };
        let mut message = outgoing();
        message.to = list("qto", counts.0);
        message.cc = list("qcc", counts.1);
        message.bcc = list("qbcc", counts.2);
        message.subject = Subject::new(&format!("qsubject {subject}"));
        message.text = PlainText(format!("qtext {text}"));
        message.html = Some(Html(format!("<p>qtext {text}")));
        message.files = vec![file(&format!("qfile{file_name}"), b"qfile")];
        let readers = match which {
            0 => Readers::ToAndCc,
            1 => Readers::OneOfBcc(message.bcc[0].clone()),
            _ => Readers::OwnDraft { mark: Some([7; 16]), note: Some(vec![7; 90]) },
        };
        let outer_subject = if is_hidden { SubjectOutside::Hidden } else { SubjectOutside::Readable };
        let (inside, outside) = both(&message, &encrypted(outer_subject, readers));

        // Outside: as it stands there, and with its encoded words read.
        let seen = read(&outside);
        let mut outer = outside.clone();
        for name in ["Subject", "From", "To", "Cc", "Bcc"] {
            outer += &all(seen.message(), name).concat();
        }
        prop_assert!(!outer.contains("qtext") && !outer.contains("qfile"));
        prop_assert_eq!(outer.contains("qsubject"), !is_hidden);
        prop_assert_eq!(outer.contains("@qto"), which != 1 && counts.0 > 0);
        prop_assert_eq!(outer.contains("@qcc"), which != 1 && counts.1 > 0);
        prop_assert_eq!(outer.contains("qbcc0@"), which == 1);
        prop_assert!(!outer.contains("qbcc1@"));

        // Inside: everything, and Bcc as far as the reader may know it.
        let own = read(&inside);
        prop_assert_eq!(own.message().subject(), message.subject.clone());
        prop_assert_eq!(own.message().to().mailboxes.len(), counts.0);
        prop_assert_eq!(own.message().cc().mailboxes.len(), counts.1);
        prop_assert_eq!(own.message().bcc().mailboxes.len(), [0, 1, counts.2][which]);

        // Every field outside is told inside as it stands there, and no other is.
        let mut outer = fields(&outside);
        outer.retain(|one| !one.starts_with("Content-") && !one.starts_with("MIME-"));
        let inner = fields(&inside);
        let told = inner.iter().filter_map(|one| one.strip_prefix("HP-Outer: "));
        prop_assert_eq!(told.collect::<Vec<_>>(), outer);
    }
}
