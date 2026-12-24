//! The colours of labels as my-mail's 25, and back.
//!
//! Gmail takes 113 colours. Each of ours has one of them, which is what is sent and what comes back as the same; any other is shown as
//! the nearest, and a label without one is grey, as Gmail shows it.

use my_mail_gmail::LabelColor;
use my_mail_model::CategoryColour;

/// What each preset is at Gmail, by its number (Microsoft's order).
const PRESETS: [u32; CategoryColour::COUNT as usize] = [
    0x00fb_4c2f, // red
    0x00ff_ad47, // orange
    0x00cf_8933, // brown
    0x00fa_d165, // yellow
    0x0016_a766, // green
    0x002d_a2bb, // teal
    0x00aa_8831, // olive
    0x004a_86e8, // blue
    0x00a4_79e2, // purple
    0x00e0_7798, // cranberry
    0x00b6_cff5, // steel
    0x000d_3472, // dark steel
    0x0099_9999, // grey
    0x0066_6666, // dark grey
    0x0000_0000, // black
    0x0082_2111, // dark red
    0x00ff_7537, // dark orange
    0x007a_4706, // dark brown
    0x00d5_ae49, // dark yellow
    0x000b_804b, // dark green
    0x000d_3b44, // dark teal
    0x0068_4e07, // dark olive
    0x001c_4587, // dark blue
    0x0041_236d, // dark purple
    0x0083_334c, // dark cranberry
];
/// A label cannot lose its colour again, so this one says that the user wants none.
const NONE: u32 = 0x00cc_cccc;
const WHITE: u32 = 0x00ff_ffff;
const BLACK: u32 = 0;

fn channels(colour: u32) -> [i64; 3] {
    let [_, red, green, blue] = colour.to_be_bytes();
    [red, green, blue].map(i64::from)
}

/// How different two colours look, by the "redmean" approximation: the eye sees green best, and red and blue by how red it is.
fn distance(one: u32, other: u32) -> i64 {
    let ([r1, g1, b1], [r2, g2, b2]) = (channels(one), channels(other));
    let mean = i64::midpoint(r1, r2);
    let (red, green, blue) = (r1 - r2, g1 - g2, b1 - b2);
    (512 + mean) * red * red / 256 + 4 * green * green + (767 - mean) * blue * blue / 256
}

/// Whether it has next to no hue. Such a one is only ever compared with its like: beside a dark blue-green, black can be the farther
/// one from a nearly black grey.
fn is_grey(colour: u32) -> bool {
    let [red, green, blue] = channels(colour);
    red.max(green).max(blue) - red.min(green).min(blue) <= 12
}

/// The number of grey.
const GREY: u8 = 12;

/// A label's colour as one of my-mail's.
pub(super) fn from_gmail(colour: Option<LabelColor>) -> CategoryColour {
    let number = match colour.map(LabelColor::background) {
        None => Some(GREY),
        Some(NONE) => None,
        Some(background) => (0..CategoryColour::COUNT)
            .zip(PRESETS)
            .filter(|(_, preset)| is_grey(*preset) == is_grey(background))
            .min_by_key(|(_, preset)| distance(*preset, background))
            .map(|(number, _)| number),
    };
    number
        .and_then(CategoryColour::preset)
        .unwrap_or(CategoryColour::NONE)
}

/// One of my-mail's colours at Gmail, with the text that can be read on it.
pub(super) fn to_gmail(colour: CategoryColour) -> Option<LabelColor> {
    let background = colour
        .number()
        .and_then(|number| PRESETS.get(usize::from(number)))
        .copied()
        .unwrap_or(NONE);
    let [red, green, blue] = channels(background);
    let is_bright = 299 * red + 587 * green + 114 * blue > 128_000;
    LabelColor::new(if is_bright { BLACK } else { WHITE }, background)
}

#[cfg(test)]
mod tests {
    use my_mail_gmail::LABEL_COLORS;

    use super::*;

    #[test]
    fn every_colour_of_ours_comes_back_as_itself() {
        let all = (0..CategoryColour::COUNT).filter_map(CategoryColour::preset);
        for colour in all.chain([CategoryColour::NONE]) {
            let there = to_gmail(colour).expect("a colour Gmail takes");
            assert_eq!(from_gmail(Some(there)), colour);
        }
        assert_eq!(from_gmail(None).number(), Some(GREY));
    }

    #[test]
    fn every_colour_of_gmails_is_the_nearest_of_ours() {
        let shown = |background| {
            from_gmail(LabelColor::new(WHITE, background))
                .number()
                .unwrap_or(u8::MAX)
        };
        // A lighter blue, a darker green, something between red and orange, and nearly black.
        assert_eq!(shown(0x006d_9eeb), 7);
        assert_eq!(shown(0x0007_6239), 19);
        assert_eq!(shown(0x00e6_6550), 16);
        assert_eq!(shown(0x0020_2124), 14);
        assert!(
            LABEL_COLORS
                .iter()
                .all(|one| *one == NONE || shown(*one) < CategoryColour::COUNT)
        );
    }
}
