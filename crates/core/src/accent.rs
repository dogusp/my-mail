//! The accent colour: the eight that can be chosen, and how a colour becomes what the interface draws
//! with (`docs/DESIGN.md` §2.3), so that text on it and in it can always be read.

use std::fmt;

/// A colour, eight bits for each of red, green and blue. It is written `#rrggbb`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

impl Rgb {
    const WHITE: Self = Self(255, 255, 255);
    const BLACK: Self = Self(0, 0, 0);

    /// The colour of the portal's `accent-color`: red, green and blue from 0 to 1. Anything
    /// outside that means "none", as the portal's specification says.
    #[must_use]
    pub fn from_portal(red: f64, green: f64, blue: f64) -> Option<Self> {
        let channel = |value: f64| {
            (0.0..=1.0)
                .contains(&value)
                .then(|| to_channel(value * 255.0))
        };
        Some(Self(channel(red)?, channel(green)?, channel(blue)?))
    }

    /// Whether white is easier to read on it than black.
    pub(crate) fn is_dark(self) -> bool {
        self.contrast(Self::WHITE) > self.contrast(Self::BLACK)
    }

    /// `self` with `t` of `other` in it, channel by channel.
    fn mix(self, other: Self, t: f64) -> Self {
        let one = |a: u8, b: u8| to_channel(f64::from(a) + (f64::from(b) - f64::from(a)) * t);
        Self(
            one(self.0, other.0),
            one(self.1, other.1),
            one(self.2, other.2),
        )
    }

    /// Red, green and blue as amounts of light, 0 to 1.
    fn linear(self) -> [f64; 3] {
        [self.0, self.1, self.2].map(|channel| linear(f64::from(channel) / 255.0))
    }

    /// WCAG's relative luminance.
    fn luminance(self) -> f64 {
        luminance(self.linear())
    }

    /// WCAG's contrast ratio of two colours, 1 to 21.
    #[must_use]
    pub fn contrast(self, other: Self) -> f64 {
        ratio(self.luminance(), other.luminance())
    }

    /// `self`, darker by steps until it `reads`: its hue stays, and so does as much of its chroma as
    /// a screen can show. Itself when it reads already, black when nothing darker does.
    fn deepen(self, reads: impl Fn(Self) -> bool) -> Self {
        const STEP: f64 = 0.002;
        if reads(self) {
            return self;
        }
        let full = Oklch::of(self);
        let steps = |from: f64| {
            (0_u32..)
                .map(move |step| from - STEP * f64::from(step))
                .take_while(|left| *left > 0.0)
        };
        steps(full.lightness)
            .skip(1)
            .filter_map(|lightness| {
                steps(full.chroma).chain([0.0]).find_map(|chroma| {
                    Oklch {
                        lightness,
                        chroma,
                        ..full
                    }
                    .to_rgb()
                })
            })
            .find(|darker| reads(*darker))
            .unwrap_or(Self::BLACK)
    }
}

/// The amount of light of a channel's value, both 0 to 1.
fn linear(value: f64) -> f64 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// WCAG's relative luminance of amounts of light.
fn luminance([red, green, blue]: [f64; 3]) -> f64 {
    0.2126 * red + 0.7152 * green + 0.0722 * blue
}

/// WCAG's contrast ratio of two luminances.
fn ratio(a: f64, b: f64) -> f64 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// A colour in OKLCH (Björn Ottosson's Oklab in polar form), where changing the lightness alone
/// looks like changing the lightness alone.
#[derive(Debug, Clone, Copy)]
struct Oklch {
    lightness: f64,
    chroma: f64,
    /// In radians.
    hue: f64,
}

impl Oklch {
    fn of(colour: Rgb) -> Self {
        let [red, green, blue] = colour.linear();
        let long =
            (0.412_221_470_8 * red + 0.536_332_536_3 * green + 0.051_445_992_9 * blue).cbrt();
        let medium =
            (0.211_903_498_2 * red + 0.680_699_545_1 * green + 0.107_396_956_6 * blue).cbrt();
        let short =
            (0.088_302_461_9 * red + 0.281_718_837_6 * green + 0.629_978_700_5 * blue).cbrt();
        let lightness = 0.210_454_255_3 * long + 0.793_617_785_0 * medium - 0.004_072_046_8 * short;
        let a = 1.977_998_495_1 * long - 2.428_592_205_0 * medium + 0.450_593_709_9 * short;
        let b = 0.025_904_037_1 * long + 0.782_771_766_2 * medium - 0.808_675_766_0 * short;
        Self {
            lightness,
            chroma: a.hypot(b),
            hue: b.atan2(a),
        }
    }

    /// The same colour in sRGB, or `None` when sRGB doesn't have it.
    fn to_rgb(self) -> Option<Rgb> {
        let (sin, cos) = self.hue.sin_cos();
        let (a, b) = (self.chroma * cos, self.chroma * sin);
        let long = (self.lightness + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
        let medium = (self.lightness - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
        let short = (self.lightness - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
        let channel = |light: f64| {
            (-Self::ROUNDING..=1.0 + Self::ROUNDING)
                .contains(&light)
                .then(|| {
                    to_channel(
                        255.0
                            * if light <= 0.003_130_8 {
                                12.92 * light
                            } else {
                                1.055 * light.powf(1.0 / 2.4) - 0.055
                            },
                    )
                })
        };
        Some(Rgb(
            channel(4.076_741_662_1 * long - 3.307_711_591_3 * medium + 0.230_969_929_2 * short)?,
            channel(-1.268_438_004_6 * long + 2.609_757_401_1 * medium - 0.341_319_396_5 * short)?,
            channel(-0.004_196_086_3 * long - 0.703_418_614_7 * medium + 1.707_614_701_0 * short)?,
        ))
    }

    /// The matrices have ten digits, so a grey comes out of them this far from grey.
    const ROUNDING: f64 = 1e-6;
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a channel's range"
)]
fn to_channel(value: f64) -> u8 {
    value.round_ties_even().clamp(0.0, 255.0) as u8
}

/// The accent colours that can be chosen: those of macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[allow(missing_docs, reason = "the names say it")]
pub enum AccentColour {
    #[default]
    Blue,
    Purple,
    Pink,
    Red,
    Orange,
    Yellow,
    Green,
    Graphite,
}

impl AccentColour {
    /// Every colour, in the order the settings show them.
    pub const ALL: [Self; 8] = [
        Self::Blue,
        Self::Purple,
        Self::Pink,
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Graphite,
    ];

    /// The word the settings file has for it.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Pink => "pink",
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Graphite => "graphite",
        }
    }

    /// The colour a settings file means by `word`. The five of Ubuntu's colours that were offered
    /// until 2026-12-23 and are gone are the nearest of today's.
    pub(crate) fn from_word(word: &str) -> Option<Self> {
        match word {
            "magenta" => Some(Self::Purple),
            "olive" | "prussian_green" => Some(Self::Green),
            "sage" => Some(Self::Graphite),
            "warty_brown" => Some(Self::Orange),
            _ => Self::ALL.into_iter().find(|colour| colour.as_str() == word),
        }
    }

    /// Its name for people.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Pink => "Pink",
            Self::Red => "Red",
            Self::Orange => "Orange",
            Self::Yellow => "Yellow",
            Self::Green => "Green",
            Self::Graphite => "Graphite",
        }
    }

    /// The colour itself, in the dark and in the light theme.
    #[must_use]
    pub const fn base(self) -> AccentBase {
        let (dark, light) = match self {
            Self::Blue => (Rgb(0x00, 0x91, 0xff), Rgb(0x00, 0x88, 0xff)),
            Self::Purple => (Rgb(0xdb, 0x34, 0xf2), Rgb(0xcb, 0x30, 0xe0)),
            Self::Pink => (Rgb(0xff, 0x37, 0x5f), Rgb(0xff, 0x2d, 0x55)),
            Self::Red => (Rgb(0xff, 0x42, 0x45), Rgb(0xff, 0x38, 0x3c)),
            Self::Orange => (Rgb(0xff, 0x92, 0x30), Rgb(0xff, 0x8d, 0x28)),
            Self::Yellow => (Rgb(0xff, 0xd6, 0x00), Rgb(0xff, 0xcc, 0x00)),
            Self::Green => (Rgb(0x30, 0xd1, 0x58), Rgb(0x34, 0xc7, 0x59)),
            Self::Graphite => (Rgb(0x8e, 0x8e, 0x93), Rgb(0x8e, 0x8e, 0x93)),
        };
        AccentBase { dark, light }
    }
}

/// A colour before it is made readable, in each theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AccentBase {
    /// In the dark theme.
    pub dark: Rgb,
    /// In the light theme.
    pub light: Rgb,
}

impl From<Rgb> for AccentBase {
    /// The desktop's colour is the same in both themes.
    fn from(colour: Rgb) -> Self {
        Self {
            dark: colour,
            light: colour,
        }
    }
}

/// What the interface draws with an accent colour in one theme (`docs/DESIGN.md` §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AccentTokens {
    /// Links, marks, lines and the focus ring. Never a fill with words on it.
    pub accent: Rgb,
    /// `accent` under the pointer.
    pub accent_hover: Rgb,
    /// The fill of primary buttons and of the chosen row, with `accent_on` on it.
    pub accent_fill: Rgb,
    /// A primary button under the pointer.
    pub accent_fill_hover: Rgb,
    /// A primary button while pressed.
    pub accent_fill_press: Rgb,
    /// Text and icons on `accent_fill`, and the mark on `control_on`.
    pub accent_on: Rgb,
    /// A switch, a check box or a round choice that is on. Only a mark stands on it, never words.
    pub control_on: Rgb,
    /// The quiet selection.
    pub selection: Rgb,
    /// The light theme's `selection`, for what is marked on white paper in either theme.
    pub paper_selection: Rgb,
}

impl Default for AccentTokens {
    /// Blue in the light theme.
    fn default() -> Self {
        Self::of(AccentColour::default().base(), false)
    }
}

/// The neutral colours of one theme that an accent is read on (`docs/DESIGN.md` §2.1), and how its
/// fill has to stand out from white words.
struct Ground {
    window: Rgb,
    pane: Rgb,
    raised: Rgb,
    avatar: Rgb,
    text: Rgb,
    /// White on `accent_fill`: the contrast of macOS's own selection.
    fill: f64,
}

const DARK: Ground = Ground {
    window: Rgb(0x32, 0x32, 0x32),
    pane: Rgb(0x1e, 0x1e, 0x1e),
    raised: Rgb(0x38, 0x38, 0x38),
    avatar: Rgb(0x3c, 0x3c, 0x3c),
    text: Rgb(0xe0, 0xe0, 0xe0),
    fill: 6.27,
};

const LIGHT: Ground = Ground {
    window: Rgb(0xec, 0xec, 0xec),
    pane: Rgb(0xff, 0xff, 0xff),
    raised: Rgb(0xfa, 0xfa, 0xfa),
    avatar: Rgb(0xe0, 0xe0, 0xe0),
    text: Rgb(0x24, 0x24, 0x24),
    fill: 5.37,
};

impl Ground {
    /// The luminance of `under` with the pointer over it: `text` at 18 of 255, the dark theme's
    /// `hover`. The light theme's own is a little weaker. It is not rounded to a channel's steps.
    fn under_pointer(&self, under: Rgb) -> f64 {
        const HOVER: f64 = 18.0 / 255.0;
        let one = |under: u8, text: u8| {
            let (under, text) = (f64::from(under), f64::from(text));
            linear((under + (text - under) * HOVER) / 255.0)
        };
        luminance([
            one(under.0, self.text.0),
            one(under.1, self.text.1),
            one(under.2, self.text.2),
        ])
    }

    /// Whether `accent` can be read everywhere it stands.
    fn reads(&self, accent: Rgb) -> bool {
        [self.window, self.pane]
            .iter()
            .all(|under| accent.contrast(*under) >= 4.8)
            && [self.raised, self.avatar]
                .iter()
                .all(|under| accent.contrast(*under) >= 4.5)
            && [self.window, self.pane]
                .iter()
                .all(|under| ratio(accent.luminance(), self.under_pointer(*under)) >= 4.5)
    }
}

/// `base` with the least of `away` in it, in hundredths, that `reads`; `away` when nothing before does.
fn mixed_until(base: Rgb, away: Rgb, reads: impl Fn(Rgb) -> bool) -> Rgb {
    (0..100_u32)
        .map(|percent| base.mix(away, f64::from(percent) / 100.0))
        .find(|colour| reads(*colour))
        .unwrap_or(away)
}

impl AccentTokens {
    /// The tokens for `base` in the dark or the light theme.
    #[must_use]
    pub fn of(base: impl Into<AccentBase>, dark: bool) -> Self {
        let both = base.into();
        let (ground, base) = if dark {
            (&DARK, both.dark)
        } else {
            (&LIGHT, both.light)
        };
        let white_on = |colour: Rgb| Rgb::WHITE.contrast(colour);
        // White on dark and black on light always read.
        let away = if dark { Rgb::WHITE } else { Rgb::BLACK };
        let accent = mixed_until(base, away, |colour| ground.reads(colour));
        let accent_fill = base.deepen(|colour| white_on(colour) >= ground.fill);
        let selection = ground.pane.mix(accent, if dark { 0.30 } else { 0.18 });
        Self {
            accent,
            accent_hover: accent.mix(away, if dark { 0.25 } else { 0.22 }),
            accent_fill,
            accent_fill_hover: accent_fill.mix(Rgb::WHITE, 0.07),
            accent_fill_press: accent_fill.mix(Rgb::BLACK, 0.11),
            accent_on: Rgb::WHITE,
            control_on: if dark {
                // A desktop's colour can be darker than the window it stands on.
                mixed_until(base, Rgb::WHITE, |colour| {
                    colour.contrast(ground.window) >= 3.5
                })
                .deepen(|colour| white_on(colour) >= 3.0)
            } else {
                accent_fill
            },
            selection: if dark {
                selection.deepen(|colour| ground.text.contrast(colour) >= 7.0)
            } else {
                selection
            },
            paper_selection: if dark {
                Self::of(both, false).selection
            } else {
                selection
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// The tables of `docs/DESIGN.md` §2.3: base, `accent`, `accent_hover`, `accent_fill`,
    /// `control_on` and `selection`, dark and light.
    #[test]
    fn the_eight_are_as_designed() {
        let table = [
            (
                AccentColour::Blue,
                [
                    "#0091ff", "#47b0ff", "#75c4ff", "#0161ae", "#0091ff", "#2a4a62",
                ],
                [
                    "#0088ff", "#0062b8", "#004c90", "#036ac9", "#036ac9", "#d1e3f2",
                ],
            ),
            (
                AccentColour::Purple,
                [
                    "#db34f2", "#e981f7", "#eea0f9", "#a600ba", "#db34f2", "#5b3c5f",
                ],
                [
                    "#cb30e0", "#a226b3", "#7e1e8c", "#b605cb", "#b605cb", "#eed8f1",
                ],
            ),
            (
                AccentColour::Pink,
                [
                    "#ff375f", "#ff839c", "#ffa2b5", "#c1013d", "#ff375f", "#623c44",
                ],
                [
                    "#ff2d55", "#bd213f", "#931a31", "#d4023e", "#d4023e", "#f3d7dc",
                ],
            ),
            (
                AccentColour::Red,
                [
                    "#ff4245", "#ff8486", "#ffa3a4", "#c3021e", "#ff4245", "#623d3d",
                ],
                [
                    "#ff383c", "#ba292c", "#912022", "#d60520", "#d60520", "#f3d8d9",
                ],
            ),
            (
                AccentColour::Orange,
                [
                    "#ff9230", "#ff9230", "#ffad64", "#934d02", "#e17906", "#614022",
                ],
                [
                    "#ff8d28", "#915017", "#713e12", "#a45504", "#a45504", "#ebe0d5",
                ],
            ),
            (
                AccentColour::Yellow,
                [
                    "#ffd600", "#ffd600", "#ffe040", "#715e01", "#af9308", "#534703",
                ],
                [
                    "#ffcc00", "#755e00", "#5b4900", "#836703", "#836703", "#e6e2d1",
                ],
            ),
            (
                AccentColour::Green,
                [
                    "#30d158", "#30d158", "#64dc82", "#016f26", "#04ac3f", "#1f512c",
                ],
                [
                    "#34c759", "#1d6f32", "#175727", "#027b2d", "#027b2d", "#d6e5da",
                ],
            ),
            (
                AccentColour::Graphite,
                [
                    "#8e8e93", "#a9a9ad", "#bebec2", "#5f5f64", "#8e8e93", "#474748",
                ],
                [
                    "#8e8e93", "#626265", "#4c4c4f", "#6a6a6f", "#6a6a6f", "#e3e3e3",
                ],
            ),
        ];
        assert_eq!(table.map(|(colour, ..)| colour), AccentColour::ALL);
        for (colour, dark, light) in table {
            for (expected, is_dark) in [(dark, true), (light, false)] {
                let base = colour.base();
                let tokens = AccentTokens::of(base, is_dark);
                let seen = [
                    if is_dark { base.dark } else { base.light },
                    tokens.accent,
                    tokens.accent_hover,
                    tokens.accent_fill,
                    tokens.control_on,
                    tokens.selection,
                ];
                assert_eq!(seen.map(|one| one.to_string()), expected, "{colour:?}");
                assert_eq!(tokens.paper_selection.to_string(), light[5], "{colour:?}");
                assert_eq!(tokens.accent_on, Rgb::WHITE);
            }
        }
    }

    /// The last column of the same tables: `accent` on its worst ground, white on its worst button.
    #[test]
    fn the_lowest_contrasts_are_as_designed() {
        let table = [
            (AccentColour::Blue, ("4.5", "5.5"), ("4.6", "4.8")),
            (AccentColour::Purple, ("4.6", "5.8"), ("4.6", "5.1")),
            (AccentColour::Pink, ("4.6", "5.9"), ("4.6", "5.1")),
            (AccentColour::Red, ("4.5", "5.9"), ("4.6", "5.1")),
            (AccentColour::Orange, ("4.8", "5.5"), ("4.7", "4.7")),
            (AccentColour::Yellow, ("7.6", "5.4"), ("4.7", "4.6")),
            (AccentColour::Green, ("5.3", "5.5"), ("4.7", "4.8")),
            (AccentColour::Graphite, ("4.6", "5.4"), ("4.6", "4.6")),
        ];
        for (colour, dark, light) in table {
            for (expected, is_dark) in [(dark, true), (light, false)] {
                let tokens = AccentTokens::of(colour.base(), is_dark);
                let lowest = |ratios: Vec<f64>| ratios.into_iter().fold(f64::INFINITY, f64::min);
                let accent = lowest(
                    accent_grounds(is_dark)
                        .map(|under| tokens.accent.contrast(under))
                        .to_vec(),
                );
                let white = lowest(
                    fills(&tokens)
                        .map(|fill| Rgb::WHITE.contrast(fill))
                        .to_vec(),
                );
                assert_eq!(
                    (format!("{accent:.1}"), format!("{white:.1}")),
                    (expected.0.to_owned(), expected.1.to_owned()),
                    "{colour:?}, dark: {is_dark}"
                );
            }
        }
    }

    #[test]
    fn a_primary_button_has_three_fills() {
        let fills = |dark| {
            let tokens = AccentTokens::of(AccentColour::default().base(), dark);
            fills(&tokens).map(|colour| colour.to_string())
        };
        assert_eq!(fills(true), ["#0161ae", "#136cb4", "#01569b"]);
        assert_eq!(fills(false), ["#036ac9", "#1574cd", "#035eb3"]);
        assert_eq!(
            AccentTokens::default(),
            AccentTokens::of(AccentColour::Blue.base(), false)
        );
    }

    #[test]
    fn deepening_keeps_what_reads_and_ends_in_black() {
        let grey = Rgb(0x80, 0x80, 0x80);
        assert_eq!(grey.deepen(|_| true), grey);
        assert_eq!(grey.deepen(|_| false), Rgb::BLACK);
        assert_eq!(Rgb::BLACK.deepen(|_| false), Rgb::BLACK);
        // A grey stays one.
        let darker = grey.deepen(|colour| Rgb::WHITE.contrast(colour) >= 7.0);
        assert!(darker.0 == darker.1 && darker.1 == darker.2, "{darker}");
        assert!(Rgb::WHITE.contrast(darker) < 7.1);
    }

    #[test]
    fn the_desktops_colour_is_taken_only_when_it_is_one() {
        assert_eq!(Rgb::from_portal(0.0, 0.5, 1.0), Some(Rgb(0, 128, 255)));
        for (red, green, blue) in [
            (-0.1, 0.5, 0.5),
            (0.5, 1.1, 0.5),
            (0.5, 0.5, f64::NAN),
            (f64::INFINITY, 0.0, 0.0),
        ] {
            assert_eq!(Rgb::from_portal(red, green, blue), None);
        }
    }

    #[test]
    fn every_colour_has_a_word_and_a_name_of_its_own() {
        use std::collections::HashSet;
        let words: HashSet<_> = AccentColour::ALL.iter().map(|c| c.as_str()).collect();
        let names: HashSet<_> = AccentColour::ALL.iter().map(|c| c.name()).collect();
        let bases: HashSet<_> = AccentColour::ALL.iter().map(|c| c.base()).collect();
        assert_eq!((words.len(), names.len(), bases.len()), (8, 8, 8));
        for colour in AccentColour::ALL {
            assert_eq!(AccentColour::from_word(colour.as_str()), Some(colour));
        }
    }

    #[test]
    fn a_colour_that_is_gone_is_the_nearest() {
        for (word, colour) in [
            ("magenta", Some(AccentColour::Purple)),
            ("olive", Some(AccentColour::Green)),
            ("prussian_green", Some(AccentColour::Green)),
            ("sage", Some(AccentColour::Graphite)),
            ("warty_brown", Some(AccentColour::Orange)),
            ("Magenta", None),
            ("", None),
        ] {
            assert_eq!(AccentColour::from_word(word), colour, "{word}");
        }
    }

    fn ground(dark: bool) -> &'static Ground {
        if dark { &DARK } else { &LIGHT }
    }

    /// Everything `accent` stands on as text; the pointer's overlay as Qt draws it.
    fn accent_grounds(dark: bool) -> [Rgb; 6] {
        let ground = ground(dark);
        let hover = if dark { 18.0 } else { 15.0 } / 255.0;
        let over = |under: Rgb| under.mix(ground.text, hover);
        [
            ground.window,
            ground.pane,
            ground.raised,
            ground.avatar,
            over(ground.window),
            over(ground.pane),
        ]
    }

    fn fills(tokens: &AccentTokens) -> [Rgb; 3] {
        [
            tokens.accent_fill,
            tokens.accent_fill_hover,
            tokens.accent_fill_press,
        ]
    }

    /// What `docs/DESIGN.md` §2.2 and §2.3 ask of the accent, for any colour a desktop may have.
    fn check(base: AccentBase, dark: bool) {
        let ground = ground(dark);
        let tokens = AccentTokens::of(base, dark);
        for (index, under) in accent_grounds(dark).into_iter().enumerate() {
            let least = if index < 2 { 4.8 } else { 4.5 };
            let ratio = tokens.accent.contrast(under);
            assert!(ratio >= least, "{base:?} on {under}: {ratio}");
        }
        for fill in fills(&tokens) {
            let ratio = tokens.accent_on.contrast(fill);
            assert!(ratio >= 4.5, "{base:?}: white on {fill}: {ratio}");
        }
        let text = ground.text.contrast(tokens.selection);
        assert!(
            text >= 7.0,
            "{base:?}: text on {}: {text}",
            tokens.selection
        );
        for (beside, what) in [
            (tokens.accent_on, "its mark"),
            (ground.window, "the window"),
        ] {
            let ratio = tokens.control_on.contrast(beside);
            assert!(
                ratio >= 3.0,
                "{base:?}: {} and {what}: {ratio}",
                tokens.control_on
            );
        }
    }

    #[test]
    fn the_eight_can_be_read() {
        for colour in AccentColour::ALL {
            check(colour.base(), true);
            check(colour.base(), false);
        }
    }

    #[test]
    fn the_ends_of_every_channel_can_be_read() {
        let ends = [0, 255];
        for red in ends {
            for green in ends {
                for blue in ends {
                    check(Rgb(red, green, blue).into(), true);
                    check(Rgb(red, green, blue).into(), false);
                }
            }
        }
    }

    proptest! {
        #[test]
        fn any_colour_of_a_desktop_can_be_read(red: u8, green: u8, blue: u8, dark: bool) {
            check(Rgb(red, green, blue).into(), dark);
        }
    }
}
