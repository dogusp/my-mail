//! The lines a style draws around an element: what tells a message that draws boxes of its own from one
//! that only has quotes and a line above them (ARCHITECTURE §7.2). In doubt a line is there.

use super::tables::{COLOUR_FUNCTIONS, NAMED_COLOURS, has};
use super::value::pixels;

/// A line thicker than this, in pixels, is an area.
pub(crate) const THICKEST_LINE: f64 = 4.0;

const TOP: usize = 0;
const RIGHT: usize = 1;
const BOTTOM: usize = 2;
const LEFT: usize = 3;

/// What `medium` is, and a border that says nothing.
const MEDIUM: f64 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Side {
    styled: bool,
    width: f64,
}

/// See the [module documentation](self).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    sides: [Side; 4],
    /// An outline, a shadow, a line above text: more than a border.
    more: bool,
}

/// What of a frame is seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Drawn {
    Nothing,
    Top,
    Bottom,
    Left,
    Right,
    /// Several sides, an area, or what no quote and no separator has.
    Box,
}

/// The words of a value, with what they are for a border.
enum Word {
    Styled,
    /// `none` and `hidden`.
    Unstyled,
    Width(f64),
    Colour,
    Other,
}

impl Frame {
    /// Of declarations, by name and value as they are written, in their order.
    pub(super) fn of<'a>(declarations: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> Self {
        let borders = declarations
            .clone()
            .filter(|(name, _)| name.starts_with("border"));
        // Which of them wins is then not told by their order.
        let only_adds = borders
            .clone()
            .any(|(_, value)| value.ends_with("!important"));
        let mut frame = Self {
            sides: [Side {
                styled: false,
                width: MEDIUM,
            }; 4],
            more: false,
        };
        for (name, value) in borders {
            frame.border(name, value, only_adds);
        }
        frame.more = declarations.into_iter().any(|(name, value)| match name {
            "box-shadow" | "text-shadow" => plain(value) != "none",
            "outline" | "outline-style" => {
                value.contains("auto") || words(value).any(|word| matches!(word, Word::Styled))
            }
            "text-decoration" | "text-decoration-line" => value.contains("overline"),
            _ => false,
        });
        frame
    }

    fn border(&mut self, name: &str, value: &str, only_adds: bool) {
        let sides: &[usize] = match name {
            "border" | "border-style" | "border-width" => &[TOP, RIGHT, BOTTOM, LEFT],
            _ if name.starts_with("border-top") => &[TOP],
            _ if name.starts_with("border-right") => &[RIGHT],
            _ if name.starts_with("border-bottom") => &[BOTTOM],
            _ if name.starts_with("border-left") => &[LEFT],
            _ => return,
        };
        let read: Vec<Word> = words(value).collect();
        if name.ends_with("-style") || name.ends_with("-width") {
            // One value for each side, as CSS deals them out; what is no such list changes nothing it
            // could take away.
            let fits = (1..=4).contains(&read.len())
                && read.iter().all(|word| match word {
                    Word::Styled | Word::Unstyled => name.ends_with("-style"),
                    Word::Width(_) => name.ends_with("-width"),
                    Word::Colour | Word::Other => false,
                });
            for &side in sides {
                let place = match (read.len(), side) {
                    (4, side) => side,
                    (2 | 3, LEFT | RIGHT) => 1,
                    (3, BOTTOM) => 2,
                    _ => 0,
                };
                let edge = &mut self.sides[side];
                match read.get(place) {
                    Some(Word::Styled) => edge.styled = true,
                    Some(Word::Unstyled) if fits && !only_adds => edge.styled = false,
                    Some(Word::Width(width)) if fits && !only_adds => edge.width = *width,
                    Some(Word::Width(width)) => edge.width = edge.width.max(*width),
                    Some(Word::Other) => {
                        *edge = Side {
                            styled: edge.styled,
                            width: f64::MAX,
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
        if name.ends_with("-color") || name.ends_with("-radius") {
            return;
        }
        let styled = read.iter().any(|word| matches!(word, Word::Styled));
        let width = read.iter().find_map(|word| match word {
            Word::Width(width) => Some(*width),
            Word::Other => Some(f64::MAX),
            _ => None,
        });
        // Only what certainly takes a border away does: a browser passes over what it cannot read.
        let clears = match &*read {
            [Word::Unstyled] => true,
            [Word::Width(width)] => *width == 0.0,
            [Word::Unstyled, Word::Width(width)] | [Word::Width(width), Word::Unstyled] => {
                *width == 0.0
            }
            _ => false,
        };
        for &side in sides {
            let edge = &mut self.sides[side];
            if styled && width != Some(0.0) {
                let width = width.unwrap_or(MEDIUM);
                *edge = Side {
                    styled: true,
                    width: if only_adds {
                        width.max(edge.width)
                    } else {
                        width
                    },
                };
            } else if clears && !only_adds {
                *edge = Side {
                    styled: false,
                    width: MEDIUM,
                };
            }
        }
    }

    /// Whether it is more than thin lines.
    pub(crate) fn is_thick(&self) -> bool {
        let thick = |side: &Side| side.styled && side.width > THICKEST_LINE;
        self.more || self.sides.iter().any(thick)
    }

    /// How wide the widest of its lines is, in pixels.
    pub(crate) fn width(&self) -> f64 {
        let widths = self.sides.iter().filter(|side| side.styled);
        widths.map(|side| side.width).fold(0.0, f64::max)
    }

    pub(crate) fn drawn(&self) -> Drawn {
        let seen = |side: &Side| side.styled && side.width > 0.0;
        if self.is_thick() {
            return Drawn::Box;
        }
        match self.sides.each_ref().map(seen) {
            [false, false, false, false] => Drawn::Nothing,
            [true, false, false, false] => Drawn::Top,
            [false, true, false, false] => Drawn::Right,
            [false, false, true, false] => Drawn::Bottom,
            [false, false, false, true] => Drawn::Left,
            _ => Drawn::Box,
        }
    }
}

/// A value without its `!important`.
pub(super) fn plain(value: &str) -> &str {
    value.strip_suffix("!important").unwrap_or(value).trim_end()
}

/// Whether a value gives a colour that is not the text's own.
pub(super) fn is_a_colour(value: &str) -> bool {
    value.starts_with('#')
        || value.split([' ', '(']).any(|word| {
            word.starts_with('#') || has(COLOUR_FUNCTIONS, word) || has(NAMED_COLOURS, word)
        })
}

fn words(value: &str) -> impl Iterator<Item = Word> {
    let mut rest = plain(value);
    std::iter::from_fn(move || {
        rest = rest.trim_start();
        if rest.is_empty() {
            return None;
        }
        let end = rest.find([' ', '(']).unwrap_or(rest.len());
        let word = &rest[..end];
        rest = &rest[end..];
        if rest.starts_with('(') {
            rest = &rest[closing(rest)..];
            return Some(if has(COLOUR_FUNCTIONS, word) {
                Word::Colour
            } else {
                // A computed width: it could be anything.
                Word::Other
            });
        }
        Some(match word {
            "dashed" | "dotted" | "double" | "groove" | "inset" | "outset" | "ridge" | "solid"
            // What is around it may have one.
            | "inherit" => Word::Styled,
            "none" | "hidden" => Word::Unstyled,
            "thin" => Word::Width(1.0),
            "medium" => Word::Width(MEDIUM),
            "thick" => Word::Width(5.0),
            _ if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') => {
                let unit = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
                let number = word[..word.len() - unit.len()].parse().ok();
                Word::Width(number.and_then(|number| pixels(number, unit)).unwrap_or(f64::MAX))
            }
            _ => Word::Colour,
        })
    })
}

/// Where what is behind the parentheses `text` starts with begins.
fn closing(text: &str) -> usize {
    let mut open = 0_usize;
    for (at, c) in text.char_indices() {
        match c {
            '(' => open += 1,
            ')' if open == 1 => return at + 1,
            ')' => open -= 1,
            _ => {}
        }
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::Style;
    use crate::found::Found;

    #[track_caller]
    fn check(expected: Drawn, styles: &[&str]) {
        for css in styles {
            let style = Style::of_attribute(css, &mut Found::default());
            assert_eq!(style.frame().drawn(), expected, "{css}");
        }
    }

    #[test]
    fn what_is_drawn_around_an_element() {
        check(
            Drawn::Nothing,
            &[
                "",
                "color:red",
                "border:none",
                "border:0",
                "border:0 none",
                "border:none windowtext 1pt",
                "border:0 solid",
                "border-width:1px",
                "border-width:0;border-style:solid",
                "border-color:red;border-radius:8px;border-collapse:collapse",
                "border:1px solid;border:none",
                "border-style:solid;border-style:none",
                "outline:none;box-shadow:none;text-decoration:underline",
            ],
        );
        check(
            Drawn::Left,
            &[
                "border-left:1px solid rgb(204, 204, 204)",
                "border:none;border-left:solid blue 1.5pt;padding:0in 0in 0in 4.0pt",
                "border-left-style:solid",
                "border:1px solid;border-width:0 0 0 1px",
                "border-style:none none none dotted",
            ],
        );
        check(
            Drawn::Top,
            &["border:none;border-top:solid #E1E1E1 1.0pt;padding:3.0pt 0in 0in 0in"],
        );
        check(Drawn::Bottom, &["border-bottom:thin solid"]);
        check(Drawn::Right, &["border-right:1px solid"]);
        check(
            Drawn::Box,
            &[
                "border:1px solid",
                "border:solid",
                "border-style:solid none",
                "border-style:none solid none",
                "border-top:1px solid;border-bottom:1px solid",
                "border-left:40px solid",
                "border-left:thick solid",
                "border-left:calc(1px * 40) solid",
                "border-left:99vw solid",
                "border-left-width:calc(40px);border-left-style:solid",
                "border-left:1px solid;border-left-width:40px",
                "box-shadow:0 0 0 1px",
                "outline:1px solid",
                "outline-style:auto",
                "text-decoration:underline overline",
                "border:inherit",
                // What a browser passes over, or what does not win, takes nothing away.
                "border:1px solid;border:none none",
                "border:1px solid;border:0 bogus",
                "border:1px solid !important;border:none",
                "border:1px solid;border-width:0 bogus",
                "border-style:solid !important;border-width:0",
            ],
        );
    }
}
