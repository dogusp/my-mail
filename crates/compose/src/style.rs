//! What a `style` attribute and the old presentational attributes say about text, as far as mail
//! being written needs it.

use std::borrow::Cow;
use std::rc::Rc;

/// An opaque colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rgb(pub(crate) u8, pub(crate) u8, pub(crate) u8);

/// What a message is written on, and with: a colour that says no more than that is left out, so
/// that a reader in dark mode gets their own colours.
const PAPER: Rgb = Rgb(255, 255, 255);
const INK: Rgb = Rgb(0, 0, 0);

/// The size of a message's text, in tenths of a point (`body::FONT`).
const TEXT_SIZE: u16 = 110;

impl Rgb {
    /// Whether text in this colour can hardly be read on white: over half of white's luminance
    /// (WCAG 2), a contrast of less than 2.
    pub(crate) fn is_light(self) -> bool {
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.0) + 0.7152 * linear(self.1) + 0.0722 * linear(self.2) > 0.475
    }
}

impl std::fmt::Display for Rgb {
    /// `#rrggbb`.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

/// A raised or lowered text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Script {
    Sub,
    Super,
}

/// How a run of text looks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // Independent facts, not a state.
pub(crate) struct Style {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    pub(crate) mono: bool,
    pub(crate) script: Option<Script>,
    /// In tenths of a point.
    pub(crate) size: Option<u16>,
    pub(crate) colour: Option<Rgb>,
    pub(crate) background: Option<Rgb>,
    pub(crate) link: Option<Rc<str>>,
}

impl Style {
    /// The style as it is kept. The size every message has and colours that are only ink on paper
    /// go, and so do the colour and
    /// the line of a link, which the editor writes into every link and which belong to the
    /// reader's mail program.
    pub(crate) fn settled(mut self) -> Self {
        if self.size == Some(TEXT_SIZE) {
            self.size = None;
        }
        if self.background == Some(PAPER) {
            self.background = None;
        }
        if self.link.is_some() {
            self.underline = false;
            self.colour = None;
        }
        if self.background.is_none() && self.colour == Some(INK) {
            self.colour = None;
        }
        self
    }

    /// Reduces it to what pasting keeps (DESIGN §3.2): no sizes and no colours.
    pub(crate) fn reduced(mut self) -> Self {
        self.colour = None;
        self.background = None;
        self.size = None;
        self
    }

    /// Applies the declarations of a `style` attribute.
    pub(crate) fn apply(&mut self, declarations: &Declarations<'_>) {
        for (name, value, _) in declarations.iter() {
            match name {
                "font-weight" => self.bold = is_bold(value),
                "font-style" => self.italic = matches!(value, "italic" | "oblique"),
                "font-family" => self.mono = is_mono(value),
                "font-size" => self.size = size(value).or(self.size),
                // The reader's own, as Outlook writes it.
                "color" if matches!(value, "windowtext" | "canvastext" | "initial") => {
                    self.colour = None;
                }
                "color" => self.colour = colour(value).or(self.colour),
                "background-color" | "background" => {
                    if let Some(colour) = first_colour(value) {
                        self.background = Some(colour);
                    }
                }
                "text-decoration" | "text-decoration-line" => {
                    if value.contains("none") {
                        (self.underline, self.strike) = (false, false);
                    }
                    self.underline |= value.contains("underline");
                    self.strike |= value.contains("line-through");
                }
                "vertical-align" => match value {
                    "sub" => self.script = Some(Script::Sub),
                    "super" => self.script = Some(Script::Super),
                    "baseline" => self.script = None,
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

fn is_bold(value: &str) -> bool {
    match value {
        "bold" | "bolder" => true,
        value => value.parse::<f32>().is_ok_and(|weight| weight >= 600.0),
    }
}

fn is_mono(value: &str) -> bool {
    ["mono", "courier", "consolas", "menlo"]
        .iter()
        .any(|name| value.contains(name))
}

/// Declarations, the strongest last: names and values in lower case, trimmed.
#[derive(Debug, Default)]
pub(crate) struct Declarations<'a>(Vec<Declared<'a>>);

#[derive(Debug)]
struct Declared<'a> {
    name: Cow<'a, str>,
    value: Cow<'a, str>,
    is_important: bool,
}

impl<'a> Declarations<'a> {
    /// Reads a `style` attribute or the block of a rule. A `revert` of what hides an element takes back what is weaker in
    /// the same block and is left out itself: what is said elsewhere counts then.
    pub(crate) fn parse(style: &'a str) -> Self {
        // Nothing that is read here depends on case.
        let lower = |text: &'a str| {
            if text.bytes().any(|b| b.is_ascii_uppercase()) {
                Cow::Owned(text.to_ascii_lowercase())
            } else {
                Cow::Borrowed(text)
            }
        };
        let declarations = split_outside_strings(style, ';')
            .filter_map(|declaration| declaration.split_once(':'))
            .map(|(name, value)| {
                let value = value.trim();
                // The sanitiser writes it like this.
                let plain = value.strip_suffix("!important");
                Declared {
                    name: lower(name.trim()),
                    value: lower(plain.unwrap_or(value).trim_end()),
                    is_important: plain.is_some(),
                }
            })
            .collect();
        let mut block = Self(declarations).sorted();
        for name in ["display", "visibility"] {
            let own = |declared: &Declared<'_>| declared.name == name;
            let reverts = |declared: &Declared<'_>| {
                own(declared) && matches!(&*declared.value, "revert" | "revert-layer")
            };
            if let Some(last) = block.0.iter().rposition(reverts) {
                let mut at = 0..;
                block
                    .0
                    .retain(|declared| at.next().is_some_and(|at| at > last) || !own(declared));
            }
        }
        block
    }

    /// These with one that is stronger than all of them.
    pub(crate) fn under(mut self, name: &'static str, value: &'static str) -> Self {
        self.0.push(Declared {
            name: name.into(),
            value: value.into(),
            is_important: true,
        });
        self
    }

    /// These over weaker ones from a style sheet (name, value, whether it is important), which
    /// count only where these say nothing, or when they are important and these are not.
    pub(crate) fn over(self, weaker: impl Iterator<Item = (&'a str, &'a str, bool)>) -> Self {
        let weaker = weaker.map(|(name, value, is_important)| Declared {
            name: name.into(),
            value: value.into(),
            is_important,
        });
        Self(weaker.chain(self.0).collect()).sorted()
    }

    /// Puts the important ones last; otherwise the order stays.
    fn sorted(mut self) -> Self {
        if self.0.iter().any(|declared| declared.is_important) {
            self.0.sort_by_key(|declared| declared.is_important);
        }
        self
    }

    /// Every declaration: name, value, whether it is important.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &str, bool)> {
        let declared = self.0.iter();
        declared.map(|own| (&*own.name, &*own.value, own.is_important))
    }

    /// The value that counts for `name`.
    pub(crate) fn get(&self, name: &str) -> Option<&str> {
        let own = self.0.iter().rev().find(|own| own.name == name)?;
        Some(&own.value)
    }

    /// One side of the margin, in pixels.
    pub(crate) fn margin(&self, side: Side) -> Option<f32> {
        let mut margin = None;
        for (name, value, _) in self.iter() {
            if name == "margin" {
                let parts = value.split_ascii_whitespace().collect::<Vec<_>>();
                let index = match (side, parts.len()) {
                    (_, 1) | (Side::Top, _) | (Side::Bottom, 2) => 0,
                    (Side::Right | Side::Left, 2 | 3) | (Side::Right, _) => 1,
                    (Side::Bottom, _) => 2,
                    (Side::Left, _) => 3,
                };
                margin = parts.get(index).and_then(|part| pixels(part));
            } else if name == side.property() {
                margin = pixels(value);
            }
        }
        margin
    }

    /// Whether what it belongs to is not shown.
    pub(crate) fn is_hidden(&self) -> bool {
        self.get("display") == Some("none")
    }

    /// Whether text and pictures in it are not seen, though they have their room; `None` when it is as around it.
    pub(crate) fn is_unseen(&self) -> Option<bool> {
        let value = self.get("visibility")?;
        (!matches!(value, "inherit" | "unset")).then_some(matches!(value, "hidden" | "collapse"))
    }

    /// Whether line breaks and spaces in the source are shown.
    pub(crate) fn keeps_spaces(&self) -> Option<bool> {
        self.get("white-space")
            .map(|value| matches!(value, "pre" | "pre-wrap" | "break-spaces"))
    }

    /// Whether it draws a line around something.
    pub(crate) fn has_border(&self) -> bool {
        self.iter().any(|(name, value, _)| {
            matches!(
                name,
                "border" | "border-top" | "border-bottom" | "border-style"
            ) && ["solid", "double", "dashed", "dotted"]
                .iter()
                .any(|line| value.contains(line))
        })
    }
}

/// A side of a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    const fn property(self) -> &'static str {
        match self {
            Self::Top => "margin-top",
            Self::Right => "margin-right",
            Self::Bottom => "margin-bottom",
            Self::Left => "margin-left",
        }
    }
}

/// The parts of `css` between separators that are not inside a string or parentheses.
pub(crate) fn split_outside_strings(css: &str, separator: char) -> impl Iterator<Item = &str> {
    let mut rest = Some(css);
    std::iter::from_fn(move || {
        let text = rest?;
        let mut quote = None;
        let mut nesting = 0_usize;
        let mut escaped = false;
        for (index, c) in text.char_indices() {
            if escaped {
                escaped = false;
                continue;
            }
            match (c, quote) {
                ('\\', _) => escaped = true,
                (c, Some(open)) if c == open => quote = None,
                ('"' | '\'', None) => quote = Some(c),
                ('(' | '[', None) => nesting += 1,
                (')' | ']', None) => nesting = nesting.saturating_sub(1),
                (c, None) if c == separator && nesting == 0 => {
                    rest = Some(&text[index + c.len_utf8()..]);
                    return Some(&text[..index]);
                }
                _ => {}
            }
        }
        rest = None;
        Some(text)
    })
}

/// A length in pixels.
fn pixels(value: &str) -> Option<f32> {
    let end = value
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+')))
        .unwrap_or(value.len());
    let number = value[..end].parse::<f32>().ok()?;
    match &value[end..] {
        "px" => Some(number),
        "pt" => Some(number * 4.0 / 3.0),
        "em" | "rem" | "pc" => Some(number * 16.0),
        "ex" => Some(number * 8.0),
        "in" => Some(number * 96.0),
        "cm" => Some(number * 96.0 / 2.54),
        "mm" => Some(number * 96.0 / 25.4),
        // Nothing is nothing in every unit.
        _ if number == 0.0 => Some(0.0),
        _ => None,
    }
}

/// The smallest and the largest text, in points.
const SIZES: (f32, f32) = (6.0, 72.0);

/// A font size, in tenths of a point.
fn size(value: &str) -> Option<u16> {
    let points = match value {
        "xx-small" => 7.0,
        "x-small" => 7.5,
        "small" => 10.0,
        "medium" => 12.0,
        "large" => 13.5,
        "x-large" => 18.0,
        "xx-large" => 24.0,
        // Relative sizes say nothing without what they are relative to.
        value if value.ends_with("em") || value.ends_with("ex") => return None,
        value => pixels(value).filter(|size| *size > 0.0)? * 0.75,
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // At most 720.
    let tenths = (points.clamp(SIZES.0, SIZES.1) * 10.0).round() as u16;
    Some(tenths)
}

/// The size of `<font size>`.
pub(crate) fn font_size(value: &str) -> Option<u16> {
    match value.trim() {
        "1" => size("x-small"),
        "2" => size("small"),
        "4" => size("large"),
        "5" => size("x-large"),
        "6" | "7" => size("xx-large"),
        _ => None,
    }
}

fn first_colour(value: &str) -> Option<Rgb> {
    split_outside_strings(value, ' ').find_map(colour)
}

/// A colour. A translucent one becomes what it is on white paper; a transparent one is none.
pub(crate) fn colour(value: &str) -> Option<Rgb> {
    let value = value.trim();
    if let Some(hex) = value.strip_prefix('#') {
        return hex_colour(hex);
    }
    let Some((name, arguments)) = value.split_once('(') else {
        return cssparser::color::parse_named_color(value)
            .ok()
            .map(|(red, green, blue)| Rgb(red, green, blue));
    };
    if !matches!(name, "rgb" | "rgba") {
        return None;
    }
    let mut parts = arguments
        .trim_end_matches(')')
        .split([',', ' ', '/'])
        .filter(|part| !part.is_empty())
        .map(|part| match part.strip_suffix('%') {
            Some(percent) => percent.parse::<f32>().map(|value| (value / 100.0, true)),
            None => part.parse::<f32>().map(|value| (value, false)),
        });
    let mut channel = || {
        let (value, is_share) = parts.next()?.ok()?;
        Some(if is_share { value * 255.0 } else { value })
    };
    let (red, green, blue) = (channel()?, channel()?, channel()?);
    let alpha = match parts.next() {
        None => 1.0,
        Some(alpha) => alpha.ok()?.0,
    };
    on_paper(red, green, blue, alpha)
}

fn hex_colour(hex: &str) -> Option<Rgb> {
    if !hex.is_ascii() {
        return None;
    }
    let digits = match hex.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    let mut channels = [255_u8; 4];
    for (index, channel) in channels.iter_mut().enumerate().take(hex.len() / digits) {
        let text = &hex[index * digits..(index + 1) * digits];
        let value = u8::from_str_radix(text, 16).ok()?;
        *channel = if digits == 1 { value * 17 } else { value };
    }
    let [red, green, blue, alpha] = channels.map(f32::from);
    on_paper(red, green, blue, alpha / 255.0)
}

fn on_paper(red: f32, green: f32, blue: f32, alpha: f32) -> Option<Rgb> {
    if !(red + green + blue + alpha).is_finite() || alpha <= 0.0 {
        return None;
    }
    let alpha = alpha.min(1.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Clamped to a byte.
    let mix =
        |channel: f32| (channel.clamp(0.0, 255.0) * alpha + 255.0 * (1.0 - alpha)).round() as u8;
    Some(Rgb(mix(red), mix(green), mix(blue)))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn colours_are_read() {
        for (text, expected) in [
            ("#ff0000", Some(Rgb(255, 0, 0))),
            ("#f80", Some(Rgb(255, 136, 0))),
            ("#00000080", Some(Rgb(127, 127, 127))),
            ("#0008", Some(Rgb(119, 119, 119))),
            ("rgba(1,2,3,0.501961)", Some(Rgb(128, 128, 129))),
            ("rgb(100%, 0%, 0%)", Some(Rgb(255, 0, 0))),
            ("rgb(1 2 3 / 100%)", Some(Rgb(1, 2, 3))),
            ("red", Some(Rgb(255, 0, 0))),
            ("transparent", None),
            ("rgba(0,0,0,0)", None),
            ("rgb(1,2)", None),
            ("rgb(1,2,x)", None),
            ("hsl(1,2,3)", None),
            ("#12", None),
            ("#gg0000", None),
            ("#éa", None),
            ("", None),
        ] {
            assert_eq!(colour(text), expected, "{text}");
        }
        assert_eq!(Rgb(1, 2, 255).to_string(), "#0102ff");
    }

    #[test]
    fn declarations_are_read_past_strings() {
        let style = Declarations::parse(
            "font-family:\"a;b:c\\\"\"; background: URL(\"x;y\") ; COLOR : Red;;bad; color:blue",
        );
        assert_eq!(style.get("font-family"), Some("\"a;b:c\\\"\""));
        assert_eq!(style.get("color"), Some("blue"));
        assert_eq!(style.get("bad"), None);
        assert_eq!(style.iter().count(), 4);
    }

    #[test]
    fn margins_are_read_from_both_forms() {
        let margins = |css: &str| {
            let style = Declarations::parse(css);
            [Side::Top, Side::Right, Side::Bottom, Side::Left].map(|side| style.margin(side))
        };
        assert_eq!(margins("margin:3px"), [Some(3.0); 4]);
        assert_eq!(
            margins("margin:0 40px"),
            [Some(0.0), Some(40.0), Some(0.0), Some(40.0)]
        );
        assert_eq!(
            margins("margin:1px 2px 3px"),
            [Some(1.0), Some(2.0), Some(3.0), Some(2.0)]
        );
        assert_eq!(
            margins("margin:1px 2px 3px 6pt;margin-top:1em"),
            [Some(16.0), Some(2.0), Some(3.0), Some(8.0)]
        );
        assert_eq!(margins("margin:auto;margin-left:5"), [None; 4]);
        // As Word writes them.
        let margins = margins("margin:0cm 1cm 1in 10mm").map(|side| side.map(f32::round));
        assert_eq!(margins, [Some(0.0), Some(38.0), Some(96.0), Some(38.0)]);
        assert_eq!(pixels("0foo"), Some(0.0));
    }

    #[test]
    fn a_style_is_what_its_declarations_say() {
        let mut style = Style::default();
        style.apply(&Declarations::parse(
            "font-weight:700;font-style:italic;font-size:20px;color:#010203;\
             text-decoration:underline line-through;vertical-align:super;\
             font-family:'Ubuntu Sans Mono';background:none yellow",
        ));
        assert_eq!(
            style,
            Style {
                bold: true,
                italic: true,
                underline: true,
                strike: true,
                mono: true,
                script: Some(Script::Super),
                size: Some(150),
                colour: Some(Rgb(1, 2, 3)),
                background: Some(Rgb(255, 255, 0)),
                link: None,
            }
        );
        style.apply(&Declarations::parse(
            "font-weight:500;font-style:normal;font-size:2em;text-decoration:none;\
             vertical-align:baseline;font-family:Arial",
        ));
        assert!(!style.bold && !style.italic && !style.underline && !style.strike && !style.mono);
        assert_eq!((style.script, style.size), (None, Some(150)));
        style.apply(&Declarations::parse("vertical-align:sub;font-weight:bold"));
        assert_eq!((style.script, style.bold), (Some(Script::Sub), true));
    }

    #[test]
    fn sizes_have_limits() {
        assert_eq!(size("1px"), Some(60));
        assert_eq!(size("999pt"), Some(720));
        assert_eq!(size("0"), None);
        assert_eq!(size("-3px"), None);
        assert_eq!(size("120%"), None);
        assert_eq!(font_size("5"), Some(180));
        assert_eq!(font_size("3"), None);
        for (word, tenths) in [("xx-small", 70), ("medium", 120), ("xx-large", 240)] {
            assert_eq!(size(word), Some(tenths));
        }
    }

    #[test]
    fn ink_and_paper_are_no_colours() {
        let settled = |colour, background| {
            let style = Style {
                colour,
                background,
                ..Style::default()
            }
            .settled();
            (style.colour, style.background)
        };
        let yellow = Some(Rgb(255, 255, 0));
        assert_eq!(settled(Some(INK), Some(PAPER)), (None, None));
        // Black on yellow stays readable in dark mode.
        assert_eq!(settled(Some(INK), yellow), (Some(INK), yellow));
        assert_eq!(settled(yellow, None), (yellow, None));
        let link = Style {
            colour: yellow,
            underline: true,
            link: Some("https://example.com/".into()),
            ..Style::default()
        }
        .settled();
        assert!(!link.underline && link.colour.is_none());
    }

    #[test]
    fn pasted_text_has_no_look_of_its_own() {
        let style = Style {
            bold: true,
            colour: Some(PAPER),
            background: Some(INK),
            size: Some(100),
            ..Style::default()
        };
        let bold = Style {
            bold: true,
            ..Style::default()
        };
        assert_eq!(style.reduced(), bold);
    }

    #[test]
    fn important_declarations_count_more() {
        let style = Declarations::parse("display:none !important;color:red;display:block");
        assert!(style.is_hidden());
        assert_eq!(style.get("color"), Some("red"));
        let over = style.over([("color", "blue", false), ("width", "1px", false)].into_iter());
        assert_eq!(
            (over.get("color"), over.get("width")),
            (Some("red"), Some("1px"))
        );
    }

    #[test]
    fn a_revert_takes_back_what_is_weaker_in_its_block() {
        for (css, is_hidden) in [
            ("display:none;display:revert", false),
            ("display:none;color:red;display:revert-layer", false),
            ("display:revert!important;display:none", false),
            ("display:none;display:revert;display:none", true),
            ("display:none!important;display:revert", true),
            ("display:none;visibility:revert", true),
        ] {
            assert_eq!(Declarations::parse(css).is_hidden(), is_hidden, "{css}");
        }
        let css = "visibility:hidden;visibility:revert";
        assert_eq!(Declarations::parse(css).is_unseen(), None);
    }

    #[test]
    fn hidden_spaces_and_borders() {
        assert!(Declarations::parse("display:none").is_hidden());
        assert_eq!(
            Declarations::parse("white-space:pre-wrap").keeps_spaces(),
            Some(true)
        );
        assert_eq!(
            Declarations::parse("white-space:normal").keeps_spaces(),
            Some(false)
        );
        assert_eq!(Declarations::parse("").keeps_spaces(), None);
        assert!(Declarations::parse("border-top:1px solid red").has_border());
        assert!(!Declarations::parse("border:none;border-radius:3px").has_border());
    }

    proptest! {
        #[test]
        fn any_style_is_read_without_a_panic(css in "\\PC{0,60}") {
            let declarations = Declarations::parse(&css);
            let mut style = Style::default();
            style.apply(&declarations);
            let _ = declarations.margin(Side::Left);
            let _ = colour(&css);
        }

        #[test]
        fn splitting_loses_nothing(css in "[a;:'\"()\\\\é]{0,30}") {
            let parts = split_outside_strings(&css, ';').collect::<Vec<_>>();
            prop_assert_eq!(parts.join(";"), css);
        }
    }
}
