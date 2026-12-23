//! What the caller decides for one message: whether remote pictures may load, and the limits that
//! bound the work on hostile input.

/// Whether pictures on the web may load.
///
/// They are blocked by default (ARCHITECTURE §7): loading one tells the sender that, when and
/// where the message was read. The interface allows them per message or per sender (DESIGN §3.1,
/// "Remote pictures bar") and sanitises the message again with [`Allow`](Self::Allow).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RemoteContent {
    /// Every remote reference is removed and counted.
    #[default]
    Block,
    /// Remote pictures and backgrounds stay, over HTTPS only. Tracking pixels are removed all the
    /// same (they show nothing), and nothing that is not a picture (style sheets, fonts, frames,
    /// media) ever loads.
    Allow,
}

/// What the result is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Purpose {
    /// Our viewer shows it. A plain message is written the way the viewer draws it on the theme's ground:
    /// without its sender's lines beside quotes, colours of plain text and the like.
    #[default]
    Viewing,
    /// It goes into mail, as a quote or a draft. It is written as its sender made it, and
    /// [`Report::plain`](crate::Report::plain) is never set.
    Writing,
}

/// Bounds on the work one message may cause and on what the viewer is given.
///
/// Reaching a limit never fails: the message is shown as far as it goes and
/// [`Report::limits`](crate::Report::limits) says which limits were reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The HTML is cut to this many bytes (at a character boundary) before it is parsed.
    pub max_input_bytes: usize,
    /// The sanitised body is cut at about this many bytes (elements still open are closed).
    pub max_output_bytes: usize,
    /// The body has at most this many elements; what follows is left out.
    pub max_elements: usize,
    /// Elements nested deeper than this are replaced by their content.
    pub max_depth: usize,
    /// The style sheets read, in bytes, all of them together; what follows is left out.
    pub max_css_bytes: usize,
    /// The largest picture a message may carry inside its HTML (a `data:` URL), in bytes.
    pub max_data_image_bytes: usize,
    /// How much work the markup may take, in steps of the tree builder; after that only the text is kept
    /// ([`LimitsReached::markup`](crate::LimitsReached::markup)). No limit ([`u64::MAX`]) is for
    /// HTML of the app's own.
    pub max_work: u64,
}

impl Default for Limits {
    /// - 8 MiB of HTML and 6 MiB of result, so a result can always be sanitised again whole.
    /// - 100 000 elements: a large newsletter has a few thousand, a long thread a few tens of
    ///   thousands.
    /// - 256 levels: Chromium's own parser stops nesting at 512, and half of it leaves room for
    ///   the page around the message.
    /// - 512 KiB of style sheets: Gmail reads 16 KiB, large newsletters carry about 100.
    /// - 2 MiB for one picture inside the HTML; larger ones belong in an attached part (`cid:`).
    /// - 40 million steps: a thread of 1500 replies needs a twentieth of it, and messages made to be
    ///   slow reach it within a second.
    fn default() -> Self {
        Self {
            max_input_bytes: 8 * 1024 * 1024,
            max_output_bytes: 6 * 1024 * 1024,
            max_elements: 100_000,
            max_depth: 256,
            max_css_bytes: 512 * 1024,
            max_data_image_bytes: 2 * 1024 * 1024,
            max_work: crate::parse::MAX_WORK,
        }
    }
}

/// Everything [`sanitize`](crate::sanitize) needs to know besides the HTML.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Policy {
    /// Whether remote pictures load.
    pub remote_content: RemoteContent,
    /// The limits.
    pub limits: Limits,
    /// What the result is for.
    pub purpose: Purpose,
}

impl Policy {
    /// The default policy with remote pictures allowed.
    #[must_use]
    pub fn allowing_remote_pictures() -> Self {
        Self {
            remote_content: RemoteContent::Allow,
            ..Self::default()
        }
    }

    /// The policy for HTML that goes into mail: remote pictures stay in it, and nothing is changed for our
    /// viewer.
    #[must_use]
    pub fn for_writing() -> Self {
        Self {
            purpose: Purpose::Writing,
            ..Self::allowing_remote_pictures()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_content_is_blocked_unless_asked_for() {
        assert_eq!(Policy::default().remote_content, RemoteContent::Block);
        let allowing = Policy::allowing_remote_pictures();
        assert_eq!(allowing.remote_content, RemoteContent::Allow);
        assert_eq!(allowing.limits, Limits::default());
        assert_eq!(allowing.purpose, Purpose::Viewing);
        let writing = Policy::for_writing();
        assert_eq!(writing.purpose, Purpose::Writing);
        assert_eq!(writing.remote_content, RemoteContent::Allow);
    }

    #[test]
    fn a_result_of_the_default_limits_can_be_read_again_whole() {
        let limits = Limits::default();
        assert!(limits.max_output_bytes + limits.max_css_bytes < limits.max_input_bytes);
    }
}
