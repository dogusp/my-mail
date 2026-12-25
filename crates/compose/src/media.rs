//! Whether the rules inside `@media` count, on a screen that is known only roughly.
//!
//! The sanitiser keeps questions about size and sharpness only. What a sender writes for phones asks for
//! less than any computer has, so for an ordinary screen most have a plain answer. Where it depends on the
//! screen there is none, and whoever asks decides what that means.

use cssparser::{ParseError, Parser, Token};

use crate::style::split_outside_strings;

/// From the least to the most that something measures.
type Range = (f64, f64);

/// The screens an answer has to be true for. Lengths are in CSS pixels.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Screen {
    /// Of the window.
    width: Range,
    device_width: Range,
    device_height: Range,
    /// Device pixels for each CSS pixel.
    sharpness: Range,
}

impl Screen {
    /// The window of a computer, from a small notebook's to a large screen's: what the reader of a message has in front of
    /// them. Decided on 2026-12-24. The largest width that newsletters call small is 1024 pixels, that of a tablet.
    pub(crate) const COMPUTER: Self = Self {
        width: (1100.0, 1920.0),
        device_width: (1280.0, 3840.0),
        device_height: (720.0, 2160.0),
        sharpness: (1.0, 3.0),
    };

    /// Everything a message is read on, from the smallest telephone.
    pub(crate) const ANY: Self = Self {
        width: (320.0, 10_000.0),
        device_width: (320.0, 10_000.0),
        device_height: (320.0, 10_000.0),
        sharpness: (0.75, 8.0),
    };

    /// Whether rules under `prelude` (`@media …`) count; `None` when it depends on the screen.
    pub(crate) fn fits(&self, prelude: &str) -> Option<bool> {
        let Some(queries) = prelude.strip_prefix("@media") else {
            return Some(false);
        };
        split_outside_strings(queries, ',')
            // One that is not understood matches nothing, as in a browser.
            .map(|query| self.query(&mut Parser::new(query)).unwrap_or(Some(false)))
            .reduce(|one, other| not(and(not(one), not(other))))
            .flatten()
    }

    fn query(&self, input: &mut Parser<'_>) -> Answer {
        let negated = input.try_parse(|input| {
            let first = input.expect_ident()?.clone();
            match &*first {
                "all" => Ok(false),
                "only" => input.expect_ident_matching("all").map(|()| false),
                _ => {
                    input.expect_ident_matching("all")?;
                    Ok(&*first == "not")
                }
            }
        });
        let Ok(negated) = negated else {
            return self.condition(input);
        };
        let mut answer = Some(true);
        if !input.is_exhausted() {
            input.expect_ident_matching("and")?;
            answer = self.condition(input)?;
        }
        Ok(if negated { not(answer) } else { answer })
    }

    /// `(…) and (…)`, `(…) or (…)`, `not (…)`.
    fn condition(&self, input: &mut Parser<'_>) -> Answer {
        if input
            .try_parse(|input| input.expect_ident_matching("not"))
            .is_ok()
        {
            let answer = self.in_parentheses(input)?;
            input.expect_exhausted()?;
            return Ok(not(answer));
        }
        let mut answer = self.in_parentheses(input)?;
        let mut joined = None;
        while !input.is_exhausted() {
            let word = input.expect_ident()?.clone();
            if joined.get_or_insert_with(|| word.clone()) != &word {
                return Err(ParseError::custom(()));
            }
            let other = self.in_parentheses(input)?;
            answer = match &*word {
                "and" => and(answer, other),
                "or" => not(and(not(answer), not(other))),
                _ => return Err(ParseError::custom(())),
            };
        }
        Ok(answer)
    }

    fn in_parentheses(&self, input: &mut Parser<'_>) -> Answer {
        input.expect_parenthesis_block()?;
        input.parse_nested_block(|input| {
            let start = input.state();
            match input.next().cloned() {
                Ok(Token::Ident(name)) if &*name != "not" => self.feature(&name, input),
                _ => {
                    input.reset(&start);
                    self.condition(input)
                }
            }
        })
    }

    /// What follows the `name` of a feature.
    fn feature(&self, name: &str, input: &mut Parser<'_>) -> Answer {
        let name = name.strip_prefix("-webkit-").unwrap_or(name);
        let (bound, what) = match name.split_once('-') {
            Some((bound @ ("min" | "max"), what)) => (bound, what),
            _ => ("", name),
        };
        let (measured, is_length) = match what {
            "width" => (self.width, true),
            "device-width" => (self.device_width, true),
            "device-height" => (self.device_height, true),
            "resolution" | "device-pixel-ratio" => (self.sharpness, false),
            _ => return Err(ParseError::custom(())),
        };
        if input.is_exhausted() {
            // Whether it is anything but nothing.
            return if bound.is_empty() {
                Ok(Some(true))
            } else {
                Err(ParseError::custom(()))
            };
        }
        input.expect_colon()?;
        let (value, unit) = match input.next()?.clone() {
            Token::Number { value, .. } => (value, String::new()),
            Token::Dimension { value, unit, .. } => (value, unit.to_ascii_lowercase()),
            _ => return Err(ParseError::custom(())),
        };
        let size = match (&*unit, is_length) {
            ("px", true) | ("dppx", false) => 1.0,
            ("em" | "rem", true) => 16.0,
            ("pt", true) => 96.0 / 72.0,
            ("in", true) => 96.0,
            ("cm", true) => 96.0 / 2.54,
            ("mm", true) => 96.0 / 25.4,
            ("dpi", false) => 1.0 / 96.0,
            ("dpcm", false) => 2.54 / 96.0,
            ("", false) if what == "device-pixel-ratio" => 1.0,
            ("", true) if value == 0.0 => 1.0,
            _ => return Err(ParseError::custom(())),
        };
        let value = f64::from(value) * size;
        let (least, most) = measured;
        let (always, never) = match bound {
            "min" => (value <= least, value > most),
            "max" => (value >= most, value < least),
            _ => (false, value < least || value > most),
        };
        Ok((always || never).then_some(always))
    }
}

/// `Err` for what is not understood, `None` for what depends on the screen.
type Answer = Result<Option<bool>, ParseError<()>>;

fn not(answer: Option<bool>) -> Option<bool> {
    answer.map(|answer| !answer)
}

/// Whether both are so. One that is not decides, whatever the other is.
pub(crate) fn and(one: Option<bool>, other: Option<bool>) -> Option<bool> {
    match (one, other) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use my_mail_sanitize::{Policy, sanitize};

    use super::*;

    /// The answers for a computer and for any screen, for a query as the sanitiser writes it.
    fn answers(query: &str) -> (Option<bool>, Option<bool>) {
        let html = format!("<style>@media {query}{{p{{color:red}}}}</style>");
        let safe = sanitize(&html, &Policy::default());
        let prelude = safe.css().split('{').next().unwrap();
        assert!(prelude.starts_with("@media "), "{query}: {prelude}");
        (Screen::COMPUTER.fits(prelude), Screen::ANY.fits(prelude))
    }

    #[test]
    fn a_computer_is_no_telephone() {
        let (yes, no) = (Some(true), Some(false));
        for (query, expected) in [
            ("all", (yes, yes)),
            ("screen", (yes, yes)),
            ("not screen", (no, no)),
            ("only screen and (max-width:600px)", (no, None)),
            ("screen and (max-device-width: 1024px)", (no, None)),
            ("(min-width:480px)", (yes, None)),
            ("(min-width:1px)", (yes, yes)),
            ("(min-width:0)", (yes, yes)),
            ("(max-width:99999px)", (yes, yes)),
            ("(max-width:100px)", (no, no)),
            ("(min-width:1200px)", (None, None)),
            ("(max-width:1400px)", (None, None)),
            ("(width:1200px)", (None, None)),
            ("(width:500px)", (no, None)),
            ("(width)", (yes, yes)),
            ("(min-width:30em)", (yes, None)),
            ("(max-width:15cm)", (no, None)),
            ("(max-width:150mm)", (no, None)),
            ("(max-width:6in)", (no, None)),
            ("(max-width:450pt)", (no, None)),
            ("(min-device-height:500px)", (yes, None)),
            ("(min-resolution:2dppx)", (None, None)),
            ("(min-resolution:9dppx)", (no, no)),
            ("(min-resolution:96dpi)", (yes, None)),
            ("(max-resolution:20dpcm)", (no, no)),
            ("(-webkit-min-device-pixel-ratio:0)", (yes, yes)),
            // One of several is enough.
            ("(max-width:600px), screen", (yes, yes)),
            ("(max-width:600px), (min-width:1200px)", (None, None)),
            ("not screen, (max-width:100px)", (no, no)),
            // Together.
            ("(max-width:600px) and (min-width:1200px)", (no, None)),
            ("(min-width:480px) and (min-width:1200px)", (None, None)),
            ("(max-width:600px) or (min-width:600px)", (yes, None)),
            ("not (max-width:600px)", (yes, None)),
            ("not screen and (max-width:600px)", (yes, None)),
            (
                "not ((max-width:600px) or (min-width:1200px))",
                (None, None),
            ),
            // Nothing a browser would take.
            ("(max-width:600)", (no, no)),
            ("not (max-width:600)", (no, no)),
            ("(max-width)", (no, no)),
            ("(min-resolution:9px)", (no, no)),
            ("(width) and (width) or (width)", (no, no)),
            ("(width) all", (no, no)),
            ("all all", (no, no)),
            ("only (width)", (no, no)),
        ] {
            assert_eq!(answers(query), expected, "{query}");
        }
    }

    #[test]
    fn other_rules_do_not_count() {
        for prelude in ["@supports (a:b)", "@media", "@media ", "@media x"] {
            assert_eq!(Screen::ANY.fits(prelude), Some(false), "{prelude}");
        }
    }
}
