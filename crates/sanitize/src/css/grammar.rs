//! Whether a browser takes a value, for the few properties that say what is seen (see [`super::sight`]). A value is only judged when
//! all of it is what the property may have; a browser that refuses one goes on with what was said before.

use cssparser::color::parse_named_color;

use super::value::{PICTURE, pixels};

/// What became of a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Judged<T> {
    Is(T),
    /// Every browser refuses it, so the declaration says nothing.
    Wrong,
    /// Nobody knows here.
    Unknown,
}

impl<T> Judged<T> {
    pub(super) fn known(self) -> Option<T> {
        match self {
            Self::Is(known) => Some(known),
            Self::Wrong | Self::Unknown => None,
        }
    }

    pub(super) fn map<U>(self, change: impl FnOnce(T) -> U) -> Judged<U> {
        match self {
            Self::Is(known) => Judged::Is(change(known)),
            Self::Wrong => Judged::Wrong,
            Self::Unknown => Judged::Unknown,
        }
    }
}

/// The words every property may have alone, but for `initial` (`true`).
pub(super) fn is_wide(value: &str) -> bool {
    matches!(
        value,
        "inherit" | "initial" | "unset" | "revert" | "revert-layer"
    )
}

/// A length, as far as it says something without the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Length {
    Pixels(f64),
    /// Of the size of the text.
    Times(f64),
    /// Of what is around it.
    Share(f64),
    /// Of the window, or worked out.
    Unsized,
}

impl Length {
    /// In pixels, when that is certain.
    pub(super) fn pixels(self) -> Option<f64> {
        match self {
            Self::Pixels(length) => Some(length),
            Self::Times(share) | Self::Share(share) if share == 0.0 => Some(0.0),
            _ => None,
        }
    }

    fn is_negative(self) -> bool {
        match self {
            Self::Pixels(length) | Self::Times(length) | Self::Share(length) => length < 0.0,
            Self::Unsized => false,
        }
    }

    pub(super) fn is_nothing(self) -> bool {
        self.pixels() == Some(0.0)
    }
}

/// A number and its unit, all of it.
fn number(value: &str) -> Option<(f64, &str)> {
    let end = value
        .find(|c: char| c == '%' || c.is_ascii_alphabetic())
        .unwrap_or(value.len());
    let (digits, unit) = value.split_at(end);
    let number = digits.parse::<f64>().ok()?;
    (number.is_finite() && (unit == "%" || unit.bytes().all(|b| b.is_ascii_alphabetic())))
        .then_some((number, unit))
}

fn begins_with_a_number(value: &str) -> bool {
    value.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-' | '+'))
        && number(value).is_some()
}

/// The parts of a value: what stands between spaces, with what is in brackets or quotes whole.
pub(super) fn parts(value: &str) -> Vec<&str> {
    split(value, ' ')
}

/// `value` where `at` stands outside of brackets and quotes. Empty parts are left out.
fn split(value: &str, at: char) -> Vec<&str> {
    let (mut depth, mut quoted, mut escaped, mut start) = (0_usize, false, false, 0);
    let mut found = Vec::new();
    for (place, c) in value.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            _ if quoted => {}
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c == at && depth == 0 => {
                found.push(value[start..place].trim());
                start = place + c.len_utf8();
            }
            _ => {}
        }
    }
    found.push(value[start..].trim());
    if at == ' ' {
        found.retain(|part| !part.is_empty());
    }
    found
}

/// One length or percentage.
pub(super) fn length(value: &str) -> Judged<Length> {
    if value.contains('(') {
        return Judged::Unknown;
    }
    let Some((number, unit)) = number(value) else {
        // Two words, or one that some browser may know.
        return if value.contains(' ') {
            Judged::Wrong
        } else {
            Judged::Unknown
        };
    };
    match unit {
        "" if number == 0.0 => Judged::Is(Length::Pixels(0.0)),
        "" | "deg" | "fr" | "grad" | "rad" | "turn" => Judged::Wrong,
        "%" => Judged::Is(Length::Share(number / 100.0)),
        "em" => Judged::Is(Length::Times(number)),
        "ex" | "ch" => Judged::Is(if number < 0.0 {
            Length::Times(number)
        } else {
            Length::Unsized
        }),
        unit => Judged::Is(match pixels(number, unit) {
            Some(length) => Length::Pixels(length),
            None if number < 0.0 => Length::Times(number),
            None => Length::Unsized,
        }),
    }
}

/// A length that is not negative: a width, a height, a padding, the size of a font.
pub(super) fn size(value: &str) -> Judged<Length> {
    match length(value) {
        Judged::Is(length) if length.is_negative() => Judged::Wrong,
        judged => judged,
    }
}

/// One to four of them, for the sides of a box: above, right, below, left.
pub(super) fn sides(value: &str) -> Judged<[Length; 4]> {
    let parts = parts(value);
    let mut sizes = Vec::with_capacity(4);
    for part in &parts {
        match size(part) {
            Judged::Is(length) => sizes.push(length),
            Judged::Wrong => return Judged::Wrong,
            Judged::Unknown => return Judged::Unknown,
        }
    }
    match *sizes {
        [all] => Judged::Is([all; 4]),
        [above, side] => Judged::Is([above, side, above, side]),
        [above, side, below] => Judged::Is([above, side, below, side]),
        [above, right, below, left] => Judged::Is([above, right, below, left]),
        _ => Judged::Wrong,
    }
}

/// A colour of its own, and how much it covers.
pub(super) fn colour(value: &str) -> Judged<([u8; 3], f64)> {
    if parts(value).len() != 1 || begins_with_a_number(value) {
        return Judged::Wrong;
    }
    if let Some(digits) = value.strip_prefix('#').filter(|digits| digits.is_ascii()) {
        return hash(digits).map_or(Judged::Wrong, Judged::Is);
    }
    if value == "transparent" {
        return Judged::Is(([0; 3], 0.0));
    }
    if let Some((name, inside)) = value
        .strip_suffix(')')
        .and_then(|value| value.split_once('('))
    {
        return function(name, inside);
    }
    parse_named_color(value).map_or(Judged::Unknown, |(red, green, blue)| {
        Judged::Is(([red, green, blue], 1.0))
    })
}

fn hash(digits: &str) -> Option<([u8; 3], f64)> {
    let step = match digits.len() {
        3 | 4 => 1,
        6 | 8 => 2,
        _ => return None,
    };
    let mut parts = [0, 0, 0, u8::MAX];
    for (part, at) in parts.iter_mut().zip((0..digits.len()).step_by(step)) {
        let one = u8::from_str_radix(&digits[at..at + step], 16).ok()?;
        *part = if step == 1 { one * 17 } else { one };
    }
    let [red, green, blue, covers] = parts;
    Some(([red, green, blue], f64::from(covers) / 255.0))
}

/// `rgb()` and `hsl()`, in the old way with commas and in the new one.
fn function(name: &str, inside: &str) -> Judged<([u8; 3], f64)> {
    let is_rgb = matches!(name, "rgb" | "rgba");
    if !(is_rgb || matches!(name, "hsl" | "hsla")) || inside.contains(['(', PICTURE]) {
        return Judged::Unknown;
    }
    let is_old = inside.contains(',');
    let mut parts: Vec<&str> = if is_old {
        inside.split(',').map(str::trim).collect()
    } else {
        let mut halves = inside.split('/').map(str::trim);
        let colour = halves.next().unwrap_or_default();
        let covers: Vec<_> = halves.collect();
        let colour: Vec<_> = colour.split_whitespace().collect();
        if colour.len() != 3 || covers.len() > 1 {
            // `from`, `none` and what comes after them.
            return if colour.iter().all(|part| number(part).is_some()) {
                Judged::Wrong
            } else {
                Judged::Unknown
            };
        }
        colour.into_iter().chain(covers).collect()
    };
    let covers = match parts.len() {
        3 => 1.0,
        4 => match parts.pop().and_then(number) {
            Some((covers, "")) => covers.clamp(0.0, 1.0),
            Some((covers, "%")) => (covers / 100.0).clamp(0.0, 1.0),
            Some(_) => return Judged::Wrong,
            None => return Judged::Unknown,
        },
        _ => return Judged::Wrong,
    };
    let mut numbers = [(0.0, ""); 3];
    for (number_of, part) in numbers.iter_mut().zip(&parts) {
        match number(part) {
            Some(known) => *number_of = known,
            None if is_old && !part.contains(['e', 'n']) => return Judged::Wrong,
            None => return Judged::Unknown,
        }
    }
    let shares = if is_rgb {
        let units = numbers.map(|(_, unit)| unit);
        match units {
            ["", "", ""] => numbers.map(|(number, _)| number / 255.0),
            ["%", "%", "%"] => numbers.map(|(number, _)| number / 100.0),
            units if units.iter().any(|unit| !matches!(*unit, "" | "%")) => return Judged::Wrong,
            _ if is_old => return Judged::Wrong,
            // The newest browsers mix them.
            _ => return Judged::Unknown,
        }
    } else {
        let [(turn, unit), (saturation, "%"), (light, "%")] = numbers else {
            return if is_old {
                Judged::Wrong
            } else {
                Judged::Unknown
            };
        };
        if !matches!(unit, "" | "deg") {
            return Judged::Unknown;
        }
        let saturation = (saturation / 100.0).clamp(0.0, 1.0);
        let light = (light / 100.0).clamp(0.0, 1.0);
        [0.0, 8.0, 4.0].map(|step| {
            let at = (step + turn / 30.0).rem_euclid(12.0);
            light - saturation * light.min(1.0 - light) * (at - 3.0).min(9.0 - at).clamp(-1.0, 1.0)
        })
    };
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Between 0 and 255.
    let byte = |share: f64| (share.clamp(0.0, 1.0) * 255.0).round() as u8;
    Judged::Is((shares.map(byte), covers))
}

/// The size of a font.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum FontSize {
    Pixels(f64),
    /// So many times that around it.
    Times(f64),
    Unknown,
}

/// `usual`: the size of text when nobody says it.
pub(super) fn font_size(value: &str, usual: f64) -> Judged<FontSize> {
    match value {
        "xx-small" | "x-small" | "small" | "medium" | "large" | "x-large" | "xx-large"
        | "xxx-large" | "initial" => return Judged::Is(FontSize::Pixels(usual)),
        "inherit" | "unset" => return Judged::Is(FontSize::Times(1.0)),
        "smaller" => return Judged::Is(FontSize::Times(0.83)),
        "larger" => return Judged::Is(FontSize::Times(1.2)),
        _ => {}
    }
    size(value).map(|size| match size {
        Length::Pixels(size) => FontSize::Pixels(size),
        Length::Times(times) | Length::Share(times) => FontSize::Times(times),
        Length::Unsized => FontSize::Unknown,
    })
}

/// What a `font` says of the size, and of the height of a line if it does. `None` for the fonts of the system and what is above.
pub(super) fn font(value: &str, usual: f64) -> Judged<Option<(FontSize, Option<&str>)>> {
    let parts = parts(value);
    if let [one] = *parts {
        if matches!(one, "inherit" | "unset" | "initial") {
            return font_size(one, usual).map(|size| Some((size, None)));
        }
        return if begins_with_a_number(one) || one.starts_with('"') {
            Judged::Wrong
        } else {
            Judged::Is(None)
        };
    }
    if value.contains('(') {
        return Judged::Unknown;
    }
    // Style, small capitals, weight and width, each once and in any order.
    let (mut said, mut normal, mut at) = ([false; 4], 0, 0);
    while let Some(part) = parts.get(at) {
        let kind = match *part {
            "normal" => {
                normal += 1;
                at += 1;
                continue;
            }
            "italic" | "oblique" => 0,
            "small-caps" => 1,
            "bold" | "bolder" | "lighter" => 2,
            "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed"
            | "semi-expanded" | "expanded" | "extra-expanded" | "ultra-expanded" => 3,
            weight => match number(weight) {
                Some((weight, "")) if (1.0..=1000.0).contains(&weight) => 2,
                // The angle of an `oblique`.
                Some((_, "deg" | "rad" | "grad" | "turn")) => return Judged::Unknown,
                _ => break,
            },
        };
        if std::mem::replace(&mut said[kind], true) {
            return Judged::Wrong;
        }
        at += 1;
    }
    if normal + said.iter().filter(|said| **said).count() > 4 {
        return Judged::Wrong;
    }
    let size = match parts.get(at).map(|size| font_size(size, usual)) {
        Some(Judged::Is(size)) if !is_wide(parts[at]) => size,
        Some(Judged::Unknown) => return Judged::Unknown,
        _ => return Judged::Wrong,
    };
    let (line, family) = match &parts[at + 1..] {
        ["/", line, family @ ..] => (Some(*line), family),
        family => (None, family),
    };
    match (line.map(line_height), families(family)) {
        (Some(Judged::Wrong), _) | (_, Judged::Wrong) => Judged::Wrong,
        (Some(Judged::Unknown), _) | (_, Judged::Unknown) => Judged::Unknown,
        (_, Judged::Is(())) => Judged::Is(Some((size, line))),
    }
}

/// Names of fonts between commas: a string, or words.
fn families(words: &[&str]) -> Judged<()> {
    if words.is_empty() {
        return Judged::Wrong;
    }
    let whole = words.join(" ");
    for name in split(&whole, ',') {
        let words = parts(name);
        let quoted = words.iter().filter(|word| word.starts_with('"')).count();
        if words.is_empty() || (quoted > 0 && words.len() > 1) || words.contains(&"/") {
            return Judged::Wrong;
        }
        if words.iter().any(|word| begins_with_a_number(word)) {
            return Judged::Wrong;
        }
        if let [word] = *words
            && (is_wide(word) || word == "default")
        {
            return Judged::Unknown;
        }
    }
    Judged::Is(())
}

/// How many times the size of the text; `None` when it does not say that.
pub(super) fn line_height(value: &str) -> Judged<Option<f64>> {
    match (value, number(value)) {
        ("normal" | "initial", _) => Judged::Is(Some(1.2)),
        (_, Some((times, _))) if times < 0.0 => Judged::Wrong,
        (_, Some((times, "" | "em"))) => Judged::Is(Some(times)),
        (_, Some((percent, "%"))) => Judged::Is(Some(percent / 100.0)),
        _ => size(value).map(|_| None),
    }
}

/// What a `background` lays behind the text, when all of it is understood.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Background {
    pub(super) colour: Option<([u8; 3], f64)>,
    /// It has a picture or a gradient.
    pub(super) pictured: bool,
    /// Its colour ends before the box does.
    pub(super) clipped: bool,
}

/// One layer, in the order people write; anything else is not known.
pub(super) fn background(value: &str) -> Option<Background> {
    if matches!(value, "initial" | "unset") {
        return Some(Background::default());
    }
    if is_wide(value) || split(value, ',').len() > 1 {
        return None;
    }
    let mut found = Background::default();
    let parts = parts(value);
    let (mut image, mut scroll, mut boxes) = (false, false, 0);
    let mut at = 0;
    while let Some(part) = parts.get(at) {
        let run = |fits: fn(&str) -> bool| parts[at..].iter().take_while(|part| fits(part)).count();
        let repeats = run(is_repeat);
        let places = run(is_position);
        if repeats > 0 {
            let is_whole = parts[at].starts_with("repeat-");
            let words = &parts[at..at + repeats];
            if repeats > 2
                || (repeats == 2 && words.iter().any(|word| word.starts_with("repeat-")))
                || parts[at + repeats..].iter().any(|part| is_repeat(part))
                || (is_whole && repeats > 1)
            {
                return None;
            }
            at += repeats;
        } else if places > 0 {
            if !is_place(&parts[at..at + places]) {
                return None;
            }
            at += places;
            if parts.get(at) == Some(&"/") {
                let sizes = parts[at + 1..]
                    .iter()
                    .take_while(|part| is_background_size(part))
                    .count();
                let is_word = parts[at + 1..]
                    .iter()
                    .take(sizes)
                    .any(|part| matches!(*part, "cover" | "contain"));
                if sizes == 0 || sizes > 2 || (is_word && sizes > 1) {
                    return None;
                }
                at += 1 + sizes;
            }
            if parts[at..].iter().any(|part| is_position(part)) {
                return None;
            }
        } else {
            at += 1;
            let first = match *part {
                "none" => !std::mem::replace(&mut image, true),
                "scroll" | "fixed" | "local" => !std::mem::replace(&mut scroll, true),
                "border-box" | "padding-box" | "content-box" => {
                    boxes += 1;
                    found.clipped |= *part == "content-box";
                    boxes <= 2
                }
                picture if picture.chars().eq([PICTURE]) => {
                    found.pictured = true;
                    !std::mem::replace(&mut image, true)
                }
                part => {
                    let colour = colour(part).known()?;
                    found.colour.replace(colour).is_none()
                }
            };
            if !first {
                return None;
            }
        }
    }
    Some(found)
}

fn is_repeat(part: &str) -> bool {
    matches!(
        part,
        "repeat" | "no-repeat" | "space" | "round" | "repeat-x" | "repeat-y"
    )
}

fn is_position(part: &str) -> bool {
    matches!(part, "left" | "right" | "top" | "bottom" | "center")
        || matches!(length(part), Judged::Is(_))
}

/// One or two of them; three and four are rare.
fn is_place(words: &[&str]) -> bool {
    let is_level = |word: &str| matches!(word, "left" | "right");
    let is_upright = |word: &str| matches!(word, "top" | "bottom");
    match *words {
        [_] => true,
        [one, other] => {
            !(is_level(one) && is_level(other))
                && !(is_upright(one) && (is_upright(other) || begins_with_a_number(other)))
                && !(begins_with_a_number(one) && is_level(other))
        }
        _ => false,
    }
}

fn is_background_size(part: &str) -> bool {
    matches!(part, "auto" | "cover" | "contain") || matches!(size(part), Judged::Is(_))
}

/// The shadows of a box: whether one lies inside, and how far those outside reach, in pixels. `None` when that is not known.
pub(super) fn box_shadow(value: &str) -> Option<(bool, f64)> {
    if matches!(value, "none" | "initial" | "unset") {
        return Some((false, 0.0));
    }
    let (mut inside, mut far) = (false, 0.0_f64);
    for shadow in split(value, ',') {
        let mut lengths = Vec::new();
        let (mut is_inside, mut has_colour, mut ended) = (false, false, false);
        for part in parts(shadow) {
            if let Judged::Is(length) = length(part) {
                if ended {
                    return None;
                }
                lengths.push(length.pixels()?);
                continue;
            }
            ended = !lengths.is_empty();
            if part == "inset" {
                if std::mem::replace(&mut is_inside, true) {
                    return None;
                }
            } else {
                let is_known = part == "currentcolor" || colour(part).known().is_some();
                if !is_known || std::mem::replace(&mut has_colour, true) {
                    return None;
                }
            }
        }
        let (blur, spread) = match lengths[..] {
            [_, _] => (0.0, 0.0),
            [_, _, blur] => (blur, 0.0),
            [_, _, blur, spread] => (blur, spread),
            _ => return None,
        };
        if blur < 0.0 {
            return None;
        }
        inside |= is_inside;
        if !is_inside {
            far = far.max(lengths[0].abs().max(lengths[1].abs()) + blur + spread);
        }
    }
    Some((inside, far))
}

/// Whether an `overflow` cuts off what does not fit: `hidden`, and the ways to scroll there.
pub(super) fn cuts(value: &str) -> bool {
    clips(value) && !value.contains("clip")
}

/// The same with `clip`, which cuts at an edge that can be moved.
pub(super) fn clips(value: &str) -> bool {
    let words = parts(value);
    (1..=2).contains(&words.len())
        && words
            .iter()
            .all(|word| matches!(*word, "hidden" | "scroll" | "auto" | "clip"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Judged<([u8; 3], f64)> = Judged::Is(([255; 3], 1.0));

    #[test]
    fn a_colour_is_whole_or_none() {
        for value in [
            "#fff",
            "#ffff",
            "#ffffff",
            "white",
            "rgb(255, 255, 255)",
            "rgb(255 255 255)",
            "rgb(300, 255, 255)",
            "rgb(100%, 100%, 100%)",
            "rgb(100% 100% 100% / 100%)",
            "rgba(255, 255, 255, 1)",
            "hsl(0, 0%, 100%)",
            "hsl(90deg 0% 100%)",
        ] {
            assert_eq!(colour(value), WHITE, "{value}");
        }
        for value in [
            "#ff",
            "#fff bogus",
            "#fff #fff",
            "0",
            "12px",
            "rgb(100%, 255, 255)",
            "rgb(255 / 255 / 255)",
            "rgb(255 255)",
            "rgb(255, 255)",
            "rgb(255, 255, 255 / 1)",
            "rgb(255, 255, 255, 1, 1)",
            "rgb(255px, 255px, 255px)",
            "hsl(0, 0, 100)",
        ] {
            assert_eq!(colour(value), Judged::Wrong, "{value}");
        }
        for value in [
            "bogus",
            "canvastext",
            "rgb(255 255 100%)",
            "rgb(none none none)",
            "rgb(from red r g b)",
            "hsl(0 0 100)",
            "hsl(1turn 0% 100%)",
            "oklch(1 0 0)",
        ] {
            assert_eq!(colour(value), Judged::Unknown, "{value}");
        }
    }

    #[test]
    fn a_size_is_not_negative_and_has_a_unit() {
        assert_eq!(size("0"), Judged::Is(Length::Pixels(0.0)));
        assert_eq!(size("12pt"), Judged::Is(Length::Pixels(16.0)));
        assert_eq!(size("50%"), Judged::Is(Length::Share(0.5)));
        assert_eq!(size("5vw"), Judged::Is(Length::Unsized));
        for value in [
            "-1px",
            "-5%",
            "-2em",
            "-1vw",
            "5",
            "0 0",
            "5px bogus",
            "3deg",
        ] {
            assert_eq!(size(value), Judged::Wrong, "{value}");
        }
        for value in ["auto", "bogus", "calc(0px)", "1px2"] {
            assert_eq!(size(value), Judged::Unknown, "{value}");
        }
        assert_eq!(sides("0 0 0"), Judged::Is([Length::Pixels(0.0); 4]));
        for value in ["-1px", "0 -1px", "0 0 0 0 0"] {
            assert_eq!(sides(value), Judged::Wrong, "{value}");
        }
        assert_eq!(sides("0 bogus"), Judged::Unknown);
    }

    #[test]
    fn a_font_has_a_size_and_then_a_family() {
        let is = |value| font(value, 16.0).known().flatten();
        let zero = FontSize::Pixels(0.0);
        assert_eq!(is("0 a"), Some((zero, None)));
        assert_eq!(is("0 / 0 a"), Some((zero, Some("0"))));
        assert_eq!(
            is("italic bold 2em / 1.5 \"A, B\", sans-serif"),
            Some((FontSize::Times(2.0), Some("1.5")))
        );
        assert_eq!(is("500 0 Open Sans, serif"), Some((zero, None)));
        for value in [
            "0",
            "0px",
            "-1px Arial",
            "0 14px Arial",
            "bold 0",
            "bold bold 0 a",
            "bold 700 0 a",
            "normal normal normal normal normal 0 a",
            "0 / -1 a",
            "0 / 0",
            "0 a, , b",
            "0 a \"b\"",
            "0 a 12px",
            "inherit a",
            "\"a\"",
        ] {
            assert_eq!(font(value, 16.0), Judged::Wrong, "{value}");
        }
        assert_eq!(font("caption", 16.0), Judged::Is(None));
        for value in ["oblique 9deg 0 a", "calc(0px) a", "bogus 0 a", "0 inherit"] {
            assert_eq!(font(value, 16.0), Judged::Unknown, "{value}");
        }
    }

    #[test]
    fn a_background_is_understood_whole() {
        let white = Some(([255; 3], 1.0));
        for value in [
            "#fff",
            "#fff none",
            "none no-repeat scroll center top #fff",
            "white repeat-x 0 0",
            "no-repeat space left 10px / cover #fff",
            "center / 10px auto padding-box border-box fixed white",
        ] {
            let found = background(value).unwrap_or_else(|| panic!("{value}"));
            assert_eq!((found.colour, found.pictured), (white, false), "{value}");
        }
        assert!(background("#fff content-box").is_some_and(|found| found.clipped));
        assert!(background("\0 #fff").is_some_and(|found| found.pictured));
        for value in [
            "#fff bogus",
            "#fff #fff",
            "#fff none none",
            "#fff left left",
            "#fff top 10px",
            "#fff 1px left",
            "#fff left #000 top",
            "left #fff top",
            "#fff / cover",
            "#fff left / cover cover",
            "#fff repeat-x repeat-y",
            "#fff scroll fixed",
            "#fff, #fff",
            "#fff text",
            "linear-gradient(#fff, #fff)",
            "inherit",
        ] {
            assert_eq!(background(value), None, "{value}");
        }
    }

    #[test]
    fn shadows_say_how_far_they_reach() {
        assert_eq!(box_shadow("none"), Some((false, 0.0)));
        assert_eq!(box_shadow("0 2px 4px #000"), Some((false, 6.0)));
        assert_eq!(
            box_shadow("inset 0 0 0 99px red, 1px 1px rgba(0, 0, 0, 0.5)"),
            Some((true, 1.0))
        );
        for value in [
            "0 0 bogus",
            "0",
            "0 0 -1px #000",
            "0 0 #000 0",
            "0 0 #000 #000",
            "none none",
            "0 2em",
        ] {
            assert_eq!(box_shadow(value), None, "{value}");
        }
    }

    #[test]
    fn other_values_that_are_not_whole() {
        assert!(cuts("hidden") && cuts("hidden auto"));
        assert!(clips("clip") && clips("auto") && !clips("bogus") && !clips("hidden bogus"));
        assert!(!cuts("hidden bogus") && !cuts("clip") && !cuts("hidden hidden hidden"));
        assert_eq!(line_height("1.5"), Judged::Is(Some(1.5)));
        assert_eq!(line_height("-1"), Judged::Wrong);
        assert_eq!(line_height("20px"), Judged::Is(None));
        assert_eq!(line_height("bogus"), Judged::Unknown);
    }
}
