//! The styles of a plain message: one that stands on the theme's ground (ARCHITECTURE §7.2). They change
//! letters, lists and the distances around text, and none of them can draw. Whatever is not on the list
//! puts the message on white paper, so nothing here has to recognise what draws.
//!
//! What mail programs write in every message without meaning anything by it (`border:none`, black text,
//! the colour of Outlook's links) is left out instead: the list needs no room for it.

use super::frame::Drawn;
use super::tables::has;
use super::value::{Style, pixels};
use super::write::write_number;

/// The smallest and the largest text, in pixels: Outlook puts 7 pt between a number and its item.
const FONT_SIZES: std::ops::RangeInclusive<f64> = 9.0..=48.0;

/// How much smaller or larger steps that are inside each other may make text: `<h6>` and `<small>` are
/// steps down, `<h1>` is one up.
const STEPS: std::ops::RangeInclusive<f64> = 0.6..=2.6;

/// How many times its text a line may be high. Lines that are lower than their text lie on each other.
const LINE_HEIGHTS: std::ops::RangeInclusive<f64> = 1.0..=3.0;

/// The largest margin, padding or indent of one element, in pixels.
const WIDEST_MARGIN: f64 = 200.0;

/// How far the first line may stand out to the left, in pixels: Outlook's lists use 0.25 to 0.5 in.
const WIDEST_HANG: f64 = 48.0;

/// Text whose three colours are no more than the first, and no further apart than the second, is black for
/// its sender: Gmail writes `#222222`, Yahoo `#26282a`.
const BLACKEST: u8 = 0x33;
const GREYEST: u8 = 0x08;

/// The colours mail programs give their links.
const LINK_COLOURS: &[&str] = &[
    "#0000cc", "#0000ee", "#0000ff", "#0066cc", "#0078d4", "#0078d7", "#0563c1", "#1155cc",
    "#467886", "#551a8b", "#800080", "#954f72", "#96607d", "blue", "purple",
];

/// Properties that are never written and say nothing about how the message looks here: how Word and other
/// engines lay out text, pages and pointers. Those starting with [`FOREIGN`] are like them.
const WITHOUT_MEANING: &[&str] = &[
    "-webkit-font-smoothing",
    "-webkit-line-break",
    "-webkit-nbsp-mode",
    "-webkit-tap-highlight-color",
    "-webkit-text-decoration",
    "-webkit-text-stroke-color",
    "-webkit-text-stroke-width",
    "behavior",
    "border-image",
    "caret-color",
    "cursor",
    "font-language-override",
    "font-optical-sizing",
    "font-size-adjust",
    "font-variant-alternates",
    "font-variant-caps",
    "font-variant-east-asian",
    "font-variant-emoji",
    "font-variant-ligatures",
    "font-variant-numeric",
    "font-variant-position",
    "font-variation-settings",
    "line-break",
    "orphans",
    "page",
    "page-break-after",
    "page-break-before",
    "page-break-inside",
    "punctuation-wrap",
    "tab-interval",
    "tab-stops",
    "text-autospace",
    "text-decoration-thickness",
    "text-justify",
    "text-underline-offset",
    "widows",
];

/// How the names of properties start that only Word or old browsers read.
const FOREIGN: &[&str] = &["mso-", "-ms-", "-moz-", "layout-grid"];

/// Whether a property that is left out could have changed the look of the message.
pub(super) fn has_meaning(name: &str) -> bool {
    !has(WITHOUT_MEANING, name) && !FOREIGN.iter().any(|start| name.starts_with(start))
}

/// Where a style stands.
#[derive(Clone, Copy, Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // Independent facts, not a state.
pub(crate) struct Place {
    /// In a style sheet: nobody works out which elements it is for, or how they stand in each other.
    pub(crate) in_sheet: bool,
    /// On an element that starts on a line of its own.
    pub(crate) block: bool,
    /// On a cell of a table, its row or the table.
    pub(crate) cell: bool,
    /// On a link or inside one.
    pub(crate) link: bool,
}

/// What becomes of the size of text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Resize {
    /// It is given, whatever the text around it has.
    To,
    /// So many times that of the text around it.
    By(f64),
}

/// A style that is on the list.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Plain {
    /// What is written of it.
    pub(crate) css: String,
    /// The sender's line at one side of the element. It is not written.
    pub(crate) line: Option<Drawn>,
    /// The style says that there is no line around the element.
    pub(crate) without_border: bool,
    pub(crate) step: Option<Resize>,
}

/// How small or large text is among the steps around it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Scale(f64);

impl Default for Scale {
    fn default() -> Self {
        Self(1.0)
    }
}

impl Scale {
    /// The scale after a step; `None` when the text gets too small or too large.
    pub(crate) fn after(self, step: Option<Resize>) -> Option<Self> {
        let scale = match step {
            None => self.0,
            Some(Resize::To) => 1.0,
            Some(Resize::By(times)) => self.0 * times,
        };
        STEPS.contains(&scale).then_some(Self(scale))
    }

    /// The scale inside an element that browsers give another size.
    pub(crate) fn inside(self, element: &str) -> Option<Self> {
        let times = match element {
            "h1" => 2.0,
            "h2" => 1.5,
            "h3" => 1.17,
            "big" => 1.2,
            "h5" | "small" | "sub" | "sup" => 0.83,
            "h6" => 0.67,
            _ => return Some(self),
        };
        self.after(Some(Resize::By(times)))
    }
}

/// What becomes of a declaration.
enum Fate {
    /// It is written, as it is or in another way.
    Keep,
    As(String),
    /// It is left out: it says what is so anyway.
    Drop,
}

impl Style {
    /// The style as a plain message has it; `None` when there is anything in it that is not on the list.
    pub(crate) fn plain(&self, place: Place) -> Option<Plain> {
        if self.has_more() {
            return None;
        }
        let mut plain = Plain::default();
        let line = self.frame().drawn();
        if line != Drawn::Nothing {
            if place.in_sheet || place.cell || line == Drawn::Box {
                return None;
            }
            plain.line = Some(line);
        }
        for (name, whole) in self.declarations() {
            if name.starts_with("border") {
                plain.without_border |= name == "border" && line == Drawn::Nothing;
                // The lines were looked at together.
                continue;
            }
            let value = super::frame::plain(whole);
            let value = match fate(name, value, place, &mut plain.step)? {
                Fate::Drop => continue,
                // The lines of quotes are ours, and nothing may weigh more than they do.
                Fate::Keep | Fate::As(_) if value.len() < whole.len() => return None,
                Fate::Keep => value.to_owned(),
                Fate::As(value) => value,
            };
            if !plain.css.is_empty() {
                plain.css.push(';');
            }
            plain.css.push_str(name);
            plain.css.push(':');
            plain.css.push_str(&value);
        }
        Some(plain)
    }
}

/// The list. `value` is as the sanitiser writes it, without `!important`.
fn fate(name: &str, value: &str, place: Place, step: &mut Option<Resize>) -> Option<Fate> {
    let keep_if = |fits: bool| fits.then_some(Fate::Keep);
    let drop_if = |fits: bool| fits.then_some(Fate::Drop);
    match name {
        "color" => drop_if(is_the_texts_own(value) || (place.link && is_a_links_own(value))),
        "background" | "background-color" | "background-image" => {
            drop_if(matches!(value, "none" | "transparent" | "initial"))
        }
        "box-shadow" | "text-shadow" | "outline" | "outline-style" => {
            drop_if(matches!(value, "none" | "initial" | "0" | "0px" | "none 0"))
        }
        "letter-spacing" | "word-spacing" => {
            drop_if(matches!(value, "normal" | "initial" | "0" | "0px" | "0pt"))
        }
        "float" => drop_if(matches!(value, "none" | "initial")),
        "display" => drop_if(
            !place.in_sheet && !place.cell && value == if place.block { "block" } else { "inline" },
        ),
        "overflow-wrap" | "word-wrap" => drop_if(matches!(value, "break-word" | "anywhere")),
        "word-break" => drop_if(matches!(value, "normal" | "initial" | "break-word")),
        "width" => drop_if(value == "auto" || (place.block && value == "100%")),
        "height" | "min-width" | "min-height" | "max-width" | "max-height" => {
            drop_if(matches!(value, "auto" | "none" | "initial"))
        }
        "table-layout" => drop_if(value == "auto"),
        "visibility" => drop_if(value == "visible"),
        "text-decoration-style" => drop_if(matches!(value, "solid" | "initial")),
        "text-decoration-color" => {
            drop_if(matches!(value, "initial" | "currentcolor") || is_the_texts_own(value))
        }
        "box-sizing"
        | "clear"
        | "text-overflow"
        | "text-size-adjust"
        | "-webkit-text-size-adjust"
        | "empty-cells" => Some(Fate::Drop),
        "direction"
        | "font-family"
        | "font-feature-settings"
        | "font-kerning"
        | "font-stretch"
        | "font-style"
        | "font-variant"
        | "font-weight"
        | "hyphens"
        | "text-align"
        | "text-transform" => Some(Fate::Keep),
        "font-size" => {
            *step = Some(font_size(value, place)?);
            Some(Fate::Keep)
        }
        "font" => {
            *step = Some(font(value)?);
            Some(Fate::Keep)
        }
        "line-height" => line_height(value),
        "list-style" | "list-style-type" | "list-style-position" => keep_if(
            value
                .bytes()
                .all(|b| b.is_ascii_lowercase() || matches!(b, b'-' | b' ')),
        ),
        "margin" | "margin-bottom" | "margin-left" | "margin-right" | "margin-top" | "padding"
        | "padding-bottom" | "padding-left" | "padding-right" | "padding-top" => {
            keep_if(value.split(' ').all(|part| {
                matches!(part, "auto" | "initial")
                    || length(part).is_some_and(|length| (0.0..=WIDEST_MARGIN).contains(&length))
            }))
        }
        "text-decoration" | "text-decoration-line" => text_lines(value),
        "text-indent" => keep_if(
            value == "initial"
                || length(value)
                    .is_some_and(|length| (-WIDEST_HANG..=WIDEST_MARGIN).contains(&length)),
        ),
        "vertical-align" => keep_if(
            value == "baseline" || (place.cell && matches!(value, "top" | "middle" | "bottom")),
        ),
        "white-space" => keep_if(matches!(
            value,
            "normal" | "initial" | "pre-wrap" | "pre-line" | "break-spaces"
        )),
        _ => None,
    }
}

/// Whether a colour is the one text has on its sender's screen when nobody chose one.
pub(crate) fn is_the_texts_own(value: &str) -> bool {
    matches!(
        value,
        "windowtext" | "initial" | "inherit" | "unset" | "currentcolor" | "black"
    ) || rgb(value).is_some_and(|parts| {
        let (least, most) = parts.iter().fold((u8::MAX, 0), |(least, most), part| {
            (least.min(*part), most.max(*part))
        });
        most <= BLACKEST && most - least <= GREYEST
    })
}

/// Whether a link, or text in one, has a colour that mail programs give theirs.
pub(crate) fn is_a_links_own(value: &str) -> bool {
    LINK_COLOURS.contains(&value) || {
        let mut hash = String::from("#");
        rgb(value).is_some_and(|parts| {
            use std::fmt::Write as _;
            for part in parts {
                // Writing into a `String` cannot fail.
                let _ = write!(hash, "{part:02x}");
            }
            LINK_COLOURS.contains(&&*hash)
        })
    }
}

/// `#rgb`, `#rrggbb` and `rgb(r, g, b)`.
pub(super) fn rgb(value: &str) -> Option<[u8; 3]> {
    if let Some(digits) = value.strip_prefix('#').filter(|digits| digits.is_ascii()) {
        let digit = |at: usize, len| u8::from_str_radix(&digits[at..at + len], 16).ok();
        return match digits.len() {
            3 => Some([digit(0, 1)? * 17, digit(1, 1)? * 17, digit(2, 1)? * 17]),
            6 => Some([digit(0, 2)?, digit(2, 2)?, digit(4, 2)?]),
            _ => None,
        };
    }
    let mut parts = value.strip_prefix("rgb(")?.strip_suffix(')')?.split(", ");
    let mut part = || parts.next()?.parse().ok();
    let colour = [part()?, part()?, part()?];
    // A fourth would say how much it covers.
    parts.next().is_none().then_some(colour)
}

/// A number and its unit.
fn number(value: &str) -> Option<(f64, &str)> {
    let unit = value.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-'));
    Some((value[..value.len() - unit.len()].parse().ok()?, unit))
}

/// A length in pixels.
pub(super) fn length(value: &str) -> Option<f64> {
    number(value).and_then(|(value, unit)| pixels(value, unit))
}

fn font_size(value: &str, place: Place) -> Option<Resize> {
    let relative = match (number(value), value) {
        (_, "inherit") => return Some(Resize::By(1.0)),
        (
            _,
            "xx-small" | "x-small" | "small" | "medium" | "large" | "x-large" | "xx-large"
            | "xxx-large" | "initial",
        ) => return Some(Resize::To),
        (_, "smaller") => 0.83,
        (_, "larger") => 1.2,
        (Some((times, "em")), _) => times,
        (Some((percent, "%")), _) => percent / 100.0,
        (Some((size, unit)), _) => {
            return pixels(size, unit)
                .filter(|size| FONT_SIZES.contains(size))
                .map(|_| Resize::To);
        }
        (None, _) => return None,
    };
    // A rule may be for an element and for those inside it.
    (!place.in_sheet || (relative - 1.0).abs() < f64::EPSILON).then_some(Resize::By(relative))
}

/// The size in a `font`: words, a length, and the fonts. Line heights are not read here.
fn font(value: &str) -> Option<Resize> {
    let mut words = value.split(' ');
    let size = words.find(|word| {
        // A weight is a number too.
        number(word).map_or_else(
            || word.ends_with("small") || word.ends_with("large") || *word == "medium",
            |(value, unit)| !unit.is_empty() || value == 0.0,
        )
    })?;
    let has_height = words.next().is_some_and(|word| word == "/");
    if has_height || value.contains('(') {
        return None;
    }
    font_size(
        size,
        Place {
            in_sheet: true,
            ..Place::default()
        },
    )
}

/// Line heights as so many times the text, which stay right for text of another size inside. Outlook
/// writes them as percentages.
fn line_height(value: &str) -> Option<Fate> {
    if matches!(value, "normal" | "initial") {
        return Some(Fate::Keep);
    }
    let (height, unit) = number(value)?;
    let times = match unit {
        "" | "em" => height,
        "%" => height / 100.0,
        _ => return None,
    };
    LINE_HEIGHTS.contains(&times).then(|| {
        let mut out = String::new();
        write_number(times, 4, &mut out);
        Fate::As(out)
    })
}

/// The lines under and through text, in its own colour.
fn text_lines(value: &str) -> Option<Fate> {
    let mut lines = Vec::new();
    for word in value.split(' ') {
        match word {
            "none" | "underline" | "line-through" => lines.push(word),
            "solid" | "initial" | "currentcolor" | "auto" => {}
            _ => return None,
        }
    }
    Some(if lines.is_empty() {
        Fate::As("none".to_owned())
    } else {
        Fate::As(lines.join(" "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::found::Found;

    const INLINE: Place = Place {
        in_sheet: false,
        block: false,
        cell: false,
        link: false,
    };
    const SHEET: Place = Place {
        in_sheet: true,
        ..INLINE
    };

    fn read(css: &str, place: Place) -> Option<Plain> {
        Style::of_attribute(css, &mut Found::default()).plain(place)
    }

    #[track_caller]
    fn written(css: &str, place: Place) -> String {
        let plain = read(css, place).unwrap_or_else(|| panic!("not plain: {css}"));
        let again = read(&plain.css, place).map(|plain| plain.css);
        assert_eq!(again.as_ref(), Some(&plain.css), "{css}");
        plain.css
    }

    #[test]
    fn the_tables_can_be_searched() {
        assert!(WITHOUT_MEANING.is_sorted());
        for colour in LINK_COLOURS {
            let is_name = matches!(*colour, "blue" | "purple");
            assert!(
                is_name || (rgb(colour).is_some() && colour.len() == 7),
                "{colour}"
            );
        }
    }

    #[test]
    fn what_only_changes_letters_and_distances_stays() {
        for css in [
            "font-weight:bold;font-style:italic",
            "font-family:\"Aptos\", sans-serif;font-size:11pt",
            "font:7pt \"Times New Roman\"",
            "font:bold 12px Helvetica",
            "margin:0in",
            "margin:0px 0px 0px 0.8ex",
            "margin-left:0.5in;text-indent:-0.25in",
            "line-height:normal",
            "text-align:center;text-transform:uppercase",
            "white-space:pre-wrap",
            "list-style-type:lower-roman",
            "text-decoration:none",
            "text-decoration:underline line-through",
        ] {
            assert_eq!(written(css, INLINE), css);
            assert_eq!(written(css, SHEET), css);
        }
        assert_eq!(written("line-height:107%", INLINE), "line-height:1.07");
        assert_eq!(written("line-height:1.5em", INLINE), "line-height:1.5");
        assert_eq!(
            written("text-decoration:underline solid initial", INLINE),
            "text-decoration:underline"
        );
    }

    #[test]
    fn what_mail_programs_always_write_is_left_out() {
        // Chrome gives this to whatever is copied from a page.
        let copied = "color:rgb(34, 34, 34);font-variant-caps:normal;letter-spacing:normal;orphans:2;\
             widows:2;word-spacing:0px;-webkit-text-stroke-width:0px;display:inline !important;\
             float:none;text-decoration-style:initial;text-decoration-color:initial";
        assert_eq!(written(copied, INLINE), "");
        for css in [
            "color:black",
            "color:#000",
            "color:#26282a",
            "color:windowtext",
            "mso-list:l0 level1 lfo1",
            "border:none",
            "border:none;border-image:initial",
            "border:0;border-radius:4px;border-collapse:collapse",
            "background:transparent",
            "box-sizing:border-box;width:auto;max-width:none",
            "word-wrap:break-word;-webkit-nbsp-mode:space;line-break:after-white-space",
            "outline:none",
        ] {
            assert_eq!(written(css, INLINE), "", "{css}");
        }
        let link = Place {
            link: true,
            ..INLINE
        };
        for colour in ["blue", "#0563C1", "rgb(17, 85, 204)", "#467886"] {
            assert_eq!(written(&format!("color:{colour}"), link), "");
            assert_eq!(read(&format!("color:{colour}"), INLINE), None);
        }
        let block = Place {
            block: true,
            ..INLINE
        };
        assert_eq!(written("display:block;width:100%", block), "");
        let cell = Place {
            cell: true,
            ..INLINE
        };
        assert_eq!(written("vertical-align:top", cell), "vertical-align:top");
    }

    #[test]
    fn everything_else_is_not_plain() {
        for css in [
            "color:red",
            "color:#343434",
            "color:rgba(0, 0, 0, 0.5)",
            "color:rgb(0 0 0 / 50%)",
            "color:#223",
            "background:white",
            "background-image:url(cid:a)",
            "background:linear-gradient(red, blue)",
            "box-shadow:0 0 0 1px",
            "text-shadow:1px 1px",
            "outline:1px solid",
            "overflow:hidden",
            "overflow-wrap:normal",
            "word-break:keep-all",
            "white-space:nowrap",
            "white-space:pre",
            "width:0",
            "width:600px",
            "height:20px",
            "min-width:9px",
            "max-width:600px",
            "float:left",
            "display:none",
            "display:inline-block",
            "display:flex",
            "visibility:hidden",
            "letter-spacing:-1px",
            "word-spacing:9px",
            "line-height:0",
            "line-height:.9",
            "line-height:10px",
            "line-height:9",
            "font-size:0",
            "font-size:5px",
            "font-size:99px",
            "font-size:calc(1px * 12)",
            "font:12px/0 a",
            "font:3px a",
            "font:caption",
            "margin-left:201px",
            "margin:5%",
            "margin:-1px",
            "padding:calc(1px)",
            "text-indent:-49px",
            "text-decoration:overline",
            "text-decoration:underline red",
            "text-decoration:underline wavy",
            "text-decoration-color:red",
            "vertical-align:9px",
            "vertical-align:top",
            "list-style-image:url(cid:a)",
            "list-style:url(cid:a)",
            "font-weight:bold !important",
            // Left out, but with a meaning.
            "position:absolute",
            "transform:scale(9)",
            "zoom:2",
            "opacity:.5",
            "unknown:1",
            "width:foo()",
        ] {
            assert_eq!(read(css, INLINE), None, "{css}");
            assert_eq!(read(css, SHEET), None, "{css}");
        }
        for css in [
            "font-size:.9em",
            "font-size:smaller",
            "border-left:1px solid",
            "display:block",
        ] {
            assert_eq!(read(css, SHEET), None, "{css}");
        }
        let cell = Place {
            cell: true,
            ..INLINE
        };
        assert_eq!(read("border-left:1px solid", cell), None);
        assert_eq!(read("border:1px solid", INLINE), None);
    }

    #[test]
    fn a_line_at_one_side_is_told_and_not_written() {
        let line = |css| read(css, INLINE).map(|plain| (plain.css, plain.line));
        assert_eq!(
            line("border:none;border-left:solid blue 1.5pt;padding:0in 0in 0in 4.0pt"),
            Some(("padding:0in 0in 0in 4pt".to_owned(), Some(Drawn::Left)))
        );
        // As Outlook on the web writes it.
        assert_eq!(
            line(
                "border-width:1pt medium medium;border-style:solid none none;\
                 border-color:rgb(225, 225, 225) currentcolor currentcolor"
            ),
            Some((String::new(), Some(Drawn::Top)))
        );
        assert!(read("border:none", INLINE).is_some_and(|plain| plain.without_border));
        assert!(read("margin:0", INLINE).is_some_and(|plain| !plain.without_border));
    }

    #[test]
    fn sizes_inside_each_other_stay_in_bounds() {
        let step = |css: &str| read(css, INLINE).and_then(|plain| plain.step);
        assert_eq!(step("font-size:12px"), Some(Resize::To));
        assert_eq!(step("font-size:small"), Some(Resize::To));
        assert_eq!(step("font:12px a"), Some(Resize::To));
        assert_eq!(step("font-size:50%"), Some(Resize::By(0.5)));
        assert_eq!(step("font-size:inherit"), Some(Resize::By(1.0)));
        assert_eq!(step("color:black"), None);

        let start = Scale::default();
        for element in ["h1", "h6", "small", "p", "big"] {
            assert!(start.inside(element).is_some(), "{element}");
        }
        assert_eq!(
            start.inside("h1").and_then(|scale| scale.inside("h1")),
            None
        );
        assert_eq!(
            start.inside("h6").and_then(|scale| scale.inside("small")),
            None
        );
        assert_eq!(start.after(Some(Resize::By(0.5))), None);
        let small = start.inside("h6");
        assert_eq!(
            small.and_then(|scale| scale.after(Some(Resize::To))),
            Some(start)
        );
        assert_eq!(small.and_then(|scale| scale.after(None)), small);
    }
}
