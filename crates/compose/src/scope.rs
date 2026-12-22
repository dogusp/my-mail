//! Confines the style sheet of a quoted message to the quote, so that it changes nothing of what
//! the user writes around it.
//!
//! The viewer's page does this with `:where()`, which Outlook and Gmail do not read. In a message
//! every selector gets the class of the quote in front instead, which every mail program with
//! style sheets understands. All rules of the quote weigh one class more then, so they stand to
//! each other as they did.

use my_mail_sanitize::BODY_ELEMENT;

use crate::style::split_outside_strings;

/// The class of the element that stands for the original's `<body>`.
pub(crate) const ORIGINAL_CLASS: &str = "mail-original";

/// What the rules of `css` are confined to already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sheet {
    /// Nothing: the sheet of the message being quoted. A rule in it for a quote is for a quote
    /// inside that message.
    Original,
    /// Those for a quote are ours, from a draft that was saved.
    Draft,
}

/// Confines `css`, a sheet the sanitiser wrote.
pub(crate) fn scope(css: &str, sheet: Sheet) -> String {
    let mut out = String::with_capacity(css.len() + css.len() / 4);
    rules(css, sheet, &mut out);
    out
}

/// The rules of a sheet: what is in front of each block, and the block.
pub(crate) fn blocks(css: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut rest = css;
    std::iter::from_fn(move || {
        let open = find_outside_strings(rest, '{')?;
        let (prelude, block) = (rest[..open].trim(), &rest[open + 1..]);
        let end = block_end(block);
        rest = block.get(end + 1..).unwrap_or_default();
        Some((prelude, &block[..end]))
    })
}

fn rules(css: &str, sheet: Sheet, out: &mut String) {
    for (prelude, content) in blocks(css) {
        if prelude.starts_with('@') {
            // The sanitiser keeps `@media` only.
            out.push_str(prelude);
            out.push('{');
            rules(content, sheet, out);
            out.push('}');
            continue;
        }
        let selectors = split_outside_strings(prelude, ',')
            .map(str::trim)
            .filter(|selector| !selector.is_empty())
            .flat_map(|selector| confined(selector, sheet))
            .collect::<Vec<_>>();
        if !selectors.is_empty() {
            out.push_str(&selectors.join(", "));
            out.push('{');
            out.push_str(content);
            out.push('}');
        }
    }
}

/// The selectors that match in the quote what `selector` matched in the message.
fn confined(selector: &str, sheet: Sheet) -> Vec<String> {
    let class = ORIGINAL_CLASS;
    let is_ours = selector
        .strip_prefix('.')
        .and_then(|rest| rest.strip_prefix(class))
        .is_some_and(|rest| !rest.starts_with(is_name_char));
    if is_ours && sheet == Sheet::Draft {
        return vec![selector.to_owned()];
    }
    if let Some(rest) = selector.strip_prefix(BODY_ELEMENT)
        && !rest.starts_with(is_name_char)
    {
        return vec![format!(".{class}{rest}")];
    }
    let inside = format!(".{class} {selector}");
    match selector.chars().next() {
        // It can match the body itself, which is the element with the class.
        Some('.' | '#' | '[') if !is_ours => vec![inside, format!(".{class}{selector}")],
        Some('*') => vec![inside, format!(".{class}{}", &selector[1..])],
        _ => vec![inside],
    }
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '\\') || !c.is_ascii()
}

/// Where `wanted` first stands outside strings and brackets.
fn find_outside_strings(css: &str, wanted: char) -> Option<usize> {
    let before = split_outside_strings(css, wanted).next()?;
    (before.len() < css.len()).then_some(before.len())
}

/// Where the block that is open at the start of `css` ends.
fn block_end(css: &str) -> usize {
    let mut nesting = 0_usize;
    let mut quote = None;
    let mut escaped = false;
    for (index, c) in css.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (c, quote) {
            ('\\', _) => escaped = true,
            (c, Some(open)) if c == open => quote = None,
            ('"' | '\'', None) => quote = Some(c),
            ('{', None) => nesting += 1,
            ('}', None) if nesting == 0 => return index,
            ('}', None) => nesting -= 1,
            _ => {}
        }
    }
    css.len()
}

#[cfg(test)]
mod tests {
    use my_mail_sanitize::{Policy, sanitize};
    use proptest::prelude::*;

    use super::*;

    fn scoped(css: &str) -> String {
        let safe = sanitize(&format!("<style>{css}</style>"), &Policy::default());
        scope(safe.css(), Sheet::Original)
    }

    #[test]
    fn every_rule_is_confined_to_the_quote() {
        for (css, expected) in [
            ("p{color:red}", ".mail-original p{color:red}"),
            ("body{color:red}", ".mail-original{color:red}"),
            ("body.a > p{color:red}", ".mail-original.a > p{color:red}"),
            (
                "td, .a b{color:red}",
                ".mail-original td, .mail-original .a b, .mail-original.a b{color:red}",
            ),
            (
                "*{color:red}",
                ".mail-original *, .mail-original{color:red}",
            ),
            (
                "@media (max-width: 600px){p{color:red}td{color:red}}",
                "@media (max-width: 600px){.mail-original p{color:red}.mail-original td{color:red}}",
            ),
            ("", ""),
        ] {
            assert_eq!(scoped(css), expected, "{css}");
        }
    }

    #[test]
    fn signs_inside_strings_are_no_syntax() {
        let css = "p:is(.a, b)[title=\"{,}\"]{font-family:\"}{\"}td{color:red}";
        assert_eq!(
            scope(css, Sheet::Original),
            ".mail-original p:is(.a, b)[title=\"{,}\"]{font-family:\"}{\"}.mail-original td{color:red}"
        );
    }

    #[test]
    fn a_quote_in_a_quote_is_confined_once_more() {
        let first = scope(".a{color:red}", Sheet::Original);
        let second = scope(&first, Sheet::Original);
        assert_eq!(
            second,
            ".mail-original .mail-original .a, .mail-original .mail-original.a{color:red}"
        );
        // A saved draft's own rules stay, whatever else is there is confined.
        assert_eq!(scope(&first, Sheet::Draft), first);
        assert_eq!(
            scope(".mail-originals{color:red}p{color:red}", Sheet::Draft),
            ".mail-original .mail-originals, .mail-original.mail-originals{color:red}\
             .mail-original p{color:red}"
        );
    }

    #[test]
    fn broken_css_ends() {
        assert_eq!(scope("p{a", Sheet::Original), ".mail-original p{a}");
        assert_eq!(scope("p", Sheet::Original), "");
        assert_eq!(scope(",{a}", Sheet::Original), "");
    }

    proptest! {
        #[test]
        fn any_sheet_is_confined(
            css in "((p|td|body|\\.a|#b|\\*|\\[title='a, b'\\]|:nth-child\\(2n\\))( |,|>)?){1,4}\\{color:red\\}"
        ) {
            let result = scoped(&css);
            for rule in result.split_inclusive('}').filter(|rule| !rule.is_empty()) {
                prop_assert!(rule.starts_with(".mail-original"), "{}", result);
            }
            // The sanitiser of whoever gets it leaves every rule in place.
            let safe = sanitize(&format!("<style>{result}</style>"), &Policy::default());
            prop_assert_eq!(safe.css(), result);
        }

        #[test]
        fn any_text_is_read_without_a_panic(css in "[a{}\"'\\\\,;()@.é ]{0,40}") {
            let _ = scope(&css, Sheet::Original);
        }
    }
}
