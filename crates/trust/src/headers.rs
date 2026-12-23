//! What a message says about itself inside of what is signed or encrypted, against what stands outside, where every
//! server on the way can read and change it (RFC 9788, and the two older ways).
//!
//! Inside and outside may differ on purpose: an encrypted message says `Subject: [...]` outside. They must not differ in
//! who sent it. Servers check the sender outside; somebody who signs in his own name that another one wrote the message
//! would otherwise have that shown with a good mark.

use my_mail_mime::MessageView;
use my_mail_seal::facts::Address;
use my_mail_seal::verdict::Sender;

/// The headers of a message as the one who reads it should see them.
#[derive(Debug, Clone, Copy)]
pub struct Headers<'m> {
    outside: MessageView<'m>,
    inside: Option<Inside<'m>>,
}

#[derive(Debug, Clone, Copy)]
struct Inside<'m> {
    message: MessageView<'m>,
    hides: Hides,
}

/// How to find out what a sender hid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hides {
    /// He hid nothing, or the message is not encrypted.
    Nothing,
    /// He wrote down inside what stands outside.
    Said,
    /// He did not, so what stands outside now has to do. Servers can have changed that.
    Guessed,
}

/// One header, and what is known of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Field {
    /// It stands inside, as the sender wrote it.
    Protected {
        /// What it says.
        text: String,
        /// Whether it says something else outside, or nothing: then only the readers know it, and an answer has to
        /// hide it too.
        is_hidden: bool,
    },
    /// It stands only outside. Anybody on the way can have written it.
    Outside(String),
}

impl Field {
    /// What it says.
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::Protected { text, .. } | Self::Outside(text) => text,
        }
    }
}

impl<'m> Headers<'m> {
    /// `payload` is what was signed or came out of the encryption **around the whole message**, all layers off; a part
    /// that is protected among others says nothing about the message. `None` if there is none.
    #[must_use]
    pub fn read(
        outside: MessageView<'m>,
        payload: Option<MessageView<'m>>,
        is_encrypted: bool,
    ) -> Self {
        Self {
            outside,
            inside: payload.and_then(|payload| Inside::read(payload, is_encrypted)),
        }
    }

    /// The message with the protected headers, if it has some. **An answer takes everybody it goes to, its subject and what
    /// it refers to from here alone**: a server can write another reader outside. Not so if it names
    /// [another sender](Self::other_sender): then the answer goes to the one outside and to nobody else.
    #[must_use]
    pub fn inside(&self) -> Option<MessageView<'m>> {
        self.inside.map(|inside| inside.message)
    }

    /// The first header with this name. The one outside is only taken if there is none inside.
    ///
    /// **Who sent it, and where an answer goes, is never taken from the inside if that names
    /// [another sender](Self::other_sender)**: whoever wrote the message can write any name there, and only the one
    /// outside was looked at by servers. If both are the same person, the name is as he protected it.
    #[must_use]
    pub fn field(&self, name: &str) -> Option<Field> {
        let is_about_sender = ["from", "sender", "reply-to"]
            .iter()
            .any(|one| name.eq_ignore_ascii_case(one));
        let inside = self
            .inside
            .filter(|_| !is_about_sender || self.other_sender().is_none())
            .and_then(|inside| Some((inside, inside.message.header(name)?)));
        match inside {
            Some((inside, text)) => Some(Field::Protected {
                is_hidden: inside.hides(&self.outside, name),
                text,
            }),
            None => self.outside.header(name).map(Field::Outside),
        }
    }

    /// Whom the message names as its sender inside, if that is not the one outside. **This is said beside the sender**, and
    /// no name from inside stands in the place of his. It is what the header says, and can be several or no address.
    #[must_use]
    pub fn other_sender(&self) -> Option<String> {
        let named = self.inside?.message.header("from")?;
        let is_one = self.sender().is_some_and(|sender| sender.is_one());
        (!is_one).then_some(named)
    }

    /// Whether this was hidden from everybody but the readers.
    #[must_use]
    pub fn is_hidden(&self, name: &str) -> bool {
        matches!(self.field(name), Some(Field::Protected { is_hidden, .. }) if is_hidden)
    }

    /// Who the message says it is from, for the verdict on its signature. `None` if it says several or none, outside or
    /// inside: then **no signature gets a good mark**, as nobody could say whose it would have to be.
    ///
    /// Without a signature that is in order the sender shown is the one outside.
    #[must_use]
    pub fn sender(&self) -> Option<Sender> {
        let inner = match self.inside {
            Some(inside) if inside.message.header("from").is_some() => Some(one(&inside.message)?),
            _ => None,
        };
        Some(Sender::new(one(&self.outside)?, inner))
    }
}

/// The one address a message says it is from.
fn one(message: &MessageView<'_>) -> Option<Address> {
    if message.has_several_from() {
        return None;
    }
    Address::read(message.from()?.address.as_str())
}

impl<'m> Inside<'m> {
    fn read(payload: MessageView<'m>, is_encrypted: bool) -> Option<Self> {
        let found = |message, hides| {
            let hides = if is_encrypted { hides } else { Hides::Nothing };
            Some(Self { message, hides })
        };
        if let Some(way) = payload.parameter("hp") {
            // What a sender meant whose message was encrypted by somebody else on the way: nothing was hidden.
            return match way.to_ascii_lowercase().as_str() {
                "cipher" => found(payload, Hides::Said),
                "clear" => found(payload, Hides::Nothing),
                _ => None,
            };
        }
        if payload.parameter("protected-headers").is_some() {
            return found(payload, Hides::Guessed);
        }
        // The way of S/MIME 3.1: the whole message in a wrapping, itself neither signed nor encrypted. Otherwise it is a
        // message that somebody passed on.
        let message = payload.wrapped()?;
        let is_plain = message.protection().is_none() && message.parameter("hp").is_none();
        is_plain.then(|| found(message, Hides::Guessed))?
    }

    fn hides(&self, outside: &MessageView<'_>, name: &str) -> bool {
        let seen: Vec<String> = match self.hides {
            Hides::Nothing => return false,
            Hides::Guessed => outside.headers(name).map(|one| plain(&one)).collect(),
            Hides::Said => {
                let all = self.message.headers("hp-outer");
                all.filter_map(|one| {
                    let (own, text) = one.split_once(':')?;
                    let is_it = own.trim().eq_ignore_ascii_case(name);
                    is_it.then(|| plain(text))
                })
                .collect()
            }
        };
        let mut all = self.message.headers(name);
        all.any(|one| !seen.contains(&plain(&one)))
    }
}

/// Folded in another way it is the same.
fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use my_mail_mime::Mime;
    use proptest::prelude::*;

    use super::*;

    const OUTSIDE: &str = "From: Mara <mara@example.org>\nTo: pia@example.org\nSubject: [...]\nX-Mark: added\n\
        Content-Type: application/pgp-encrypted\n\n";
    const INSIDE: &str = "From: Mara M. <Mara@example.org>\nTo: pia@example.org\nSubject: The =?utf-8?q?caf=C3=A9?=\n";

    fn mime(text: &str) -> Mime {
        Mime::read(text.replace('\n', "\r\n").into_bytes()).unwrap()
    }

    fn with<T>(
        outside: &str,
        inside: &str,
        is_encrypted: bool,
        see: impl Fn(Headers<'_>) -> T,
    ) -> T {
        let (outside, inside) = (mime(outside), mime(inside));
        see(Headers::read(
            outside.message(),
            Some(inside.message()),
            is_encrypted,
        ))
    }

    fn hidden(headers: Headers<'_>) -> Vec<&'static str> {
        let all = ["From", "To", "Subject", "X-Mark", "Date"];
        all.into_iter()
            .filter(|name| headers.is_hidden(name))
            .collect()
    }

    fn typed(parameters: &str) -> String {
        format!("{INSIDE}Content-Type: text/plain; charset=utf-8{parameters}\n")
    }

    #[test]
    fn what_the_sender_wrote_down_says_what_he_hid() {
        let inside = typed("; hp=\"cipher\"")
            + "HP-Outer: From: Mara M.\n <Mara@example.org>\nhp-outer: To: pia@example.org\nHP-Outer: Subject: [...]\n\ntext\n";
        with(OUTSIDE, &inside, true, |headers| {
            assert_eq!(hidden(headers), ["Subject"]);
            let subject = headers.field("subject").unwrap();
            assert_eq!(subject.text(), "The café");
            assert_eq!(
                headers.field("x-mark").unwrap(),
                Field::Outside("added".into())
            );
            assert_eq!(headers.field("Date"), None);
            assert!(headers.sender().unwrap().is_one());
        });
        // It was not encrypted by the sender, or not at all.
        with(OUTSIDE, &inside, false, |headers| {
            assert_eq!(hidden(headers).len(), 0);
        });
        let clear = inside.replace("cipher", "clear");
        with(OUTSIDE, &clear, true, |headers| {
            assert_eq!(hidden(headers).len(), 0);
            assert!(headers.inside().is_some());
        });
        // What a server writes outside later changes nothing of it.
        let outside = OUTSIDE.replace("[...]", "The café").replace("pia@", "eve@");
        with(&outside, &inside, true, |headers| {
            assert_eq!(hidden(headers), ["Subject"]);
            let to = headers.inside().unwrap().to().mailboxes;
            assert_eq!(to[0].address.as_str(), "pia@example.org");
        });
    }

    #[test]
    fn the_older_ways_are_read_too() {
        let marked = typed("; protected-headers=\"v1\"") + "\ntext\n";
        let wrapped = format!("Content-Type: message/rfc822\n\n{}\ntext\n", typed(""));
        for inside in [&marked, &wrapped] {
            with(OUTSIDE, inside, true, |headers| {
                // The name is another one outside.
                assert_eq!(hidden(headers), ["From", "Subject"]);
                assert_eq!(headers.field("Subject").unwrap().text(), "The café");
                assert!(
                    headers
                        .inside()
                        .unwrap()
                        .root()
                        .media_type()
                        .to_string()
                        .starts_with("text/plain")
                );
            });
        }
        with(OUTSIDE, &wrapped, false, |headers| {
            assert_eq!(hidden(headers).len(), 0);
        });
    }

    #[test]
    fn a_message_without_protected_headers_has_only_those_outside() {
        let signed = "Content-Type: message/rfc822\n\nSubject: passed on\nContent-Type: multipart/signed; \
            protocol=\"application/pgp-signature\"; boundary=b\n\n--b\n\ntext\n--b\nContent-Type: application/pgp-signature\n\nx\n--b--\n";
        let other = format!(
            "Content-Type: message/rfc822\n\n{}\ntext\n",
            typed("; hp=\"clear\"")
        );
        let unknown = typed("; hp=\"other\"") + "\ntext\n";
        for inside in [&(typed("") + "\ntext\n"), signed, &other, &unknown] {
            with(OUTSIDE, inside, true, |headers| {
                assert!(headers.inside().is_none(), "{inside}");
                assert_eq!(
                    headers.field("Subject"),
                    Some(Field::Outside("[...]".into()))
                );
                assert!(headers.sender().unwrap().is_one());
            });
        }
        let outside = mime(OUTSIDE);
        assert!(
            Headers::read(outside.message(), None, false)
                .inside()
                .is_none()
        );
    }

    #[test]
    fn a_message_has_one_sender_or_none() {
        let inside = |from: &str| format!("{from}Content-Type: text/plain; hp=\"clear\"\n\ntext\n");
        let is_one = |outside: &str, from: &str| {
            with(outside, &inside(from), false, |headers| {
                headers.sender().map(|one| one.is_one())
            })
        };
        assert_eq!(is_one(OUTSIDE, "From: <mara@EXAMPLE.org>\n"), Some(true));
        assert_eq!(
            is_one(OUTSIDE, "From: Mara <boss@example.org>\n"),
            Some(false)
        );
        // Not said again inside: then it counts as it stands outside.
        assert_eq!(is_one(OUTSIDE, ""), Some(true));
        let two = "From: mara@example.org\nFrom: boss@example.org\n";
        for from in [
            two,
            "From: mara@example.org, boss@example.org\n",
            "From: Mara\n",
        ] {
            assert_eq!(is_one(OUTSIDE, from), None, "{from}");
        }
        let outside = OUTSIDE.replacen("From:", "From: boss@example.org\nFrom:", 1);
        assert_eq!(is_one(&outside, "From: mara@example.org\n"), None);
        assert_eq!(
            is_one("Subject: no sender\n\n", "From: mara@example.org\n"),
            None
        );
    }

    #[test]
    fn another_sender_inside_is_named_and_never_shown_as_the_sender() {
        let inside = |from: &str| {
            format!(
                "{from}Sender: x@example.org\nReply-To: x@example.org\nSubject: in\n\
                Content-Type: text/plain; hp=\"clear\"\n\ntext\n"
            )
        };
        let outside = OUTSIDE.replacen("To:", "Reply-To: list@example.org\nTo:", 1);
        let two = "From: mara@example.org\nFrom: boss@example.org\n";
        for (from, other) in [
            ("From: Boss <boss@example.org>\n", "Boss <boss@example.org>"),
            (two, "mara@example.org"),
            ("From: nobody\n", "nobody"),
        ] {
            with(&outside, &inside(from), true, |headers| {
                assert_eq!(headers.other_sender().as_deref(), Some(other));
                let mara = Field::Outside("Mara <mara@example.org>".into());
                assert_eq!(headers.field("FROM"), Some(mara));
                assert_eq!(headers.field("Sender"), None);
                let list = Field::Outside("list@example.org".into());
                assert_eq!(headers.field("Reply-To"), Some(list));
                assert_eq!(headers.field("Subject").unwrap().text(), "in");
                assert!(!headers.is_hidden("From"));
            });
        }
        for from in ["", "From: M. <mara@example.org>\n"] {
            with(&outside, &inside(from), true, |headers| {
                assert_eq!(headers.other_sender(), None);
                assert_eq!(headers.field("Reply-To").unwrap().text(), "x@example.org");
            });
        }
    }

    proptest! {
        #[test]
        fn nothing_breaks_it(outside in "(From: |HP-Outer: |Subject|:|\n| |[a-z@<>=?;\"]){0,40}", inside in "(Content-Type: message/rfc822; hp=|cipher|From: |HP-Outer: |:|\n| |[a-z@<>=?;\"]){0,40}") {
            with(&format!("Date: x\n{outside}\n\n"), &format!("Date: x\n{inside}\n\n"), true, |headers| {
                let _ = (headers.sender(), headers.field("subject"), headers.is_hidden("from"));
            });
        }
    }
}
