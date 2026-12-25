//! Which layer lies around a message or a part, by its structure alone. Nothing is guessed: `my-mail-mime` counts a part
//! as protected only if it is built as the standards say, and here come the few other shapes that servers make of one.

use my_mail_mime::{
    CrlfWriter, Disposition, MessageView, Mime, Part, PartPath, Protection, ReadError, Scheme,
    SmimeKind,
};
use std::io::Write as _;

/// The longest text of the part that says which version of OpenPGP follows.
const VERSION: u64 = 1000;

/// A layer, with its bytes.
pub(crate) enum Shell {
    /// A signature beside what it signs.
    Signed {
        scheme: Scheme,
        signature: Vec<u8>,
        /// Read from the signed bytes, with the line ends they were signed with.
        inside: Result<Mime, ReadError>,
    },
    /// A message of OpenPGP.
    Pgp(Vec<u8>),
    /// A CMS message. Only its content says whether it is signed or encrypted.
    Smime(Vec<u8>),
}

/// Where a layer is looked for.
#[derive(Clone)]
pub(crate) enum Around {
    /// Around all of a message, as it came.
    Message,
    /// Around the first part, beside which a mailing list put its footer.
    List,
    /// Around this part.
    Part(PartPath),
    /// Around all of what was in another layer.
    Inside,
}

/// The layer around this, if there is one. It decodes and copies: work for a thread that may block.
pub(crate) fn shell(mime: &Mime, around: &Around) -> Option<Shell> {
    let message = mime.message();
    match around {
        Around::Message => {
            let found = of(mime, message.protection());
            found.or_else(|| of_server(message.root()))
        }
        Around::List => of(mime, before_footer(&message)?.protection()),
        Around::Part(path) => of(mime, protection_of(mime, path)),
        Around::Inside => of(mime, message.protection()),
    }
}

/// Whoever lists the parts of a message knows an encrypted one by where its data is: in OpenPGP the last of the two parts that are one
/// together.
fn protection_of<'m>(mime: &'m Mime, path: &PartPath) -> Option<Protection<'m>> {
    let own = || mime.part(path)?.protection();
    let around = || {
        let path_of_data = path.to_string();
        let (outer, _) = path_of_data.rsplit_once('.')?;
        let protection = mime.part(&outer.parse().ok()?)?.protection()?;
        let is_its =
            matches!(&protection, Protection::PgpEncrypted { data } if data.path() == Some(path));
        is_its.then_some(protection)
    };
    own().or_else(around)
}

fn of(mime: &Mime, protection: Option<Protection<'_>>) -> Option<Shell> {
    Some(match protection? {
        Protection::Signed {
            scheme,
            signed,
            signature,
            ..
        } => {
            // Signed is the text with these line ends, and so nothing else may be read either.
            let mut bytes = CrlfWriter::new(Vec::with_capacity(signed.raw().len()));
            bytes.write_all(signed.raw()).ok()?;
            Shell::Signed {
                scheme,
                signature: signature.decode(),
                inside: mime.read_inside(bytes.into_inner()),
            }
        }
        Protection::PgpEncrypted { data } => Shell::Pgp(data.decode()),
        // They protect nothing and are listed as a file.
        Protection::Smime {
            kind: SmimeKind::Certificates,
            ..
        } => return None,
        Protection::Smime { data, .. } => Shell::Smime(data.decode()),
    })
}

/// What servers make of an encrypted message. What opens is still only what was encrypted.
fn of_server(root: Part<'_>) -> Option<Shell> {
    if root.is_damaged() || root.is_cut() {
        return None;
    }
    let media_type = root.media_type();
    match media_type.as_str() {
        // Some name S/MIME by its file name alone (RFC 8551, 3.9).
        "application/octet-stream" => {
            let is_smime = root
                .file_name()
                .extension()
                .is_some_and(|own| own.eq_ignore_ascii_case("p7m"));
            let bytes = is_smime.then(|| root.decode())?;
            // Every CMS message begins so; anything else is a file with that name.
            (bytes.first() == Some(&0x30)).then_some(Shell::Smime(bytes))
        }
        // Exchange writes `mixed` for `encrypted`, and puts an empty text before it.
        "multipart/mixed" => {
            let parts: Vec<_> = root.children().take(4).collect();
            let [before @ .., version, data] = &parts[..] else {
                return None;
            };
            let is = |part: &Part<'_>, is_it: &str| {
                part.media_type().as_str() == is_it && !part.is_damaged() && !part.is_cut()
            };
            let is_right = before.len() <= 1
                && before.iter().all(is_empty_text)
                && is(version, "application/pgp-encrypted")
                && version.decoded_len() <= VERSION
                && version
                    .decode()
                    .trim_ascii()
                    .eq_ignore_ascii_case(b"version: 1")
                && is(data, "application/octet-stream");
            is_right.then(|| Shell::Pgp(data.decode()))
        }
        _ => None,
    }
}

fn is_empty_text(part: &Part<'_>) -> bool {
    matches!(part.media_type().as_str(), "text/plain" | "text/html")
        && part.decoded_len() <= VERSION
        && part.decode().trim_ascii().is_empty()
}

/// The part before a footer, if this came over a mailing list that added one (RFC 9787, 6.2.1.1): two parts, the second
/// a text and nothing else.
pub(crate) fn before_footer<'m>(message: &MessageView<'m>) -> Option<Part<'m>> {
    let root = message.root();
    let is_from_list = message.header("list-id").is_some() || message.list_post().is_some();
    if !is_from_list
        || root.media_type().as_str() != "multipart/mixed"
        || root.is_damaged()
        || root.is_cut()
    {
        return None;
    }
    let mut parts = root.children();
    let (Some(first), Some(footer), None) = (parts.next(), parts.next(), parts.next()) else {
        return None;
    };
    let is_footer = footer.media_type().as_str() == "text/plain"
        && footer.disposition() != Some(Disposition::Attachment)
        && !footer.is_damaged()
        && !footer.is_cut();
    is_footer.then_some(first)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;

    use super::*;

    const DATA: &str = "Content-Type: application/octet-stream\n\nthe data";
    const VERSION_1: &str = "Content-Type: application/pgp-encrypted\n\nVersion: 1";
    const FOOTER: &str = "Content-Type: text/plain\n\n-- \nthe list";

    fn mime(text: &str) -> Mime {
        Mime::read(text.replace('\n', "\r\n").into_bytes()).unwrap()
    }

    fn multipart(kind: &str, boundary: &str, parts: &[&str]) -> String {
        let parts = parts.iter().map(|part| format!("--{boundary}\n{part}\n"));
        let parts: String = parts.collect();
        format!("Content-Type: multipart/{kind}; boundary={boundary}\n\n{parts}--{boundary}--\n")
    }

    fn signed(part: &str) -> String {
        let signature = "Content-Type: application/pgp-signature\n\nx";
        multipart("signed", "s", &[part, signature])
    }

    /// What is around it, in a word.
    fn around(text: &str, around: &Around) -> Option<&'static str> {
        shell(&mime(text), around).map(|found| match found {
            Shell::Signed { .. } => "signed",
            Shell::Pgp(_) => "pgp",
            Shell::Smime(_) => "smime",
        })
    }

    #[test]
    fn only_what_is_around_all_of_a_message_is_its_layer() {
        let part = signed("Content-Type: text/plain\n\ntext");
        assert_eq!(around(&part, &Around::Message), Some("signed"));
        assert_eq!(around(&part, &Around::Inside), Some("signed"));
        let among = multipart("mixed", "m", &[&part, FOOTER]);
        assert_eq!(around(&among, &Around::Message), None);
        let first = Around::Part("1".parse().unwrap());
        assert_eq!(around(&among, &first), Some("signed"));
        for (none, why) in [("2", "a text"), ("7", "nothing")] {
            let none = Around::Part(none.parse().unwrap());
            assert_eq!(around(&among, &none), None, "{why}");
        }
        let certificates = "Content-Type: application/pkcs7-mime; smime-type=certs-only\n\nx";
        assert_eq!(around(certificates, &Around::Message), None);
    }

    #[test]
    fn an_encrypted_part_is_known_by_its_data_too() {
        let sealed = multipart("encrypted", "e", &[VERSION_1, DATA]);
        let sealed = sealed.replacen(
            "boundary=e",
            "protocol=\"application/pgp-encrypted\"; boundary=e",
            1,
        );
        let among = multipart("mixed", "m", &[FOOTER, &sealed, FOOTER]);
        let at = |path: &str| around(&among, &Around::Part(path.parse().unwrap()));
        assert_eq!((at("2"), at("2.2")), (Some("pgp"), Some("pgp")));
        for other in ["1", "2.1", "2.3", "3"] {
            assert_eq!(at(other), None, "{other}");
        }
    }

    #[test]
    fn what_was_signed_is_read_with_the_line_ends_it_was_signed_with() {
        let text = signed("Content-Type: text/plain\n\none\ntwo");
        for text in [text.replace('\n', "\r\n"), text] {
            let mime = Mime::read(text.into_bytes()).unwrap();
            let Some(Shell::Signed { inside, .. }) = shell(&mime, &Around::Message) else {
                unreachable!()
            };
            assert_eq!(
                inside.unwrap().bytes(),
                b"Content-Type: text/plain\r\n\r\none\r\ntwo"
            );
        }
    }

    #[test]
    fn a_footer_is_allowed_for_only_as_lists_add_it() {
        let part = signed("Content-Type: text/plain\n\ntext");
        let list = "List-Id: <a.example.org>\n";
        let good = format!("{list}{}", multipart("mixed", "m", &[&part, FOOTER]));
        assert_eq!(around(&good, &Around::List), Some("signed"));
        let post = good.replace(list, "List-Post: <mailto:a@example.org>\n");
        assert_eq!(around(&post, &Around::List), Some("signed"));
        let mixed = |parts: &[&str]| format!("{list}{}", multipart("mixed", "m", parts));
        let file = "Content-Disposition: attachment; filename=a.txt\n".to_owned() + FOOTER;
        for none in [
            // Nobody says that it came over a list.
            good.replace(list, ""),
            good.replace("multipart/mixed", "multipart/related"),
            // The end is missing.
            good.replace("--m--", ""),
            mixed(&[&part]),
            mixed(&[FOOTER, &part]),
            mixed(&[&part, FOOTER, FOOTER]),
            mixed(&[&part, "Content-Type: text/html\n\n<p>"]),
            mixed(&[&part, &file]),
            mixed(&[FOOTER, FOOTER]),
        ] {
            assert_eq!(around(&none, &Around::List), None, "{none}");
        }
    }

    #[test]
    fn what_exchange_makes_of_an_encrypted_message_is_one() {
        let empty = "Content-Type: text/plain\n\n\n ";
        for parts in [&[VERSION_1, DATA][..], &[empty, VERSION_1, DATA]] {
            let text = multipart("mixed", "m", parts);
            let Some(Shell::Pgp(data)) = shell(&mime(&text), &Around::Message) else {
                unreachable!()
            };
            assert_eq!(data, b"the data");
            // Only of the message itself, as only that went through a server.
            assert_eq!(around(&text, &Around::Inside), None);
        }
        let other = VERSION_1.replace("Version: 1", "MZ");
        let named = DATA.replace("octet-stream", "pdf");
        for parts in [
            &[FOOTER, VERSION_1, DATA][..],
            &[empty, empty, VERSION_1, DATA],
            &[VERSION_1, DATA, empty],
            &[&other, DATA],
            &[VERSION_1, &named],
            &[DATA],
            &[],
        ] {
            let text = multipart("mixed", "m", parts);
            assert_eq!(around(&text, &Around::Message), None, "{text}");
        }
        let cut = multipart("mixed", "m", &[VERSION_1, DATA]).replace("--m--", "");
        assert_eq!(around(&cut, &Around::Message), None);
    }

    #[test]
    fn a_name_can_say_that_it_is_smime() {
        let file = |name: &str, body: &str| {
            format!(
                "Content-Type: application/octet-stream; name={name}\n\
                Content-Transfer-Encoding: base64\n\n{body}\n"
            )
        };
        let is = |text: &str| around(text, &Around::Message);
        assert_eq!(is(&file("smime.P7M", "MIAA")), Some("smime"));
        assert_eq!(is(&file("smime.p7m", "aGVsbG8=")), None);
        assert_eq!(is(&file("other.bin", "MIAA")), None);
        assert_eq!(around(&file("smime.p7m", "MIAA"), &Around::Inside), None);
    }

    proptest! {
        #[test]
        fn nothing_breaks_it(text in "(Content-Type: |multipart/(mixed|signed|encrypted)|application/(pkcs7-mime|octet-stream)|; boundary=b|--b|--|List-Id: x|\n| ){0,40}") {
            let mime = mime(&format!("X: y\n{text}"));
            for around in [Around::Message, Around::List, Around::Inside] {
                let _ = shell(&mime, &around);
            }
        }
    }
}
