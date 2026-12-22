//! Characters of a message's text that are not shown as written: controls and the characters that
//! turn text around.

use my_mail_model::is_default_ignorable;

/// What happens to a character of the text.
enum Fate {
    Keep,
    Replace(char),
    Remove,
}

/// Controls would not survive being written and parsed again (a carriage return becomes a line
/// feed, a NUL disappears), and the two directional overrides (U+202D and U+202E) show text
/// backwards: `moc.elpmaxe` reads as `example.com`. The marks and embeddings that right-to-left
/// mail really uses stay. A byte order mark is only invisible.
fn fate(c: char) -> Fate {
    match c {
        '\n' | '\t' => Fate::Keep,
        '\r' => Fate::Replace('\n'),
        '\u{202D}' | '\u{202E}' | '\u{FEFF}' => Fate::Remove,
        c if c.is_control() => Fate::Remove,
        _ => Fate::Keep,
    }
}

/// The characters of a text node as they are written.
pub(crate) fn clean_chars(text: &str) -> impl Iterator<Item = char> {
    text.chars().filter_map(|c| match fate(c) {
        Fate::Keep => Some(c),
        Fate::Replace(other) => Some(other),
        Fate::Remove => None,
    })
}

/// An attribute's value as it is written: like text, on one line.
pub(crate) fn clean_attribute(value: &str) -> String {
    clean_chars(value)
        .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
        .collect()
}

/// Text for the interface, on one line of at most `max_chars` characters: no invisible characters,
/// and white space collapsed to single spaces.
pub(crate) fn one_line(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let visible = text
        .chars()
        .filter(|c| !is_default_ignorable(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>();
    for word in visible.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    if let Some((end, _)) = out.char_indices().nth(max_chars) {
        out.truncate(end);
        out.truncate(out.trim_end().len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(raw: &str) -> String {
        clean_chars(raw).collect()
    }

    #[test]
    fn controls_and_overrides_are_removed_from_text() {
        assert_eq!(text("a\r\nb\tc\0\u{1b}\u{7f}\u{85}d"), "a\n\nb\tcd");
        assert_eq!(text("\u{feff}\u{202e}moc\u{202d}"), "moc");
        // Marks, embeddings and joiners are part of real text.
        assert_eq!(
            text("\u{200f}\u{202b}א\u{202c}\u{200d}"),
            "\u{200f}\u{202b}א\u{202c}\u{200d}"
        );
        assert_eq!(clean_attribute("a\r\n\tb"), "a   b");
    }

    #[test]
    fn a_line_is_visible_text_only() {
        assert_eq!(one_line("  a \n\t b\u{200b}c\u{0}d ", 100), "a bc d");
        assert_eq!(one_line("abc def", 4), "abc");
        assert_eq!(one_line("abc def", 5), "abc d");
        assert_eq!(one_line("ééé", 2), "éé");
        assert_eq!(one_line("\u{202e}", 5), "");
    }
}
