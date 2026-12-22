//! What a pass over a message collects on the way, shared by the HTML writer and the CSS reader.

use std::collections::HashSet;

use crate::policy::Policy;
use crate::report::RemoteFound;
use crate::urls::{ImageSource, image_source};

/// See the [module documentation](self).
#[derive(Debug, Default)]
pub(crate) struct Found {
    pub(crate) remote: RemoteFound,
    /// Content-IDs, each once and in order.
    pub(crate) inline_parts: Vec<String>,
    known_parts: HashSet<String>,
    pub(crate) sets_colours: bool,
}

impl Found {
    /// Notes the address of a picture and returns the one to write, if it is kept.
    pub(crate) fn picture(&mut self, source: ImageSource) -> Option<String> {
        match source {
            ImageSource::Inline { url, content_id } => {
                if self.known_parts.insert(content_id.clone()) {
                    self.inline_parts.push(content_id);
                }
                Some(url)
            }
            ImageSource::Data(url) => Some(url),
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
