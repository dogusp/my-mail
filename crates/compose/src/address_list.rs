//! Reading the addresses in what was typed or pasted into a recipient field.
//!
//! The grammar is RFC 5322's address list as people and programs really write it: names with and
//! without quotes, comments, groups (`Team: a@example.com, b@example.com;`), and commas,
//! semicolons, line breaks or only spaces between addresses. Nothing is dropped without a word:
//! what is no address becomes an [invalid entry](crate::RecipientEntry::Invalid) with its text, and
//! a quotation mark or bracket that is never closed does not hide what is after it.

use std::borrow::Cow;

use my_mail_model::{EmailAddress, is_default_ignorable};
use percent_encoding::percent_decode_str;

use crate::recipient::RecipientEntry;

/// The longest text that is read, in bytes: more than any server's limit of recipients takes. The
/// rest is left out, and [`AddressList::is_cut`] says so.
pub const MAX_ADDRESS_LIST_BYTES: usize = 1024 * 1024;

/// The addresses in a text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AddressList {
    /// The entries, in order, duplicates included.
    pub entries: Vec<RecipientEntry>,
    /// Whether the end of the text was not read.
    pub is_cut: bool,
}

/// Reads any number of addresses.
///
/// - Between addresses stand `,`, `;` (also `，`, `；` and `、`), a line break or a tab, or only
///   spaces where that can be told (`a@example.com b@example.com`).
/// - A name is in quotes or not (`Mara Weber <mara@example.com>`), in front of an address in angle
///   brackets or of a bare one. `Weber, Mara <mara@example.com>`, as Outlook copies it, is one
///   recipient when it is alone or semicolons separate the others; otherwise a comma always
///   separates.
/// - The name of a group in front of its first member is left out; a header's name in front of a
///   pasted line (`To:`) goes the same way, and so does `mailto:`.
/// - A comment is the name (`mara@example.com (Mara Weber)`), or goes to its end. The address can be
///   in it (`Mara Weber (mara@example.com)`); a second address in one makes the entry invalid, since
///   whoever it belongs to would be left out unseen.
/// - Invisible characters, which come along from web pages and other programs, are left out.
#[must_use]
pub fn parse_address_list(text: &str) -> AddressList {
    let end = text.floor_char_boundary(MAX_ADDRESS_LIST_BYTES);
    let segments = split(&text[..end]);
    let mut entries = Vec::new();
    let by_semicolon = segments.iter().any(|s| s.end == End::Semicolon);
    let alone = segments.len() == 2;
    let mut index = 0;
    while let Some(segment) = segments.get(index) {
        index += 1;
        // `Weber, Mara <…>`: a family name and then the rest of the name with the address.
        if segment.end == End::Comma
            && (by_semicolon || alone)
            && segment.address.is_none()
            && !segment.words.contains('@')
            && let Some(next) = segments.get(index)
            && let Some(address) = &next.address
            && !next.name().is_empty()
        {
            let name = format!("{}, {}", segment.name(), next.name());
            let whole = format!("{}, {}", segment.raw, next.raw);
            let start = entries.len();
            entries.push(entry(&name, address, &whole));
            let comments = [segment.comments.as_slice(), &next.comments].concat();
            add_comments(&comments, &whole, start, &mut entries);
            index += 1;
            continue;
        }
        read_segment(segment, &mut entries);
    }
    AddressList {
        entries,
        is_cut: end < text.len(),
    }
}

/// Whether a separator typed after `text` ends a recipient. It does not inside quotes, a comment
/// or angle brackets (`"Weber` in `"Weber, Mara"`).
#[must_use]
pub fn is_complete(text: &str) -> bool {
    let mut scanner = Scanner::default();
    for c in text.chars() {
        scanner.step(c, true);
    }
    !scanner.is_inside() && !text.trim().is_empty()
}

/// How a segment ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Comma,
    Semicolon,
    Other,
}

/// The text of one recipient, or of several with only spaces between them.
#[derive(Debug)]
struct Segment {
    /// As it was written, for an entry that turns out to be no address.
    raw: String,
    /// What is outside angle brackets and comments, without the quotes.
    words: String,
    /// The same with quotes, which are part of an address (`"a b"@example.com`).
    quoted: String,
    /// What is in angle brackets.
    address: Option<String>,
    /// What is in parentheses, without those around it and without empty ones.
    comments: Vec<String>,
    end: End,
}

impl Segment {
    fn name(&self) -> String {
        self.words.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn is_empty(&self) -> bool {
        self.address.is_none() && self.quoted.trim().is_empty() && self.comments.is_empty()
    }
}

/// Where in the grammar a character stands.
#[derive(Debug, Default)]
struct Scanner {
    in_quotes: bool,
    angle: Angle,
    comments: usize,
    escaped: bool,
}

/// Whether a character stands in angle brackets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Angle {
    #[default]
    Outside,
    Inside,
    /// In one that is never closed, which ends with the recipient.
    Loose,
}

/// What a character is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Text of a name or an address.
    Text,
    /// Text in quotes.
    Quoted,
    /// The quotes and backslashes around it.
    Syntax,
    /// In a comment, its parentheses included.
    Comment,
    /// In angle brackets.
    Angle,
    /// The brackets.
    AngleOpen,
    AngleClose,
}

impl Scanner {
    const fn is_in_angle(&self) -> bool {
        !matches!(self.angle, Angle::Outside)
    }

    const fn is_inside(&self) -> bool {
        self.in_quotes || self.is_in_angle() || self.comments > 0
    }

    /// Reads `c`. `is_closed` says for a sign that opens something whether it is closed later.
    fn step(&mut self, c: char, is_closed: bool) -> Part {
        if self.angle == Angle::Loose && (c == '<' || separator(c).is_some()) {
            self.angle = Angle::Outside;
        }
        let part = if self.in_quotes || self.comments > 0 {
            if self.in_quotes {
                Part::Quoted
            } else {
                Part::Comment
            }
        } else if self.is_in_angle() {
            Part::Angle
        } else {
            Part::Text
        };
        if self.escaped {
            self.escaped = false;
            return part;
        }
        match c {
            '\\' if self.in_quotes || self.comments > 0 => {
                self.escaped = true;
                if self.in_quotes { Part::Syntax } else { part }
            }
            '"' if self.comments == 0 && !self.is_in_angle() && (self.in_quotes || is_closed) => {
                self.in_quotes = !self.in_quotes;
                Part::Syntax
            }
            '(' if self.comments > 0 || part == Part::Text && is_closed => {
                self.comments += 1;
                Part::Comment
            }
            ')' if self.comments > 0 => {
                self.comments -= 1;
                Part::Comment
            }
            '<' if part == Part::Text => {
                self.angle = if is_closed {
                    Angle::Inside
                } else {
                    Angle::Loose
                };
                Part::AngleOpen
            }
            '>' if part == Part::Angle => {
                self.angle = Angle::Outside;
                Part::AngleClose
            }
            _ => part,
        }
    }
}

/// What `c` ends when it separates recipients.
const fn separator(c: char) -> Option<End> {
    match c {
        ',' | '，' | '、' => Some(End::Comma),
        ';' | '；' => Some(End::Semicolon),
        '\t' => Some(End::Other),
        _ => None,
    }
}

/// For every byte of `line` whether a quotation mark or bracket stands there that is closed.
fn closed(line: &str) -> Vec<bool> {
    let bytes = line.as_bytes();
    let mut closed = vec![false; bytes.len()];
    // Whether an odd number of backslashes is in front.
    let mut escaped = vec![false; bytes.len()];
    for index in 1..bytes.len() {
        escaped[index] = bytes[index - 1] == b'\\' && !escaped[index - 1];
    }
    let mut open = Vec::new();
    for (index, byte) in bytes.iter().enumerate().filter(|(i, _)| !escaped[*i]) {
        match byte {
            b'(' => open.push(index),
            b')' => {
                if let Some(start) = open.pop() {
                    closed[start] = true;
                }
            }
            _ => {}
        }
    }
    let (mut quote_follows, mut end_follows) = (false, false);
    for (index, byte) in bytes.iter().enumerate().rev() {
        match byte {
            b'"' => {
                closed[index] = quote_follows;
                quote_follows |= !escaped[index];
            }
            // `<a, B <b>`: the end is that of the second.
            b'<' => closed[index] = std::mem::take(&mut end_follows),
            b'>' => end_follows = true,
            _ => {}
        }
    }
    closed
}

/// Splits `text` at everything that separates recipients.
fn split(text: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut current = Current::default();
    for line in text.split(['\n', '\r']) {
        let closed = closed(line);
        let mut rest = line;
        while !rest.is_empty() {
            rest = current.read(rest, &closed[line.len() - rest.len()..], &mut segments);
        }
        current.finish(End::Other, &mut segments);
    }
    segments
}

/// The segment being read.
#[derive(Default)]
struct Current {
    raw: String,
    words: String,
    quoted: String,
    address: Option<String>,
    comments: Vec<String>,
    /// The name of a group in front (`Team:`).
    group: String,
    /// Whether there is an `@` in `quoted`.
    has_at: bool,
    /// Whether an address literal (`[IPv6:…]`) began, in which a colon is no group's.
    in_literal: bool,
}

impl Current {
    /// Reads up to the next separator and returns what is after it. `closed` is about `text`.
    fn read<'a>(&mut self, text: &'a str, closed: &[bool], segments: &mut Vec<Segment>) -> &'a str {
        let mut scanner = Scanner::default();
        let (mut angle, mut comment) = (String::new(), String::new());
        for (index, c) in text.char_indices() {
            let after = &text[index + c.len_utf8()..];
            let was_in_angle = scanner.is_in_angle();
            let part = scanner.step(c, closed[index]);
            if was_in_angle && !matches!(part, Part::Angle | Part::AngleClose) {
                // `Mara <mara@example.com` without its end.
                self.address = Some(std::mem::take(&mut angle));
            }
            if part == Part::Text {
                if let Some(end) = separator(c) {
                    self.finish(end, segments);
                    return after;
                }
                let is_group = self.address.is_none() && !self.has_at && !self.in_literal;
                if c == ':' && is_group && !after.starts_with("//") {
                    // `Team:`, `To:` or `mailto:`.
                    if self.words.trim().eq_ignore_ascii_case("mailto") {
                        *self = Self::default();
                        return self.mailto(after, segments);
                    }
                    let group = std::mem::take(&mut self.group) + &self.raw + ":";
                    *self = Self {
                        group,
                        ..Self::default()
                    };
                    continue;
                }
                if !c.is_whitespace() && self.address.is_some() {
                    // Another recipient right after the brackets of the last.
                    self.finish(End::Other, segments);
                }
                self.in_literal |= c == '[';
            }
            if is_default_ignorable(c) {
                continue;
            }
            self.has_at |= c == '@' && matches!(part, Part::Text | Part::Quoted);
            match part {
                Part::Text => {
                    self.words.push(c);
                    self.quoted.push(c);
                }
                Part::Quoted => {
                    if matches!(c, '"' | '\\') {
                        self.quoted.push('\\');
                    }
                    self.words.push(c);
                    self.quoted.push(c);
                }
                Part::Syntax if c == '"' => {
                    if self.address.is_some() {
                        self.finish(End::Other, segments);
                    }
                    self.quoted.push(c);
                }
                Part::AngleOpen => {
                    if self.address.is_some() {
                        self.finish(End::Other, segments);
                    }
                }
                Part::Angle => angle.push(c),
                Part::AngleClose => self.address = Some(std::mem::take(&mut angle)),
                Part::Comment => {
                    comment.push(c);
                    if scanner.comments == 0 {
                        self.comment(&std::mem::take(&mut comment));
                    }
                }
                Part::Syntax => {}
            }
            self.raw.push(c);
        }
        if scanner.is_in_angle() {
            self.address = Some(angle);
        }
        ""
    }

    /// Keeps a comment, given with its parentheses, unless there is nothing in it.
    fn comment(&mut self, comment: &str) {
        let inner = comment.get(1..comment.len() - 1).unwrap_or_default();
        let words = inner.split_whitespace().collect::<Vec<_>>();
        if !words.is_empty() {
            self.comments.push(words.join(" "));
        }
    }

    /// Reads the addresses of a `mailto:` link (RFC 6068), which are percent-encoded, up to what is
    /// after it.
    fn mailto<'a>(&mut self, text: &'a str, segments: &mut Vec<Segment>) -> &'a str {
        let text = text.trim_start();
        let end = text
            .find(|c: char| c.is_whitespace() || matches!(c, ';' | '>'))
            .unwrap_or(text.len());
        let (link, after) = text.split_at(end);
        let addresses = link.split('?').next().unwrap_or_default();
        if addresses.bytes().all(|byte| byte == b',') {
            // To nobody.
            self.raw = format!("mailto:{link}");
            self.quoted.clone_from(&self.raw);
            self.finish(End::Other, segments);
            return after;
        }
        for address in addresses.split(',') {
            let address = percent_decode_str(address).decode_utf8_lossy();
            let address = address
                .chars()
                .filter(|c| !is_default_ignorable(*c))
                .collect::<String>();
            self.raw.clone_from(&address);
            self.words.clone_from(&address);
            self.quoted = address;
            self.finish(End::Other, segments);
        }
        after
    }

    fn finish(&mut self, end: End, segments: &mut Vec<Segment>) {
        let Self {
            raw,
            words,
            quoted,
            address,
            comments,
            group,
            ..
        } = std::mem::take(self);
        let group = group.trim();
        // The name of a group is dropped only when somebody in it is found, and for one that says it
        // is empty (`undisclosed-recipients:;`). Those of a header say nothing in any case.
        let is_header = ["to:", "cc:", "bcc:", "from:", "reply-to:"]
            .iter()
            .any(|name| group.eq_ignore_ascii_case(name));
        let mut segment = Segment {
            raw: raw.trim().to_owned(),
            words,
            quoted,
            address,
            comments,
            end,
        };
        if !group.is_empty() && !is_header {
            if segment.is_empty() && end != End::Semicolon {
                group.clone_into(&mut segment.quoted);
            }
            segment.raw = format!("{group} {}", segment.raw);
        }
        if !segment.is_empty() {
            segments.push(segment);
        } else if end == End::Semicolon
            && let Some(last) = segments.last_mut()
        {
            // `a@example.com ;` after a line break or a group's end.
            last.end = if last.end == End::Comma {
                last.end
            } else {
                end
            };
        }
    }
}

/// Adds the recipients of a segment.
fn read_segment(segment: &Segment, entries: &mut Vec<RecipientEntry>) {
    let start = entries.len();
    match &segment.address {
        // `<mara@example.com>`
        Some(address) if !address.trim().is_empty() || segment.name().is_empty() => {
            entries.push(entry(&segment.name(), address, &segment.raw));
        }
        // From some web pages, `mara@example.com <>`.
        Some(_) => read_words(segment, entries),
        None => match segment.comments.as_slice() {
            // `Mara Weber (mara@example.com)`
            [only] if !segment.quoted.contains('@') && address_of(only).is_some() => {
                entries.push(entry(&segment.name(), only, &segment.raw));
                return;
            }
            _ => read_words(segment, entries),
        },
    }
    add_comments(&segment.comments, &segment.raw, start, entries);
}

/// Adds `comments` to the name of the last of the entries from `start` on, which were made from
/// `whole`.
fn add_comments(comments: &[String], whole: &str, start: usize, entries: &mut Vec<RecipientEntry>) {
    // One that is no address has the whole text already.
    let Some(RecipientEntry::Valid(recipient)) = entries[start..].last() else {
        return;
    };
    let address = recipient.address().clone();
    let mut name = recipient.name().to_string();
    for comment in comments {
        if comment.eq_ignore_ascii_case(address.as_str()) {
            continue;
        }
        if comment.contains('@') {
            entries.truncate(start);
            entries.push(RecipientEntry::new("", whole, whole));
            return;
        }
        if name.is_empty() {
            name.clone_from(comment);
        } else {
            name = format!("{name} ({comment})");
        }
    }
    if let Some(last) = entries.last_mut() {
        *last = RecipientEntry::new(&name, address.as_str(), whole);
    }
}

/// Reads a segment without angle brackets.
fn read_words(segment: &Segment, entries: &mut Vec<RecipientEntry>) {
    let whole = segment.quoted.trim();
    if address_of(whole).is_some() {
        entries.push(entry("", whole, &segment.raw));
        return;
    }
    let words = whole.split_whitespace().collect::<Vec<_>>();
    if words.iter().filter(|word| word.contains('@')).count() > 1
        && words.iter().all(|word| address_of(word).is_some())
    {
        entries.extend(words.iter().map(|word| entry("", word, word)));
        return;
    }
    // `Mara Weber mara@example.com`
    if let Some((address, name)) = words.split_last()
        && address_of(address).is_some()
        && !name.iter().any(|word| word.contains('@'))
    {
        let name = segment.name();
        let name = name.rsplit_once(' ').map_or("", |(name, _)| name);
        entries.push(entry(name, address, &segment.raw));
        return;
    }
    entries.push(entry("", whole, &segment.raw));
}

fn entry(name: &str, address: &str, whole: &str) -> RecipientEntry {
    let address = address.trim();
    let address = match address.get(..7) {
        Some(scheme) if scheme.eq_ignore_ascii_case("mailto:") => &address[7..],
        _ => address,
    };
    let address = address_of(address).unwrap_or(address);
    RecipientEntry::new(name, &without_idle_backslashes(address), whole)
}

/// Takes out of the quotes of an address each backslash that says nothing: `"\a"@example.com` is
/// `"a"@example.com` (RFC 5322, 3.2.4), and both have to be known as one.
fn without_idle_backslashes(address: &str) -> Cow<'_, str> {
    if !address.starts_with('"') || !address.contains('\\') {
        return Cow::Borrowed(address);
    }
    let mut plain = String::with_capacity(address.len());
    let mut letters = address.chars();
    let mut quotes = 0;
    while let Some(letter) = letters.next() {
        if letter == '\\' && quotes == 1 {
            let meant = letters.next();
            if matches!(meant, None | Some('"' | '\\')) {
                plain.push('\\');
            }
            plain.extend(meant);
            continue;
        }
        quotes += usize::from(letter == '"');
        plain.push(letter);
    }
    Cow::Owned(plain)
}

/// `text` when it is an address, without the quotes around it and the full stop after it that come
/// along from running text.
fn address_of(text: &str) -> Option<&str> {
    let bare = text
        .strip_prefix('\'')
        .and_then(|text| text.strip_suffix('\''))
        .unwrap_or(text);
    [text, bare, bare.trim_end_matches('.')]
        .into_iter()
        .enumerate()
        // `'a@example.com'` is an address of its own by the grammar; nobody means it.
        .filter(|(index, _)| *index > 0 || bare.len() == text.len())
        .map(|(_, text)| text)
        .find(|text| text.parse::<EmailAddress>().is_ok())
}

#[cfg(test)]
mod tests {
    use my_mail_model::{MAX_DISPLAY_NAME_CHARS, ParseAddressError};
    use proptest::prelude::*;

    use super::*;
    use crate::{Recipient, RecipientProblem};

    /// Every entry as text, an invalid one with `!` in front.
    fn read(text: &str) -> Vec<String> {
        parse_address_list(text)
            .entries
            .iter()
            .map(|entry| match entry {
                RecipientEntry::Valid(_) | RecipientEntry::Group(_) => entry.to_string(),
                RecipientEntry::Invalid(invalid) => format!("!{}", invalid.text()),
            })
            .collect()
    }

    #[test]
    fn addresses_with_every_separator() {
        let expected = ["a@example.com", "b@example.com", "c@example.com"];
        for text in [
            "a@example.com, b@example.com, c@example.com",
            "a@example.com;b@example.com;c@example.com;",
            "a@example.com\nb@example.com\r\n\r\nc@example.com\n",
            "a@example.com\tb@example.com\tc@example.com",
            "a@example.com b@example.com  c@example.com",
            ",;, a@example.com ,, b@example.com ; c@example.com ,",
            "a@example.com，b@example.com、c@example.com；",
            "<a@example.com> <b@example.com><c@example.com>",
        ] {
            assert_eq!(read(text), expected, "{text:?}");
        }
        assert_eq!(read(" \n ;, "), [""; 0]);
    }

    #[test]
    fn names_with_and_without_quotes() {
        for (text, expected) in [
            ("Mara Weber <m@example.com>", "Mara Weber <m@example.com>"),
            (
                "\"Weber, Mara\" <m@example.com>",
                "\"Weber, Mara\" <m@example.com>",
            ),
            (
                "\"a \\\"b\\\"; c\" <m@example.com>",
                "\"a \\\"b\\\"; c\" <m@example.com>",
            ),
            ("Mara Weber m@example.com", "Mara Weber <m@example.com>"),
            ("'Mara Weber' <m@example.com>", "Mara Weber <m@example.com>"),
            (
                "Mara (at work) <m@example.com> (x, y)",
                "\"Mara (at work) (x, y)\" <m@example.com>",
            ),
            ("m@example.com (Mara Weber)", "Mara Weber <m@example.com>"),
            ("Mara Weber (m@example.com)", "Mara Weber <m@example.com>"),
            ("(m@example.com)", "m@example.com"),
            ("m@example.com (M@example.com) ()", "m@example.com"),
            ("'m@example.com' <m@example.com>", "m@example.com"),
            ("'m@example.com'", "m@example.com"),
            ("m@example.com <>", "m@example.com"),
            ("Mara <m@example.com", "Mara <m@example.com>"),
            ("Mara <mailto:m@example.com>", "Mara <m@example.com>"),
            ("m@example.com.", "m@example.com"),
            ("\"a b\"@example.com", "\"a b\"@example.com"),
            ("\u{202a}m@example.com\u{202c}", "m@example.com"),
            (
                "O'Neil <o'neil@example.com>",
                "\"O'Neil\" <o'neil@example.com>",
            ),
            ("Mara <m@bücher.example>", "Mara <m@bücher.example>"),
        ] {
            assert_eq!(read(text), [expected], "{text:?}");
        }
    }

    #[test]
    fn a_comma_in_a_name_as_outlook_copies_it() {
        assert_eq!(
            read("Weber, Mara <m@example.com>; Lee, Sam <s@example.com>"),
            [
                "\"Weber, Mara\" <m@example.com>",
                "\"Lee, Sam\" <s@example.com>"
            ]
        );
        assert_eq!(
            read("Weber, Mara <m@example.com>"),
            ["\"Weber, Mara\" <m@example.com>"]
        );
        // With commas between recipients it cannot be told: nobody is lost.
        assert_eq!(
            read("jonas, Mara <m@example.com>, s@example.com"),
            ["!jonas", "Mara <m@example.com>", "s@example.com"]
        );
        assert_eq!(
            read("a@example.com, Mara <m@example.com>; b@example.com"),
            ["a@example.com", "Mara <m@example.com>", "b@example.com"]
        );
        assert_eq!(read("jonas, <m@example.com>"), ["!jonas", "m@example.com"]);
    }

    /// Found by the fuzz target: in brackets and in parentheses a quoted address was read with more
    /// backslashes than anywhere else.
    #[test]
    fn a_quoted_address_is_the_same_wherever_it_stands() {
        for (address, meant) in [
            (r#""\a"@example.com"#, r#""a"@example.com"#),
            (r#""\\\aT@a"@example.com"#, r#""\\aT@a"@example.com"#),
            (r#""a\"b\\"@example.com"#, r#""a\"b\\"@example.com"#),
        ] {
            for text in [
                address.to_owned(),
                format!("<{address}>"),
                format!("({address})"),
                format!("Mara <{address}>"),
                format!("Mara ({address})"),
            ] {
                let list = parse_address_list(&text);
                let [RecipientEntry::Valid(one)] = list.entries.as_slice() else {
                    panic!("{text}: {:?}", read(&text));
                };
                assert_eq!(one.address().as_str(), meant, "{text}");
                let again = parse_address_list(&one.to_string());
                assert_eq!(again.entries, list.entries, "{text}");
            }
        }
        // As it was found, with what stood behind it.
        let text = "(\"\\\\\\aT@a\"@0)\u{fffd}\u{2}B{\0\0\0aa( am";
        let first = parse_address_list(text).entries;
        let written: Vec<String> = first
            .iter()
            .filter_map(RecipientEntry::recipient)
            .map(ToString::to_string)
            .collect();
        assert_eq!(parse_address_list(&written.join("; ")).entries, first);
        assert_eq!(first.len(), 1);
    }

    #[test]
    fn groups_and_header_names_leave_their_members() {
        for text in [
            "Team: a@example.com, B <b@example.com>;",
            "To: a@example.com, B <b@example.com>",
            "\"The: Team\": a@example.com; B <b@example.com>",
        ] {
            assert_eq!(read(text), ["a@example.com", "B <b@example.com>"], "{text}");
        }
        assert_eq!(read("undisclosed-recipients:;"), [""; 0]);
    }

    #[test]
    fn mailto_links_are_decoded() {
        assert_eq!(
            read("mailto:a%2Bb@example.com,c@example.com?subject=x,y; d@example.com"),
            ["a+b@example.com", "c@example.com", "d@example.com"]
        );
        assert_eq!(read("MAILTO: a@example.com b"), ["a@example.com", "!b"]);
        assert_eq!(read("mailto:?subject=x"), ["!mailto:?subject=x"]);
        assert_eq!(read("mailto:"), ["!mailto:"]);
        // Nothing of it ends a line, and nothing is lost.
        assert_eq!(read("mailto:a%0D%0Ab@example.com"), ["a <b@example.com>"]);
    }

    #[test]
    fn what_is_no_address_is_kept_as_it_was() {
        assert_eq!(
            read("mara@, jonas, a@b@, Mara <nobody>, a@[192.0.2.1]"),
            [
                "!mara@",
                "!jonas",
                "!a@b@",
                "!Mara <nobody>",
                "!a@[192.0.2.1]"
            ]
        );
        assert_eq!(read("a@example.com or b@example.com").len(), 1);
        assert!(read("a@example.com or b@example.com")[0].starts_with('!'));
        assert_eq!(read("Mara <>"), ["!Mara <>"]);
        let entries = parse_address_list("mara").entries;
        let RecipientEntry::Invalid(invalid) = &entries[0] else {
            panic!("{entries:?}");
        };
        assert_eq!(
            invalid.problem(),
            RecipientProblem::Address(ParseAddressError::NoAtSign)
        );
    }

    #[test]
    fn a_sign_that_is_never_closed_swallows_nobody() {
        for (text, expected) in [
            (
                "m@example.com (work, b@example.com",
                vec!["!m@example.com (work", "b@example.com"],
            ),
            (
                "Mara <m@example.com, b@example.com",
                vec!["Mara <m@example.com>", "b@example.com"],
            ),
            (
                "Mara <m@example.com, Bob <b@example.com>",
                vec!["Mara <m@example.com>", "Bob <b@example.com>"],
            ),
            (
                "\"Mara <m@example.com>, b@example.com",
                vec!["\"\\\"Mara\" <m@example.com>", "b@example.com"],
            ),
            (
                "Bob (HR <b@example.com>, e@example.com",
                vec!["\"Bob (HR\" <b@example.com>", "e@example.com"],
            ),
            (
                "\"Mara <m@example.com>\nb@example.com",
                vec!["\"\\\"Mara\" <m@example.com>", "b@example.com"],
            ),
        ] {
            assert_eq!(read(text), expected, "{text}");
        }
        let many = (0..60).map(|n| format!("user{n}@example.com"));
        let many = many.collect::<Vec<_>>().join(", ");
        assert_eq!(read(&format!("Mara <{many}")).len(), 60);
    }

    #[test]
    fn a_comment_is_not_dropped() {
        for (text, expected) in [
            ("(work)", "!(work)"),
            // Somebody else's address would be hidden behind the first.
            (
                "a@example.com (cc b@example.com)",
                "!a@example.com (cc b@example.com)",
            ),
            (
                "A <a@example.com> (b@example.com)",
                "!A <a@example.com> (b@example.com)",
            ),
        ] {
            assert_eq!(read(text), [expected], "{text}");
        }
    }

    #[test]
    fn a_name_with_a_colon_and_nothing_behind_it_stays() {
        assert_eq!(read("Team:"), ["!Team:"]);
        // The empty lines of a pasted header, and a group that says it is empty.
        assert_eq!(read("To: a@example.com\nCc:\nBcc: "), ["a@example.com"]);
        assert_eq!(read("Team:;"), [""; 0]);
    }

    #[test]
    fn a_web_address_is_nobody() {
        for text in [
            "https://medium.example/@bob.example",
            "http://a@example.com",
        ] {
            assert_eq!(read(text), [format!("!{text}")]);
        }
    }

    #[test]
    fn a_long_text_that_is_no_address_is_kept_whole() {
        let text = "word ".repeat(1000);
        assert_eq!(read(&text), [format!("!{}", text.trim())]);
    }

    #[test]
    fn the_longest_text_is_read_in_time_that_follows_its_length() {
        for text in [":", "a:", "(", "<", "\"", "\\", "<a(\"", "@:"] {
            let text = format!("[{}", text.repeat(MAX_ADDRESS_LIST_BYTES / text.len() - 1));
            let start = std::time::Instant::now();
            assert!(!parse_address_list(&text).is_cut);
            // Under a second in a debug build; it was minutes.
            assert!(start.elapsed().as_secs() < 20, "{}", &text[..4]);
        }
    }

    #[test]
    fn a_very_long_list_is_cut_and_says_so() {
        let text = "a@example.com,".repeat(MAX_ADDRESS_LIST_BYTES / 14 + 10);
        let list = parse_address_list(&text);
        assert!(list.is_cut);
        assert!(!parse_address_list("a@example.com").is_cut);
    }

    #[test]
    fn a_separator_inside_quotes_does_not_end_a_recipient() {
        for text in ["mara", "\"Weber, Mara\" <m@example.com>", "a (b)"] {
            assert!(is_complete(text), "{text}");
        }
        for text in ["", " ", "\"Weber", "\"a\\\"", "Mara <m", "a (b"] {
            assert!(!is_complete(text), "{text}");
        }
    }

    #[test]
    fn a_name_that_is_too_long_is_not_cut() {
        let name = "n".repeat(MAX_DISPLAY_NAME_CHARS);
        assert_eq!(
            read(&format!("{name} <a@example.com>")),
            [format!("{name} <a@example.com>")]
        );
        for text in [
            format!("{name}b <a@example.com>"),
            format!("\"{name}b\" <a@example.com>"),
            format!("{name}b a@example.com"),
            format!("a@example.com ({name}b)"),
            format!("{name} <a@example.com> (b)"),
        ] {
            // It stays as it was typed, and is not sent to before it is corrected.
            assert_eq!(read(&text), [format!("!{text}")]);
        }
        // The other people in the field are not touched.
        let text = format!("b@example.com, {name}b <a@example.com>, c@example.com");
        let read = read(&text);
        assert_eq!(
            (read.len(), &*read[0], &*read[2]),
            (3, "b@example.com", "c@example.com")
        );
    }

    proptest! {
        #[test]
        fn any_text_is_read(text in "([a-z@.<>\"'(),;:\\\\ \n\u{202a}é\\[]|mailto:|a@example.com){0,30}") {
            let list = parse_address_list(&text);
            // Reading what was understood gives the same again.
            for recipient in list.entries.iter().filter_map(RecipientEntry::recipient) {
                let again = parse_address_list(&recipient.to_string()).entries;
                prop_assert_eq!(again, vec![RecipientEntry::Valid(recipient.clone())]);
            }
        }

        #[test]
        fn recipients_survive_being_written(
            people in proptest::collection::vec(("\\PC{0,12}", "[a-z]{1,5}(\\.[a-z+']{1,3})?"), 1..6),
            separator in prop::sample::select(vec![", ", "; ", "\n"]),
        ) {
            let people = people
                .iter()
                .map(|(name, local)| {
                    Recipient::new(name, format!("{local}@example.com").parse().unwrap())
                })
                .collect::<Vec<_>>();
            let text = people.iter().map(ToString::to_string).collect::<Vec<_>>().join(separator);
            let read = parse_address_list(&text).entries;
            let expected = people.into_iter().map(RecipientEntry::Valid).collect::<Vec<_>>();
            prop_assert_eq!(read, expected);
        }

        #[test]
        fn nothing_typed_disappears(text in "([a-z@.<>\"'(),; \\\\]|a@example\\.com| b@example\\.com){0,30}") {
            let read = read(&text).join(" ").to_lowercase();
            for word in text.split(|c: char| !c.is_alphanumeric()) {
                prop_assert!(read.contains(word), "{word} is not in {read}");
            }
        }

        #[test]
        fn nobody_disappears(locals in proptest::collection::vec("[a-z]{1,6}", 1..20)) {
            let text = locals.iter().map(|l| format!("{l}@example.com")).collect::<Vec<_>>();
            for separator in [",", ";", "\n", " ", "\t"] {
                prop_assert_eq!(read(&text.join(separator)), text.clone());
            }
        }
    }
}
