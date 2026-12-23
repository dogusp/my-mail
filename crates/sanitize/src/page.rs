//! The page the viewer is given: the sanitised message with the colours around it and a Content
//! Security Policy of its own, so the page is locked down even where the viewer is not.

use std::fmt;

use crate::Sanitized;
use crate::css::scoped;
use crate::names::BODY_ELEMENT;
use crate::policy::RemoteContent;
use crate::urls::CID_SCHEME;

/// An opaque colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    /// Red.
    pub red: u8,
    /// Green.
    pub green: u8,
    /// Blue.
    pub blue: u8,
}

impl fmt::Display for Colour {
    /// `#rrggbb`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.red, self.green, self.blue)
    }
}

/// The colours a message is shown with where it sets none: the theme's, or those of white paper
/// when [`Report::wants_paper`](crate::Report::wants_paper) (DESIGN §3.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageColours {
    /// The page.
    pub background: Colour,
    /// The text.
    pub text: Colour,
    /// Links.
    pub link: Colour,
    /// Whether the background is dark, so scroll bars match it.
    pub dark: bool,
}

impl Sanitized {
    /// The Content Security Policy for this message. The viewer sends or sets it as well; both
    /// apply.
    #[must_use]
    pub fn content_security_policy(&self) -> String {
        let remote = match self.policy.remote_content {
            RemoteContent::Block => "",
            RemoteContent::Allow => " https:",
        };
        format!(
            "default-src 'none'; img-src {CID_SCHEME}: data:{remote}; style-src 'unsafe-inline'; \
             base-uri 'none'; form-action 'none'"
        )
    }

    /// The complete HTML page for the viewer. It has a name for screen readers, but no title: the viewer
    /// tells its loads apart by the address that stands in for one.
    ///
    /// The message's rules match its own element and what is in it only, so they cannot reach the
    /// page around it, and they weigh more than the page's: those say how a message looks that says
    /// nothing itself.
    #[must_use]
    pub fn page(&self, colours: &PageColours) -> String {
        let PageColours {
            background,
            text,
            link,
            dark,
        } = colours;
        let scheme = if *dark { "dark" } else { "light" };
        let policy = self.content_security_policy();
        let (css, body) = (scoped(self.css(), &self.policy), self.body());
        format!(
            "<!DOCTYPE html><html aria-label=\"Message text\"><head><meta charset=\"utf-8\">\
             <meta http-equiv=\"Content-Security-Policy\" content=\"{policy}\">\
             <meta name=\"referrer\" content=\"no-referrer\">\
             <style>:root{{color-scheme:{scheme};background:{background};color:{text}}}\
             body{{margin:0}}{BODY_ELEMENT}{{display:block;overflow-wrap:break-word;\
             font:15px/1.6 \"Ubuntu Sans\",sans-serif}}:where(:any-link){{color:{link};\
             text-decoration:underline}}</style>\
             <style>{css}</style></head><body>{body}</body></html>"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Policy, sanitize};

    const COLOURS: PageColours = PageColours {
        background: Colour {
            red: 0x1e,
            green: 0x24,
            blue: 0x2c,
        },
        text: Colour {
            red: 0xff,
            green: 0xff,
            blue: 0xff,
        },
        link: Colour {
            red: 0,
            green: 0x0a,
            blue: 0xff,
        },
        dark: true,
    };

    #[test]
    fn the_page_holds_the_message_its_rules_and_the_policy() {
        let message = sanitize("<style>p{margin:0}</style><p>x", &Policy::default());
        let page = message.page(&COLOURS);
        assert!(page.contains("<style>p:where(my-mail-body, my-mail-body *){margin:0}</style>"));
        assert!(page.contains("<body><my-mail-body><p>x</p></my-mail-body></body>"));
        assert!(page.contains(":root{color-scheme:dark;background:#1e242c;color:#ffffff}"));
        assert!(page.contains(&message.content_security_policy()));
        let light = message.page(&PageColours {
            dark: false,
            ..COLOURS
        });
        assert!(light.contains("color-scheme:light"));
    }

    #[test]
    fn the_policy_lets_remote_pictures_in_only_when_allowed() {
        let blocked = sanitize("", &Policy::default()).content_security_policy();
        assert!(blocked.starts_with("default-src 'none'; img-src my-mail-cid: data:; "));
        assert!(!blocked.contains("https:"));
        let allowed = sanitize("", &Policy::allowing_remote_pictures()).content_security_policy();
        assert!(allowed.contains("img-src my-mail-cid: data: https:;"));
        assert!(!allowed.contains("http:"));
    }
}
