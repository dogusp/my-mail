//! CSS in a message: `style` attributes and `<style>` elements, read with Servo's tokenizer (the
//! one Firefox uses) and written anew from the tokens that are on the allow-lists. What is not
//! understood is never copied: a declaration, selector or rule with anything unknown in it is left
//! out whole, as browsers do.

mod flow;
mod frame;
mod selector;
mod sheet;
mod tables;
mod value;
mod write;

use cssparser::{Parser, Token};

use crate::found::Found;
use crate::policy::Policy;
use crate::urls::is_remote;

pub(crate) use frame::{Drawn, THICKEST_LINE};
pub(crate) use sheet::{Known, StyleSheets, scoped};
pub(crate) use value::{Display, Size, Style};
pub(crate) use write::write_string;

/// What reading CSS needs.
pub(crate) struct Context<'a> {
    pub(crate) policy: &'a Policy,
    pub(crate) found: &'a mut Found,
}

/// How deep functions and blocks may nest in what is read.
const MAX_NESTING: usize = 8;

/// Whether an attribute's value (`bgcolor`, `color`) gives a colour of its own.
pub(crate) fn is_colour(value: &str) -> bool {
    let value = value.trim().to_ascii_lowercase();
    !value.is_empty() && !matches!(&*value, "transparent" | "inherit" | "windowtext")
}

/// Counts the remote addresses in CSS that is left out, so the reader is told that the message
/// wanted them.
fn count_remote(input: &mut Parser<'_>, found: &mut Found, nesting: usize) {
    while let Ok(token) = input.next().cloned() {
        match token {
            Token::UnquotedUrl(url) => found.remote.other += usize::from(is_remote(&url)),
            Token::Function(name) => {
                let is_url = name.eq_ignore_ascii_case("url") || name.eq_ignore_ascii_case("src");
                nested(input, |input| {
                    if is_url {
                        if let Ok(url) = input.expect_string() {
                            found.remote.other += usize::from(is_remote(url));
                        }
                    } else if nesting < MAX_NESTING {
                        count_remote(input, found, nesting + 1);
                    }
                    Some(())
                });
            }
            Token::ParenthesisBlock | Token::SquareBracketBlock | Token::CurlyBracketBlock
                if nesting < MAX_NESTING =>
            {
                nested(input, |input| {
                    count_remote(input, found, nesting + 1);
                    Some(())
                });
            }
            _ => {}
        }
    }
}

/// Reads the block or the function whose opening token was just read; `None` when `read` gives
/// that or leaves something unread.
fn nested<'i, T>(
    input: &mut Parser<'i>,
    read: impl FnOnce(&mut Parser<'i>) -> Option<T>,
) -> Option<T> {
    input
        .parse_nested_block(|input| read(input).ok_or_else(refused))
        .ok()
}

/// The error for everything that is left out: nobody looks at the reason.
fn refused() -> cssparser::ParseError<()> {
    cssparser::ParseError::custom(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_addresses_are_counted_at_any_depth() {
        let count = |css: &str| {
            let mut found = Found::default();
            count_remote(&mut Parser::new(css), &mut found, 0);
            found.remote.other
        };
        assert_eq!(
            count("url(https://example.com/a) url('https://example.com/b')"),
            2
        );
        assert_eq!(
            count("a{b:c(url(//example.com/a))} [url(cid:x)] (src('https://example.com'))"),
            2
        );
        assert_eq!(count("url(a.png) url(url) x 'https://example.com'"), 0);
        assert_eq!(count(&"(".repeat(100_000)), 0);
    }

    #[test]
    fn a_colour_is_more_than_a_default() {
        assert!(is_colour("#fff") && is_colour(" Red "));
        assert!(!is_colour("") && !is_colour(" Transparent ") && !is_colour("windowtext"));
    }
}
