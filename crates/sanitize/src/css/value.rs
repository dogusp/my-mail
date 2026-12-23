//! Declarations: which properties a message may set and to what.

use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, Token,
};

use super::flow::Flow;
use super::frame::Frame;
use super::tables::{
    COLOUR_FUNCTIONS, COLOUR_PROPERTIES, GRADIENT_FUNCTIONS, IMAGE_PROPERTIES, MATH_FUNCTIONS,
    NAMED_COLOURS, PROPERTIES, UNITS, has,
};
use super::write::{write_ident, write_number, write_string};
use super::{Context, MAX_NESTING, count_remote, nested, refused};
use crate::found::Found;

/// How far to the left `text-indent` may move a line, in pixels: Outlook's lists hang their
/// numbers a few dozen pixels out, and pages hide text by moving it thousands away.
const MAX_HANGING_INDENT: f64 = 200.0;

/// How much `letter-spacing` and `word-spacing` may pull text together, in pixels. More would
/// stack letters or show words backwards.
const MAX_TIGHTENING: f64 = 5.0;

/// Boxes lower than this, in pixels, hold no line of text: what is in them is cut off.
const LOWEST_LINE: f64 = 10.0;

/// The least a text's colour may cover. A link that cannot be seen could lie over another.
const LEAST_ALPHA: f64 = 0.1;

/// Text smaller than this, in pixels, is not read.
const SMALLEST_FONT: f64 = 3.0;

/// How an element takes part in the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Display {
    /// `none`.
    Gone,
    /// In a line with what is around it (`inline-block` too).
    Inline,
    Block,
}

/// What styles say about an element's size and whether it is seen, to recognise pictures and text
/// that show nothing. `None` where they say nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Size {
    /// In pixels, when given as a length.
    pub(crate) width: Option<f64>,
    /// In pixels, when given as a length.
    pub(crate) height: Option<f64>,
    pub(crate) display: Option<Display>,
    pub(crate) visible: Option<bool>,
    /// Whether the text is large enough to be read.
    pub(crate) readable: Option<bool>,
    /// Whether a height is given that is lower than a line.
    pub(crate) low: bool,
    /// Whether it may be wider than `width` says.
    pub(crate) maybe_wider: bool,
    /// Whether it may be higher than `height` says.
    pub(crate) maybe_higher: bool,
}

impl Size {
    /// With what a stronger rule says.
    pub(crate) fn overridden_by(self, stronger: Self) -> Self {
        Self {
            width: stronger.width.or(self.width),
            height: stronger.height.or(self.height),
            display: stronger.display.or(self.display),
            visible: stronger.visible.or(self.visible),
            readable: stronger.readable.or(self.readable),
            low: stronger.low || self.low,
            maybe_wider: stronger.maybe_wider || self.maybe_wider,
            maybe_higher: stronger.maybe_higher || self.maybe_higher,
        }
    }

    /// Notes that a declaration (`value` as it is written) may make an element larger than `width` and
    /// `height` say, which are the smallest that was given; `before` is without it.
    fn note_stretching(&mut self, name: &str, value: &str, before: &Self) {
        // A length in pixels that says the same as those before, and wins over none that follows.
        let same = |known: Option<f64>| {
            length(value)
                .is_some_and(|length| known.is_none_or(|known| (known - length).abs() < 0.01))
        };
        match name {
            "width" => self.maybe_wider |= !same(before.width),
            "height" => self.maybe_higher |= !same(before.height),
            "min-width" | "aspect-ratio" | "flex" | "flex-basis" | "flex-grow" => {
                self.maybe_wider = true;
                self.maybe_higher = true;
            }
            "min-height" | "padding" | "padding-top" | "padding-bottom" => {
                self.maybe_higher |= !value
                    .split(' ')
                    .all(|part| part.starts_with('0') && !part.contains('.'));
            }
            _ => {}
        }
    }

    /// Whether both sides are given and at most a pixel long.
    pub(crate) fn is_pixel(&self) -> bool {
        let tiny = |side: Option<f64>| side.is_some_and(|side| side <= 1.0);
        tiny(self.width) && tiny(self.height)
    }
}

/// A declaration that is kept.
struct Declaration {
    name: String,
    /// The value, with [`PICTURE`] in the place of each picture.
    value: String,
    urls: Vec<String>,
    sets_colour: bool,
}

/// The declarations that are kept of a `style` attribute or a rule.
#[derive(Default)]
pub(crate) struct Style {
    declarations: Vec<Declaration>,
    pub(crate) size: Size,
}

impl Style {
    /// Reads a `style` attribute.
    pub(crate) fn of_attribute(css: &str, found: &mut Found) -> Self {
        declarations(&mut Parser::new(css), found, false)
    }

    /// The lines it draws around its element.
    pub(crate) fn frame(&self) -> Frame {
        Frame::of(
            self.declarations
                .iter()
                .map(|one| (&*one.name, &*one.value)),
        )
    }

    /// How it changes where text goes.
    pub(crate) fn flow(&self) -> Flow {
        Flow::of(
            self.declarations
                .iter()
                .map(|one| (&*one.name, &*one.value)),
        )
    }

    /// Whether it can put blocks beside each other.
    pub(crate) fn puts_side_by_side(&self) -> bool {
        self.declarations.iter().any(|one| match &*one.name {
            "float" => !one.value.starts_with("none"),
            "display" => ["flex", "grid", "table", "inline"]
                .iter()
                .any(|kind| one.value.contains(kind)),
            _ => false,
        })
    }

    /// Writes the declarations. Pictures behind an element that shows nothing only report that the
    /// message was read.
    pub(crate) fn write(&self, context: &mut Context<'_>, shows_nothing: bool) -> String {
        let mut out = String::new();
        for declaration in &self.declarations {
            context.found.sets_colours |= declaration.sets_colour;
            if !out.is_empty() {
                out.push(';');
            }
            out.push_str(&declaration.name);
            out.push(':');
            let mut parts = declaration.value.split(PICTURE);
            out.push_str(parts.next().unwrap_or(""));
            for (raw, rest) in declaration.urls.iter().zip(parts) {
                match context.found.background(raw, context.policy, shows_nothing) {
                    Some(url) => {
                        out.push_str("url(");
                        write_string(&url, &mut out);
                        out.push(')');
                    }
                    // The rest of a `background` (its colour, say) still counts.
                    None => out.push_str("none"),
                }
                out.push_str(rest);
            }
        }
        out
    }
}

/// Reads a list of declarations. In a rule that is `interactive` nothing is kept that would load a
/// picture when the reader does something: neither pictures nor what shows an element with one.
pub(super) fn declarations(input: &mut Parser<'_>, found: &mut Found, interactive: bool) -> Style {
    let mut reader = Declarations {
        found,
        interactive,
        style: Style::default(),
        clipped: false,
    };
    // Every item adds itself; what is refused is skipped.
    RuleBodyParser::new(input, &mut reader).for_each(drop);
    let clipped = reader.clipped;
    let mut style = reader.style;
    if style.size.low && !clipped {
        // What does not fit into the box would lie over what follows it.
        style.declarations.push(Declaration {
            name: "overflow".to_owned(),
            value: "hidden".to_owned(),
            urls: Vec::new(),
            sets_colour: false,
        });
    }
    style
}

struct Declarations<'a> {
    found: &'a mut Found,
    interactive: bool,
    style: Style,
    /// Whether the box cuts off what does not fit.
    clipped: bool,
}

impl<'i> DeclarationParser<'i> for Declarations<'_> {
    type Declaration = ();
    type Error = ();

    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _start: &ParserState,
    ) -> Result<(), ParseError<()>> {
        let name = name.to_ascii_lowercase();
        let start = input.state();
        if name == "opacity" {
            if is_see_through(input) == Some(true) {
                self.style.size.visible = Some(false);
                self.keep("visibility", "hidden".to_owned(), Vec::new(), false);
                return Ok(());
            }
            return Err(refused());
        }
        if has(PROPERTIES, &name) && !(self.interactive && name == "display") {
            let mut value = Value {
                property: &name,
                interactive: self.interactive,
                out: String::new(),
                urls: Vec::new(),
                sets_colour: false,
                size: self.style.size,
                font_size_read: false,
            };
            if value.read(input, Place::Top, 0).is_some() && !value.out.is_empty() {
                let Value {
                    out,
                    urls,
                    sets_colour,
                    mut size,
                    ..
                } = value;
                size.note_stretching(&name, &out, &self.style.size);
                self.style.size = size;
                self.clipped |= matches!(&*name, "overflow" | "overflow-y");
                self.keep(&name, out, urls, sets_colour);
                return Ok(());
            }
            input.reset(&start);
        }
        count_remote(input, self.found, 0);
        Err(refused())
    }
}

impl Declarations<'_> {
    fn keep(&mut self, name: &str, value: String, urls: Vec<String>, sets_colour: bool) {
        self.style.declarations.push(Declaration {
            name: name.to_owned(),
            value,
            urls,
            sets_colour,
        });
    }
}

/// Whether an `opacity` leaves nothing to see. Between that and solid it is not kept: several half
/// transparent elements inside each other cannot be seen either.
fn is_see_through(input: &mut Parser<'_>) -> Option<bool> {
    let value = match input.next().ok()? {
        Token::Number { value, .. } => *value,
        Token::Percentage { unit_value, .. } => *unit_value,
        _ => return None,
    };
    Some(f64::from(value) < LEAST_ALPHA)
}

/// Stands for a picture while a value is read: whether it is counted depends on whether the whole
/// value is kept. No token is written with a control character.
const PICTURE: char = '\0';

impl AtRuleParser<'_> for Declarations<'_> {
    type Prelude = ();
    type AtRule = ();
    type Error = ();
}

impl QualifiedRuleParser<'_> for Declarations<'_> {
    type Prelude = ();
    type QualifiedRule = ();
    type Error = ();
}

impl RuleBodyItemParser<'_, (), ()> for Declarations<'_> {
    fn parse_declarations(&self) -> bool {
        true
    }

    fn parse_qualified(&self) -> bool {
        false
    }
}

/// Where in a value a token stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Top,
    Colour,
    Gradient,
    Math,
}

/// One value while it is read.
struct Value<'a> {
    property: &'a str,
    interactive: bool,
    out: String,
    urls: Vec<String>,
    sets_colour: bool,
    size: Size,
    /// Whether the size in a `font` was read: the line height comes after it.
    font_size_read: bool,
}

impl Value<'_> {
    /// Reads the tokens up to the end of the value or function; `None` refuses the declaration.
    fn read(&mut self, input: &mut Parser<'_>, place: Place, nesting: usize) -> Option<()> {
        while let Ok(token) = input.next().cloned() {
            match token {
                Token::Comma => self.out.push(','),
                Token::Delim('/') if place != Place::Gradient => self.word("/"),
                Token::Delim(sign @ ('+' | '-' | '*')) if place == Place::Math => {
                    self.word(sign.encode_utf8(&mut [0; 4]));
                }
                Token::Delim('!') if place == Place::Top => {
                    input.expect_ident_matching("important").ok()?;
                    self.word("!important");
                    return input.is_exhausted().then_some(());
                }
                Token::Ident(name) => self.ident(&name, place)?,
                Token::QuotedString(text) if place == Place::Top && self.takes_names() => {
                    self.space();
                    write_string(&text, &mut self.out);
                }
                Token::Hash(digits) | Token::IDHash(digits) if place != Place::Math => {
                    if !matches!(digits.len(), 3 | 4 | 6 | 8)
                        || !digits.bytes().all(|b| b.is_ascii_hexdigit())
                    {
                        return None;
                    }
                    if self.property == "color" && hash_alpha(&digits) < LEAST_ALPHA {
                        return None;
                    }
                    self.word("#");
                    self.out.push_str(&digits.to_ascii_lowercase());
                    self.colour();
                }
                Token::Number { value, .. } => self.number(f64::from(value), "", place)?,
                Token::Percentage { unit_value, .. } => {
                    self.number(f64::from(unit_value) * 100.0, "%", place)?;
                }
                Token::Dimension { value, unit, .. } => {
                    let unit = unit.to_ascii_lowercase();
                    if !has(UNITS, &unit) {
                        return None;
                    }
                    self.number(f64::from(value), &unit, place)?;
                }
                Token::UnquotedUrl(url) if place == Place::Top => self.picture(&url)?,
                Token::Function(name) => self.function(&name, input, place, nesting)?,
                Token::ParenthesisBlock if place == Place::Math && nesting < MAX_NESTING => {
                    self.word("(");
                    nested(input, |input| self.read(input, place, nesting + 1))?;
                    self.out.push(')');
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn function(
        &mut self,
        name: &str,
        input: &mut Parser<'_>,
        place: Place,
        nesting: usize,
    ) -> Option<()> {
        let name = name.to_ascii_lowercase();
        if nesting >= MAX_NESTING {
            return None;
        }
        if name == "url" && place == Place::Top {
            let url = nested(input, |input| input.expect_string_cloned().ok())?;
            return self.picture(&url);
        }
        let inner = if has(COLOUR_FUNCTIONS, &name) && place != Place::Math {
            Place::Colour
        } else if has(MATH_FUNCTIONS, &name) && self.lowest().is_none() {
            Place::Math
        } else if has(GRADIENT_FUNCTIONS, &name)
            && place == Place::Top
            && has(IMAGE_PROPERTIES, self.property)
        {
            Place::Gradient
        } else {
            return None;
        };
        if inner != Place::Math {
            self.colour();
        }
        // It could come to nothing.
        self.size.low |= inner == Place::Math && self.is_height();
        self.word(&name);
        self.out.push('(');
        let start = self.out.len();
        nested(input, |input| self.read(input, inner, nesting + 1))?;
        if self.property == "color"
            && inner == Place::Colour
            && (name == "color-mix" || function_alpha(&self.out[start..])? < LEAST_ALPHA)
        {
            return None;
        }
        self.out.push(')');
        Some(())
    }

    fn ident(&mut self, name: &str, place: Place) -> Option<()> {
        if place == Place::Top && self.takes_names() {
            self.space();
            write_ident(name, &mut self.out);
            return Some(());
        }
        let name = name.to_ascii_lowercase();
        if place == Place::Math
            || name.starts_with("--")
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return None;
        }
        let inherits = matches!(&*name, "inherit" | "unset" | "revert" | "revert-layer");
        match self.property {
            // Something that cannot be seen could be clicked.
            "color" if name == "transparent" => return None,
            // `visible` is what an element has anyway; naming it only undoes what cuts off.
            "overflow" | "overflow-x" | "overflow-y"
                if inherits || matches!(&*name, "visible" | "initial") =>
            {
                return None;
            }
            // The element above may have a picture that has not loaded.
            property if self.interactive && inherits && has(IMAGE_PROPERTIES, property) => {
                return None;
            }
            "display" => {
                self.size.display = Some(match &*name {
                    "none" => Display::Gone,
                    "contents" => Display::Inline,
                    name if name.starts_with("inline") => Display::Inline,
                    _ => Display::Block,
                });
            }
            "visibility" if !inherits => {
                self.size.visible = Some(!matches!(&*name, "hidden" | "collapse"));
            }
            // `small`, `larger`…
            "font-size" if !inherits => self.size.readable = Some(true),
            _ => {}
        }
        if has(NAMED_COLOURS, &name) {
            self.colour();
        }
        self.word(&name);
        Some(())
    }

    fn number(&mut self, value: f64, unit: &str, place: Place) -> Option<()> {
        let pixels = pixels(value, unit);
        if place == Place::Top {
            if let Some(lowest) = self.lowest()
                && value < 0.0
                && pixels.is_none_or(|pixels| pixels < lowest)
            {
                return None;
            }
            match self.property {
                "width" | "max-width" => self.size.width = smaller(self.size.width, pixels),
                "height" | "max-height" => self.size.height = smaller(self.size.height, pixels),
                "font" | "font-size" if !self.font_size_read => {
                    // Relative to the text around it: only nothing stays nothing.
                    let relative = matches!(unit, "%" | "em" | "ex" | "ch");
                    if value == 0.0 || (!relative && pixels.is_some()) {
                        self.size.readable = Some(pixels.is_some_and(|size| size >= SMALLEST_FONT));
                    }
                    self.font_size_read = pixels.is_some() || unit == "%";
                }
                _ => {}
            }
        }
        self.size.low |= self.is_height() && pixels.unwrap_or(value * LOWEST_LINE) < LOWEST_LINE;
        self.space();
        // A percentage is stored as a fraction, so its last digits are not exact.
        write_number(value, if unit == "%" { 2 } else { 4 }, &mut self.out);
        self.out.push_str(unit);
        Some(())
    }

    /// The most negative length the property may have, in pixels, if it has a bound. Such a
    /// property takes no computed values, which could be anything.
    fn lowest(&self) -> Option<f64> {
        match self.property {
            // A negative margin lays an element over what is in front of it.
            "margin" | "margin-bottom" | "margin-left" | "margin-right" | "margin-top" => Some(0.0),
            "text-indent" => Some(-MAX_HANGING_INDENT),
            "letter-spacing" | "word-spacing" => Some(-MAX_TIGHTENING),
            _ => None,
        }
    }

    fn is_height(&self) -> bool {
        matches!(self.property, "height" | "max-height")
    }

    /// Whether the value names fonts, so its words and strings are the sender's own.
    fn takes_names(&self) -> bool {
        matches!(
            self.property,
            "font" | "font-family" | "font-feature-settings"
        )
    }

    fn picture(&mut self, url: &str) -> Option<()> {
        if !has(IMAGE_PROPERTIES, self.property) || self.interactive {
            return None;
        }
        self.space();
        self.out.push(PICTURE);
        self.urls.push(url.to_owned());
        Some(())
    }

    fn colour(&mut self) {
        self.sets_colour |= has(COLOUR_PROPERTIES, self.property);
    }

    /// Writes a word, apart from the one in front of it.
    fn word(&mut self, word: &str) {
        self.space();
        self.out.push_str(word);
    }

    fn space(&mut self) {
        if !self.out.is_empty() && !self.out.ends_with('(') {
            self.out.push(' ');
        }
    }
}

/// How much a colour covers, by its four or eight hexadecimal digits.
fn hash_alpha(digits: &str) -> f64 {
    let alpha = match digits.len() {
        4 => u8::from_str_radix(&digits[3..], 16).map(|digit| digit * 17),
        8 => u8::from_str_radix(&digits[6..], 16),
        _ => Ok(u8::MAX),
    };
    // The digits were checked.
    f64::from(alpha.unwrap_or(0)) / 255.0
}

/// How much a colour covers, by what was written of its function. `None` when it is not a number.
fn function_alpha(inside: &str) -> Option<f64> {
    let alpha = match inside.rsplit_once('/') {
        Some((_, alpha)) => alpha,
        None if inside.matches(',').count() == 3 => inside.rsplit_once(',')?.1,
        None => return Some(1.0),
    }
    .trim();
    match alpha.strip_suffix('%') {
        Some(percentage) => Some(percentage.parse::<f64>().ok()? / 100.0),
        None => alpha.parse().ok(),
    }
}

/// A value that is a single length of a fixed size, in pixels.
fn length(value: &str) -> Option<f64> {
    let unit = value.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    pixels(value[..value.len() - unit.len()].parse().ok()?, unit)
}

/// The smaller of what was known and what is new.
fn smaller(known: Option<f64>, new: Option<f64>) -> Option<f64> {
    match (known, new) {
        (Some(known), Some(new)) => Some(known.min(new)),
        (known, new) => new.or(known),
    }
}

/// A length in pixels; those relative to a font are taken at 16 pixels. `None` for other units.
pub(super) fn pixels(value: f64, unit: &str) -> Option<f64> {
    let factor = match unit {
        "px" => 1.0,
        "" if value == 0.0 => 1.0,
        "pt" => 96.0 / 72.0,
        "pc" | "em" | "rem" => 16.0,
        "in" => 96.0,
        "cm" => 96.0 / 2.54,
        "mm" => 96.0 / 25.4,
        "q" => 96.0 / 101.6,
        "ch" | "ex" => 8.0,
        _ => return None,
    };
    Some(value * factor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::Policy;
    use crate::report::RemoteFound;

    fn written(css: &str, policy: &Policy, found: &mut Found) -> (String, Size) {
        let style = Style::of_attribute(css, found);
        let css = style.write(&mut Context { policy, found }, false);
        (css, style.size)
    }

    fn read(css: &str, policy: &Policy) -> (String, Size, Found) {
        let mut found = Found::default();
        let (kept, size) = written(css, policy, &mut found);
        let (again, _) = written(&kept, policy, &mut Found::default());
        assert_eq!(again, kept, "{css}");
        (kept, size, found)
    }

    fn style(css: &str) -> String {
        read(css, &Policy::default()).0
    }

    #[test]
    fn presentation_is_kept_and_written_in_one_form() {
        for (css, kept) in [
            ("color: RED; Font-Size:12PT;", "color:red;font-size:12pt"),
            ("color:#ABC", "color:#abc"),
            ("color:#aabbccdd", "color:#aabbccdd"),
            ("margin:0 auto", "margin:0 auto"),
            ("margin/**/:/**/0/**/0", "margin:0 0"),
            (
                "padding:1.50px +2px .5em 33.3333%",
                "padding:1.5px 2px 0.5em 33.33%",
            ),
            (
                "font:bold 12px/1.5 'Segoe UI', Arial, sans-serif",
                "font:bold 12px / 1.5 \"Segoe UI\", Arial, sans-serif",
            ),
            ("color:rgba( 1,2 , 3, .5)", "color:rgba(1, 2, 3, 0.5)"),
            ("color:rgb(1 2 3 / 50%)", "color:rgb(1 2 3 / 50%)"),
            (
                "width:calc(100% - (2 * 10px))",
                "width:calc(100% - (2 * 10px))",
            ),
            (
                "background:linear-gradient(to right, red 0%, rgb(0,0,1) 100%)",
                "background:linear-gradient(to right, red 0%, rgb(0, 0, 1) 100%)",
            ),
            ("color:red !important", "color:red !important"),
            ("color:red ! IMPORTANT", "color:red !important"),
            (
                "mso-line-height-rule:exactly;line-height:20px",
                "line-height:20px",
            ),
            (
                "text-indent:-18.0pt;margin-left:36pt",
                "text-indent:-18pt;margin-left:36pt",
            ),
            ("letter-spacing:-0.5px", "letter-spacing:-0.5px"),
            ("c\\6f lor:r\\65 d", "color:red"),
            ("width:99999999px", "width:1000000px"),
            (
                "font-family:'</style><script>'",
                "font-family:\"\\3c /style\\3e \\3c script\\3e \"",
            ),
            ("font-family:a\\<b", "font-family:a\\3c b"),
        ] {
            assert_eq!(style(css), kept, "{css}");
        }
    }

    #[test]
    fn what_is_not_on_the_lists_is_left_out() {
        for css in [
            "position:fixed",
            "position:absolute",
            "position:sticky",
            "top:0",
            "z-index:9999",
            "transform:scale(9)",
            "content:'x'",
            "behavior:url(#default#x)",
            "-moz-binding:url(https://example.com/x.xml#a)",
            "animation:x 1s",
            "--x:red",
            "color:var(--x)",
            "width:expression(alert(1))",
            "width:env(x)",
            "color:attr(x)",
            "margin:-1px",
            "margin-top:-5%",
            "margin:calc(0px - 9px)",
            "text-indent:-9999px",
            "text-indent:-50%",
            "text-indent:min(1px,-9999px)",
            "letter-spacing:-9px",
            "word-spacing:-1in",
            "height:100vh",
            "width:1xyz",
            "color:#ggg",
            "color:#12",
            "color:red!",
            "color:red !x",
            "color:red !important x",
            "color:'red'",
            "color:",
            "color",
            "color:{red}",
            "color:[red]",
            "color:(red)",
            "width:calc(1px + a)",
            "width:calc(#fff)",
            "color:--x",
            "color:r\\0 ed",
            "color:url(x)",
            "width:url(x)",
            "background:image-set(url(cid:a) 1x)",
            "background:element(#a)",
            "width:linear-gradient(red,blue)",
            "background:linear-gradient(url(cid:a))",
            "background:url(cid:a b)",
            "background:url('cid:a",
            "color:red}body{color:blue",
            "direction:rtl;unicode-bidi:bidi-override",
            "@import 'x';",
            "{}",
            "a{color:red}",
            "filter:progid:DXImageTransform.Microsoft.gradient()",
            "color:a/b;x",
        ] {
            let kept = style(css);
            let harmless = [
                "",
                "direction:rtl",
                "color:a / b",
                "background:url(\"my-mail-cid:a\")",
            ];
            assert!(harmless.contains(&&*kept), "{css}: {kept}");
        }
        // One bad declaration does not take the others along.
        assert_eq!(
            style("position:fixed;color:red;;*zoom:1;width:1px"),
            "color:red;width:1px"
        );
        assert_eq!(
            style(&format!(
                "width:{}1px{}",
                "calc(".repeat(50),
                ")".repeat(50)
            )),
            ""
        );
        assert_eq!(style(&"calc(".repeat(100_000)), "");
        assert_eq!(style(&format!("width:{}", "calc(".repeat(100_000))), "");
    }

    #[test]
    fn pictures_follow_the_policy() {
        let blocked = Policy::default();
        let (css, _, found) = read(
            "background:#fff url(https://example.com/a.png) no-repeat",
            &blocked,
        );
        assert_eq!(css, "background:#fff none no-repeat");
        assert_eq!(
            found.remote,
            RemoteFound {
                pictures: 1,
                ..RemoteFound::default()
            }
        );
        assert!(found.sets_colours);

        let allowed = Policy::allowing_remote_pictures();
        let (css, _, found) = read(
            "background-image:URL( 'http://example.com/a\\27 ).png' ), url(cid:x)",
            &allowed,
        );
        assert_eq!(
            css,
            "background-image:url(\"https://example.com/a').png\"), url(\"my-mail-cid:x\")"
        );
        assert_eq!(found.remote.pictures, 1);
        assert_eq!(found.inline_parts, ["x"]);

        // Where no picture may stand, a remote address is counted and never kept.
        for css in [
            "cursor:url(https://example.com/a.cur),auto",
            "content:url('https://example.com/a.png')",
            "border-image:url(https://example.com/a.png) 1",
            "color:url(https://example.com/a.png)",
            "background:image-set(url(https://example.com/a.png) 1x)",
        ] {
            let (kept, _, found) = read(css, &allowed);
            assert_eq!(kept, "", "{css}");
            assert_eq!(
                found.remote,
                RemoteFound {
                    other: 1,
                    ..RemoteFound::default()
                },
                "{css}"
            );
        }
        // A picture in a declaration that is refused is not counted as one that could show.
        let (kept, _, found) = read(
            "background:url(https://example.com/a.png) var(--x)",
            &allowed,
        );
        assert_eq!(
            (&*kept, found.remote.pictures, found.remote.other),
            ("", 0, 1)
        );
    }

    #[test]
    fn a_message_with_its_own_colours_is_told_from_one_without() {
        let own = |css| read(css, &Policy::default()).2.sets_colours;
        for css in [
            "color:red",
            "color:#000",
            "background:rgb(0,0,0)",
            "background-color:white",
            "background:linear-gradient(red,blue)",
        ] {
            assert!(own(css), "{css}");
        }
        for css in [
            "color:inherit",
            "background:none",
            "color:windowtext",
            "border:1px solid red",
            "background:transparent",
            "color:position",
            "font-family:red",
            "color:red foo(",
        ] {
            assert!(!own(css), "{css}");
        }
    }

    #[test]
    fn sizes_are_read_for_tracking_pixels() {
        let size = |css| read(css, &Policy::default()).1;
        let tiny = size("width:1px;height:0");
        assert_eq!((tiny.width, tiny.height), (Some(1.0), Some(0.0)));
        assert!(tiny.is_pixel() && tiny.display.is_none() && tiny.visible.is_none());
        assert!(!size("width:1px").is_pixel() && !size("width:1px;height:2px").is_pixel());
        assert_eq!(size("width:100px;max-width:1px").width, Some(1.0));
        assert_eq!(size("width:1in").width, Some(96.0));
        // No size at all, which is said: it could be any.
        let unknown = Size {
            maybe_wider: true,
            maybe_higher: true,
            ..Size::default()
        };
        assert_eq!(size("width:100%;height:auto"), unknown);
        let hidden = |css| {
            let size = size(css);
            size.display == Some(Display::Gone) || size.visible == Some(false)
        };
        for css in [
            "display:none",
            "visibility:hidden",
            "opacity:0",
            "opacity:5%",
            "display:none !important",
        ] {
            assert!(hidden(css), "{css}");
        }
        assert!(!hidden("display:block;opacity:.5"));
        // Only what is kept counts, and the last of two.
        assert!(!hidden("display:none foo("));
        assert!(!hidden("display:none;display:block"));
        assert_eq!(size("display:inline-block").display, Some(Display::Inline));
        assert_eq!(size("display:contents").display, Some(Display::Inline));
        let weak = size("width:1px;display:none");
        let strong = size("width:9px;visibility:visible");
        let both = weak.overridden_by(strong);
        assert_eq!(both.width, Some(9.0));
        assert_eq!(both.display, Some(Display::Gone));
        assert_eq!(both.visible, Some(true));
    }

    #[test]
    fn a_size_that_may_be_larger_is_told() {
        let larger = |css| {
            let size = read(css, &Policy::default()).1;
            (size.maybe_wider, size.maybe_higher)
        };
        for css in [
            "width:9px;height:1in",
            "max-width:100%;max-height:1px",
            "padding:0 0",
        ] {
            assert_eq!(larger(css), (false, false), "{css}");
        }
        for css in [
            "width:50%",
            "width:auto",
            "width:calc(1px * 9)",
            "width:1px;width:9px",
            "width:9px !important",
        ] {
            assert_eq!(larger(css), (true, false), "{css}");
        }
        for css in [
            "height:1px;height:9px",
            "min-height:9px",
            "padding:9px 0",
            "padding-top:.5em",
        ] {
            assert_eq!(larger(css), (false, true), "{css}");
        }
        for css in ["min-width:9px", "flex:1", "aspect-ratio:9"] {
            assert_eq!(larger(css), (true, true), "{css}");
        }
    }

    #[test]
    fn text_too_small_to_read_is_told() {
        for (css, readable) in [
            ("font-size:0", Some(false)),
            ("font-size:1px", Some(false)),
            ("font-size:0em", Some(false)),
            ("font:0/0 a", Some(false)),
            ("font:bold 1px/20px a", Some(false)),
            ("font:700 12px/1 a", Some(true)),
            ("font-size:12pt", Some(true)),
            ("font-size:small", Some(true)),
            ("font-size:.5em", None),
            ("font-size:80%", None),
            ("font-size:inherit", None),
        ] {
            assert_eq!(read(css, &Policy::default()).1.readable, readable, "{css}");
        }
    }

    #[test]
    fn nothing_unseen_can_be_clicked() {
        for (css, kept) in [
            ("opacity:0", "visibility:hidden"),
            ("opacity:0.05;color:red", "visibility:hidden;color:red"),
            ("opacity:.5", ""),
            ("opacity:calc(0)", ""),
            ("opacity:x", ""),
            ("color:transparent", ""),
            ("color:#0000", ""),
            ("color:#00000010", ""),
            ("color:#000f", "color:#000f"),
            ("color:rgba(0,0,0,0)", ""),
            ("color:rgb(0 0 0 / 0%)", ""),
            ("color:rgb(0 0 0 / calc(0))", ""),
            ("color:hsla(0,0%,0%,.5)", "color:hsla(0, 0%, 0%, 0.5)"),
            ("color:rgb(from rgb(0 0 0 / 0) r g b)", ""),
            ("color:color-mix(in srgb, red 1%, red 1%)", ""),
            ("background:transparent", "background:transparent"),
            ("background:rgba(0,0,0,0)", "background:rgba(0, 0, 0, 0)"),
        ] {
            assert_eq!(style(css), kept, "{css}");
        }
    }

    #[test]
    fn low_boxes_cut_off_what_does_not_fit() {
        for (css, kept) in [
            ("height:0", "height:0;overflow:hidden"),
            ("height:0;overflow:visible", "height:0;overflow:hidden"),
            (
                "max-height:0 !important;overflow:inherit",
                "max-height:0 !important;overflow:hidden",
            ),
            ("height:0;overflow:auto", "height:0;overflow:auto"),
            // The other direction only.
            (
                "height:0;overflow-x:clip",
                "height:0;overflow-x:clip;overflow:hidden",
            ),
            ("height:.5em", "height:0.5em;overflow:hidden"),
            ("height:0%", "height:0%;overflow:hidden"),
            (
                "height:calc(1px - 1px)",
                "height:calc(1px - 1px);overflow:hidden",
            ),
            ("height:40px", "height:40px"),
            ("height:100%;height:auto", "height:100%;height:auto"),
            ("overflow:visible", ""),
        ] {
            assert_eq!(style(css), kept, "{css}");
        }
    }
}
