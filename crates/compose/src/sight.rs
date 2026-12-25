//! What of a message its reader does not see though it is there: text in the colour of what is behind it, too small, or cut off. The
//! sanitiser decides it, with the check it has for screen readers; here its answers find their elements.

use std::rc::Rc;

use my_mail_sanitize::{BODY_ELEMENT, Limits, Policy, Shown, shown};

use crate::markup::{Node, NodeId, Tree};
use crate::media::Screen;
use crate::scope::blocks;

/// Elements around those of a quote, which is as deep as a message can be.
const MORE_DEPTH: usize = 16;

/// What becomes of text in the colour of what is behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SameColour {
    /// It is not read: somebody else wrote it.
    #[default]
    LeftOut,
    /// It gets the usual colour. In a draft it may be the user's own, seen where they wrote it (on a dark ground), and what is
    /// not is seen before it is sent.
    Mended,
}

/// What is seen of the text in each element.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sight {
    /// By the number of the element in its tree. Without an answer it is seen.
    shown: Rc<[Shown]>,
    pub(crate) same_colour: SameColour,
}

impl Sight {
    /// Looks at `html`, whose elements are those of `tree`, with the rules of `css` as they count on `screen`.
    pub(crate) fn of(
        css: &str,
        html: &str,
        tree: &Tree,
        policy: &Policy,
        screen: &Screen,
        same_colour: SameColour,
    ) -> Self {
        // Most of what is written says nothing of all this.
        let says = |word| html.contains(word);
        if css.is_empty() && !["style=", "color", "hidden"].into_iter().any(says) {
            return Self::default();
        }
        let mut page = String::from("<style>");
        on(screen, css, &mut page);
        page.push_str("</style>");
        page.push_str(html);
        let limits = policy.limits;
        let policy = Policy {
            limits: Limits {
                max_depth: limits.max_depth + MORE_DEPTH,
                max_input_bytes: page.len(),
                max_output_bytes: usize::MAX,
                max_css_bytes: usize::MAX,
                ..limits
            },
            ..*policy
        };
        let mut answers = shown(&page, &policy).into_iter().peekable();
        if tree.elements().nth(1).map(|first| &*first.name) != Some(BODY_ELEMENT) {
            // The body around them is not in the tree.
            answers.next();
        }
        let shown = tree
            .nodes()
            .enumerate()
            .map(|(id, node)| match node {
                Node::Element(_) if id > 0 => answers.next().unwrap_or_default(),
                _ => Shown::Seen,
            })
            .collect();
        debug_assert!(answers.peek().is_none(), "each element has one answer");
        Self { shown, same_colour }
    }

    pub(crate) fn shown(&self, id: NodeId) -> Shown {
        self.shown.get(id).copied().unwrap_or_default()
    }
}

/// The rules of `css` that count on `screen`; those of which it is not known stay under their condition.
fn on(screen: &Screen, css: &str, out: &mut String) {
    for (prelude, content) in blocks(css) {
        let is_media = prelude.starts_with('@');
        match is_media.then(|| screen.fits(prelude)) {
            Some(Some(false)) => {}
            Some(Some(true)) => on(screen, content, out),
            Some(None) => {
                out.push_str(prelude);
                out.push('{');
                on(screen, content, out);
                out.push('}');
            }
            None => {
                out.push_str(prelude);
                out.push('{');
                out.push_str(content);
                out.push('}');
            }
        }
    }
}
