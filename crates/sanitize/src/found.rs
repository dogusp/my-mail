//! What a pass over a message collects on the way, shared by the HTML writer and the CSS reader.

use std::collections::HashSet;

use unicode_segmentation::UnicodeSegmentation as _;

use crate::picture::PictureRoom;
use crate::policy::Policy;
use crate::report::RemoteFound;
use crate::urls::{ImageSource, image_source};

/// See the [module documentation](self).
#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // Independent facts, not a state.
pub(crate) struct Found {
    pub(crate) remote: RemoteFound,
    /// Content-IDs, each once and in order.
    pub(crate) inline_parts: Vec<String>,
    known_parts: HashSet<String>,
    /// What the pictures inside the HTML count for.
    pub(crate) data_pixels: u64,
    pub(crate) sets_colours: bool,
    /// Something was drawn that is a box, or may be one.
    pub(crate) boxes: bool,
    /// How many lines there are: separators and the bars of quotes.
    lines: usize,
    left_bar: bool,
    right_bar: bool,
    /// Blocks may stand beside each other.
    pub(crate) side_by_side: bool,
    /// A style sheet makes some text take less room than its length says.
    pub(crate) dense: bool,
    /// How much text was read since the last separator.
    since_separator: Option<usize>,
    /// How wide the pictures of this line are together that can be parts of a bar, and how high the
    /// highest of them is.
    line_of_pictures: (f64, f64),
}

/// Two separators with less text between them, in characters, could be the top and the bottom of a bar
/// of ours. What stands between those of a conversation is an answer and the names, date and subject
/// over it.
const LEAST_BETWEEN: usize = 300;

/// Pictures at least this wide, in pixels, can be a whole bar, unless they are higher than a third of
/// that. A logo is smaller, a photo is higher.
const WIDTH_OF_A_BAR: f64 = 240.0;
const SHAPE_OF_A_BAR: f64 = 3.0;

/// Pictures up to this height, in pixels, can be tiles of a bar whatever their shape.
const HEIGHT_OF_A_BAR: f64 = 100.0;

/// The bars of quotes inside each other are at most this wide together, in pixels: 24 of Gmail's, 12 of
/// Outlook's. Side by side, more of them would be an area.
const WIDEST_BARS: f64 = 24.0;

impl Found {
    /// Whether the message draws a box that could pass for a part of ours (ARCHITECTURE §7.2).
    pub(crate) const fn draws_boxes(&self) -> bool {
        self.boxes
            || (self.left_bar && self.right_bar)
            // Lines that are beside each other are not told from those that follow each other.
            || (self.side_by_side && self.lines > 1)
    }

    /// Text that is seen and takes the room of its letters.
    pub(crate) fn read(&mut self, text: &str) {
        if let Some(read) = &mut self.since_separator
            && !self.dense
        {
            // Marks and invisible characters take no room.
            *read += text
                .graphemes(true)
                .filter(|letter| letter.contains(char::is_alphanumeric))
                .count();
        }
    }

    /// A line across the message.
    pub(crate) fn separator(&mut self) {
        self.lines += 1;
        self.boxes |= self
            .since_separator
            .replace(0)
            .is_some_and(|read| read < LEAST_BETWEEN);
    }

    /// The bar beside a quote; `widths` is that of all bars around the place, this one too.
    pub(crate) fn quote_bar(&mut self, left: bool, widths: f64) {
        self.lines += 1;
        self.boxes |= widths > WIDEST_BARS;
        if left {
            self.left_bar = true;
        } else {
            self.right_bar = true;
        }
    }

    /// A picture that shows, or will once it may, with the size it is given; `None` when nothing says it.
    pub(crate) fn picture_of_size(&mut self, width: Option<f64>, height: Option<f64>) {
        let Some(width) = width else {
            self.boxes = true;
            return;
        };
        let is_low = height.is_none_or(|height| width >= height * SHAPE_OF_A_BAR);
        let height = height.unwrap_or(0.0);
        if is_low || height <= HEIGHT_OF_A_BAR {
            let (widths, highest) = &mut self.line_of_pictures;
            *widths += width;
            *highest = highest.max(height);
            self.boxes |= *widths >= WIDTH_OF_A_BAR && *widths >= *highest * SHAPE_OF_A_BAR;
        }
    }

    /// What follows stands under what was there.
    pub(crate) const fn new_line(&mut self) {
        if !self.side_by_side {
            self.line_of_pictures = (0.0, 0.0);
        }
    }

    /// Notes the address of a picture and returns the one to write, if it is kept.
    pub(crate) fn picture(&mut self, source: ImageSource) -> Option<String> {
        match source {
            ImageSource::Inline { url, content_id } => {
                if self.known_parts.insert(content_id.clone()) {
                    self.inline_parts.push(content_id);
                }
                Some(url)
            }
            ImageSource::Data { url, pixels, .. } => PictureRoom::beside(self.data_pixels)
                .take_pixels(pixels)
                .then(|| {
                    self.data_pixels += pixels;
                    url
                }),
            ImageSource::Remote(url) => {
                self.remote.pictures += 1;
                Some(url)
            }
            ImageSource::Blocked => {
                self.remote.pictures += 1;
                None
            }
            ImageSource::RefusedRemote => {
                self.remote.other += 1;
                None
            }
            ImageSource::Refused => None,
        }
    }

    /// The same for a background, which also gives the message a colour of its own: a dark theme
    /// behind it would not be what the sender saw. That holds while the picture is blocked too, so
    /// the paper does not change when pictures are shown.
    /// Behind an element that `shows_nothing` it is a tracking pixel.
    pub(crate) fn background(
        &mut self,
        raw: &str,
        policy: &Policy,
        shows_nothing: bool,
    ) -> Option<String> {
        let source = image_source(raw, policy);
        if shows_nothing && source.is_remote() {
            self.remote.tracking_pixels += 1;
            return None;
        }
        self.sets_colours |= !matches!(source, ImageSource::Refused);
        self.picture(source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_counted_and_parts_listed_once() {
        let policy = Policy::default();
        let mut found = Found::default();
        for (raw, kept) in [
            ("cid:a", Some("my-mail-cid:a")),
            ("cid:b", Some("my-mail-cid:b")),
            ("cid:a", Some("my-mail-cid:a")),
            ("javascript:1", None),
        ] {
            assert_eq!(found.picture(image_source(raw, &policy)).as_deref(), kept);
        }
        assert_eq!(found.inline_parts, ["a", "b"]);
        assert!(!found.remote.any() && !found.sets_colours);
        assert_eq!(found.background("x", &policy, false), None);
        assert!(!found.sets_colours);
        assert_eq!(
            found.background("https://example.com/a.png", &policy, false),
            None
        );
        assert_eq!(
            found.background("https://localhost/a.png", &policy, false),
            None
        );
        assert!(found.sets_colours);
        assert_eq!(
            found.remote,
            RemoteFound {
                pictures: 1,
                tracking_pixels: 0,
                other: 1
            }
        );
        let allowing = Policy::allowing_remote_pictures();
        assert!(
            found
                .background("https://example.com/a.png", &allowing, false)
                .is_some()
        );
        assert_eq!(found.remote.pictures, 2);
        let pixel = found.background("https://example.com/a.png", &allowing, true);
        assert_eq!((pixel, found.remote.tracking_pixels), (None, 1));
        assert!(found.background("cid:a", &allowing, true).is_some());
    }
}
