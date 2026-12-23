//! `format=flowed` (RFC 3676): plain text whose paragraphs were broken into lines for old programs and
//! are put together again here.

/// `text` with its paragraphs on one line each. Quoted lines keep their marks (`> `), which are put
/// together only with lines quoted as deeply. `del_sp` is the parameter `DelSp=yes`: the space before a
/// break is not part of the text.
#[must_use]
pub fn unflow(text: &str, del_sp: bool) -> String {
    let mut out = String::with_capacity(text.len());
    // How deeply the paragraph that is not at its end is quoted.
    let mut open: Option<usize> = None;
    for line in text.split_inclusive('\n') {
        let (line, end) = match line.strip_suffix("\r\n") {
            Some(line) => (line, "\r\n"),
            None => line
                .strip_suffix('\n')
                .map_or((line, ""), |line| (line, "\n")),
        };
        let content = line.trim_start_matches('>');
        let depth = line.len() - content.len();
        // A space was put before what begins with a space, a mark or "From ".
        let stuffed = content.strip_prefix(' ');
        let content = stuffed.unwrap_or(content);
        let is_signature = content == "-- ";
        if open != Some(depth) || is_signature {
            if open.is_some() {
                out.push_str("\r\n");
            }
            out.extend(std::iter::repeat_n('>', depth));
            // Without it the line would be a quoted one.
            if depth > 0 && !content.is_empty() || content.starts_with('>') {
                out.push(' ');
            }
        }
        let is_flowed = content.ends_with(' ') && !is_signature && !end.is_empty();
        if is_flowed {
            let content = if del_sp {
                &content[..content.len() - 1]
            } else {
                content
            };
            out.push_str(content);
            open = Some(depth);
        } else {
            out.push_str(content);
            out.push_str(end);
            open = None;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn paragraphs_are_put_together() {
        for (text, expected) in [
            ("one \r\ntwo\r\nthree\r\n", "one two\r\nthree\r\n"),
            ("one \ntwo", "one two"),
            // Quoted, and quoted more deeply.
            (
                "> a \r\n> b\r\n>> c \r\n> d\r\n",
                "> a b\r\n>> c \r\n> d\r\n",
            ),
            // The line before a signature never flows into it, nor it into the next.
            ("bye \r\n-- \r\nMara\r\n", "bye \r\n-- \r\nMara\r\n"),
            // What was stuffed.
            (" From here\r\n  two\r\n", "From here\r\n two\r\n"),
            (" > no quote\r\n", " > no quote\r\n"),
            ("\r\n", "\r\n"),
            ("", ""),
            ("ends open \r\n", "ends open "),
        ] {
            assert_eq!(unflow(text, false), expected, "{text:?}");
        }
        assert_eq!(unflow("日 \r\n本\r\n", true), "日本\r\n");
        assert_eq!(unflow("> x \r\n", true), "> x");
    }

    proptest! {
        #[test]
        fn no_word_is_lost(text in "[ab> \n]{0,40}") {
            let letters = |text: &str| text.chars().filter(|c| c.is_alphabetic()).collect::<String>();
            let unflowed = unflow(&text, false);
            prop_assert_eq!(letters(&unflowed), letters(&text));
            prop_assert!(unflowed.len() <= 3 * text.len() + 2);
        }
    }
}
