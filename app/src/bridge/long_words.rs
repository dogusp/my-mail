//! Words without an end, on their way into an editor and out again (ARCHITECTURE §9.7). Plain Rust.
//!
//! Qt lays a word that does not fit on a line out again and again, in the square of its length: one of
//! 400 KB keeps the window from answering for two seconds, at every key. So a very long word gets places
//! where a line may end, which nobody sees, when it comes in, and gives them back when it leaves. What
//! somebody wrote is never changed.

use std::borrow::Cow;

/// Where a line may end, with a sign before it that has no use there: two signs that do not show, so that
/// one of the text's own is not taken for ours. Two of them are one of the text's own.
const MARK: &str = "\u{2060}\u{200b}";

/// How long a word may be. No real one is, nor are nearly all addresses.
const MAX_WORD: usize = 1000;

/// Elements inside a line: a word goes on through them.
const IN_LINE: [&str; 16] = [
    "a", "b", "big", "code", "em", "font", "i", "img", "s", "small", "span", "strike", "strong",
    "sub", "sup", "u",
];

/// HTML of `my-mail-compose` for an editor.
pub(crate) fn part_html(html: &str) -> Cow<'_, str> {
    part(html, true)
}

/// Plain text for an editor.
pub(crate) fn part_text(text: &str) -> Cow<'_, str> {
    part(text, false)
}

/// What an editor gives, as it was without the places we made.
pub(crate) fn join(text: &str) -> Cow<'_, str> {
    if !text.contains(MARK) {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(MARK) {
        out.push_str(&rest[..at]);
        rest = &rest[at + MARK.len()..];
        if let Some(after) = rest.strip_prefix(MARK) {
            out.push_str(MARK);
            rest = after;
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

fn part(text: &str, is_html: bool) -> Cow<'_, str> {
    let text = if text.contains(MARK) {
        Cow::Owned(text.replace(MARK, &MARK.repeat(2)))
    } else {
        Cow::Borrowed(text)
    };
    let places = places(&text, is_html);
    if places.is_empty() {
        return text;
    }
    let mut out = String::with_capacity(text.len() + places.len() * MARK.len());
    let mut from = 0;
    for place in places {
        out.push_str(&text[from..place]);
        out.push_str(MARK);
        from = place;
    }
    out.push_str(&text[from..]);
    Cow::Owned(out)
}

/// Where the marks go.
fn places(text: &str, is_html: bool) -> Vec<usize> {
    let mut places = Vec::new();
    let (mut at, mut in_word) = (0, 0);
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        if is_html && c == '<' {
            let tag = &rest[..tag_length(rest)];
            if !IN_LINE.contains(&&*tag_name(tag)) {
                in_word = 0;
            }
            at += tag.len();
            continue;
        }
        if ends_word(c) {
            in_word = 0;
        } else {
            // Not between a letter and what belongs to it, unless that has no end either.
            if in_word >= MAX_WORD && c.is_alphanumeric() || in_word >= 2 * MAX_WORD {
                places.push(at);
                in_word = 0;
            }
            in_word += 1;
        }
        // `&amp;` is one sign.
        let entity = (is_html && c == '&')
            .then(|| rest.bytes().take(11).position(|byte| byte == b';'))
            .flatten();
        at += entity.map_or(c.len_utf8(), |end| end + 1);
    }
    places
}

/// Whether a line may end at it: white space other than what holds words together, a place somebody made,
/// and the signs of Chinese, Japanese and Korean.
const fn ends_word(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | '\r' | '\u{2028}' | '\u{2029}' | '\u{200b}' | '\u{3000}'..='\u{d7ff}'
            | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}'
    )
}

/// How long the tag is that `text` begins with.
fn tag_length(text: &str) -> usize {
    let mut quote = None;
    for (at, byte) in text.bytes().enumerate() {
        match (quote, byte) {
            (None, b'>') => return at + 1,
            (None, b'"' | b'\'') => quote = Some(byte),
            (Some(open), _) if open == byte => quote = None,
            _ => {}
        }
    }
    text.len()
}

fn tag_name(tag: &str) -> String {
    tag.chars()
        .skip_while(|c| matches!(c, '<' | '/'))
        .take_while(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The longest word between the places where a line may end.
    fn longest(text: &str) -> usize {
        let words = text.split([' ', '\u{200b}']);
        words.map(|word| word.chars().count()).max().unwrap_or(0)
    }

    #[test]
    fn a_word_without_an_end_gets_places_for_a_line_to_end() {
        for text in [
            "x".repeat(400_000),
            "\u{301}".repeat(400_000),
            "\u{a0}".repeat(400_000),
            format!("a {} b", "\u{1f600}".repeat(5_000)),
        ] {
            let parted = part_text(&text);
            assert!(longest(&parted) <= 2 * MAX_WORD + 1);
            assert_eq!(join(&parted), text);
            let html = format!("<div style=\"a > b\">{text}</div>");
            let parted = part_html(&html);
            assert!(longest(&parted) <= 2 * MAX_WORD + 30);
            assert_eq!(join(&parted), html);
        }
    }

    #[test]
    fn a_word_goes_on_through_formats_and_ends_with_its_line() {
        let bold = "<b>x</b>y".repeat(MAX_WORD);
        let parted = part_html(&bold);
        assert_eq!(parted.matches(MARK).count(), 1);
        assert!(parted.contains("</b>y<b>\u{2060}\u{200b}x</b>"));
        assert_eq!(join(&parted), bold);
        for lines in ["<p>x</p>", "x<br>", "<li>x</li>"] {
            let lines = lines.repeat(3 * MAX_WORD);
            assert_eq!(part_html(&lines), lines);
        }
        // Neither a tag nor a sign written as an entity is parted.
        let picture = format!("<img src=\"{}\">", "x".repeat(5_000));
        assert_eq!(part_html(&picture), picture);
        let signs = "&amp;".repeat(5_000);
        let parted = part_html(&signs);
        assert!(parted.contains(MARK));
        assert_eq!(parted.replace(MARK, ""), signs);
        assert_eq!(parted.matches("&amp;").count(), 5_000);
        // What only looks like markup is text.
        assert_eq!(part_text("<b"), "<b");
        assert_eq!(part_html("<b"), "<b");
        assert_eq!(part_html("a & b"), "a & b");
    }

    #[test]
    fn ordinary_text_stays_as_it_is() {
        let address = format!("https://example.com/{}", "a".repeat(900));
        let chinese = "\u{4e2d}".repeat(10_000);
        for text in [
            "",
            "Hello,\n\u{a0}you",
            &address,
            &"word ".repeat(9_000),
            &chinese,
        ] {
            assert!(matches!(part_text(text), Cow::Borrowed(same) if same == text));
            assert!(matches!(join(text), Cow::Borrowed(same) if same == text));
        }
    }

    #[test]
    fn the_same_signs_in_a_text_stay() {
        for text in [
            MARK.to_owned(),
            MARK.repeat(3),
            format!("a{MARK}b"),
            "\u{2060}\u{2060}\u{200b}\u{200b}".to_owned(),
            format!("{0}{MARK}{0}{MARK}", "x".repeat(MAX_WORD)),
            format!("{0}{MARK}{0}", "x".repeat(3 * MAX_WORD)),
        ] {
            assert_eq!(join(&part_text(&text)), text);
            assert_eq!(join(&part_html(&text)), text);
        }
    }
}
