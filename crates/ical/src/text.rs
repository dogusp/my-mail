//! Text values: what is escaped in them, and lists.

/// Writes text as a value: `\`, `;`, `,` and line breaks are escaped.
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {
                if letters.peek() == Some(&'\n') {
                    letters.next();
                }
                out.push_str("\\n");
            }
            letter => out.push(letter),
        }
    }
    out
}

/// Reads a value as text. `\:` and `\"` are no escapes but are written by some programs; a `\` before any other
/// letter is meant as it stands (`C:\Files`).
pub(crate) fn unescape(value: &str) -> String {
    if !value.contains('\\') {
        return value.to_owned();
    }
    let mut out = String::with_capacity(value.len());
    let mut letters = value.chars();
    while let Some(letter) = letters.next() {
        if letter != '\\' {
            out.push(letter);
            continue;
        }
        match letters.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(letter @ ('\\' | ';' | ',' | ':' | '"')) => out.push(letter),
            Some(letter) => out.extend(['\\', letter]),
            None => out.push('\\'),
        }
    }
    out
}

/// The parts of a value between `separator`s that are not escaped, still escaped themselves.
pub(crate) fn split(value: &str, separator: char) -> impl Iterator<Item = &str> {
    let mut is_escaped = false;
    value.split(move |letter: char| {
        if is_escaped {
            is_escaped = false;
            return false;
        }
        is_escaped = letter == '\\';
        letter == separator
    })
}

/// A list of texts, without the empty ones.
pub(crate) fn list(value: &str) -> impl Iterator<Item = String> {
    split(value, ',')
        .map(|part| unescape(part).trim().to_owned())
        .filter(|part| !part.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_escaped_and_read() {
        assert_eq!(escape("a;b,c\\d\r\ne\rf"), "a\\;b\\,c\\\\d\\ne\\nf");
        assert_eq!(unescape("a\\;b\\,c\\\\d\\ne\\N"), "a;b,c\\d\ne\n");
        // What nobody defined stays, also at the end.
        assert_eq!(unescape("\\:\\\"\\x\\"), ":\"\\x\\");
    }

    #[test]
    fn parts_end_at_separators_that_are_not_escaped() {
        let parts: Vec<_> = split("a\\;b;c\\\\;;d", ';').collect();
        assert_eq!(parts, ["a\\;b", "c\\\\", "", "d"]);
        let list: Vec<_> = list(" a\\,b ,, c").collect();
        assert_eq!(list, ["a,b", "c"]);
    }
}
