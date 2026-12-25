//! The quoted original under a reply or in a forwarded message.
//!
//! The original is kept as its sender wrote it, sanitised: the editor could not hold it, so it
//! stays beside what the user writes until they ask to change it. Pictures on the web stay in it,
//! for whoever gets it decides about them themselves, but tracking pixels are gone: they would
//! report to the first sender who read the answer. Nothing here loads anything; the interface shows
//! the quote like any message, with remote pictures blocked.

use std::collections::HashSet;
use std::fmt;

use my_mail_model::Mailbox;
use my_mail_sanitize::{BODY_ELEMENT, CID_SCHEME, Limits, Policy, sanitize};

use crate::body::{Body, SavedBody, whole_draft};
use crate::document::{self, Block, Document, Inline, Paragraph, Source};
use crate::fragment::{Converted, Fragment, collect_pictures};
use crate::markup::{Element, NodeId, ROOT, Tree};
use crate::media::Screen;
use crate::original::{AnswerKind, Original, OriginalBody};
use crate::picture::{EmbeddedPicture, PictureSource, take_embedded};
use crate::recipient::RecipientEntry;
use crate::scope::{ORIGINAL_CLASS, Sheet, scope};
use crate::sheet::{Rules, needed};
use crate::sight::{SameColour, Sight};
use crate::style::{Declarations, Style, split_outside_strings};
use crate::write_html::{self, Target};
use crate::write_text;

/// How often a quote is read again until nothing in it changes: what is taken out can leave another
/// rule without use.
const MOST_ROUNDS: usize = 4;

/// The original in an answer.
#[derive(Clone, PartialEq, Eq)]
pub struct Quote {
    html: String,
    css: String,
    text: String,
    pictures: Vec<PictureSource>,
    is_cut: bool,
    embedded: Vec<EmbeddedPicture>,
}

impl Quote {
    /// Quotes `original`. For a reply it is set in under a line that says who wrote it and when;
    /// forwarded, it stands under its own header, as it was.
    ///
    /// Sanitising a long message takes a while: call it on a blocking thread.
    #[must_use]
    pub fn new(original: &Original<'_>, kind: AnswerKind) -> Self {
        let mut are_over = false;
        let (body, css, is_cut, embedded) = match original.body {
            OriginalBody::Text(text) => {
                let start = cut(text, &Limits::default());
                let html = Fragment::from_text(start).html().to_owned();
                (html, String::new(), start.len() < text.len(), Vec::new())
            }
            OriginalBody::Html(html) => sanitised(html, &mut are_over),
        };
        let html = if kind == AnswerKind::Forward {
            let header = write_html::write(&forwarded_header(original), Target::Mail);
            format!("{header}{body}")
        } else {
            let line = write_html::write(&attribution(original), Target::Mail);
            format!(
                "{line}<blockquote style=\"margin:0 0 0 6pt;border-left:1.5pt solid #cccccc;\
                 padding:0 0 0 6pt\">{body}</blockquote>"
            )
        };
        let mut quote = Self::from_parts(html, &css, document::MAX_PREFORMATTED_LINES);
        // A rule that shows something can match nothing, and only without it is it known that a
        // picture is never seen. Such a picture would tell its sender who reads the answer, and the
        // draft would be another one when it is opened again. When the rules are too much work, everything they may hide is out
        // already, and reading them again and again would be, too.
        if css.contains("display") && !are_over {
            for _ in 0..MOST_ROUNDS {
                let page = Body::new(&Fragment::default(), None, Some(&quote)).html;
                match SavedBody::read(&page).quote {
                    Some(again) if again.html != quote.html || again.css != quote.css => {
                        quote = again;
                    }
                    _ => break,
                }
            }
        }
        quote.is_cut |= is_cut;
        quote.embedded = embedded;
        quote
    }

    /// The quote of a draft that was saved: `html` is what [`html`](Self::html) gave, sanitised
    /// since, and `css` the rules of the whole draft. `most_lines` is the limit for its preformatted text.
    pub(crate) fn from_draft(html: String, css: &str, most_lines: usize) -> Self {
        Self::from_parts(html, &scope(css, Sheet::Draft), most_lines)
    }

    fn from_parts(html: String, css: &str, most_lines: usize) -> Self {
        let tree = Tree::parse(&html);
        let css = needed(css, &tree);
        let screen = &Screen::COMPUTER;
        let policy = whole_draft();
        let sight = Sight::of(&css, &html, &tree, &policy, screen, SameColour::LeftOut);
        let rules = Rules::parse(&css, &tree, screen).with_sight(sight);
        let pictures = &PictureSource::from_url;
        let read = document::read_up_to(most_lines, &tree, ROOT, Source::Mail, &rules, pictures);
        let mut pictures = Vec::new();
        collect_pictures(&read.document.blocks, &mut HashSet::new(), &mut pictures);
        // Backgrounds are pictures too, though a document has none.
        add_backgrounds(&tree, &mut pictures);
        Self {
            text: write_text::write(&read.document),
            html,
            css,
            pictures,
            is_cut: read.is_cut,
            embedded: Vec::new(),
        }
    }

    /// The quote after the user changed it, in place of the original.
    #[must_use]
    pub fn edited(fragment: &Fragment) -> Self {
        Self {
            html: fragment.html().to_owned(),
            css: String::new(),
            text: fragment.text().to_owned(),
            pictures: fragment.pictures().to_vec(),
            is_cut: false,
            embedded: Vec::new(),
        }
    }

    /// The pictures that stood in the HTML of the original itself (`data:`), which Gmail and Outlook
    /// do not show there. The quote shows them by their Content-IDs, so each has to become an
    /// attachment of the draft: take them out before the quote goes into it.
    #[must_use]
    pub fn take_embedded(&mut self) -> Vec<EmbeddedPicture> {
        std::mem::take(&mut self.embedded)
    }

    /// The quote as the editor can hold it, for changing it. What the editor cannot show, such as
    /// the layout of a newsletter, is simplified, so do this only when the user asks for it.
    #[must_use]
    pub fn to_fragment(&self) -> Converted {
        let page = format!("<style>{}</style>{}", self.css, self.html);
        Fragment::from_quote(&page)
    }

    /// The HTML, without its style sheet.
    #[must_use]
    pub fn html(&self) -> &str {
        &self.html
    }

    /// Its style sheet: the rules that match something in it, without pictures. Every rule matches
    /// only inside the quote.
    #[must_use]
    pub fn css(&self) -> &str {
        &self.css
    }

    /// The plain text, with `> ` in front of the lines of a reply's original.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The pictures it shows. The parts among them have to go with the message.
    #[must_use]
    pub fn pictures(&self) -> &[PictureSource] {
        &self.pictures
    }

    /// Whether something of the original is missing: its end, because it is larger than a message we read ([`Limits`]), or what its
    /// style sheet may hide, because it was made so that finding out takes too long.
    /// Somebody who forwards it should know.
    #[must_use]
    pub const fn is_cut(&self) -> bool {
        self.is_cut
    }
}

impl fmt::Debug for Quote {
    /// Sizes only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Quote")
            .field("html_bytes", &self.html.len())
            .field("css_bytes", &self.css.len())
            .field("pictures", &self.pictures.len())
            .field("is_cut", &self.is_cut)
            .field("embedded", &self.embedded.len())
            .finish_non_exhaustive()
    }
}

/// The body of an HTML original as a `div`, its style sheet, whether its end is missing, and the
/// pictures that were in it. `are_over` says that its rules are too much work ([`Rules::are_over`]).
fn sanitised(html: &str, are_over: &mut bool) -> (String, String, bool, Vec<EmbeddedPicture>) {
    let safe = sanitize(html, &Policy::for_writing());
    let mut tree = Tree::parse(safe.body());
    restore_content_ids(&mut tree);
    let rules = Rules::parse(safe.css(), &tree, &Screen::ANY);
    hide(&mut tree, &rules);
    *are_over = rules.are_over();
    // Afterwards, so that no picture goes along of what was taken out.
    let embedded = take_embedded(&mut tree);
    for element in tree.elements_mut() {
        if element.name != BODY_ELEMENT {
            continue;
        }
        "div".clone_into(&mut element.name);
        let class = element.attrs.iter_mut().find(|(name, _)| name == "class");
        if let Some((_, class)) = class {
            *class = format!("{ORIGINAL_CLASS} {class}");
        } else {
            let class = ("class".to_owned(), ORIGINAL_CLASS.to_owned());
            element.attrs.insert(0, class);
        }
    }
    let mut body = String::new();
    tree.write_children(ROOT, &mut body);
    let css = scope(safe.css(), Sheet::Original);
    let is_cut = safe.report().limits.text_is_missing() || *are_over;
    (body, css, is_cut, embedded)
}

/// Writes on every element that is hidden on any screen that it is: programs that do not read style sheets would show it.
///
/// What only some screens hide stays as its sender wrote it. The answer may be read on one of the others, and there it would be
/// missing: messages often have one block for telephones and one for computers.
///
/// When it took too much work to find out what is hidden, everything that may be is emptied. The element stays, with what a selector
/// asks for, so that the others have the neighbours and the number they had.
fn hide(tree: &mut Tree, rules: &Rules) {
    let parents = tree.parents();
    let hidden = (0..parents.len())
        .map(|id| rules.hides(id, tree))
        .collect::<Vec<_>>();
    let are_over = rules.are_over();
    let mut is_in_hidden = vec![false; parents.len()];
    for (id, [is_gone, is_unseen]) in hidden.into_iter().enumerate() {
        // What is inside comes after it.
        is_in_hidden[id] = is_in_hidden[parents[id]];
        let Some(element) = tree.element_mut(id) else {
            continue;
        };
        if is_in_hidden[id] {
            // It is out; its pictures are not to be found either.
            element.attrs.clear();
            continue;
        }
        if is_gone && are_over {
            is_in_hidden[id] = true;
            element
                .attrs
                .retain(|(name, _)| matches!(name.as_str(), "class" | "id"));
            let is_empty = element.children.is_empty();
            element.children.clear();
            set_style(element, "display", "none");
            if !is_empty {
                // `:empty` is about it no more than before.
                tree.append_text(id, " ");
            }
        } else if is_gone {
            set_style(element, "display", "none");
        } else if is_unseen {
            set_style(element, "visibility", "hidden");
        }
    }
}

/// Makes `name: value` what the `style` of `element` says about `name`.
fn set_style(element: &mut Element, name: &str, value: &str) {
    let index = element.attrs.iter().position(|(name, _)| name == "style");
    let before = index.map_or("", |index| &element.attrs[index].1);
    if Declarations::parse(before).get(name) == Some(value) {
        return;
    }
    let is_other = |declaration: &&str| {
        let own = declaration.split(':').next().unwrap_or_default().trim();
        !own.is_empty() && !own.eq_ignore_ascii_case(name)
    };
    let mut style = split_outside_strings(before, ';')
        .filter(is_other)
        .collect::<Vec<_>>()
        .join(";");
    if !style.is_empty() {
        style.push(';');
    }
    style = format!("{style}{name}:{value}");
    match index {
        Some(index) => element.attrs[index].1 = style,
        None => element.attrs.push(("style".to_owned(), style)),
    }
}

/// The start of a plain text whose HTML is within the limits an HTML original has.
fn cut<'a>(text: &'a str, limits: &Limits) -> &'a str {
    let (mut bytes, mut elements) = (0, 1);
    let mut after_space = true;
    for (index, c) in text.char_indices() {
        // At least what `Fragment::from_text` writes for it.
        bytes += match c {
            '\n' | '\r' => "<div><br></div>".len(),
            '\t' => " &nbsp; &nbsp;".len(),
            ' ' if after_space => "&nbsp;".len(),
            '&' => "&amp;".len(),
            '<' | '>' => "&lt;".len(),
            '\u{a0}' => "&nbsp;".len(),
            c => c.len_utf8(),
        };
        after_space = matches!(c, ' ' | '\t' | '\n' | '\r');
        elements += usize::from(matches!(c, '\n' | '\r'));
        if bytes > limits.max_output_bytes || elements > limits.max_elements {
            return &text[..index];
        }
    }
    text
}

/// Turns the addresses the sanitiser gives the parts of a message for the viewer back into `cid:`
/// URLs.
pub(crate) fn restore_content_ids(tree: &mut Tree) {
    for element in tree.elements_mut() {
        for (name, value) in &mut element.attrs {
            match name.as_str() {
                "src" | "background" => {
                    let id = value
                        .strip_prefix(CID_SCHEME)
                        .and_then(|rest| rest.strip_prefix(':'));
                    if let Some(id) = id {
                        *value = format!("cid:{id}");
                    }
                }
                "style" => *value = content_ids_in_css(value),
                _ => {}
            }
        }
    }
}

/// The same in CSS, where the sanitiser writes every address as `url("…")`; inside a string it
/// escapes the quotation mark, so this is found nowhere else.
fn content_ids_in_css(css: &str) -> String {
    css.replace(&format!("url(\"{CID_SCHEME}:"), "url(\"cid:")
}

/// Adds the parts of the message used as backgrounds.
fn add_backgrounds(tree: &Tree, pictures: &mut Vec<PictureSource>) {
    let mut seen = pictures.iter().cloned().collect::<HashSet<_>>();
    let mut add = |url: &str| {
        if let Some(picture) = PictureSource::from_url(url)
            && seen.insert(picture.clone())
        {
            pictures.push(picture);
        }
    };
    let in_css = |css: &str, add: &mut dyn FnMut(&str)| {
        for part in css.split("url(\"").skip(1) {
            add(part.split('"').next().unwrap_or_default());
        }
    };
    for element in tree.elements() {
        if let Some(url) = element.attr("background") {
            add(url);
        }
        if let Some(style) = element.attr("style") {
            in_css(style, &mut add);
        }
    }
}

fn text(text: &str, bold: bool) -> Inline {
    let style = Style {
        bold,
        ..Style::default()
    };
    Inline::Text(text.to_owned(), style)
}

fn line(inlines: Vec<Inline>) -> Block {
    Block::Paragraph(Paragraph {
        inlines,
        ..Paragraph::default()
    })
}

/// `On Mon, 14 Dec 2026 at 09:58, Mara Weber wrote:`
fn attribution(original: &Original<'_>) -> Document {
    let author = original.from.as_ref().or(original.sender.as_ref());
    let author = author.map(Mailbox::label).filter(|label| !label.is_empty());
    let sent = original.sent.map(|sent| {
        let (date, time) = sent.date_and_time();
        format!("On {date} at {time}")
    });
    let words = match (sent, author) {
        (Some(sent), Some(author)) => format!("{sent}, {author} wrote:"),
        (None, Some(author)) => format!("{author} wrote:"),
        (Some(sent), None) => format!("{sent}:"),
        (None, None) => "Original message:".to_owned(),
    };
    Document {
        blocks: vec![line(vec![text(&words, false)])],
    }
}

/// The header of a forwarded message: who wrote it to whom, when and about what. Lines with
/// nothing to say are left out.
fn forwarded_header(original: &Original<'_>) -> Document {
    let names = |mailboxes: &[Mailbox]| {
        mailboxes
            .iter()
            .filter(|mailbox| !mailbox.label().is_empty())
            .map(|mailbox| RecipientEntry::from(mailbox).to_string())
            .collect::<Vec<_>>()
            .join("; ")
    };
    let from = original.from.as_ref().or(original.sender.as_ref());
    let sent = original.sent.map(|sent| {
        let (date, time) = sent.date_and_time();
        format!("{date} {time} {}", sent.zone())
    });
    let fields = [
        ("From:", from.map(std::slice::from_ref).map(names)),
        ("Sent:", sent),
        ("To:", Some(names(&original.to))),
        ("Cc:", Some(names(&original.cc))),
        ("Subject:", Some(original.subject.to_string())),
    ];
    let mut blocks = vec![line(vec![text(
        "---------- Forwarded message ----------",
        false,
    )])];
    for (name, value) in fields {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            blocks.push(line(vec![
                text(name, true),
                text(&format!(" {value}"), false),
            ]));
        }
    }
    blocks.push(line(Vec::new()));
    Document { blocks }
}

/// The HTML of the nodes `ids`, one after the other.
pub(crate) fn html_of(tree: &Tree, ids: &[NodeId]) -> String {
    let mut html = String::new();
    for id in ids {
        tree.write(*id, &mut html);
    }
    html
}
