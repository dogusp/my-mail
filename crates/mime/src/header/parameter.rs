//! `Content-Type` and `Content-Disposition`: a value and its parameters (RFC 2045, 5.1; RFC 2231).

use percent_encoding::percent_decode_str;

use super::unfold;
use super::word::decode_words;
use crate::charset::decode_text;

/// The most parameters read of one field. A long name in pieces has a few dozen.
const MAX_PARAMETERS: usize = 500;

/// A value and its parameters.
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) struct Parameters {
    /// What comes before the first `;`, without comments, in lower case.
    pub(crate) value: String,
    /// The names in lower case, each once.
    all: Vec<(String, String)>,
}

/// One parameter as it is written.
struct Piece {
    name: String,
    /// Its number, when the value is in pieces.
    number: u32,
    /// Whether percent signs in it stand for bytes, and the charset comes first in the first piece.
    is_extended: bool,
    /// Whether it is written in the way of RFC 2231, which counts more than the plain one.
    is_new: bool,
    text: String,
}

impl Parameters {
    pub(crate) fn read(field: &str) -> Self {
        let field = unfold(field);
        let mut rest = Semicolons { rest: &field };
        let first = without_comments(rest.next().unwrap_or_default());
        // `multipart/mixed boundary=x`: some programs forget the first semicolon.
        let (value, forgotten) = match first.trim().split_once(char::is_whitespace) {
            Some((value, more)) if more.contains('=') => (value, Some(more)),
            _ => (first.trim(), None),
        };
        let value = value.to_ascii_lowercase();
        let mut pieces = forgotten
            .into_iter()
            .chain(rest)
            .filter_map(Piece::read)
            .take(MAX_PARAMETERS)
            .collect::<Vec<_>>();
        // Pieces of a value can come in any order. Of a parameter written twice the first counts.
        pieces.sort_by(|a, b| (&a.name, !a.is_new, a.number).cmp(&(&b.name, !b.is_new, b.number)));
        let mut all: Vec<(String, String)> = Vec::new();
        for same in pieces.chunk_by(|a, b| a.name == b.name) {
            let Some(first) = same.first() else { continue };
            let value = if first.is_new {
                joined(same)
            } else {
                first.text.clone()
            };
            let value = if is_file_name(&first.name) {
                // Outlook and others put encoded words in the quotes, where RFC 2047 allows none.
                decode_words(&value)
            } else {
                value
            };
            all.push((first.name.clone(), value));
        }
        Self { value, all }
    }

    /// The parameter with this name (in lower case).
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        self.all
            .iter()
            .find(|(own, _)| own == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Splits at the semicolons outside of quotes.
struct Semicolons<'a> {
    rest: &'a str,
}

impl<'a> Iterator for Semicolons<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        if self.rest.is_empty() {
            return None;
        }
        let mut in_quotes = false;
        let mut is_escaped = false;
        let mut last = '=';
        for (at, character) in self.rest.char_indices() {
            match character {
                _ if is_escaped => is_escaped = false,
                '\\' if in_quotes => is_escaped = true,
                // A quote in the middle of a word is a character (`name=5"-disk`).
                '"' if in_quotes || last == '=' => in_quotes = !in_quotes,
                ';' if !in_quotes => {
                    let part = &self.rest[..at];
                    self.rest = &self.rest[at + 1..];
                    return Some(part);
                }
                _ => {}
            }
            if !character.is_whitespace() {
                last = character;
            }
        }
        Some(std::mem::take(&mut self.rest))
    }
}

impl Piece {
    fn read(text: &str) -> Option<Self> {
        let (name, value) = text.split_once('=')?;
        let name = without_comments(name).trim().to_ascii_lowercase();
        let value = value.trim();
        let (name, is_extended) = match name.strip_suffix('*') {
            Some(name) => (name, true),
            None => (name.as_str(), false),
        };
        let numbered = name
            .rsplit_once('*')
            .and_then(|(name, number)| Some((name, number.parse().ok()?)));
        let (name, number) = numbered.unwrap_or((name, 0));
        if name.is_empty() {
            return None;
        }
        let text = if let Some(quoted) = value.strip_prefix('"') {
            unquoted(quoted)
        } else if is_file_name(name) {
            // `report (1).pdf` without the quotes it needs.
            value.to_owned()
        } else {
            without_comments(value).trim().to_owned()
        };
        Some(Self {
            name: name.to_owned(),
            number,
            is_extended,
            is_new: is_extended || numbered.is_some(),
            text,
        })
    }
}

fn is_file_name(parameter: &str) -> bool {
    matches!(parameter, "name" | "filename")
}

/// A quoted string from after its first quote to its last, or to the end when that is missing.
fn unquoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        match character {
            '"' => break,
            '\\' => match characters.next() {
                Some(next @ ('"' | '\\')) => out.push(next),
                // A path from Windows, not escaped as it should be: `C:\files\a.txt`.
                Some(next) => out.extend(['\\', next]),
                None => out.push('\\'),
            },
            _ => out.push(character),
        }
    }
    out
}

/// The text without comments in parentheses, which can be in each other.
fn without_comments(text: &str) -> String {
    let mut depth = 0_usize;
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(character),
            _ => {}
        }
    }
    out
}

/// Puts the pieces of a value together (RFC 2231), which are in order.
fn joined(pieces: &[Piece]) -> String {
    let mut label = None;
    let mut bytes = Vec::new();
    let mut expected = pieces.first().map_or(0, |first| first.number);
    for (index, piece) in pieces.iter().filter(|piece| piece.is_new).enumerate() {
        if piece.number != expected {
            // The same piece again, or one is missing.
            if piece.number < expected {
                continue;
            }
            break;
        }
        expected = expected.saturating_add(1);
        let mut text = piece.text.as_str();
        if piece.is_extended {
            let mut parts = text.splitn(3, '\'');
            if index == 0
                && let (Some(charset), Some(_), Some(rest)) =
                    (parts.next(), parts.next(), parts.next())
            {
                label = Some(charset);
                text = rest;
            }
            bytes.extend(percent_decode_str(text));
        } else {
            bytes.extend_from_slice(text.as_bytes());
        }
    }
    decode_text(&bytes, label, false).text
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn name(field: &str) -> Option<String> {
        Parameters::read(field).get("filename").map(str::to_owned)
    }

    #[test]
    fn a_value_and_its_parameters_are_read() {
        let read = Parameters::read(
            " Text/Plain (a comment);\r\n\tCHARSET = \"utf-8\" ; format=flowed (x);\r\n x=1; x=2;;=3; y",
        );
        assert_eq!(read.value, "text/plain");
        assert_eq!(read.get("charset"), Some("utf-8"));
        assert_eq!(read.get("format"), Some("flowed"));
        assert_eq!(read.get("x"), Some("1"));
        assert_eq!(read.get("y"), None);
        let read = Parameters::read("multipart/mixed; boundary=\"a;b=\\\"c\\\"\"\r\n");
        assert_eq!(read.get("boundary"), Some("a;b=\"c\""));
        assert_eq!(Parameters::read("").value, "");
    }

    #[test]
    fn names_are_read_as_programs_write_them() {
        for (parameters, expected) in [
            ("filename=a.pdf", "a.pdf"),
            ("filename=my report (1).pdf", "my report (1).pdf"),
            ("filename=\"a;b.pdf\"", "a;b.pdf"),
            ("filename=\"no end.pdf", "no end.pdf"),
            ("filename=5\"-disk.pdf; x=y", "5\"-disk.pdf"),
            ("filename=\"C:\\files\\a.txt\"", "C:\\files\\a.txt"),
            ("filename=\"Übung.pdf\"", "Übung.pdf"),
            // RFC 2231.
            ("filename*=UTF-8''%C3%9Cbung.pdf", "Übung.pdf"),
            ("filename*=iso-8859-1'de'%DCbung.pdf", "Übung.pdf"),
            ("filename*0=a; filename*1=\"b.pdf\"", "ab.pdf"),
            (
                "filename*1*=%9Cbung;\r\n filename*0*=utf-8''%C3; filename*2=\".p%64f\"",
                "Übung.p%64f",
            ),
            ("filename*0=a; filename*2=c", "a"),
            ("filename*0=a; filename*0=b; filename*1=c", "ac"),
            // Written twice, for old programs.
            ("filename=\"?.pdf\"; filename*=utf-8''%C3%9C.pdf", "Ü.pdf"),
            ("filename*=%C3%9C.pdf", "Ü.pdf"),
            // RFC 2047 in the quotes.
            (
                "filename=\"=?utf-8?B?w5w=?=\r\n =?utf-8?Q?.pdf?=\"",
                "Ü.pdf",
            ),
        ] {
            let field = format!("attachment; {parameters}");
            assert_eq!(name(&field).as_deref(), Some(expected), "{parameters}");
        }
        assert_eq!(name("attachment; filename"), None);
    }

    proptest! {
        #[test]
        fn anything_is_read(field in "([a-c*0-2='%\";() \\\\]|filename){0,40}") {
            let read = Parameters::read(&field);
            prop_assert!(read.all.iter().map(|(_, value)| value.len()).sum::<usize>() <= 3 * field.len());
        }
    }
}
