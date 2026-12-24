//! What messages of other programs say about themselves, and what ours do.
//!
//! The examples of the RFC are those of RFC 9788, appendix C (their text is under the revised BSD licence). The others are
//! made here, in the form each program writes: nothing is a real message.
#![allow(clippy::unwrap_used)]

use my_mail_compose::Recipient;
use my_mail_mime::{
    Autocrypt, Cover, CoverOptions, FileContent, Mime, Outgoing, PlainText, Protected, Readers,
    Seed, SentTime, SubjectOutside,
};
use my_mail_model::{Subject, Timestamp};
use my_mail_trust::{Field, Headers};

/// A message whose outside is `outside`, and what came out of it.
struct Message {
    /// Who wrote it.
    by: &'static str,
    outside: &'static str,
    inside: &'static str,
    is_encrypted: bool,
    /// Whether it says anything of itself inside.
    is_protected: bool,
    subject: &'static str,
    hidden: &'static [&'static str],
}

const RFC_OUTSIDE: &str = "Subject: [...]\nMessage-ID: <smime-signed-enc-hp-baseline-reply@example>\n\
    From: Alice <alice@smime.example>\nTo: Bob <bob@smime.example>\nDate: Sat, 20 Feb 2021 10:15:02 -0500\n\
    User-Agent: Sample MUA Version 1.0\nIn-Reply-To: <smime-signed-enc-hp-baseline@example>\n\
    References: <smime-signed-enc-hp-baseline@example>\n";

const MESSAGES: [Message; 9] = [
    Message {
        by: "RFC 9788, C.3.5",
        outside: RFC_OUTSIDE,
        inside: "MIME-Version: 1.0\nContent-Transfer-Encoding: 7bit\n\
            Subject: smime-signed-enc-hp-baseline-reply\nMessage-ID: <smime-signed-enc-hp-baseline-reply@example>\n\
            From: Alice <alice@smime.example>\nTo: Bob <bob@smime.example>\nDate: Sat, 20 Feb 2021 10:15:02 -0500\n\
            User-Agent: Sample MUA Version 1.0\nIn-Reply-To: <smime-signed-enc-hp-baseline@example>\n\
            References: <smime-signed-enc-hp-baseline@example>\nHP-Outer: Subject: [...]\nHP-Outer:\n \
            Message-ID: <smime-signed-enc-hp-baseline-reply@example>\nHP-Outer: From: Alice <alice@smime.example>\n\
            HP-Outer: To: Bob <bob@smime.example>\nHP-Outer: Date: Sat, 20 Feb 2021 10:15:02 -0500\n\
            HP-Outer: User-Agent: Sample MUA Version 1.0\nHP-Outer: In-Reply-To: <smime-signed-enc-hp-baseline@example>\n\
            HP-Outer: References: <smime-signed-enc-hp-baseline@example>\n\
            Content-Type: text/plain; charset=\"utf-8\"; hp=\"cipher\"\n\ntext\n",
        is_encrypted: true,
        is_protected: true,
        subject: "smime-signed-enc-hp-baseline-reply",
        hidden: &["Subject"],
    },
    Message {
        by: "RFC 9788, C.2.1",
        outside: "Subject: smime-one-part-hp\nFrom: Alice <alice@smime.example>\nTo: Bob <bob@smime.example>\n",
        inside: "MIME-Version: 1.0\nContent-Transfer-Encoding: 7bit\nSubject: smime-one-part-hp\n\
            From: Alice <alice@smime.example>\nTo: Bob <bob@smime.example>\n\
            Content-Type: text/plain; charset=\"utf-8\"; hp=\"clear\"\n\ntext\n",
        is_encrypted: false,
        is_protected: true,
        subject: "smime-one-part-hp",
        hidden: &[],
    },
    Message {
        by: "RFC 9788, C.3.17 (the way of RFC 8551)",
        outside: "Subject: [...]\nMessage-ID: <smime-enc-signed-complex-rfc8551hp-baseline@example>\nFrom: Alice <alice@smime.example>\nTo: Bob <bob@smime.example>\n",
        inside: "MIME-Version: 1.0\nContent-Type: message/rfc822\n\nMIME-Version: 1.0\n\
            Content-Type: multipart/mixed; boundary=\"144\"\nSubject: smime-enc-signed-complex-rfc8551hp-baseline\n\
            Message-ID:\n <smime-enc-signed-complex-rfc8551hp-baseline@example>\nFrom: Alice <alice@smime.example>\n\
            To: Bob <bob@smime.example>\n\n--144\nContent-Type: text/plain\n\ntext\n--144--\n",
        is_encrypted: true,
        is_protected: true,
        subject: "smime-enc-signed-complex-rfc8551hp-baseline",
        hidden: &["Subject"],
    },
    Message {
        by: "Thunderbird, OpenPGP",
        outside: "Subject: ...\nMessage-ID: <1@example.com>\nFrom: Ada <ada@example.com>\nTo: Mara <mara@example.com>\n",
        inside: "Content-Type: multipart/mixed; boundary=\"------------0a\"; protected-headers=\"v1\"\n\
            From: Ada <ada@example.com>\nTo: Mara <mara@example.com>\nMessage-ID: <1@example.com>\n\
            Subject: The contract\n\n--------------0a\nContent-Type: text/plain; charset=UTF-8; format=flowed\n\n\
            text\n\n--------------0a--\n",
        is_encrypted: true,
        is_protected: true,
        subject: "The contract",
        hidden: &["Subject"],
    },
    Message {
        by: "Thunderbird, S/MIME",
        outside: "Subject: The contract\nFrom: Ada <ada@example.com>\nTo: Mara <mara@example.com>\n",
        inside: "Content-Type: text/plain; charset=UTF-8; format=flowed\nContent-Transfer-Encoding: 7bit\n\ntext\n",
        is_encrypted: true,
        is_protected: false,
        subject: "The contract",
        hidden: &[],
    },
    Message {
        by: "GnuPG on the command line",
        outside: "Subject: The contract\nFrom: Ada <ada@example.com>\nTo: Mara <mara@example.com>\n",
        inside: "\ntext\n",
        is_encrypted: true,
        is_protected: false,
        subject: "The contract",
        hidden: &[],
    },
    Message {
        by: "GnuPG's add-in for Outlook",
        outside: "Subject: The contract\nFrom: Ada <ada@example.com>\nTo: Mara <mara@example.com>\n",
        inside: "Content-Type: multipart/mixed; boundary=\"=-=1\"; protected-headers=\"v1\"\nMIME-Version: 1.0\n\
            Subject: The contract\nFrom: ada@example.com\nTo: mara@example.com\n\n--=-=1\n\
            Content-Type: text/plain; charset=utf-8\n\ntext\n--=-=1--\n",
        is_encrypted: true,
        is_protected: true,
        subject: "The contract",
        // The names are missing inside, so what stands outside is something else.
        hidden: &["From", "To"],
    },
    Message {
        by: "Outlook, S/MIME",
        outside: "Subject: The contract\nFrom: Ada <ada@example.com>\nTo: Mara <mara@example.com>\nThread-Topic: The contract\n",
        inside: "Content-Type: multipart/alternative;\n\tboundary=\"----=_NextPart_000_0001_01DA0001.00000001\"\n\n\
            ------=_NextPart_000_0001_01DA0001.00000001\nContent-Type: text/plain;\n\tcharset=\"us-ascii\"\n\n\
            text\n\n------=_NextPart_000_0001_01DA0001.00000001--\n",
        is_encrypted: true,
        is_protected: false,
        subject: "The contract",
        hidden: &[],
    },
    Message {
        by: "Apple Mail, S/MIME",
        outside: "Subject: The contract\nFrom: Ada <ada@example.com>\nTo: Mara <mara@example.com>\nMime-Version: 1.0 (Mac OS X Mail 16.0)\n",
        inside: "Content-Type: multipart/alternative;\n\tboundary=\"Apple-Mail=_0A\"\n\n--Apple-Mail=_0A\n\
            Content-Transfer-Encoding: 7bit\nContent-Type: text/plain;\n\tcharset=us-ascii\n\ntext\n--Apple-Mail=_0A--\n",
        is_encrypted: true,
        is_protected: false,
        subject: "The contract",
        hidden: &[],
    },
];

const NAMES: [&str; 7] = [
    "Subject",
    "From",
    "To",
    "Date",
    "Message-ID",
    "In-Reply-To",
    "References",
];

fn mime(text: &str) -> Mime {
    Mime::read(text.replace('\n', "\r\n").into_bytes()).unwrap()
}

fn hidden(headers: &Headers<'_>) -> Vec<&'static str> {
    let mut all = NAMES.to_vec();
    all.retain(|name| headers.is_hidden(name));
    all
}

/// An answer of ours.
fn answer(subject: &str, outside: SubjectOutside) -> (Mime, Mime) {
    let person = |name, address: &str| Recipient::new(name, address.parse().unwrap());
    let mut message = Outgoing::new(
        person("Mara", "mara@example.com"),
        SentTime::new(Timestamp::from_unix_millis(1_797_231_480_000), 60),
        Seed::from_bytes([3; 32]),
    );
    message.to = vec![person("Ada", "ada@example.com")];
    message.subject = Subject::new(subject);
    message.text = PlainText("text".to_owned());
    message.thread.in_reply_to = Some("<1@example.com>".parse().unwrap());
    let options = CoverOptions {
        cover: Cover::Encrypted {
            subject: outside,
            readers: Readers::ToAndCc,
        },
        is_international: false,
        autocrypt: Autocrypt::new("addr=mara@example.com; keydata= bWFyYQ=="),
    };
    let covered = message.covered(&options).unwrap();
    let (mut inside, mut whole) = (Vec::new(), Vec::new());
    covered.write_payload(&mut inside).unwrap();
    let sealed = b"-----BEGIN PGP MESSAGE-----\n\nwQED0gEB\n-----END PGP MESSAGE-----\n";
    let sealed = Protected::PgpEncrypted {
        data: FileContent::Bytes(sealed.to_vec()),
    };
    covered.write(&sealed, &mut whole).unwrap();
    (Mime::read(whole).unwrap(), Mime::read(inside).unwrap())
}

#[test]
fn each_program_is_understood_and_its_secret_kept_in_the_answer() {
    for one in &MESSAGES {
        let by = one.by;
        let outside = format!("{}Content-Type: application/pkcs7-mime\n\nx\n", one.outside);
        let (outside, inside) = (mime(&outside), mime(one.inside));
        let headers = Headers::read(outside.message(), Some(inside.message()), one.is_encrypted);
        assert_eq!(headers.inside().is_some(), one.is_protected, "{by}");
        let subject = headers.field("Subject").unwrap();
        assert_eq!(subject.text(), one.subject, "{by}");
        assert_eq!(hidden(&headers), one.hidden, "{by}");
        assert!(headers.sender().unwrap().is_one(), "{by}");

        // What it hid, our answer hides.
        let is_secret = headers.is_hidden("Subject");
        let shown = if is_secret {
            SubjectOutside::Hidden
        } else {
            SubjectOutside::Readable
        };
        let (whole, inside) = answer(&format!("Re: {}", one.subject), shown);
        let ours = Headers::read(whole.message(), Some(inside.message()), true);
        let expected = ["Subject"].into_iter().filter(|_| is_secret);
        assert_eq!(hidden(&ours), expected.collect::<Vec<_>>(), "{by}");
        let Some(Field::Protected { text, .. }) = ours.field("Subject") else {
            panic!("{by}: not protected");
        };
        assert_eq!(text, format!("Re: {}", one.subject));
        let outer = whole.message().subject();
        assert_eq!(outer.as_str().contains(one.subject), !is_secret, "{by}");
        assert!(ours.sender().unwrap().is_one());
        assert!(!ours.is_hidden("Autocrypt"));
    }
}

/// The same fields as the RFC's own example, in the same places.
#[test]
fn ours_is_built_as_the_example_of_the_rfc() {
    let (_, ours) = answer("smime-signed-enc-hp-baseline-reply", SubjectOutside::Hidden);
    let theirs = mime(MESSAGES[0].inside);
    let told = |mime: &Mime| {
        let all = mime.message().headers("HP-Outer");
        let names = all.map(|one| one.trim().split(':').next().unwrap().to_owned());
        // What only one of them has at all.
        let mut names: Vec<_> = names
            .filter(|name| !["User-Agent", "References", "Autocrypt"].contains(&name.as_str()))
            .collect();
        names.sort_unstable();
        names
    };
    assert_eq!(told(&ours), told(&theirs));
    assert_eq!(told(&ours).len(), 6);
    for name in ["hp", "charset"] {
        let of = |mime: &Mime| mime.message().parameter(name).map(str::to_owned);
        assert_eq!(of(&ours), of(&theirs));
    }
}
