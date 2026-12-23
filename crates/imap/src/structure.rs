//! The structure of a mail (`BODYSTRUCTURE`): which parts it has, and under which number each is
//! fetched.
//!
//! Whoever sends a mail decides its structure, so it is read with a stack of its own, at most 64
//! levels deep and 10,000 parts wide. A structure beyond that, or one the server wrote wrongly, is
//! [`UnreadableStructure`]: the mail is then fetched whole and read by the MIME reader.

use std::fmt;

use crate::lexer::{Cursor, Malformed};

/// How deep parts may lie inside each other.
const MAX_DEPTH: usize = 64;
/// The most parts of one mail.
const MAX_PARTS: usize = 10_000;
/// The most parameters kept of one part.
const MAX_PARAMETERS: usize = 100;

/// The number of a part, such as `2.1`, as the protocol counts them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PartPath(String);

impl PartPath {
    /// Reads a number such as `2.1`: up to 64 levels, none of them 0.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let mut levels = 0;
        for level in text.split('.') {
            levels += 1;
            let value = crate::lexer::number(level.as_bytes())?;
            if value == 0 || value > u64::from(u32::MAX) || levels > 2 * MAX_DEPTH {
                return None;
            }
        }
        Some(Self(text.to_owned()))
    }

    /// The number as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A parameter of a part, such as `charset` or `name`. The value is raw: encoded words and
/// continuations are for the MIME reader.
#[derive(Clone, PartialEq, Eq)]
pub struct Parameter {
    /// The name in small letters.
    pub name: String,
    /// The value as the server wrote it.
    pub value: Vec<u8>,
}

impl fmt::Debug for Parameter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Parameter({}, {} bytes)", self.name, self.value.len())
    }
}

/// What kind of part it is, as far as the numbering goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartKind {
    /// Something to fetch: text, a file.
    Leaf,
    /// A container of other parts. It has no content of its own.
    Multipart,
    /// A mail inside the mail; what follows deeper is its content.
    Message,
}

/// One part of a mail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// Its number, to fetch it by. `None` for a container that has none of its own: the outermost
    /// one, and the one directly inside an attached mail.
    pub path: Option<PartPath>,
    /// How deep it lies; the outermost part has 0.
    pub depth: usize,
    /// What it is.
    pub kind: PartKind,
    /// The media type in small letters, such as `text`.
    pub media: String,
    /// The subtype in small letters, such as `html`.
    pub subtype: String,
    /// The parameters of the type.
    pub parameters: Vec<Parameter>,
    /// The content id, with its brackets.
    pub id: Option<Vec<u8>>,
    /// The transfer encoding in small letters; empty for containers.
    pub encoding: String,
    /// The size as it is transferred, encoded. A claim of the server's.
    pub size: u64,
    /// `inline`, `attachment` or another word, in small letters.
    pub disposition: Option<String>,
    /// The parameters of the disposition, such as `filename`.
    pub disposition_parameters: Vec<Parameter>,
}

/// The parts of a mail, each before what is inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Structure {
    parts: Vec<Part>,
}

/// The server's description of a mail could not be read: fetch the mail whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the structure of the mail could not be read")]
pub struct UnreadableStructure;

impl Structure {
    /// The parts, each before what is inside it.
    #[must_use]
    pub fn parts(&self) -> &[Part] {
        &self.parts
    }
}

/// What is open around the part that is read.
enum Open {
    Multipart {
        index: usize,
        children: u32,
        /// The number its children are counted under; empty at the top.
        base: String,
    },
    Message {
        index: usize,
        base: String,
    },
}

/// Reads a `BODYSTRUCTURE` or `BODY` value. The cursor is behind it only when it succeeds.
pub(crate) fn parse(cursor: &mut Cursor<'_>) -> Result<Structure, Malformed> {
    let mut parts: Vec<Part> = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    loop {
        cursor.spaces();
        cursor.expect(b'(', "a part is missing")?;
        if parts.len() >= MAX_PARTS || open.len() >= MAX_DEPTH {
            return Err(Malformed("a structure is too large"));
        }
        // The number of this part, and whether it has one even if it is a container.
        let (path, counted) = match open.last() {
            None => (String::new(), false),
            Some(Open::Message { base, .. }) => (base.clone(), false),
            Some(Open::Multipart { children, base, .. }) => (join(base, *children), true),
        };
        cursor.spaces();
        if cursor.peek() == Some(b'(') {
            parts.push(Part {
                path: counted.then(|| PartPath(path.clone())),
                depth: open.len(),
                kind: PartKind::Multipart,
                media: "multipart".to_owned(),
                subtype: String::new(),
                parameters: Vec::new(),
                id: None,
                encoding: String::new(),
                size: 0,
                disposition: None,
                disposition_parameters: Vec::new(),
            });
            open.push(Open::Multipart {
                index: parts.len() - 1,
                children: 1,
                base: path,
            });
            continue;
        }
        let path = if counted { path } else { join(&path, 1) };
        let (mut part, inside) = leaf(cursor, open.len(), path.clone())?;
        if inside {
            part.kind = PartKind::Message;
            parts.push(part);
            open.push(Open::Message {
                index: parts.len() - 1,
                base: path,
            });
            continue;
        }
        extension(cursor, &mut part, true)?;
        parts.push(part);
        // Close everything that ends here.
        loop {
            match open.last_mut() {
                None => return Ok(Structure { parts }),
                Some(Open::Multipart {
                    index, children, ..
                }) => {
                    cursor.spaces();
                    if cursor.peek() == Some(b'(') {
                        *children += 1;
                        break;
                    }
                    let part = &mut parts[*index];
                    part.subtype = word(cursor)?;
                    cursor.spaces();
                    if cursor.peek() != Some(b')') {
                        part.parameters = parameters(cursor)?;
                    }
                    extension(cursor, part, false)?;
                }
                Some(Open::Message { index, .. }) => {
                    cursor.spaces();
                    // The number of lines.
                    if cursor.peek() != Some(b')') {
                        cursor.skip_value()?;
                    }
                    extension(cursor, &mut parts[*index], true)?;
                }
            }
            open.pop();
        }
    }
}

fn join(base: &str, number: u32) -> String {
    if base.is_empty() {
        number.to_string()
    } else {
        format!("{base}.{number}")
    }
}

/// The fields of a part up to where a mail inside it would begin; `true` when one does.
fn leaf(cursor: &mut Cursor<'_>, depth: usize, path: String) -> Result<(Part, bool), Malformed> {
    let media = word(cursor)?;
    let subtype = word(cursor)?;
    cursor.spaces();
    let parameters = parameters(cursor)?;
    cursor.spaces();
    let id = cursor.nstring()?.map(std::borrow::Cow::into_owned);
    cursor.spaces();
    // The description: nobody shows it.
    cursor.nstring()?;
    let encoding = word(cursor)?;
    cursor.spaces();
    // Some servers write NIL or -1 for a size they do not know.
    let size = crate::lexer::number(cursor.atom()?).unwrap_or(0);
    cursor.spaces();
    let is_message = media == "message" && matches!(subtype.as_str(), "rfc822" | "global");
    let mut inside = false;
    if media == "text" {
        // The number of lines, which some servers leave out.
        if cursor.peek().is_some_and(|b| b.is_ascii_digit()) {
            cursor.atom()?;
        }
    } else if is_message && cursor.peek() == Some(b'(') {
        // The envelope of the mail inside; its headers are fetched raw when they are needed.
        cursor.skip_value()?;
        cursor.spaces();
        inside = cursor.peek() == Some(b'(');
        if !inside {
            // No structure for it (NIL): the lines, and what else follows.
            cursor.skip_value()?;
            cursor.spaces();
            if cursor.peek().is_some_and(|b| b.is_ascii_digit()) {
                cursor.atom()?;
            }
        }
    }
    let part = Part {
        path: Some(PartPath(path)),
        depth,
        kind: PartKind::Leaf,
        media,
        subtype,
        parameters,
        id,
        encoding,
        size,
        disposition: None,
        disposition_parameters: Vec::new(),
    };
    Ok((part, inside))
}

/// The optional fields at the end of a part and its closing bracket: an MD5 for single parts, then
/// the disposition, then what nobody needs.
fn extension(cursor: &mut Cursor<'_>, part: &mut Part, single: bool) -> Result<(), Malformed> {
    let mut index = usize::from(!single);
    loop {
        cursor.spaces();
        if cursor.eat(b')') {
            return Ok(());
        }
        if index == 1 && cursor.eat(b'(') {
            part.disposition = Some(word(cursor)?);
            cursor.spaces();
            if cursor.peek() != Some(b')') {
                part.disposition_parameters = parameters(cursor)?;
            }
            cursor.spaces();
            cursor.expect(b')', "a disposition does not end")?;
        } else {
            cursor.skip_value()?;
        }
        index += 1;
    }
}

/// `("charset" "utf-8" …)` or `NIL`. An odd one out is left away.
fn parameters(cursor: &mut Cursor<'_>) -> Result<Vec<Parameter>, Malformed> {
    if !cursor.eat(b'(') {
        cursor.nstring()?;
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    loop {
        cursor.spaces();
        if cursor.eat(b')') {
            return Ok(found);
        }
        let name = cursor.nstring()?.unwrap_or_default();
        cursor.spaces();
        if cursor.eat(b')') {
            return Ok(found);
        }
        let value = cursor.nstring()?;
        if let Some(value) = value
            && found.len() < MAX_PARAMETERS
        {
            found.push(Parameter {
                name: String::from_utf8_lossy(&name).to_ascii_lowercase(),
                value: value.into_owned(),
            });
        }
    }
}

/// A string that is a word: a type, an encoding.
fn word(cursor: &mut Cursor<'_>) -> Result<String, Malformed> {
    cursor.spaces();
    let word = cursor.nstring()?.unwrap_or_default();
    let word = &word[..word.len().min(128)];
    Ok(String::from_utf8_lossy(word).to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::values;

    fn read(text: &str) -> Result<Structure, Malformed> {
        let pieces = values(format!("{text}\r\n").as_bytes());
        let mut cursor = Cursor::new(&pieces);
        let structure = parse(&mut cursor)?;
        assert!(cursor.is_at_end(), "{text}");
        Ok(structure)
    }

    fn numbers(structure: &Structure) -> Vec<(String, String)> {
        structure
            .parts()
            .iter()
            .map(|part| {
                (
                    part.path.as_ref().map_or("-", PartPath::as_str).to_owned(),
                    format!("{}/{}", part.media, part.subtype),
                )
            })
            .collect()
    }

    fn expect(structure: &Structure, wanted: &[(&str, &str)]) {
        let wanted: Vec<_> = wanted
            .iter()
            .map(|(path, media)| ((*path).to_owned(), (*media).to_owned()))
            .collect();
        assert_eq!(numbers(structure), wanted);
    }

    #[test]
    fn a_single_text() {
        let structure = read(
            r#"("TEXT" "PLAIN" ("CHARSET" "US-ASCII") NIL NIL "7BIT" 3028 92 NIL ("inline" NIL) NIL NIL)"#,
        )
        .unwrap();
        expect(&structure, &[("1", "text/plain")]);
        let part = &structure.parts()[0];
        assert_eq!((part.size, part.encoding.as_str()), (3028, "7bit"));
        assert_eq!(part.disposition.as_deref(), Some("inline"));
        assert_eq!(part.parameters[0].name, "charset");
        assert_eq!(part.parameters[0].value, b"US-ASCII");
        // Without the optional end, as `BODY` gives it.
        assert!(read(r#"("TEXT" "PLAIN" NIL NIL NIL "7BIT" 3028 92)"#).is_ok());
    }

    /// The example of RFC 3501 §6.4.5: a mail in a mail, both with several parts.
    #[test]
    fn the_numbers_of_the_rfc() {
        let leaf = |kind: &str| format!(r#"({kind} NIL NIL NIL "7BIT" 1)"#);
        let text = leaf(r#""TEXT" "PLAIN""#);
        let data = leaf(r#""APPLICATION" "OCTET-STREAM""#);
        let envelope = r#"("d" "s" NIL NIL NIL NIL NIL NIL NIL "<i>")"#;
        let image = leaf(r#""IMAGE" "GIF""#);
        let html = leaf(r#""TEXT" "RICHTEXT""#);
        let inner = format!(
            r#"("MESSAGE" "RFC822" NIL NIL NIL "7BIT" 1 {envelope} ({text}{data} "MIXED") 7 NIL NIL)"#
        );
        let last = format!(
            r#"("MESSAGE" "RFC822" NIL NIL NIL "7BIT" 1 {envelope} ({text}({text}{html} "ALTERNATIVE") "MIXED") 7)"#
        );
        let structure = read(&format!(
            r#"({text}{data}{inner}({image}{last} "MIXED" ("boundary" "x") NIL NIL) "MIXED")"#
        ))
        .unwrap();
        expect(
            &structure,
            &[
                ("-", "multipart/mixed"),
                ("1", "text/plain"),
                ("2", "application/octet-stream"),
                ("3", "message/rfc822"),
                ("-", "multipart/mixed"),
                ("3.1", "text/plain"),
                ("3.2", "application/octet-stream"),
                ("4", "multipart/mixed"),
                ("4.1", "image/gif"),
                ("4.2", "message/rfc822"),
                ("-", "multipart/mixed"),
                ("4.2.1", "text/plain"),
                ("4.2.2", "multipart/alternative"),
                ("4.2.2.1", "text/plain"),
                ("4.2.2.2", "text/richtext"),
            ],
        );
        assert_eq!(structure.parts()[3].kind, PartKind::Message);
        assert_eq!(structure.parts()[12].depth, 4);
    }

    #[test]
    fn a_mail_whose_only_part_is_a_mail() {
        let structure = read(
            r#"("MESSAGE" "RFC822" NIL NIL NIL "7BIT" 9 (NIL NIL NIL NIL NIL NIL NIL NIL NIL NIL) ("TEXT" "HTML" NIL NIL NIL "8BIT" 5 1) 3)"#,
        )
        .unwrap();
        expect(&structure, &[("1", "message/rfc822"), ("1.1", "text/html")]);
    }

    #[test]
    fn what_real_servers_write_wrongly_is_read() {
        for text in [
            // No envelope and no body, and a report that is no mail.
            r#"("MESSAGE" "RFC822" NIL NIL NIL "7BIT" 9)"#,
            r#"("MESSAGE" "RFC822" NIL NIL NIL "7BIT" 9 (NIL) NIL 3 NIL)"#,
            r#"("MESSAGE" "DELIVERY-STATUS" NIL NIL NIL "7BIT" 9 NIL NIL NIL)"#,
            // Sizes that are none, lines left out, words where strings belong, a stray parameter.
            r#"("TEXT" "PLAIN" NIL NIL NIL "7BIT" NIL)"#,
            r#"(TEXT PLAIN ("a") NIL NIL 7BIT -1 -1)"#,
            r#"("APPLICATION" NIL ("NAME" NIL "x" "y") NIL NIL NIL 5)"#,
            r#"(("TEXT" "PLAIN" NIL NIL NIL "7BIT" 1 1) ("TEXT" "HTML" NIL NIL NIL "7BIT" 1 1)  "ALTERNATIVE")"#,
        ] {
            assert!(read(text).is_ok(), "{text}");
        }
    }

    #[test]
    fn what_is_no_structure_is_an_error() {
        for text in [
            "NIL",
            "()",
            "((",
            r#"("TEXT")"#,
            r#"(("MIXED"))"#,
            r#"("A" "B" (("x")) NIL NIL "7BIT" 1)"#,
        ] {
            assert!(read(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_file_name_as_a_literal() {
        let structure = read(
            "(\"IMAGE\" \"PNG\" NIL \"<c@d>\" NIL \"BASE64\" 10 NIL (\"ATTACHMENT\" (\"FILENAME\" {5}\r\na\"b).)) NIL)",
        )
        .unwrap();
        let part = &structure.parts()[0];
        assert_eq!(part.disposition_parameters[0].value, b"a\"b).");
        assert_eq!(part.id.as_deref(), Some(&b"<c@d>"[..]));
        // Names of files and people stay out of debug output.
        assert!(!format!("{:?}", part.disposition_parameters).contains("a\\\""));
    }

    #[test]
    fn depth_and_width_are_bounded() {
        let nested = |depth: usize| {
            format!(
                r#"{}("TEXT" "PLAIN" NIL NIL NIL "7BIT" 1 1){}"#,
                "(".repeat(depth),
                r#" "MIXED")"#.repeat(depth)
            )
        };
        assert!(read(&nested(MAX_DEPTH - 1)).is_ok());
        for depth in [MAX_DEPTH, 5_000, 40_000] {
            assert!(read(&nested(depth)).is_err());
        }
        let wide = |count: usize| {
            format!(
                r#"({} "MIXED")"#,
                r#"("A" "B" NIL NIL NIL "C" 1)"#.repeat(count)
            )
        };
        assert_eq!(read(&wide(MAX_PARTS - 1)).unwrap().parts().len(), MAX_PARTS);
        assert!(read(&wide(MAX_PARTS)).is_err());
    }

    #[test]
    fn part_numbers_are_checked() {
        for good in ["1", "2.1", "4294967295"] {
            assert_eq!(PartPath::new(good).unwrap().as_str(), good);
        }
        for wrong in [
            "",
            "0",
            "1.",
            ".1",
            "1.0",
            "a",
            "1]",
            "4294967296",
            &"1.".repeat(200),
        ] {
            assert!(PartPath::new(wrong).is_none(), "{wrong}");
        }
    }
}
