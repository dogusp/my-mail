//! Reading the addresses in what was typed or pasted into a recipient field.
//!
//! The grammar is RFC 5322's address list as people and programs really write it: names with and
//! without quotes, comments, groups (`Team: a@example.com, b@example.com;`), and commas,
//! semicolons, line breaks or only spaces between addresses. Nothing is dropped without a word:
//! what is no address becomes an [invalid entry](crate::RecipientEntry::Invalid) with its text.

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
/// - The name of a group is left out and its members are kept; a header's name in front of a pasted
///   line (`To:`) goes the same way, and so does `mailto:`.
/// - Comments (`(at work)`) and invisible characters, which come along from web pages and other
///   programs, are left out.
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
            entries.push(entry(&name, address, &whole));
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
        scanner.step(c);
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
    end: End,
}

impl Segment {
    fn name(&self) -> String {
        self.words.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn is_empty(&self) -> bool {
        self.address.is_none() && self.quoted.trim().is_empty()
    }
}

/// Where in the grammar a character stands.
#[derive(Debug, Default)]
struct Scanner {
    in_quotes: bool,
    in_angle: bool,
    comments: usize,
    escaped: bool,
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
    const fn is_inside(&self) -> bool {
        self.in_quotes || self.in_angle || self.comments > 0
    }

    fn step(&mut self, c: char) -> Part {
        let part = if self.in_quotes || self.comments > 0 {
            if self.in_quotes {
                Part::Quoted
            } else {
                Part::Comment
            }
        } else if self.in_angle {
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
            '"' if self.comments == 0 && !self.in_angle => {
                self.in_quotes = !self.in_quotes;
                Part::Syntax
            }
            '(' if !self.in_quotes && !self.in_angle => {
                self.comments += 1;
                Part::Comment
            }
            ')' if self.comments > 0 => {
                self.comments -= 1;
                Part::Comment
            }
            '<' if part == Part::Text => {
                self.in_angle = true;
                Part::AngleOpen
            }
            '>' if part == Part::Angle => {
                self.in_angle = false;
                Part::AngleClose
            }
            _ => part,
        }
    }
}

/// Splits `text` at everything that separates recipients.
fn split(text: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut current = Current::default();
    for line in text.split(['\n', '\r']) {
        // An unfinished quote, comment or bracket does not swallow the lines after it.
        let mut rest = line;
        while !rest.is_empty() {
            rest = current.read(rest, &mut segments);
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
}

impl Current {
    /// Reads up to the next separator and returns what is after it.
    fn read<'a>(&mut self, text: &'a str, segments: &mut Vec<Segment>) -> &'a str {
        let mut scanner = Scanner::default();
        let mut angle = String::new();
        let mut literal = false;
        for (index, c) in text.char_indices() {
            let after = &text[index + c.len_utf8()..];
            let part = scanner.step(c);
            if part == Part::Text {
                let end = match c {
                    ',' | '，' | '、' => Some(End::Comma),
                    ';' | '；' => Some(End::Semicolon),
                    '\t' => Some(End::Other),
                    _ => None,
                };
                if let Some(end) = end {
                    self.finish(end, segments);
                    return after;
                }
                if c == ':' && self.address.is_none() && !self.quoted.contains('@') && !literal {
                    // `Team:`, `To:` or `mailto:`.
                    let is_mailto = self.words.trim().eq_ignore_ascii_case("mailto");
                    *self = Self::default();
                    if is_mailto {
                        return self.mailto(after, segments);
                    }
                    continue;
                }
                if !c.is_whitespace() && self.address.is_some() {
                    // Another recipient right after the brackets of the last.
                    self.finish(End::Other, segments);
                }
                literal |= c == '[';
            }
            if is_default_ignorable(c) {
                continue;
            }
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
                Part::Syntax | Part::Comment => {}
            }
            self.raw.push(c);
        }
        if scanner.in_angle {
            // `Mara <mara@example.com` without its end.
            self.address = Some(angle);
        }
        ""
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
        for address in addresses.split(',') {
            let address = percent_decode_str(address).decode_utf8_lossy();
            let address = address
                .chars()
                .filter(|c| !is_default_ignorable(*c))
                .collect::<String>();
            self.raw.clone_from(&address);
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
        } = std::mem::take(self);
        let segment = Segment {
            raw: raw.trim().to_owned(),
            words,
            quoted,
            address,
            end,
        };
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
    if let Some(address) = &segment.address {
        // `<mara@example.com>` and, from some web pages, `mara@example.com <>`.
        if address.trim().is_empty() && !segment.name().is_empty() {
            read_words(segment, entries);
        } else {
            entries.push(entry(&segment.name(), address, &segment.raw));
        }
        return;
    }
    read_words(segment, entries);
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
    RecipientEntry::new(name, address, whole)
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
    use my_mail_model::ParseAddressError;
    use proptest::prelude::*;

    use super::*;
    use crate::{Recipient, RecipientProblem};

    /// Every entry as text, an invalid one with `!` in front.
    fn read(text: &str) -> Vec<String> {
        parse_address_list(text)
            .entries
            .iter()
            .map(|entry| match entry {
                RecipientEntry::Valid(recipient) => recipient.to_string(),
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
                "Mara <m@example.com>",
            ),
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
        assert_eq!(read("mailto:?subject=x"), [""; 0]);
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
    fn an_unfinished_quote_ends_with_its_line() {
        assert_eq!(
            read("\"Mara <m@example.com>\nb@example.com"),
            ["!\"Mara <m@example.com>", "b@example.com"]
        );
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
        fn nobody_disappears(locals in proptest::collection::vec("[a-z]{1,6}", 1..20)) {
            let text = locals.iter().map(|l| format!("{l}@example.com")).collect::<Vec<_>>();
            for separator in [",", ";", "\n", " ", "\t"] {
                prop_assert_eq!(read(&text.join(separator)), text.clone());
            }
        }
    }
}
