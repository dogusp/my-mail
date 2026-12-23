//! The accent colour: the ten that can be chosen, and how a colour becomes what the interface draws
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

    /// `self` with `t` of `other` in it, channel by channel.
    fn mix(self, other: Self, t: f64) -> Self {
        let one = |a: u8, b: u8| to_channel(f64::from(a) + (f64::from(b) - f64::from(a)) * t);
        Self(
            one(self.0, other.0),
            one(self.1, other.1),
            one(self.2, other.2),
        )
    }

    /// WCAG's relative luminance.
    fn luminance(self) -> f64 {
        let linear = |channel: u8| {
            let value = f64::from(channel) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.0) + 0.7152 * linear(self.1) + 0.0722 * linear(self.2)
    }

    /// WCAG's contrast ratio of two colours, 1 to 21.
    #[must_use]
    pub fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a channel's range"
)]
fn to_channel(value: f64) -> u8 {
    value.round_ties_even().clamp(0.0, 255.0) as u8
}

/// Ubuntu's accent colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[allow(missing_docs, reason = "the names say it")]
pub enum AccentColour {
    Orange,
    #[default]
    Blue,
    Purple,
    Red,
    Magenta,
    Sage,
    Olive,
    WartyBrown,
    PrussianGreen,
    Yellow,
}

impl AccentColour {
    /// Every colour, in the order the settings show them.
    pub const ALL: [Self; 10] = [
        Self::Blue,
        Self::Orange,
        Self::Purple,
        Self::Red,
        Self::Magenta,
        Self::Sage,
        Self::Olive,
        Self::WartyBrown,
        Self::PrussianGreen,
        Self::Yellow,
    ];

    /// The word the settings file has for it.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Orange => "orange",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Red => "red",
            Self::Magenta => "magenta",
            Self::Sage => "sage",
            Self::Olive => "olive",
            Self::WartyBrown => "warty_brown",
            Self::PrussianGreen => "prussian_green",
            Self::Yellow => "yellow",
        }
    }

    /// Its name for people.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Orange => "Orange",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Red => "Red",
            Self::Magenta => "Magenta",
            Self::Sage => "Sage",
            Self::Olive => "Olive",
            Self::WartyBrown => "Warty Brown",
            Self::PrussianGreen => "Prussian Green",
            Self::Yellow => "Yellow",
        }
    }

    /// The colour itself, as its swatch shows it.
    #[must_use]
    pub const fn base(self) -> Rgb {
        match self {
            Self::Orange => Rgb(0xe9, 0x54, 0x20),
            Self::Blue => Rgb(0x00, 0x73, 0xe5),
            Self::Purple => Rgb(0x77, 0x64, 0xd8),
            Self::Red => Rgb(0xda, 0x34, 0x50),
            Self::Magenta => Rgb(0xb3, 0x4c, 0xb3),
            Self::Sage => Rgb(0x65, 0x7b, 0x69),
            Self::Olive => Rgb(0x4b, 0x85, 0x01),
            Self::WartyBrown => Rgb(0xb3, 0x91, 0x69),
            Self::PrussianGreen => Rgb(0x30, 0x82, 0x80),
            Self::Yellow => Rgb(0xc8, 0x88, 0x00),
        }
    }
}

/// What the interface draws with an accent colour in one theme (`docs/DESIGN.md` §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AccentTokens {
    /// Buttons, links, marks and the focus ring.
    pub accent: Rgb,
    /// Text and icons on `accent`.
    pub accent_on: Rgb,
    /// `accent` under the pointer.
    pub accent_hover: Rgb,
    /// What is selected.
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

/// The neutral colours of one theme that an accent is read on (`docs/DESIGN.md` §2.1).
struct Ground {
    window: Rgb,
    pane: Rgb,
    raised: Rgb,
    avatar: Rgb,
    text: Rgb,
    /// How much of `text` lies over what the pointer is on.
    hover: f64,
    accent_on: Rgb,
}

const DARK: Ground = Ground {
    window: Rgb(0x14, 0x17, 0x1c),
    pane: Rgb(0x1a, 0x1e, 0x24),
    raised: Rgb(0x23, 0x28, 0x30),
    avatar: Rgb(0x26, 0x2e, 0x3a),
    text: Rgb(0xe6, 0xe9, 0xef),
    hover: 0.07,
    accent_on: Rgb(0x0d, 0x0f, 0x12),
};

const LIGHT: Ground = Ground {
    window: Rgb(0xe1, 0xe4, 0xea),
    pane: Rgb(0xe9, 0xec, 0xf0),
    raised: Rgb(0xe9, 0xec, 0xf0),
    avatar: Rgb(0xd9, 0xdf, 0xe7),
    text: Rgb(0x23, 0x28, 0x31),
    hover: 0.06,
    accent_on: Rgb(0xff, 0xff, 0xff),
};

impl AccentTokens {
    /// The tokens for `base` in the dark or the light theme.
    #[must_use]
    pub fn of(base: Rgb, dark: bool) -> Self {
        let (ground, away) = if dark {
            (&DARK, Rgb::WHITE)
        } else {
            (&LIGHT, Rgb::BLACK)
        };
        let under_pointer = |under: Rgb| under.mix(ground.text, ground.hover);
        let read_on = [
            ground.raised,
            ground.avatar,
            under_pointer(ground.window),
            under_pointer(ground.pane),
        ];
        let accent_of = |strong: Rgb| {
            if dark {
                strong.mix(Rgb::WHITE, 0.25)
            } else {
                strong
            }
        };
        let reads = |strong: Rgb| {
            let accent = accent_of(strong);
            [ground.window, ground.pane]
                .iter()
                .all(|under| strong.contrast(*under) >= 4.8)
                && read_on.iter().all(|under| accent.contrast(*under) >= 4.5)
        };
        let strong = (0..100_u32)
            .map(|percent| base.mix(away, f64::from(percent) / 100.0))
            .find(|strong| reads(*strong))
            // White on dark and black on light always read.
            .unwrap_or(away);
        let accent = accent_of(strong);
        let selection = ground.pane.mix(strong, if dark { 0.30 } else { 0.18 });
        Self {
            accent,
            accent_on: ground.accent_on,
            accent_hover: if dark {
                accent.mix(Rgb::WHITE, 0.25)
            } else {
                accent.mix(Rgb::BLACK, 0.22)
            },
            selection,
            paper_selection: if dark {
                Self::of(base, false).selection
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

    /// The table of `docs/DESIGN.md` §2.3: `accent`, `accent_hover` and `selection`, dark and light.
    #[test]
    fn the_ten_are_as_designed() {
        let table = [
            (
                AccentColour::Blue,
                ["#62a9ef", "#89bef3", "#203f5f"],
                ["#005db9", "#004990", "#bfd2e6"],
            ),
            (
                AccentColour::Orange,
                ["#ef845e", "#f3a386", "#583026"],
                ["#a53c17", "#812f12", "#ddccc9"],
            ),
            (
                AccentColour::Purple,
                ["#aa9ee6", "#bfb6ec", "#3c3a5c"],
                ["#6051af", "#4b3f88", "#d0d0e4"],
            ),
            (
                AccentColour::Red,
                ["#e98798", "#eea5b2", "#56323c"],
                ["#b12a41", "#8a2133", "#dfc9d0"],
            ),
            (
                AccentColour::Magenta,
                ["#d08fd0", "#dcabdc", "#4c3553"],
                ["#8f3d8f", "#703070", "#d9ccdf"],
            ),
            (
                AccentColour::Sage,
                ["#9daba0", "#b6c0b8", "#374040"],
                ["#516254", "#3f4c42", "#ced3d4"],
            ),
            (
                AccentColour::Olive,
                ["#8eb25f", "#aac587", "#314326"],
                ["#3c6a01", "#2f5301", "#cad5c5"],
            ),
            (
                AccentColour::WartyBrown,
                ["#c6ac8e", "#d4c1aa", "#484039"],
                ["#715b42", "#584733", "#d3d2d1"],
            ),
            (
                AccentColour::PrussianGreen,
                ["#7bb0ae", "#9cc4c2", "#2a4245"],
                ["#266866", "#1e5150", "#c6d4d7"],
            ),
            (
                AccentColour::Yellow,
                ["#d6a640", "#e0bc70", "#4e3e19"],
                ["#805700", "#644400", "#d6d1c5"],
            ),
        ];
        assert_eq!(table.map(|(colour, ..)| colour), AccentColour::ALL);
        for (colour, dark, light) in table {
            for (expected, is_dark) in [(dark, true), (light, false)] {
                let tokens = AccentTokens::of(colour.base(), is_dark);
                let seen = [tokens.accent, tokens.accent_hover, tokens.selection];
                assert_eq!(seen.map(|one| one.to_string()), expected, "{colour:?}");
                assert_eq!(tokens.paper_selection.to_string(), light[2], "{colour:?}");
            }
        }
    }

    #[test]
    fn blue_gives_the_drawn_colours() {
        let text = |tokens: AccentTokens| {
            [
                tokens.accent,
                tokens.accent_on,
                tokens.accent_hover,
                tokens.selection,
            ]
            .map(|colour| colour.to_string())
        };
        let blue = AccentColour::default().base();
        assert_eq!(
            text(AccentTokens::of(blue, true)),
            ["#62a9ef", "#0d0f12", "#89bef3", "#203f5f"]
        );
        assert_eq!(
            text(AccentTokens::of(blue, false)),
            ["#005db9", "#ffffff", "#004990", "#bfd2e6"]
        );
        assert_eq!(AccentTokens::default(), AccentTokens::of(blue, false));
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
        assert_eq!((words.len(), names.len(), bases.len()), (10, 10, 10));
    }

    /// What `docs/DESIGN.md` §2.2 asks of the accent, for any colour a desktop may have.
    fn check(base: Rgb, dark: bool) {
        let ground = if dark { &DARK } else { &LIGHT };
        let tokens = AccentTokens::of(base, dark);
        let over = |under: Rgb| under.mix(ground.text, ground.hover);
        for under in [
            ground.window,
            ground.pane,
            ground.raised,
            ground.avatar,
            over(ground.window),
            over(ground.pane),
            tokens.accent_on,
        ] {
            let ratio = tokens.accent.contrast(under);
            assert!(ratio >= 4.5, "{base} on {under}: {ratio}");
        }
        for (text, under) in [
            (tokens.accent_on, tokens.accent_hover),
            (ground.text, tokens.selection),
        ] {
            let ratio = text.contrast(under);
            assert!(ratio >= 4.5, "{base}: {text} on {under}: {ratio}");
        }
    }

    #[test]
    fn the_ten_can_be_read() {
        for colour in AccentColour::ALL {
            check(colour.base(), true);
            check(colour.base(), false);
        }
    }

    proptest! {
        #[test]
        fn any_colour_of_a_desktop_can_be_read(red: u8, green: u8, blue: u8, dark: bool) {
            check(Rgb(red, green, blue), dark);
        }
    }
}
