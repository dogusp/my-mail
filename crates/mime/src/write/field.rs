//! Header fields as they are written.
//!
//! A field is made of [`Word`]s only, and a word is made by the functions here, which write every
//! character that is not visible ASCII in an encoded form or not at all. So no text, wherever it comes
//! from, can end its field and begin another.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_compose::{MessageIdHeader, Recipient};

use super::WriteError;
use super::encode::hex;

/// The width lines are folded at (RFC 5322, 2.1.1).
const WIDTH: usize = 78;
/// The most bytes of text in an encoded word: 75 characters (RFC 2047, 2) without `=?utf-8?b??=`.
const WORD_ROOM: usize = 63;
/// The longest word and the longest quoted string written as they are. Others are encoded, which can be
/// folded.
const MAX_PLAIN: usize = 60;
/// The most characters of a parameter in one piece (RFC 2231).
const PIECE_ROOM: usize = 54;

/// A piece of a field that is not folded: visible ASCII, and spaces inside of quotes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Word(String);

impl Word {
    /// A word of ours, or one whose type allows only what may stand here. Whatever else is in it is left
    /// out.
    pub(super) fn plain(text: &str) -> Self {
        Self(text.chars().filter(|c| matches!(c, ' '..='~')).collect())
    }

    /// An address with letters that are not ASCII, for servers that take them (RFC 6532).
    fn international(text: &str) -> Self {
        Self(text.chars().filter(|c| !c.is_control()).collect())
    }

    fn ending_with(mut self, end: char) -> Self {
        self.0.push(end);
        self
    }
}

/// Adds the field to `out`: `name: words`, folded between them.
pub(super) fn write_field(out: &mut String, name: &str, words: &[Word]) {
    out.push_str(name);
    out.push(':');
    let mut width = name.len() + 1;
    for (index, Word(word)) in words.iter().enumerate() {
        let is_too_wide = width + 1 + word.len() > WIDTH;
        // The first word stays in the first line, which some programs want, unless that line would
        // be longer than any may be.
        if is_too_wide && (index > 0 || width + word.len() > super::encode::MAX_LINE - 1) {
            out.push_str("\r\n");
            width = 0;
        }
        out.push(' ');
        out.push_str(word);
        width += 1 + word.len();
    }
    out.push_str("\r\n");
}

/// The words of an `HP-Outer` field for the field `name: words`. Its name and the first word are not folded apart, as the
/// grammar has it (RFC 9788, 2.2.1), unless the line would be too long.
pub(super) fn outer(name: &str, words: &[Word]) -> Vec<Word> {
    let mut start = format!("{name}: ");
    let mut words = words.to_vec();
    match words.first_mut() {
        Some(Word(first)) if start.len() + first.len() < super::encode::MAX_LINE => {
            first.insert_str(0, &start);
        }
        // The space comes before the next word.
        Some(_) => {
            start.pop();
            words.insert(0, Word(start));
        }
        None => words.push(Word(start)),
    }
    words
}

/// Text on one line, such as a subject.
pub(super) fn text(value: &str, name: &str) -> Vec<Word> {
    let words = value.split(' ').collect::<Vec<_>>();
    let is_plain = words.iter().all(|word| {
        !word.is_empty() && word.len() <= MAX_PLAIN && word.bytes().all(|b| b.is_ascii_graphic())
    }) && !value.contains("=?");
    if is_plain {
        words.into_iter().map(Word::plain).collect()
    } else {
        encoded(value, WORD_ROOM.saturating_sub(name.len()).max(20))
    }
}

/// `value` as encoded words (RFC 2047) in UTF-8, the first with at most `first_room` bytes in it: base64
/// or the readable form, whichever is shorter. No character is cut.
fn encoded(value: &str, first_room: usize) -> Vec<Word> {
    let length = |character: char| {
        if is_readable(character) || character == ' ' {
            1
        } else {
            3 * character.len_utf8()
        }
    };
    let is_readable_shorter = value.chars().map(length).sum::<usize>() <= value.len() * 4 / 3 + 2;
    let mut words = Vec::new();
    let mut piece = String::new();
    let mut width = 0;
    let mut room = first_room;
    let mut finish = |piece: &mut String| {
        if piece.is_empty() {
            return;
        }
        words.push(Word(if is_readable_shorter {
            format!("=?utf-8?q?{}?=", readable(piece))
        } else {
            format!("=?utf-8?b?{}?=", STANDARD.encode(piece.as_bytes()))
        }));
        piece.clear();
    };
    for character in value.chars() {
        let (now, then) = if is_readable_shorter {
            (width, width + length(character))
        } else {
            (width, width + character.len_utf8())
        };
        let encoded_width = if is_readable_shorter {
            then
        } else {
            then.div_ceil(3) * 4
        };
        if encoded_width > room && now > 0 {
            finish(&mut piece);
            room = WORD_ROOM;
            width = then - now;
        } else {
            width = then;
        }
        piece.push(character);
    }
    finish(&mut piece);
    words
}

/// Whether a character stands for itself in an encoded word, wherever that is (RFC 2047, 5).
const fn is_readable(character: char) -> bool {
    character.is_ascii_alphanumeric() || matches!(character, '!' | '*' | '+' | '-' | '/')
}

fn readable(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut buffer = [0; 4];
    for character in text.chars() {
        match character {
            ' ' => out.push('_'),
            _ if is_readable(character) => out.push(character),
            _ => {
                for byte in character.encode_utf8(&mut buffer).bytes() {
                    out.push('=');
                    out.push(hex(byte >> 4));
                    out.push(hex(byte & 0xf));
                }
            }
        }
    }
    out
}

/// A quoted string of printable ASCII.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars().filter(|c| matches!(c, ' '..='~')) {
        if matches!(character, '"' | '\\') {
            out.push('\\');
        }
        out.push(character);
    }
    out.push('"');
    out
}

/// The name of a person: words, a quoted string, or encoded words.
fn phrase(name: &str) -> Vec<Word> {
    let is_ascii = name.chars().all(|c| matches!(c, ' '..='~')) && !name.contains("=?");
    let is_atom = |word: &str| {
        !word.is_empty()
            && word.len() <= MAX_PLAIN
            && word
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~".contains(&b))
    };
    if name.is_empty() {
        Vec::new()
    } else if is_ascii && name.split(' ').all(is_atom) {
        name.split(' ').map(Word::plain).collect()
    } else if is_ascii && name.len() <= MAX_PLAIN {
        vec![Word(quoted(name))]
    } else {
        encoded(name, WORD_ROOM)
    }
}

/// An address as a server takes it: the domain in the form of DNS, the rest in ASCII unless the server
/// takes more (`is_international`, RFC 6531).
pub(super) fn address(recipient: &Recipient, is_international: bool) -> Result<String, WriteError> {
    let address = recipient.address();
    if is_international {
        return Ok(address.as_str().to_owned());
    }
    if !address.local_part().is_ascii() {
        return Err(WriteError::NeedsInternationalServer);
    }
    let domain = domain(recipient)?;
    Ok(format!("{}@{domain}", address.local_part()))
}

/// The domain of an address in the form of DNS.
pub(super) fn domain(recipient: &Recipient) -> Result<String, WriteError> {
    idna::domain_to_ascii(recipient.address().domain())
        .ok()
        .filter(|domain| !domain.is_empty())
        .ok_or(WriteError::ImpossibleDomain)
}

/// A list of addresses with their names.
pub(super) fn addresses(
    recipients: &[Recipient],
    is_international: bool,
) -> Result<Vec<Word>, WriteError> {
    let mut words = Vec::new();
    for (index, recipient) in recipients.iter().enumerate() {
        let address = address(recipient, is_international)?;
        let name = phrase(recipient.name().as_str());
        let address = if name.is_empty() {
            address
        } else {
            format!("<{address}>")
        };
        words.extend(name);
        let word = Word::international(&address);
        words.push(if index + 1 < recipients.len() {
            word.ending_with(',')
        } else {
            word
        });
    }
    Ok(words)
}

/// Ids of messages, each with its brackets.
pub(super) fn ids<'a>(ids: impl IntoIterator<Item = &'a MessageIdHeader>) -> Vec<Word> {
    ids.into_iter().map(|id| Word::plain(id.as_str())).collect()
}

/// A value and its parameters.
#[derive(Clone)]
pub(super) struct Value(Vec<Word>);

impl Value {
    pub(super) fn new(value: &str) -> Self {
        Self(vec![Word::plain(value)])
    }

    fn push(&mut self, word: Word) {
        if let Some(last) = self.0.last_mut() {
            last.0.push(';');
        }
        self.0.push(word);
    }

    /// A parameter whose value is ours.
    pub(super) fn with(mut self, name: &str, value: &str) -> Self {
        self.push(Word::plain(&format!("{name}={value}")));
        self
    }

    pub(super) fn with_quoted(mut self, name: &str, value: &str) -> Self {
        self.push(Word(format!("{name}={}", quoted(value))));
        self
    }

    /// The name of a file for programs that do not know RFC 2231, Outlook's old versions first: encoded
    /// words in quotes, which Thunderbird, Gmail and Outlook write too.
    pub(super) fn with_old_name(mut self, name: &str) -> Self {
        if is_plain_name(name) {
            return self.with_quoted("name", name);
        }
        let words = encoded(name, WORD_ROOM);
        let last = words.len().saturating_sub(1);
        for (index, Word(word)) in words.into_iter().enumerate() {
            let start = if index == 0 { "name=\"" } else { "" };
            let end = if index == last { "\"" } else { "" };
            let word = Word(format!("{start}{word}{end}"));
            if index == 0 {
                self.push(word);
            } else {
                self.0.push(word);
            }
        }
        self
    }

    /// The name of a file as RFC 2231 has it, in pieces when it is long.
    pub(super) fn with_name(mut self, name: &str) -> Self {
        if is_plain_name(name) {
            return self.with_quoted("filename", name);
        }
        let mut pieces = vec![String::new()];
        let mut buffer = [0; 4];
        for character in name.chars() {
            let mut own = String::new();
            for byte in character.encode_utf8(&mut buffer).bytes() {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_') {
                    own.push(char::from(byte));
                } else {
                    own.push('%');
                    own.push(hex(byte >> 4));
                    own.push(hex(byte & 0xf));
                }
            }
            match pieces.last_mut() {
                Some(last) if last.len() + own.len() <= PIECE_ROOM => last.push_str(&own),
                _ => pieces.push(own),
            }
        }
        if let [piece] = pieces.as_slice() {
            return self.with("filename*", &format!("utf-8''{piece}"));
        }
        for (index, piece) in pieces.iter().enumerate() {
            let start = if index == 0 { "utf-8''" } else { "" };
            self = self.with(&format!("filename*{index}*"), &format!("{start}{piece}"));
        }
        self
    }

    pub(super) fn words(&self) -> &[Word] {
        &self.0
    }
}

/// Whether a name can stand in quotes as it is.
fn is_plain_name(name: &str) -> bool {
    name.len() <= MAX_PLAIN && name.chars().all(|c| matches!(c, ' '..='~')) && !name.contains("=?")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::header::parameter::Parameters;
    use crate::read::decode_header_text;

    fn field(name: &str, words: &[Word]) -> String {
        let mut out = String::new();
        write_field(&mut out, name, words);
        assert!(out.ends_with("\r\n"));
        for line in out.split("\r\n") {
            assert!(line.len() <= 998 && !line.contains(['\r', '\n']), "{out}");
        }
        out
    }

    fn subject(value: &str) -> String {
        field("Subject", &text(value, "Subject"))
    }

    #[test]
    fn a_subject_is_written() {
        assert_eq!(subject("Plans for May"), "Subject: Plans for May\r\n");
        assert_eq!(subject("Grüße"), "Subject: =?utf-8?b?R3LDvMOfZQ==?=\r\n");
        assert_eq!(
            subject("Grüße aus Rom an alle"),
            "Subject: =?utf-8?q?Gr=C3=BC=C3=9Fe_aus_Rom_an_alle?=\r\n"
        );
        assert_eq!(subject("日本"), "Subject: =?utf-8?b?5pel5pys?=\r\n");
        // It would be read as an encoded word.
        assert_eq!(subject("=?x"), "Subject: =?utf-8?b?PT94?=\r\n");
        assert_eq!(subject(""), "Subject:\r\n");
        let long = subject(&"word ".repeat(40).trim_end().replace("word", "words"));
        assert!(long.split("\r\n").all(|line| line.len() <= 78));
    }

    #[test]
    fn nothing_ends_a_field() {
        let evil = "x\r\nBcc: a@example.com\r\n\r\nbody";
        assert!(
            subject(evil)
                .trim_end()
                .split("\r\n")
                .skip(1)
                .all(|line| line.starts_with(' '))
        );
        assert_eq!(Word::plain(evil).0, "xBcc: a@example.combody");
        assert_eq!(Word::international(evil).0, "xBcc: a@example.combody");
        assert!(!quoted(evil).contains('\n'));
        let value = Value::new("attachment").with_old_name(evil).with_name(evil);
        assert!(!field("X", value.words()).contains("\nBcc"));
    }

    #[test]
    fn people_are_written() {
        let one = |name: &str, address: &str| {
            let one = Recipient::new(name, address.parse().unwrap());
            addresses(&[one], false).map(|words| field("To", &words))
        };
        for (name, address, expected) in [
            ("", "m@example.com", "To: m@example.com\r\n"),
            (
                "Mara Weber",
                "m@example.com",
                "To: Mara Weber <m@example.com>\r\n",
            ),
            (
                "Weber, Mara",
                "m@example.com",
                "To: \"Weber, Mara\" <m@example.com>\r\n",
            ),
            (
                "J. \"X\"",
                "m@example.com",
                "To: \"J. \\\"X\\\"\" <m@example.com>\r\n",
            ),
            (
                "Jörg Weber",
                "m@example.com",
                "To: =?utf-8?q?J=C3=B6rg_Weber?= <m@example.com>\r\n",
            ),
            ("", "m@bücher.example", "To: m@xn--bcher-kva.example\r\n"),
            ("", "\"a b\"@example.com", "To: \"a b\"@example.com\r\n"),
        ] {
            assert_eq!(one(name, address).unwrap(), expected);
        }
        assert!(matches!(
            one("", "jörg@example.com"),
            Err(WriteError::NeedsInternationalServer)
        ));
        let jorg = Recipient::new("", "jörg@bücher.example".parse().unwrap());
        let words = addresses(&[jorg.clone(), jorg], true).unwrap();
        assert_eq!(
            field("To", &words),
            "To: jörg@bücher.example, jörg@bücher.example\r\n"
        );
    }

    #[test]
    fn file_names_are_written_twice() {
        let both = |name: &str| {
            field(
                "X",
                Value::new("a/b")
                    .with_old_name(name)
                    .with_name(name)
                    .words(),
            )
        };
        assert_eq!(
            both("a b.pdf"),
            "X: a/b; name=\"a b.pdf\"; filename=\"a b.pdf\"\r\n"
        );
        assert_eq!(
            both("über-uns.pdf"),
            "X: a/b; name=\"=?utf-8?q?=C3=BCber-uns=2Epdf?=\";\r\n filename*=utf-8''%C3%BCber-uns.pdf\r\n"
        );
        assert!(both(&"ü".repeat(90)).contains("filename*4*="));
    }

    proptest! {
        #[test]
        fn a_text_comes_back(value in "([a-z=?_é日 ]|\\PC){0,120}") {
            let value = my_mail_model::Subject::new(&value);
            let written = subject(value.as_str());
            prop_assert!(written.is_ascii());
            prop_assert!(written.split("\r\n").all(|line| line.len() <= 90));
            let read = decode_header_text(written.strip_prefix("Subject:").unwrap().as_bytes());
            prop_assert_eq!(my_mail_model::Subject::new(&read), value);
        }

        #[test]
        fn a_file_name_comes_back(name in "([a-z\"\\\\;=?'%*é日 .]|\\PC){1,120}") {
            let value = Value::new("a/b").with_old_name(&name).with_name(&name);
            let written = field("X", value.words());
            let read = Parameters::read(written.strip_prefix("X:").unwrap());
            prop_assert_eq!(read.get("filename"), Some(name.as_str()));
            prop_assert_eq!(read.get("name"), Some(name.as_str()));
        }
    }
}
