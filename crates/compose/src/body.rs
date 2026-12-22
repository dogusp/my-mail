//! The body of a message: what the user wrote, the signature and the quote, put together for
//! sending and saving, and taken apart again when a draft comes back from the server.
//!
//! The three are kept apart on purpose. The signature can be swapped and the quote taken out or
//! put back without looking for them in the text, so neither can ever touch what the user wrote.

use std::collections::HashSet;
use std::fmt::{self, Write as _};

use my_mail_sanitize::{BODY_ELEMENT, Limits, Policy, sanitize};

use crate::document::{self, Source};
use crate::fragment::{Converted, Fragment};
use crate::markup::{Node, NodeId, ROOT, Tree, write_attribute};
use crate::picture::{EmbeddedPicture, PictureSource, take_embedded};
use crate::quote::{Quote, html_of, restore_content_ids};
use crate::sheet::{Rules, style_elements};

/// The classes that mark the parts in a saved draft. (Those that start with `my-mail-` are the
/// viewer's, and the sanitiser removes them.)
const TEXT_CLASS: &str = "mail-text";
const SIGNATURE_CLASS: &str = "mail-signature";
const QUOTE_CLASS: &str = "mail-quote";

/// The font of a message. Without one Outlook shows Times New Roman. These are on every computer
/// and phone, and Outlook measures in points. There is no colour: the text has the reader's own, in
/// dark mode too.
pub(crate) const FONT: &str = "font-family:Arial,Helvetica,sans-serif;font-size:11pt";

/// An empty line.
const GAP: &str = "<div><br></div>";

/// A body ready for sending.
#[derive(Clone, PartialEq, Eq)]
pub struct Body {
    /// The HTML document.
    pub html: String,
    /// The plain-text alternative, lines separated by `\n`.
    pub text: String,
    /// The Content-IDs of the parts it shows, each once.
    pub inline_parts: Vec<String>,
}

impl fmt::Debug for Body {
    /// Sizes only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Body")
            .field("html_bytes", &self.html.len())
            .field("text_bytes", &self.text.len())
            .field("inline_parts", &self.inline_parts.len())
            .finish()
    }
}

impl Body {
    /// Puts a body together: the text, the signature under it, the quote last, as Outlook and
    /// Gmail do. An empty signature is one the user took out: nothing shows, but
    /// [`SavedBody::read`] finds it.
    #[must_use]
    pub fn new(written: &Fragment, signature: Option<&Fragment>, quote: Option<&Quote>) -> Self {
        let is_removed = signature.is_some_and(Fragment::is_empty);
        let signature = signature.filter(|signature| !signature.is_empty());
        let css = quote.map_or("", Quote::css);
        let style = style_elements(css);
        let mut html = format!(
            "<!DOCTYPE html><html><head><meta http-equiv=\"Content-Type\" \
             content=\"text/html; charset=utf-8\">{style}</head><body>"
        );
        let mut text = written.text().to_owned();
        let mut part = |class: &str, gap: &str, content: &str| {
            // Writing into a `String` cannot fail.
            let _ = write!(
                html,
                "<div class=\"{class}\" style=\"{FONT}\">{gap}{content}</div>"
            );
        };
        part(TEXT_CLASS, "", written.html());
        if let Some(signature) = signature {
            part(SIGNATURE_CLASS, GAP, signature.html());
            // The line by which mail programs know a signature (RFC 3676, 4.3).
            let has_line = signature.text().lines().next().map(str::trim_end) == Some("--");
            text.push_str(if has_line { "\n\n" } else { "\n\n-- \n" });
            text.push_str(signature.text());
        }
        if is_removed {
            part(SIGNATURE_CLASS, "", "");
        }
        if let Some(quote) = quote {
            part(QUOTE_CLASS, GAP, quote.html());
            text.push_str("\n\n");
            text.push_str(quote.text());
        }
        html.push_str("</body></html>");
        let mut inline_parts = Vec::new();
        let mut seen = HashSet::new();
        let pictures = written
            .pictures()
            .iter()
            .chain(signature.iter().flat_map(|signature| signature.pictures()))
            .chain(quote.iter().flat_map(|quote| quote.pictures()));
        for picture in pictures {
            if let PictureSource::Inline(id) = picture
                && seen.insert(id)
            {
                inline_parts.push(id.clone());
            }
        }
        Self {
            html,
            text,
            inline_parts,
        }
    }
}

/// The policy for a draft of ours: the limits are those of what goes into one, the longest text the
/// editor gives and the longest quote. With those for a message from outside, a long text would push
/// the quote below it out.
pub(crate) fn whole_draft() -> Policy {
    Policy {
        limits: Limits {
            max_input_bytes: 32 * 1024 * 1024,
            max_output_bytes: 32 * 1024 * 1024,
            max_elements: 1_000_000,
            // Confining the rules of a quote makes a sheet several times as long.
            max_css_bytes: 8 * 1024 * 1024,
            ..Limits::default()
        },
        ..Policy::allowing_remote_pictures()
    }
}

/// The policy for a draft this computer wrote and kept. It is as long as it is: a limit would only cut
/// off what the user wrote. The sizes stand for "all of it": the longest text that is kept
/// ([`MAX_KEPT_BYTES`](crate::MAX_KEPT_BYTES)) is not half as long with everything around it, and an
/// element takes at least four bytes.
fn own_draft() -> Policy {
    let whole = whole_draft();
    Policy {
        limits: Limits {
            max_input_bytes: 256 * 1024 * 1024,
            max_output_bytes: 256 * 1024 * 1024,
            max_elements: 64 * 1024 * 1024,
            max_work: u64::MAX,
            ..whole.limits
        },
        ..whole
    }
}

/// The parts of a saved draft.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedBody {
    /// What the user wrote.
    pub written: Converted,
    /// The signature, when there is one; empty when the user took it out (see
    /// [`DraftSignature::restored`](crate::DraftSignature::restored)).
    pub signature: Option<Fragment>,
    /// The quote, when there is one.
    pub quote: Option<Quote>,
    /// Pictures another program put into the HTML itself, wherever they are in the draft. They have
    /// to become attachments of it.
    pub embedded: Vec<EmbeddedPicture>,
}

impl SavedBody {
    /// Takes the HTML of a draft apart, as the server gives it. Whatever cannot be told to be the
    /// signature or the quote is what the user wrote: a draft from another program, or one in
    /// which another program put text under the quote.
    ///
    /// When the end is missing (`written.is_cut`), saving it again would delete that from the
    /// server: open such a draft as a copy.
    ///
    /// Call it on a blocking thread, as everything that sanitises.
    #[must_use]
    pub fn read(html: &str) -> Self {
        Self::read_within(html, &whole_draft(), document::MAX_PREFORMATTED_LINES)
    }

    /// The same for a draft this computer kept, whose HTML is what [`Body::new`] gave or what
    /// [`read`](Self::read) read whole before: nothing of it is cut, however long it is. The limits
    /// of `read` are for what comes from the server, which anybody may have made.
    #[must_use]
    pub fn read_own(html: &str) -> Self {
        Self::read_within(html, &own_draft(), usize::MAX)
    }

    fn read_within(html: &str, policy: &Policy, most_lines: usize) -> Self {
        let safe = sanitize(html, policy);
        let mut tree = Tree::parse(safe.body());
        restore_content_ids(&mut tree);
        let embedded = take_embedded(&mut tree);
        let rules = Rules::parse(safe.css());
        // What the body itself says holds for all of it.
        let mut around = "<".to_owned() + BODY_ELEMENT;
        if let Some(body) = tree.find(BODY_ELEMENT).and_then(|id| tree.element(id)) {
            for (name, value) in &body.attrs {
                write_attribute(name, value, &mut around);
            }
        }
        let fragment = |html: &str| {
            let html = format!("{around}>{html}</{BODY_ELEMENT}>");
            fragment(&html, &rules, most_lines)
        };
        let mut parts = parts(&tree);
        let mut last_with = |class: &str| {
            let last = *parts.last()?;
            tree.element(last)?.has_class(class).then(|| parts.pop())?
        };
        let quote = last_with(QUOTE_CLASS);
        let signature = last_with(SIGNATURE_CLASS);
        let written = parts
            .iter()
            .map(|id| match tree.element(*id) {
                // Without the font around it, which is the message's.
                Some(element) if element.has_class(TEXT_CLASS) => html_of(&tree, &element.children),
                _ => html_of(&tree, &[*id]),
            })
            .collect::<String>();
        let content = |id: NodeId| html_of(&tree, without_gap(&tree, id));
        let mut written = fragment(&written);
        // Without its markup the parts cannot be told apart.
        let limits = safe.report().limits;
        written.is_cut |= limits.text_is_missing() || limits.markup;
        Self {
            written,
            signature: signature.map(|id| fragment(&content(id)).fragment),
            quote: quote.map(|id| Quote::from_draft(content(id), safe.css(), most_lines)),
            embedded,
        }
    }
}

/// Sanitised HTML with `cid:` addresses as a fragment.
fn fragment(html: &str, rules: &Rules, most_lines: usize) -> Converted {
    let tree = Tree::parse(html);
    let pictures = &PictureSource::from_url;
    let read = document::read_up_to(most_lines, &tree, ROOT, Source::Mail, rules, pictures);
    Converted {
        fragment: Fragment::new(&read.document),
        pictures_left_out: read.pictures_left_out,
        is_cut: read.is_cut,
        ..Converted::default()
    }
}

/// What stands side by side in the body, inside whatever another program wrapped around all of it.
fn parts(tree: &Tree) -> Vec<NodeId> {
    let mut parent = tree.find(BODY_ELEMENT).unwrap_or(ROOT);
    loop {
        let children = tree
            .children(parent)
            .iter()
            .copied()
            .filter(|id| !is_white_space(tree, *id))
            .collect::<Vec<_>>();
        match children.as_slice() {
            [only]
                if tree.element(*only).is_some_and(|element| {
                    element.name == "div"
                        && ![TEXT_CLASS, SIGNATURE_CLASS, QUOTE_CLASS]
                            .iter()
                            .any(|class| element.has_class(class))
                }) && has_parts(tree, *only) =>
            {
                parent = *only;
            }
            _ => return children,
        }
    }
}

/// Whether one of the parts is directly in `id` or in the only elements around it.
fn has_parts(tree: &Tree, id: NodeId) -> bool {
    let mut id = id;
    loop {
        let children = tree.children(id);
        let is_part = |child: &NodeId| {
            tree.element(*child)
                .is_some_and(|element| element.has_class(TEXT_CLASS))
        };
        if children.iter().any(is_part) {
            return true;
        }
        match children {
            [only] => id = *only,
            _ => return false,
        }
    }
}

fn is_white_space(tree: &Tree, id: NodeId) -> bool {
    match tree.node(id) {
        Node::Text(text) => text.trim_ascii().is_empty(),
        Node::Element(_) => false,
    }
}

/// The content of a part, without the empty line it starts with.
fn without_gap(tree: &Tree, id: NodeId) -> &[NodeId] {
    let children = tree.children(id);
    let Some((first, rest)) = children.split_first() else {
        return children;
    };
    let is_gap = tree
        .element(*first)
        .is_some_and(|element| match element.children.as_slice() {
            [only] => tree.element(*only).is_some_and(|only| only.name == "br"),
            _ => false,
        });
    if is_gap { rest } else { children }
}
