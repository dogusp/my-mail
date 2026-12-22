//! The text of a message without its markup: what is shown when the markup takes too much work or
//! does not settle. The tokens are read once and no tree is searched, so the work follows the size
//! whatever the message holds.

use std::cell::{Cell, RefCell};

use html5ever::interface::{ElementFlags, NodeOrText, TreeSink as _};
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{StartTag, Tag, Token, TokenSink, TokenSinkResult};
use html5ever::{LocalName, QualName, ns};

use crate::dom::{DOCUMENT, Dom, Node, NodeData, NodeId};
use crate::names::is_block;
use crate::parse::{Reader, read};
use crate::policy::Limits;
use crate::report::LimitsReached;
use crate::text::clean_chars;

/// The message as a body with text and `<br>` only.
pub(crate) fn text_only(html: &str, limits: &Limits, reached: &mut LimitsReached) -> Vec<Node> {
    let dom = Dom::new();
    let page = element(&dom, "html", DOCUMENT);
    let body = element(&dom, "body", page);
    let reader = Flat {
        dom,
        body,
        max_breaks: limits.max_elements,
        breaks: Cell::new(0),
        at_line_start: Cell::new(true),
        break_pending: Cell::new(false),
        skipped: RefCell::new(None),
        produced_token: Cell::new(false),
    };
    // The writer counts the breaks too, exactly, and says when there were too many.
    read(reader, html, reached).dom.finish()
}

/// The text of the message as people read it: a line for each block, runs of white space as one space,
/// no characters that show text differently than it is written.
pub(crate) fn plain(html: &str, limits: &Limits) -> String {
    let end = html.floor_char_boundary(limits.max_input_bytes);
    // The caller has no use for what was left out: a text cut short is still the message's text.
    let nodes = text_only(&html[..end], limits, &mut LimitsReached::default());
    let mut text = String::new();
    for node in &nodes {
        match &node.data {
            // Runs of text are in the order of the message: nothing is ever moved in this tree.
            NodeData::Text(run) => {
                for c in clean_chars(run) {
                    let space = c.is_ascii_whitespace();
                    if space && (text.is_empty() || text.ends_with([' ', '\n'])) {
                        continue;
                    }
                    let c = if space { ' ' } else { c };
                    if text.len() + c.len_utf8() > limits.max_output_bytes {
                        return text;
                    }
                    text.push(c);
                }
            }
            NodeData::Element { name, .. } if &*name.local == "br" => {
                if text.ends_with(' ') {
                    text.pop();
                }
                if text.len() < limits.max_output_bytes {
                    text.push('\n');
                }
            }
            _ => {}
        }
    }
    if text.ends_with(' ') {
        text.pop();
    }
    text
}

fn element(dom: &Dom, name: &str, parent: NodeId) -> NodeId {
    let name = QualName::new(None, ns!(html), LocalName::from(name));
    let id = dom.create_element(name, Vec::new(), ElementFlags::default());
    dom.append(&parent, NodeOrText::AppendNode(id));
    id
}

struct Flat {
    dom: Dom,
    body: NodeId,
    max_breaks: usize,
    breaks: Cell<usize>,
    /// Whether nothing was written since the last break.
    at_line_start: Cell<bool>,
    /// Whether a break is due before the next text.
    break_pending: Cell<bool>,
    /// The element whose content is left out, and how many of its name are open.
    skipped: RefCell<Option<(LocalName, usize)>>,
    produced_token: Cell<bool>,
}

impl Flat {
    fn tag(&self, tag: &Tag) -> TokenSinkResult<()> {
        let start = tag.kind == StartTag;
        let mut skipped = self.skipped.borrow_mut();
        if let Some((name, open)) = &mut *skipped {
            if *name == tag.name {
                *open = match (start, tag.self_closing) {
                    (true, true) => *open,
                    (true, false) => *open + 1,
                    (false, _) => *open - 1,
                };
                if *open == 0 {
                    *skipped = None;
                }
            }
            return TokenSinkResult::Continue;
        }
        if &*tag.name == "br" || is_block(&tag.name) {
            // Several blocks that start or end together make one break.
            self.break_pending.set(!self.at_line_start.get());
        }
        if start
            && matches!(&*tag.name, "td" | "th")
            && !self.at_line_start.get()
            && !self.break_pending.get()
        {
            let space = NodeOrText::AppendText(" ".into());
            self.dom.append(&self.body, space);
        }
        if !start {
            return TokenSinkResult::Continue;
        }
        let (skip, result) = match &*tag.name {
            "iframe" | "noembed" | "noframes" | "style" | "xmp" => {
                (true, TokenSinkResult::RawData(RawKind::Rawtext))
            }
            "script" => (true, TokenSinkResult::RawData(RawKind::ScriptData)),
            "textarea" | "title" => (true, TokenSinkResult::RawData(RawKind::Rcdata)),
            "plaintext" => (true, TokenSinkResult::Plaintext),
            "math" | "svg" => (!tag.self_closing, TokenSinkResult::Continue),
            "applet" | "audio" | "canvas" | "datalist" | "object" | "select" | "template"
            | "video" => (true, TokenSinkResult::Continue),
            _ => (false, TokenSinkResult::Continue),
        };
        if skip {
            *skipped = Some((tag.name.clone(), 1));
        }
        result
    }
}

impl TokenSink for Flat {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        if matches!(token, Token::ParseError(_)) {
            return TokenSinkResult::Continue;
        }
        self.produced_token.set(true);
        match token {
            Token::TagToken(tag) => return self.tag(&tag),
            Token::CharacterTokens(text) if self.skipped.borrow().is_none() && !self.is_done() => {
                if self.break_pending.get() && !text.trim_ascii().is_empty() {
                    self.break_pending.set(false);
                    element(&self.dom, "br", self.body);
                    self.breaks.set(self.breaks.get() + 1);
                }
                if !text.trim_ascii().is_empty() {
                    self.at_line_start.set(false);
                }
                self.dom.append(&self.body, NodeOrText::AppendText(text));
            }
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

impl Reader for Flat {
    fn is_done(&self) -> bool {
        self.breaks.get() > self.max_breaks
    }

    fn take_produced(&self) -> bool {
        self.produced_token.replace(false)
    }
}
