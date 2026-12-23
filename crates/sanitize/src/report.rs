//! What the sanitiser tells the interface about a message besides its HTML.

use std::fmt;

use crate::links::Link;

/// Remote content found in a message. Under [`RemoteContent::Block`](crate::RemoteContent::Block)
/// all of it was removed; under [`Allow`](crate::RemoteContent::Allow) `pictures` stayed and the
/// rest was removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemoteFound {
    /// Pictures and backgrounds that "Show pictures" shows.
    pub pictures: usize,
    /// Pictures that show nothing (at most one pixel large, or hidden): they are there to report
    /// that the message was read, and never load.
    pub tracking_pixels: usize,
    /// Everything else that would have been fetched: style sheets, fonts, frames, media, scripts,
    /// prefetched pages, pictures at addresses that may not load. It never loads.
    pub other: usize,
}

impl RemoteFound {
    /// Whether the message refers to anything outside itself (links do not count).
    #[must_use]
    pub const fn any(self) -> bool {
        self.pictures > 0 || self.tracking_pixels > 0 || self.other > 0
    }
}

/// Which [`Limits`](crate::Limits) the message reached. The default says none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Independent facts, not a state.
pub struct LimitsReached {
    /// The HTML was longer than was read: the end of the message is missing.
    pub input: bool,
    /// The result would have been too large: the end of the message is missing.
    pub output: bool,
    /// There were too many elements: the end of the message is missing.
    pub elements: bool,
    /// Elements were nested too deep and lost their formatting; their text is there.
    pub depth: bool,
    /// A tag had too many attributes; the rest of them was left out.
    pub attributes: bool,
    /// The style sheets were too large; the rest of them was left out.
    pub css: bool,
    /// The markup did not settle or took too much work (see [`sanitize`](crate::sanitize)): only the
    /// text is shown, and nothing is said about remote content, of which none is left.
    pub markup: bool,
}

impl LimitsReached {
    /// Whether part of the message's text is missing from the result.
    #[must_use]
    pub const fn text_is_missing(self) -> bool {
        self.input || self.output || self.elements
    }
}

/// What was found in a message; see [`sanitize`](crate::sanitize).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Remote content in the message as it was sent.
    pub remote: RemoteFound,
    /// The Content-IDs of the inline parts the result shows, without angle brackets, each once and
    /// in the order they appear. The viewer asks for them as `my-mail-cid:` URLs
    /// ([`content_id_of`](crate::content_id_of)).
    pub inline_parts: Vec<String>,
    /// What the pictures inside the HTML (`data:` URLs) take of the message's
    /// [`PictureRoom`](crate::PictureRoom).
    pub data_pixels: u64,
    /// The links in the result, in order.
    pub links: Vec<Link>,
    /// Whether the message sets colours or backgrounds of its own: it is then shown on white paper in both
    /// themes ([`wants_paper`](Self::wants_paper), DESIGN §3.1).
    pub sets_colours: bool,
    /// Whether it draws boxes, frames or bars, or shows pictures that can be some: on our own ground one
    /// could pass for a part of my-mail. It is the same whether pictures are shown or not.
    pub draws_boxes: bool,
    /// The limits the message reached.
    pub limits: LimitsReached,
}

impl Report {
    /// Whether the interface shows the message on white paper instead of the theme's ground.
    #[must_use]
    pub const fn wants_paper(&self) -> bool {
        self.sets_colours || self.draws_boxes
    }
}

impl fmt::Debug for Report {
    /// Numbers only: links and Content-IDs are the message's content and must not reach a log.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Report")
            .field("remote", &self.remote)
            .field("inline_parts", &self.inline_parts.len())
            .field("data_pixels", &self.data_pixels)
            .field("links", &self.links.len())
            .field("sets_colours", &self.sets_colours)
            .field("draws_boxes", &self.draws_boxes)
            .field("limits", &self.limits)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_remote_content_counts() {
        assert!(!RemoteFound::default().any());
        for found in [
            RemoteFound {
                pictures: 1,
                ..RemoteFound::default()
            },
            RemoteFound {
                tracking_pixels: 1,
                ..RemoteFound::default()
            },
            RemoteFound {
                other: 1,
                ..RemoteFound::default()
            },
        ] {
            assert!(found.any());
        }
    }

    #[test]
    fn missing_text_is_told_apart_from_lost_formatting() {
        let none = LimitsReached::default();
        assert!(!none.text_is_missing());
        assert!(
            !LimitsReached {
                depth: true,
                attributes: true,
                css: true,
                markup: true,
                ..none
            }
            .text_is_missing()
        );
        assert!(
            LimitsReached {
                input: true,
                ..none
            }
            .text_is_missing()
        );
        assert!(
            LimitsReached {
                output: true,
                ..none
            }
            .text_is_missing()
        );
        assert!(
            LimitsReached {
                elements: true,
                ..none
            }
            .text_is_missing()
        );
    }

    #[test]
    fn debug_output_shows_no_content() {
        let report = Report {
            inline_parts: vec!["secret-part@example.com".to_owned()],
            ..Report::default()
        };
        let debug = format!("{report:?}");
        assert!(!debug.contains("secret"));
        assert!(debug.contains("inline_parts: 1"));
    }
}
