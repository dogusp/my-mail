//! Plain-text bodies: their quoted parts and their links. The text stays text; nothing in it becomes
//! markup.
//!
//! CPU work on untrusted input: call [`read`] on a blocking thread. Its cost follows the length.

use my_mail_sanitize::{Limits, Link, Policy, sanitize};

use super::view::{Quote, TextBody, TextLink};

/// The most links given for a text.
pub const MAX_LINKS: usize = 200;

/// Quotes deeper than this count as this deep.
const MAX_DEPTH: u8 = 5;

/// The longest address read as a link, in bytes.
const MAX_LINK_BYTES: usize = 2048;

/// How an address in a text starts, compared without case.
const STARTS: [&str; 4] = ["https://", "http://", "mailto:", "www."];

/// Reads a plain text: takes out what is not text, notes the quotes and finds the links.
pub(super) fn read(raw: &str) -> TextBody {
    let end = raw.floor_char_boundary(Limits::default().max_output_bytes);
    let clean = clean(&raw[..end]);
    let mut text = String::with_capacity(clean.len());
    let mut quotes: Vec<Quote> = Vec::new();
    let mut at = 0;
    let mut before = 0;
    for (number, line) in clean.split('\n').enumerate() {
        if number > 0 {
            text.push('\n');
            at += 1;
        }
        let (depth, line) = unquoted(line);
        let length = line.encode_utf16().count();
        if depth > 0 {
            match quotes.last_mut() {
                Some(quote) if before == depth => quote.length = at + length - quote.start,
                _ => quotes.push(Quote {
                    start: at,
                    length,
                    depth,
                }),
            }
        }
        before = depth;
        text.push_str(line);
        at += length;
    }
    let links = links(&text);
    TextBody {
        text,
        quotes,
        links,
    }
}

/// The text with `\n` for every line end, without control characters and without the characters that
/// make text read in another order than it has.
fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            '\r' => {
                if characters.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            '\n' | '\t' => out.push(character),
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => {}
            character if character.is_control() => {}
            character => out.push(character),
        }
    }
    out
}

/// How deep a line is quoted, and the line without the marks. Both `>> ` and `> > ` are two deep.
fn unquoted(line: &str) -> (u8, &str) {
    let mut depth = 0_u8;
    let mut rest = line;
    while let Some(after) = rest.strip_prefix('>') {
        depth = depth.saturating_add(1);
        rest = after.strip_prefix(' ').unwrap_or(after);
    }
    (depth.min(MAX_DEPTH), rest)
}

/// The links in `text`. What starts like an address is only a link when the sanitiser, which knows
/// where a link may go, keeps it as one; it also says when the words name another place.
fn links(text: &str) -> Vec<TextLink> {
    let policy = Policy::default();
    let mut found = Vec::new();
    // Where the text read so far ends, in bytes and in UTF-16 units.
    let (mut bytes, mut units) = (0, 0);
    let mut before: Option<char> = None;
    let mut skip_to = 0;
    for (index, character) in text.char_indices() {
        let starts = index >= skip_to && !before.is_some_and(char::is_alphanumeric);
        before = Some(character);
        if !starts {
            continue;
        }
        let Some(address) = address_at(&text[index..]) else {
            continue;
        };
        skip_to = index + address.len();
        let Some(link) = checked(address, &policy) else {
            continue;
        };
        units += text[bytes..index].encode_utf16().count();
        bytes = index;
        found.push(TextLink {
            start: units,
            length: address.encode_utf16().count(),
            link,
        });
        if found.len() == MAX_LINKS {
            break;
        }
    }
    found
}

/// The address `text` starts with, without the punctuation of the sentence around it.
fn address_at(text: &str) -> Option<&str> {
    let start = STARTS.iter().find(|start| {
        text.get(..start.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(start))
    })?;
    let ends = |character: char| {
        character.is_whitespace()
            || matches!(
                character,
                '<' | '>' | '"' | '`' | '“' | '”' | '«' | '»' | '„'
            )
    };
    let window = &text[..text.floor_char_boundary(MAX_LINK_BYTES + 1)];
    let mut address = &window[..window.find(ends).unwrap_or(window.len())];
    if address.len() > MAX_LINK_BYTES {
        return None;
    }
    // A closing bracket belongs to the address only when it was opened in it.
    let count = |bracket: char| address.matches(bracket).count();
    let mut open = [
        (')', count('('), count(')')),
        (']', count('['), count(']')),
        ('}', count('{'), count('}')),
    ];
    while let Some(last) = address.chars().next_back() {
        let over = match open.iter_mut().find(|(bracket, ..)| *bracket == last) {
            Some((_, opened, closed)) if *closed > *opened => {
                *closed -= 1;
                true
            }
            Some(_) => false,
            None => matches!(
                last,
                '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '*' | '_' | '~' | '…'
            ),
        };
        if !over {
            break;
        }
        address = &address[..address.len() - last.len_utf8()];
    }
    (address.len() > start.len()).then_some(address)
}

fn checked(address: &str, policy: &Policy) -> Option<Link> {
    let escaped = escape(address);
    let scheme = if address
        .get(..4)
        .is_some_and(|head| head.eq_ignore_ascii_case("www."))
    {
        "https://"
    } else {
        ""
    };
    let html = format!("<a href=\"{scheme}{escaped}\">{escaped}</a>");
    let mut links = sanitize(&html, policy).report().links.clone();
    (links.len() == 1).then(|| links.remove(0))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn cut(text: &str, start: usize, length: usize) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        String::from_utf16(&units[start..start + length]).unwrap()
    }

    fn quoted(raw: &str) -> Vec<(u8, String)> {
        let body = read(raw);
        body.quotes
            .iter()
            .map(|quote| (quote.depth, cut(&body.text, quote.start, quote.length)))
            .collect()
    }

    fn linked(raw: &str) -> Vec<(String, String)> {
        let body = read(raw);
        body.links
            .iter()
            .map(|link| {
                (
                    cut(&body.text, link.start, link.length),
                    link.link.target.clone(),
                )
            })
            .collect()
    }

    #[test]
    fn quotes_lose_their_marks_and_keep_their_place() {
        let raw = "Yes 🙂.\r\n\r\n> one\r\n> two\r\n>> inside\r\n> > too\r\n> back\r\n\r\n>again";
        assert_eq!(
            read(raw).text,
            "Yes 🙂.\n\none\ntwo\ninside\ntoo\nback\n\nagain"
        );
        let expected = [
            (1, "one\ntwo"),
            (2, "inside\ntoo"),
            (1, "back"),
            (1, "again"),
        ];
        assert_eq!(quoted(raw), expected.map(|(d, t)| (d, t.to_owned())));
        assert_eq!(quoted(">>>>>>>> deep"), [(5, "deep".to_owned())]);
        assert_eq!(quoted("a > b\n -> c"), []);
        assert_eq!(quoted(">\n>\n"), [(1, "\n".to_owned())]);
    }

    #[test]
    fn what_is_not_text_is_left_out() {
        assert_eq!(
            read("a\u{0}\u{1b}[1m\u{202e}b\u{2067}\tc\rd").text,
            "a[1mb\tc\nd"
        );
        assert_eq!(read("").text, "");
        let most = Limits::default().max_output_bytes;
        assert_eq!(read(&"é".repeat(most)).text.len(), most / 2 * 2);
    }

    #[test]
    fn addresses_are_found_without_the_sentence_around_them() {
        let pairs = |raw| linked(raw);
        assert_eq!(
            pairs(
                "🙂 See https://example.com/a_(b), (www.example.org) or <http://example.net/?q=1&r=2>."
            ),
            [
                ("https://example.com/a_(b)", "https://example.com/a_(b)"),
                ("www.example.org", "https://www.example.org/"),
                ("http://example.net/?q=1&r=2", "http://example.net/?q=1&r=2"),
            ]
            .map(|(a, b)| (a.to_owned(), b.to_owned()))
        );
        assert_eq!(pairs("Write to MAILTO:me@example.com!").len(), 1);
        for none in [
            "https://",
            "www.",
            "xhttps://example.com",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "ftp://example.com",
            "https://exa mple",
        ] {
            assert!(
                pairs(none).iter().all(|(_, to)| to == "https://exa/"),
                "{none}"
            );
        }
        let long = format!("https://example.com/{}", "a".repeat(MAX_LINK_BYTES));
        assert_eq!(pairs(&long), []);
        assert_eq!(pairs(&"www.example.com ".repeat(300)).len(), MAX_LINKS);
    }

    #[test]
    fn a_link_in_a_quote_is_where_the_text_without_marks_has_it() {
        assert_eq!(
            linked("> a\n> https://example.com/x")[0].0,
            "https://example.com/x"
        );
    }

    proptest! {
        #[test]
        fn every_position_is_inside_the_text(raw in "([>a 🙂\n(\\)\u{202e}]|https://|www\\.|example\\.com|mailto:|é){0,60}") {
            let body = read(&raw);
            let length = body.text.encode_utf16().count();
            let mut end = 0;
            for quote in &body.quotes {
                prop_assert!(quote.start >= end && (1..=5).contains(&quote.depth));
                end = quote.start + quote.length;
                prop_assert!(end <= length);
                cut(&body.text, quote.start, quote.length);
            }
            end = 0;
            for link in &body.links {
                prop_assert!(link.start >= end && link.length > 0);
                end = link.start + link.length;
                prop_assert!(end <= length);
                let target = &link.link.target;
                prop_assert!(["https:", "http:", "mailto:"].iter().any(|s| target.starts_with(s)));
                cut(&body.text, link.start, link.length);
            }
        }
    }
}
