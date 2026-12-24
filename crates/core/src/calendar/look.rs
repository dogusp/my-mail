//! How calendars are told apart: a colour and a shape for each. Both are given once and stored with the calendar, so none
//! changes its look because another one came.

use my_mail_model::Rgb;

use crate::words::CATEGORY_COLOURS;

/// The shapes, in the order calendars are given them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs, reason = "the names say it")]
pub enum Shape {
    Square,
    Diamond,
    Triangle,
    Ring,
    Hexagon,
    Cross,
}

/// All shapes.
pub const SHAPES: [Shape; 6] = [
    Shape::Square,
    Shape::Diamond,
    Shape::Triangle,
    Shape::Ring,
    Shape::Hexagon,
    Shape::Cross,
];

/// The colours calendars have, by their names in `Theme`: eight of the categories' colours that are far from each other, in the
/// order calendars are given them.
pub const SWATCHES: [&str; 8] = [
    "blue",
    "orange",
    "green",
    "purple",
    "teal",
    "red",
    "yellow",
    "cranberry",
];

/// What each of them is, as in the dark theme: what a server is told, and what its colours are compared with.
const SHADES: [Rgb; 8] = [
    Rgb([0x59, 0x99, 0xe6]),
    Rgb([0xef, 0x7b, 0x1c]),
    Rgb([0x45, 0xab, 0x4b]),
    Rgb([0xa8, 0x86, 0xe1]),
    Rgb([0x1c, 0xa8, 0x9d]),
    Rgb([0xe9, 0x72, 0x76]),
    Rgb([0xe8, 0xc4, 0x00]),
    Rgb([0xdf, 0x74, 0xa6]),
];

/// How a calendar looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Look {
    /// Its colour, as a place in [`SWATCHES`].
    pub swatch: usize,
    /// Its shape.
    pub shape: Shape,
}

impl Look {
    /// The name of its colour in `Theme`.
    #[must_use]
    pub fn colour(&self) -> &'static str {
        SWATCHES.get(self.swatch).copied().unwrap_or(SWATCHES[0])
    }

    /// The name of its colour as it is shown: "Teal".
    #[must_use]
    pub fn colour_name(&self) -> &'static str {
        CATEGORY_COLOURS
            .iter()
            .find(|(id, ..)| *id == self.colour())
            .map_or("", |(_, name, _)| name)
    }

    /// Its colour, to store it or to tell a server.
    #[must_use]
    pub fn rgb(&self) -> Rgb {
        SHADES.get(self.swatch).copied().unwrap_or(SHADES[0])
    }
}

/// A colour as the eye sees it (Oklab, Björn Ottosson 2020): equal distances look equally far.
fn seen(Rgb(channels): Rgb) -> [f64; 3] {
    let [red, green, blue] = channels.map(|channel| {
        let value = f64::from(channel) / 255.0;
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    });
    let mix =
        |weights: [f64; 3]| weights[0].mul_add(red, weights[1].mul_add(green, weights[2] * blue));
    let long = mix([0.412_221_470_8, 0.536_332_536_3, 0.051_445_994_9]).cbrt();
    let middle = mix([0.211_903_498_2, 0.680_699_545_1, 0.107_396_956_6]).cbrt();
    let short = mix([0.088_302_461_9, 0.281_718_837_6, 0.629_978_700_5]).cbrt();
    let of = |weights: [f64; 3]| {
        weights[0].mul_add(long, weights[1].mul_add(middle, weights[2] * short))
    };
    [
        of([0.210_454_255_3, 0.793_617_785_0, -0.004_072_046_8]),
        of([1.977_998_495_1, -2.428_592_205_0, 0.450_593_709_9]),
        of([0.025_904_037_1, 0.782_771_766_2, -0.808_675_766_0]),
    ]
}

/// The place in [`SWATCHES`] of the colour that looks most like a server's. How light it is counts for less than its hue, as
/// a pale and a deep blue are both blue.
#[must_use]
pub fn nearest_swatch(colour: Rgb) -> usize {
    let own = seen(colour);
    let distance = |shade: Rgb| {
        let other = seen(shade);
        let light = (own[0] - other[0]) / 3.0;
        let (red, yellow) = (own[1] - other[1], own[2] - other[2]);
        light.mul_add(light, red.mul_add(red, yellow * yellow))
    };
    let distances = SHADES.iter().map(|shade| distance(*shade)).enumerate();
    distances
        .min_by(|(_, one), (_, other)| one.total_cmp(other))
        .map_or(0, |(place, _)| place)
}

/// The looks of calendars in the order of their list. Of each is given what is known: the look it was given before, and the
/// colour its server says. What is missing is chosen so that no two look alike as long as that can be.
#[must_use]
pub fn looks(known: &[(Option<Look>, Option<Rgb>)]) -> Vec<Look> {
    let mut found: Vec<Option<Look>> = known.iter().map(|(look, _)| *look).collect();
    for (index, (look, colour)) in known.iter().enumerate() {
        if look.is_some() {
            continue;
        }
        let taken = |look: Look| found.iter().flatten().filter(|one| **one == look).count();
        let shaped = |shape| {
            let same = found.iter().flatten().filter(|one| one.shape == shape);
            same.count()
        };
        let coloured = |swatch| {
            let same = found.iter().flatten().filter(|one| one.swatch == swatch);
            same.count()
        };
        let swatch = colour.map(nearest_swatch);
        // The least used of each, the first of these; and never one that another calendar has as a whole, if there is a free one.
        let chosen = SHAPES
            .into_iter()
            .enumerate()
            .flat_map(|(order, shape)| {
                (0..SWATCHES.len()).map(move |swatch| (order, Look { swatch, shape }))
            })
            .filter(|(_, look)| swatch.is_none_or(|swatch| look.swatch == swatch))
            .min_by_key(|(order, look)| {
                (
                    taken(*look),
                    shaped(look.shape),
                    coloured(look.swatch),
                    *order,
                    look.swatch,
                )
            });
        found[index] = chosen.map(|(_, look)| look);
    }
    let first = Look {
        swatch: 0,
        shape: Shape::Square,
    };
    found
        .into_iter()
        .map(|look| look.unwrap_or(first))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use proptest::prelude::*;

    use super::*;

    #[test]
    fn a_colour_of_ours_is_itself_and_has_a_name() {
        for (swatch, shade) in SHADES.into_iter().enumerate() {
            assert_eq!(nearest_swatch(shade), swatch, "{}", SWATCHES[swatch]);
            let look = Look {
                swatch,
                shape: Shape::Ring,
            };
            assert_eq!(look.rgb(), shade);
            assert_ne!(look.colour_name(), "");
        }
        let teal = Look {
            swatch: 4,
            shape: Shape::Square,
        };
        assert_eq!((teal.colour(), teal.colour_name()), ("teal", "Teal"));
    }

    #[test]
    fn a_server_s_colour_is_the_one_it_looks_like() {
        for (rgb, name) in [
            ([0x00, 0x00, 0xff], "blue"),
            ([0x9f, 0xc6, 0xe7], "blue"),
            ([0x0f, 0x6c, 0xbd], "blue"),
            ([0xff, 0x00, 0x00], "red"),
            ([0x00, 0x80, 0x00], "green"),
            ([0x7b, 0xd1, 0x48], "green"),
            ([0xfa, 0xd1, 0x65], "yellow"),
            ([0xff, 0xad, 0x46], "orange"),
            ([0x42, 0xd6, 0x92], "green"),
            ([0x9a, 0x9c, 0xff], "purple"),
            ([0xf6, 0x91, 0xb2], "cranberry"),
            ([0x00, 0x80, 0x80], "teal"),
        ] {
            assert_eq!(SWATCHES[nearest_swatch(Rgb(rgb))], name, "{rgb:02x?}");
        }
    }

    #[test]
    fn the_first_calendars_get_the_shapes_in_order() {
        let looks = looks(&[(None, None); 7]);
        let shapes: Vec<Shape> = looks.iter().map(|look| look.shape).collect();
        assert_eq!(shapes[..6], SHAPES);
        assert_eq!(shapes[6], Shape::Square);
        assert_ne!(looks[6].swatch, looks[0].swatch);
    }

    #[test]
    fn what_a_calendar_has_it_keeps() {
        let own = Look {
            swatch: 3,
            shape: Shape::Cross,
        };
        let blue = Some(Rgb([0, 0, 255]));
        let looks = looks(&[(None, blue), (Some(own), blue), (None, blue)]);
        assert_eq!(looks[1], own);
        assert_eq!((looks[0].colour(), looks[2].colour()), ("blue", "blue"));
        assert_ne!(looks[0].shape, looks[2].shape);
    }

    proptest! {
        #[test]
        fn calendars_look_different_as_long_as_they_can(
            colours in proptest::collection::vec(proptest::option::of(any::<[u8; 3]>()), 0..20),
            at in 0_usize..20,
        ) {
            let known: Vec<_> = colours.iter().map(|colour| (None, colour.map(Rgb))).collect();
            let given = looks(&known);
            for swatch in 0..SWATCHES.len() {
                let same: Vec<_> = given.iter().filter(|look| look.swatch == swatch).collect();
                let shapes: HashSet<_> = same.iter().map(|look| look.shape).collect();
                prop_assert_eq!(shapes.len(), same.len().min(SHAPES.len()));
            }
            // One more changes none of them.
            let mut more: Vec<_> = known
                .iter()
                .zip(&given)
                .map(|((_, colour), look)| (Some(*look), *colour))
                .collect();
            let at = at.min(more.len());
            more.insert(at, (None, None));
            let mut now = looks(&more);
            now.remove(at);
            prop_assert_eq!(now, given);
        }
    }
}
