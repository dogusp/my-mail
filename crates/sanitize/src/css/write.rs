//! Writing CSS tokens back. Everything we emit goes through here, and nothing here writes `<`,
//! `>` or `&`: a style sheet is raw text inside `<style>`, where `</style` would end it and the
//! HTML parser does not decode character references, so those three characters are written as
//! CSS hex escapes (`\3c `) in identifiers and strings, which CSS reads back as the same text.

use std::fmt::Write as _;

/// Writes `c` as a CSS hex escape, with the space that ends it.
fn hex_escape(c: char, out: &mut String) {
    // Writing into a `String` cannot fail.
    let _ = write!(out, "\\{:x} ", u32::from(c));
}

/// Whether `c` may stand unescaped in an identifier (CSS Syntax "ident code point").
fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

/// Writes the rest of an identifier or a name: name characters as they are, U+0000 as U+FFFD,
/// everything else as a hex escape.
fn write_name_chars(value: &str, out: &mut String) {
    for c in value.chars() {
        if c == '\0' {
            out.push('\u{fffd}');
        } else if is_name_char(c) {
            out.push(c);
        } else {
            hex_escape(c, out);
        }
    }
}

/// Writes an identifier (CSSOM "serialize an identifier", with hex escapes only).
pub(crate) fn write_ident(value: &str, out: &mut String) {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return;
    };
    let rest = chars.as_str();
    if first == '-' && rest.is_empty() {
        out.push_str("\\-");
        return;
    }
    if first == '-' && rest.starts_with('-') {
        // A custom identifier (`--name`): the rest is written as a name.
        out.push_str("--");
        write_name_chars(&rest[1..], out);
        return;
    }
    let mut rest = rest;
    let mut first = first;
    if first == '-' {
        out.push('-');
        let mut tail = rest.chars();
        match tail.next() {
            Some(second) => {
                first = second;
                rest = tail.as_str();
            }
            None => return,
        }
    }
    if first.is_ascii_digit() {
        hex_escape(first, out);
    } else {
        write_name_chars(first.encode_utf8(&mut [0; 4]), out);
    }
    write_name_chars(rest, out);
}

/// Writes a double-quoted string.
pub(crate) fn write_string(value: &str, out: &mut String) {
    out.push('"');
    for c in value.chars() {
        match c {
            '\0' => out.push('\u{fffd}'),
            '"' | '\\' | '<' | '>' | '&' => hex_escape(c, out),
            c if c.is_control() => hex_escape(c, out),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The largest number that is written; larger ones are cut to it.
const MAX_NUMBER: f64 = 1_000_000.0;

/// Writes a number with at most `decimals` decimals, without an exponent. A number that was
/// written this way reads back and is written the same again.
pub(crate) fn write_number(value: f64, decimals: usize, out: &mut String) {
    let text = format!("{:.decimals$}", value.clamp(-MAX_NUMBER, MAX_NUMBER));
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        &text
    };
    out.push_str(if text == "-0" { "0" } else { text });
}

#[cfg(test)]
mod tests {
    use super::*;
    use cssparser::{Parser, Token};
    use proptest::prelude::*;

    fn ident(value: &str) -> String {
        let mut out = String::new();
        write_ident(value, &mut out);
        out
    }

    fn string(value: &str) -> String {
        let mut out = String::new();
        write_string(value, &mut out);
        out
    }

    #[test]
    fn identifiers_are_escaped() {
        assert_eq!(ident("color"), "color");
        assert_eq!(ident("-webkit-x"), "-webkit-x");
        assert_eq!(ident("--var"), "--var");
        assert_eq!(ident("--"), "--");
        assert_eq!(ident("-"), "\\-");
        assert_eq!(ident("1a"), "\\31 a");
        assert_eq!(ident("-1a"), "-\\31 a");
        assert_eq!(ident("a<b>&c"), "a\\3c b\\3e \\26 c");
        assert_eq!(ident("a b"), "a\\20 b");
        assert_eq!(ident("a\0b"), "a\u{fffd}b");
        assert_eq!(ident("é"), "é");
        assert_eq!(ident(""), "");
    }

    #[test]
    fn strings_are_escaped() {
        assert_eq!(string("Arial"), "\"Arial\"");
        assert_eq!(string("a\"b\\c"), "\"a\\22 b\\5c c\"");
        assert_eq!(
            string("</style><script>"),
            "\"\\3c /style\\3e \\3c script\\3e \""
        );
        assert_eq!(string("a\nb"), "\"a\\a b\"");
        assert_eq!(string("\0"), "\"\u{fffd}\"");
    }

    #[test]
    fn numbers_are_short_and_bounded() {
        let number = |value| {
            let mut out = String::new();
            write_number(value, 4, &mut out);
            out
        };
        assert_eq!(number(1.5), "1.5");
        assert_eq!(number(100.0), "100");
        assert_eq!(number(-0.000_01), "0");
        assert_eq!(number(-2.25), "-2.25");
        assert_eq!(number(1.0 / 3.0), "0.3333");
        assert_eq!(number(1e30), "1000000");
        assert_eq!(number(f64::NEG_INFINITY), "-1000000");
        let mut out = String::new();
        write_number(120.0, 0, &mut out);
        assert_eq!(out, "120");
    }

    fn read_back(css: &str) -> Vec<String> {
        let mut parser = Parser::new(css);
        let mut tokens = Vec::new();
        while let Ok(token) = parser.next_including_whitespace_and_comments() {
            tokens.push(match token {
                Token::Ident(value) => format!("ident:{value}"),
                Token::QuotedString(value) => format!("string:{value}"),
                other => format!("{other:?}"),
            });
        }
        tokens
    }

    proptest! {
        #[test]
        fn what_is_written_reads_back_as_the_same_token(value in "\\PC{1,12}|[-0-9a-z<>&\"\\\\ ]{1,8}") {
            let value = value.replace('\0', "\u{fffd}");
            let written = ident(&value);
            prop_assert!(!written.contains(['<', '>', '&']));
            prop_assert_eq!(read_back(&written), vec![format!("ident:{value}")]);
            let written = string(&value);
            prop_assert!(!written.contains(['<', '>', '&']));
            prop_assert_eq!(read_back(&written), vec![format!("string:{value}")]);
        }
    }
}
