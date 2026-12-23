//! Styles that lay text or boxes over each other, or push much text into little room. A message that does
//! that can put a picture of a bar together from what is harmless alone (ARCHITECTURE §7.2). What is not
//! understood counts as such a style.

use super::frame::{is_a_colour, plain};
use super::value::pixels;

/// Lines at least this high, in pixels, do not lie on each other in text of an ordinary size.
const LOWEST_LINE: f64 = 10.0;

/// Text at least this large, in pixels, takes the room that text is expected to.
const SMALL_TEXT: f64 = 9.0;

/// How a style changes where text goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Flow {
    /// Something in it may lie over something else, or is coloured as no text is.
    pub(crate) overlays: bool,
    /// It has a height of its own, so what is in it may lie over what follows.
    pub(crate) fixed_height: bool,
    /// Its text takes less room than its length says.
    pub(crate) dense: bool,
}

impl Flow {
    /// Of declarations, by name and value as they are written.
    pub(super) fn of<'a>(declarations: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        let mut flow = Self::default();
        for (name, value) in declarations {
            let value = plain(value);
            match name {
                "height" | "max-height" => {
                    flow.fixed_height |= !(is_wide_keyword(value)
                        || matches!(value, "auto" | "none")
                        || matches!(number(value), Some((share, "%")) if share >= 100.0));
                }
                "line-height" => flow.overlays |= is_tight(value),
                "letter-spacing" | "word-spacing" if value.starts_with('-') => {
                    let pull = number(&value[1..]).and_then(|(by, unit)| pixels(by, unit));
                    flow.overlays |= pull.is_none_or(|pull| pull >= 1.0);
                    flow.dense = true;
                }
                "text-decoration" | "text-decoration-color" => {
                    flow.overlays |= is_a_colour(value);
                }
                "white-space" => flow.dense |= value.starts_with("nowrap") || value == "pre",
                "font-size" => flow.dense |= is_small(value),
                "font" => {
                    let mut words = value.split(' ');
                    let size = words.find(|word| {
                        number(word).is_some_and(|(value, unit)| !unit.is_empty() || value == 0.0)
                            || matches!(*word, "smaller" | "x-small" | "xx-small")
                            || word.contains('(')
                    });
                    flow.dense |= size.is_some_and(is_small);
                    if let Some((_, after)) = value.split_once("/ ") {
                        flow.overlays |= is_tight(after.split(' ').next().unwrap_or(""));
                    }
                }
                _ => {}
            }
        }
        flow
    }
}

fn is_wide_keyword(value: &str) -> bool {
    matches!(
        value,
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    )
}

/// A number and its unit.
fn number(value: &str) -> Option<(f64, &str)> {
    let unit = value.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    Some((value[..value.len() - unit.len()].parse().ok()?, unit))
}

/// Whether lines of this height may lie on each other.
fn is_tight(value: &str) -> bool {
    if value == "normal" || is_wide_keyword(value) {
        return false;
    }
    !matches!(number(value), Some((height, unit)) if match unit {
        "" | "em" => height >= 1.0,
        "%" => height >= 100.0,
        _ => pixels(height, unit).is_some_and(|height| height >= LOWEST_LINE),
    })
}

fn is_small(value: &str) -> bool {
    match number(value) {
        Some((size, "em")) => size < 1.0,
        Some((size, "%")) => size < 100.0,
        Some((size, unit)) => pixels(size, unit).is_none_or(|size| size < SMALL_TEXT),
        None => matches!(value, "smaller" | "x-small" | "xx-small") || value.contains('('),
    }
}

#[cfg(test)]
mod tests {
    use crate::css::Style;
    use crate::found::Found;

    #[test]
    fn what_lays_text_over_text_is_told() {
        let flow = |css: &str| Style::of_attribute(css, &mut Found::default()).flow();
        for css in [
            "line-height:0",
            "line-height:.9",
            "line-height:99%",
            "line-height:1px",
            "line-height:.5em",
            "line-height:calc(1px)",
            "line-height:0 !important",
            "font:12px/0 a",
            "letter-spacing:-2px",
            "word-spacing:-.2em",
            "text-decoration:underline #d6dce4",
            "text-decoration-color:rgb(1,2,3)",
        ] {
            assert!(flow(css).overlays, "{css}");
        }
        for css in [
            "height:1px",
            "max-height:0",
            "height:50%",
            "height:calc(1px)",
        ] {
            assert!(flow(css).fixed_height, "{css}");
        }
        for css in [
            "white-space:nowrap",
            "white-space:pre",
            "font-size:4px",
            "font-size:.5em",
            "font-size:70%",
            "font-size:smaller",
            "font:bold 5px a",
            "letter-spacing:-.1pt",
        ] {
            assert!(flow(css).dense, "{css}");
        }
        for css in [
            "",
            "line-height:normal",
            "line-height:1",
            "line-height:115%",
            "line-height:12.0pt",
            "line-height:inherit",
            "font:700 12px/1.5 a",
            "font:12px a",
            "font-size:small",
            "font-size:11.0pt",
            "font-size:1em",
            "height:auto",
            "height:100%",
            "max-height:none",
            "min-height:9px",
            "white-space:pre-wrap",
            "text-decoration:underline",
            "text-decoration-color:currentcolor",
            "text-decoration-color:inherit",
            "text-indent:-.25in",
            "letter-spacing:1px",
        ] {
            assert_eq!(flow(css), super::Flow::default(), "{css}");
        }
    }
}
