//! `mailto:` links (RFC 6068): what a web page, a document or a mail asks to be written.
//!
//! Whoever wrote the link is a stranger, and following it is one click. So a link fills in who the
//! message goes to, its subject and its text, and nothing else: it chooses no account, attaches no
//! file, sends nothing, and every recipient is seen before sending.

use std::fmt;

use percent_encoding::percent_decode_str;

use crate::address_list::parse_address_list;
use crate::recipient::{Recipient, RecipientEntry, RecipientList};

/// The longest link that is read, in bytes.
pub const MAX_MAIL_LINK_BYTES: usize = 64 * 1024;

/// The most recipients a link gives a message, To, Cc and Bcc together. The rest is left out.
pub const MAX_MAIL_LINK_RECIPIENTS: usize = 100;

/// What a `mailto:` link asks to be written. `Debug` shows how much there is, not what.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct MailLink {
    /// Who it goes to; nobody twice.
    pub to: Vec<Recipient>,
    /// Who gets a copy.
    pub cc: Vec<Recipient>,
    /// Who gets a copy unseen by the others.
    pub bcc: Vec<Recipient>,
    /// The subject, on one line; may be empty.
    pub subject: String,
    /// The text, plain, with `\n` between its lines; may be empty.
    pub body: String,
    /// It named a file to attach. That is never done: a page could take any file of the user.
    pub wanted_file: bool,
}

impl fmt::Debug for MailLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailLink")
            .field("to", &self.to.len())
            .field("cc", &self.cc.len())
            .field("bcc", &self.bcc.len())
            .field("wanted_file", &self.wanted_file)
            .finish_non_exhaustive()
    }
}

/// Why a text is no link to write a message from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MailLinkError {
    /// It does not start with `mailto:`.
    #[error("not a mailto link")]
    NotAMailLink,
    /// It is longer than [`MAX_MAIL_LINK_BYTES`].
    #[error("the mailto link is too long")]
    TooLong,
    /// It names recipients, and none of them is an address.
    #[error("no address in the mailto link can be used")]
    NoAddress,
}

impl MailLink {
    /// Whether `text` starts as a `mailto:` link does, in any case.
    #[must_use]
    pub fn is_one(text: &str) -> bool {
        after_scheme(text).is_some()
    }

    /// Reads a link.
    ///
    /// - `to`, `cc` and `bcc` add up when they come more than once; of `subject` and `body` the first
    ///   counts. Fields it does not know are passed over, as the RFC asks for.
    /// - What is no address is left out, and so are control characters and those that turn the
    ///   direction of writing. A `+` is a plus.
    ///
    /// # Errors
    ///
    /// See [`MailLinkError`].
    pub fn parse(text: &str) -> Result<Self, MailLinkError> {
        let rest = after_scheme(text).ok_or(MailLinkError::NotAMailLink)?;
        if text.len() > MAX_MAIL_LINK_BYTES {
            return Err(MailLinkError::TooLong);
        }
        // A fragment has no meaning in a mail link.
        let rest = rest.split_once('#').map_or(rest, |(link, _)| link);
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (mut to, mut cc, mut bcc) = <(RecipientList, RecipientList, RecipientList)>::default();
        let mut named = false;
        let mut add = |list: &mut RecipientList, raw: &str| {
            let text = decode(raw);
            named |= !text.trim().is_empty();
            list.extend(
                parse_address_list(&text)
                    .entries
                    .into_iter()
                    .filter(|entry| matches!(entry, RecipientEntry::Valid(_))),
            );
        };
        // `mailto://mara@example.com` is wrong and common.
        add(&mut to, path.trim_start_matches('/'));
        let (mut subject, mut body) = (None, None);
        let mut wanted_file = false;
        for field in query.split('&') {
            let (name, value) = field.split_once('=').unwrap_or((field, ""));
            match decode(name).to_ascii_lowercase().as_str() {
                "to" => add(&mut to, value),
                "cc" => add(&mut cc, value),
                "bcc" => add(&mut bcc, value),
                "subject" => {
                    subject.get_or_insert_with(|| one_line(&decode(value)));
                }
                "body" => {
                    body.get_or_insert_with(|| lines(&decode(value)));
                }
                "attach" | "attachment" => wanted_file = true,
                _ => {}
            }
        }
        let mut room = MAX_MAIL_LINK_RECIPIENTS;
        let mut take = |list: &RecipientList| {
            let taken: Vec<Recipient> = list.recipients().take(room).cloned().collect();
            room -= taken.len();
            taken
        };
        let link = Self {
            to: take(&to),
            cc: take(&cc),
            bcc: take(&bcc),
            subject: subject.unwrap_or_default(),
            body: body.unwrap_or_default(),
            wanted_file,
        };
        let nobody = link.to.is_empty() && link.cc.is_empty() && link.bcc.is_empty();
        if named && nobody && link.subject.is_empty() && link.body.is_empty() {
            return Err(MailLinkError::NoAddress);
        }
        Ok(link)
    }
}

fn after_scheme(text: &str) -> Option<&str> {
    const SCHEME: &str = "mailto:";
    let text = text.trim();
    let start = text.get(..SCHEME.len())?;
    start
        .eq_ignore_ascii_case(SCHEME)
        .then(|| &text[SCHEME.len()..])
}

/// The text behind the percent signs. Bytes that are no UTF-8 become U+FFFD.
fn decode(raw: &str) -> String {
    percent_decode_str(raw).decode_utf8_lossy().into_owned()
}

/// Whether a character has no place in a text a stranger gives the user to send: controls, and those
/// that make text read as something else than it is.
fn is_unwanted(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

fn lines(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.chars().filter(|c| !is_unwanted(*c)).collect()
}

fn one_line(text: &str) -> String {
    let text = lines(text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn parse(text: &str) -> MailLink {
        MailLink::parse(text).unwrap_or_else(|error| panic!("{text}: {error}"))
    }

    fn written(people: &[Recipient]) -> Vec<String> {
        people.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn the_examples_of_the_rfc() {
        assert_eq!(
            written(&parse("mailto:chris@example.com").to),
            ["chris@example.com"]
        );
        let link = parse("mailto:infobot@example.com?subject=current-issue");
        assert_eq!(link.subject, "current-issue");
        let link = parse("mailto:infobot@example.com?body=send%20current-issue%0D%0Asend%20index");
        assert_eq!(link.body, "send current-issue\nsend index");
        let link = parse("mailto:joe@example.com?cc=bob@example.com&body=hello");
        assert_eq!(
            (written(&link.cc), &*link.body),
            (vec!["bob@example.com".to_owned()], "hello")
        );
        let link = parse("mailto:?to=addr1@an.example,addr2@an.example");
        assert_eq!(link.to.len(), 2);
        assert_eq!(
            written(&parse("mailto:gorby%25kremvax@example.com").to),
            ["gorby%kremvax@example.com"]
        );
        assert_eq!(
            written(&parse("mailto:%22not%40me%22@example.org").to),
            ["\"not@me\"@example.org"]
        );
        let link = parse("mailto:user@example.org?subject=caf%C3%A9&body=caf%C3%A9");
        assert_eq!((&*link.subject, &*link.body), ("café", "café"));
    }

    #[test]
    fn what_people_write_is_understood() {
        assert_eq!(
            written(&parse("MAILTO://a@example.com").to),
            ["a@example.com"]
        );
        assert_eq!(parse("mailto:a@example.com;b@example.com").to.len(), 2);
        assert_eq!(
            written(&parse("mailto:Mara%20Weber%20%3Cm@example.com%3E").to),
            ["Mara Weber <m@example.com>"]
        );
        let link = parse(" mailto:a+b@example.com?SUBJECT=1+1&%62ody=x#top ");
        assert_eq!(written(&link.to), ["a+b@example.com"]);
        assert_eq!((&*link.subject, &*link.body), ("1+1", "x"));
        assert_eq!(parse("mailto:"), MailLink::default());
        assert_eq!(parse("mailto:?"), MailLink::default());
    }

    #[test]
    fn fields_add_up_or_the_first_counts() {
        let link = parse(
            "mailto:a@example.com?to=b@example.com&to=A@EXAMPLE.com&subject=1&subject=2&body=&body=2",
        );
        assert_eq!(link.to.len(), 2);
        assert_eq!((&*link.subject, &*link.body), ("1", ""));
    }

    #[test]
    fn nothing_else_is_filled_in() {
        let link = parse(
            "mailto:a@example.com?attach=/etc/passwd&from=x@example.com&in-reply-to=%3Cx%3E&x=1",
        );
        let only = MailLink {
            to: link.to.clone(),
            wanted_file: true,
            ..MailLink::default()
        };
        assert_eq!(link, only);
        assert!(parse("mailto:?Attachment=~/.ssh/id").wanted_file);
    }

    #[test]
    fn a_link_cannot_add_lines_or_turn_the_text() {
        let link = parse(
            "mailto:?subject=Hi%0D%0ABcc:%20x@example.com%00&body=a%07%E2%80%AEb%0D%0Ac%0Dd%09e",
        );
        assert_eq!(link.subject, "Hi Bcc: x@example.com");
        assert_eq!(link.body, "ab\nc\nd\te");
        assert_eq!(link.bcc, []);
    }

    #[test]
    fn what_cannot_be_read_says_why() {
        for (text, error) in [
            ("", MailLinkError::NotAMailLink),
            ("https://example.com", MailLinkError::NotAMailLink),
            ("mailtö:x", MailLinkError::NotAMailLink),
            ("mailto:nobody", MailLinkError::NoAddress),
            ("mailto:?cc=%20x", MailLinkError::NoAddress),
        ] {
            assert_eq!(MailLink::parse(text), Err(error), "{text}");
        }
        let long = format!("mailto:?body={}", "x".repeat(MAX_MAIL_LINK_BYTES));
        assert_eq!(MailLink::parse(&long), Err(MailLinkError::TooLong));
        // Some of it can be used.
        assert_eq!(parse("mailto:nobody?subject=x").subject, "x");
        assert_eq!(parse("mailto:nobody,a@example.com").to.len(), 1);
    }

    #[test]
    fn recipients_have_a_limit_over_all_fields() {
        let people = |name: &str| -> String {
            let all: Vec<_> = (0..70).map(|n| format!("{name}{n}@example.com")).collect();
            all.join(",")
        };
        let link = parse(&format!(
            "mailto:{}?cc={}&bcc={}",
            people("a"),
            people("b"),
            people("c")
        ));
        assert_eq!((link.to.len(), link.cc.len(), link.bcc.len()), (70, 30, 0));
    }

    #[test]
    fn debug_shows_nothing_of_it() {
        let link = parse("mailto:secret@example.com?subject=secret&body=secret");
        assert!(!format!("{link:?}").contains("secret"));
    }

    proptest! {
        #[test]
        fn any_text_is_read_safely(text in "(mailto:)?[ -~\\x00-\\x1f\u{80}-\u{300}%?&=@,;]{0,200}") {
            if let Ok(link) = MailLink::parse(&text) {
                prop_assert!(!link.subject.chars().any(char::is_control));
                prop_assert!(!link.body.chars().any(is_unwanted));
            }
        }

        #[test]
        fn what_is_encoded_comes_back(subject in "[a-zäöü&=?#%+]{0,30}", body in "[a-z&=?#%+\n]{0,60}") {
            use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
            let encode = |text: &str| utf8_percent_encode(text, NON_ALPHANUMERIC).to_string();
            let link = parse(&format!(
                "mailto:m@example.com?subject={}&body={}",
                encode(&subject),
                encode(&body)
            ));
            prop_assert_eq!(link.subject, subject);
            prop_assert_eq!(link.body, body);
        }
    }
}
