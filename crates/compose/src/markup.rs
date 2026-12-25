//! HTML as a tree, for the two kinds this crate reads: what `QTextDocument` writes and what the
//! sanitiser writes. Both close every element they open, so the tokens are enough and none of the
//! repairs a browser makes are needed; other HTML is read without error, only less exactly.
//! Nothing here decides what is safe: whoever writes HTML from a tree does.

use std::cell::RefCell;
use std::collections::HashMap;

use html5ever::TokenizerResult;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{
    BufferQueue, StartTag, Tag, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts,
};

/// Elements nested deeper than this are replaced by their content, so that walking a tree
/// recursively is safe. The sanitiser stops at 256.
const MAX_DEPTH: usize = 300;

/// The index of a node in its [`Tree`].
pub(crate) type NodeId = usize;

/// The node that holds everything.
pub(crate) const ROOT: NodeId = 0;

/// An element.
#[derive(Debug, Default)]
pub(crate) struct Element {
    /// Its name, in lower case.
    pub(crate) name: String,
    /// Its attributes, names in lower case, each once.
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) children: Vec<NodeId>,
}

impl Element {
    /// The value of an attribute.
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Whether it has the class. Outlook on the web writes `x_` in front of the classes of a
    /// message it changes.
    pub(crate) fn has_class(&self, class: &str) -> bool {
        self.attr("class").is_some_and(|classes| {
            classes
                .split_ascii_whitespace()
                .any(|own| own.trim_start_matches("x_") == class)
        })
    }
}

/// One node.
#[derive(Debug)]
pub(crate) enum Node {
    Element(Element),
    Text(String),
}

/// A piece of HTML.
#[derive(Debug)]
pub(crate) struct Tree {
    nodes: Vec<Node>,
}

impl Tree {
    /// Reads `html`. Comments, document types, scripts and style sheets are left out.
    pub(crate) fn parse(html: &str) -> Self {
        let sink = Builder(RefCell::new(Building {
            nodes: vec![Node::Element(Element::default())],
            open: Vec::new(),
            names: HashMap::new(),
            parents: vec![ROOT],
            raw: None,
        }));
        let tokenizer = Tokenizer::new(sink, TokenizerOpts::default());
        let input = BufferQueue::default();
        input.push_back(StrTendril::from_slice(html));
        // It stops at the end of a script and at a `<meta charset>`; neither means anything here.
        while !matches!(tokenizer.feed(&input), TokenizerResult::Done) {}
        tokenizer.end();
        Self {
            nodes: tokenizer.sink.0.into_inner().nodes,
        }
    }

    /// Every node, in document order.
    pub(crate) fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter()
    }

    pub(crate) fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    /// The element `id`, or `None` when it is text.
    pub(crate) fn element(&self, id: NodeId) -> Option<&Element> {
        match &self.nodes[id] {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        }
    }

    /// The children of `id`; none when it is text.
    pub(crate) fn children(&self, id: NodeId) -> &[NodeId] {
        self.element(id)
            .map_or(&[], |element| element.children.as_slice())
    }

    /// The parent of every node, by its index; the root is its own.
    pub(crate) fn parents(&self) -> Vec<NodeId> {
        let mut parents = vec![ROOT; self.nodes.len()];
        for (id, node) in self.nodes.iter().enumerate() {
            if let Node::Element(element) = node {
                for child in &element.children {
                    parents[*child] = id;
                }
            }
        }
        parents
    }

    /// The element `id`, for changing it.
    pub(crate) fn element_mut(&mut self, id: NodeId) -> Option<&mut Element> {
        match &mut self.nodes[id] {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        }
    }

    /// Adds text at the end of the element `id`. It comes after every other node.
    pub(crate) fn append_text(&mut self, id: NodeId, text: &str) {
        let text_id = self.nodes.len();
        if let Node::Element(element) = &mut self.nodes[id] {
            element.children.push(text_id);
            self.nodes.push(Node::Text(text.to_owned()));
        }
    }

    /// Every element, in document order.
    pub(crate) fn elements(&self) -> impl Iterator<Item = &Element> {
        self.nodes.iter().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    /// Every element, for changing it.
    pub(crate) fn elements_mut(&mut self) -> impl Iterator<Item = &mut Element> {
        self.nodes.iter_mut().filter_map(|node| match node {
            Node::Element(element) => Some(element),
            Node::Text(_) => None,
        })
    }

    /// The first element named `name`, in document order.
    pub(crate) fn find(&self, name: &str) -> Option<NodeId> {
        // Nodes are made in document order.
        (0..self.nodes.len()).find(|id| self.element(*id).is_some_and(|e| e.name == name))
    }

    /// Writes what is in `id` as HTML again.
    pub(crate) fn write_children(&self, id: NodeId, out: &mut String) {
        for child in self.children(id) {
            self.write(*child, out);
        }
    }

    /// Writes `id` as HTML again.
    pub(crate) fn write(&self, id: NodeId, out: &mut String) {
        match &self.nodes[id] {
            Node::Text(text) => escape_text(text, out),
            Node::Element(element) => {
                out.push('<');
                out.push_str(&element.name);
                for (name, value) in &element.attrs {
                    write_attribute(name, value, out);
                }
                out.push('>');
                if !is_void(&element.name) {
                    self.write_children(id, out);
                    out.push_str("</");
                    out.push_str(&element.name);
                    out.push('>');
                }
            }
        }
    }
}

struct Building {
    nodes: Vec<Node>,
    /// The open elements: the name, and whether it has a node or is nested too deep for one.
    open: Vec<(String, bool)>,
    /// How many of each name are open, so an end tag that ends nothing costs nothing.
    names: HashMap<String, usize>,
    /// The nodes of the open elements, the root first.
    parents: Vec<NodeId>,
    /// The element whose raw text is being skipped.
    raw: Option<String>,
}

impl Building {
    fn parent(&self) -> NodeId {
        self.parents.last().copied().unwrap_or(ROOT)
    }

    fn append(&mut self, node: Node) -> NodeId {
        let parent = self.parent();
        let id = self.nodes.len();
        self.nodes.push(node);
        if let Node::Element(element) = &mut self.nodes[parent] {
            element.children.push(id);
        }
        id
    }

    fn text(&mut self, text: &str) {
        if self.raw.is_some() {
            return;
        }
        let parent = self.parent();
        let last = self.children_of(parent).last().copied();
        if let Some(Node::Text(before)) = last.map(|id| &mut self.nodes[id]) {
            before.push_str(text);
        } else {
            self.append(Node::Text(text.to_owned()));
        }
    }

    fn children_of(&self, id: NodeId) -> &[NodeId] {
        match &self.nodes[id] {
            Node::Element(element) => &element.children,
            Node::Text(_) => &[],
        }
    }

    fn start(&mut self, tag: &Tag) -> TokenSinkResult<()> {
        let name = tag.name.to_string();
        if let Some(kind) = raw_text(&name) {
            self.raw = Some(name);
            return TokenSinkResult::RawData(kind);
        }
        let has_node = self.parents.len() <= MAX_DEPTH;
        let node = has_node.then(|| {
            self.append(Node::Element(Element {
                name: name.clone(),
                attrs: tag
                    .attrs
                    .iter()
                    .map(|attr| (attr.name.local.to_string(), attr.value.to_string()))
                    .collect(),
                children: Vec::new(),
            }))
        });
        if !is_void(&name) {
            self.parents.extend(node);
            *self.names.entry(name.clone()).or_default() += 1;
            self.open.push((name, has_node));
        }
        TokenSinkResult::Continue
    }

    fn end(&mut self, name: &str) {
        if self.raw.as_deref() == Some(name) {
            self.raw = None;
            return;
        }
        if self.names.get(name).is_none_or(|open| *open == 0) {
            return;
        }
        while let Some((closed, has_node)) = self.open.pop() {
            if has_node {
                self.parents.pop();
            }
            if let Some(open) = self.names.get_mut(&closed) {
                *open -= 1;
            }
            if closed == name {
                break;
            }
        }
    }
}

struct Builder(RefCell<Building>);

impl TokenSink for Builder {
    type Handle = ();

    fn process_token(&self, token: Token, _line: u64) -> TokenSinkResult<()> {
        let mut building = self.0.borrow_mut();
        match token {
            Token::CharacterTokens(text) => building.text(&text),
            Token::TagToken(tag) if tag.kind == StartTag => return building.start(&tag),
            Token::TagToken(tag) => building.end(&tag.name),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}

/// Elements whose content is not markup, and never part of a message's text.
fn raw_text(name: &str) -> Option<RawKind> {
    match name {
        "iframe" | "noembed" | "noframes" | "style" | "xmp" => Some(RawKind::Rawtext),
        "script" => Some(RawKind::ScriptData),
        "textarea" | "title" => Some(RawKind::Rcdata),
        _ => None,
    }
}

/// Elements without an end tag.
fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "source"
            | "track"
            | "wbr"
    )
}

/// Writes ` name="value"`.
pub(crate) fn write_attribute(name: &str, value: &str, out: &mut String) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("&quot;"),
            c => escape(c, out),
        }
    }
    out.push('"');
}

/// Writes text.
pub(crate) fn escape_text(text: &str, out: &mut String) {
    for c in text.chars() {
        escape(c, out);
    }
}

fn escape(c: char, out: &mut String) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '\u{a0}' => out.push_str("&nbsp;"),
        c => out.push(c),
    }
}

#[cfg(test)]
mod tests {
    use my_mail_sanitize::{Policy, sanitize};
    use proptest::prelude::*;

    use super::*;

    fn again(html: &str) -> String {
        let mut out = String::new();
        Tree::parse(html).write_children(ROOT, &mut out);
        out
    }

    #[test]
    fn well_formed_html_is_written_as_it_was_read() {
        for html in [
            "",
            "a &amp; b &lt;c&gt; &nbsp;",
            "<p class=\"a\" style=\"font-family:&quot;A;B&quot;\">x<br>y<b>z</b></p><hr><img src=\"cid:a\">",
            "<pre>\n\nx</pre>",
        ] {
            assert_eq!(again(html), html);
        }
    }

    #[test]
    fn what_is_not_the_message_is_left_out() {
        assert_eq!(
            again("<!DOCTYPE html><!-- c --><style>p{}</style><script>1</script><title>t</title>a"),
            "a"
        );
    }

    #[test]
    fn tags_that_do_not_match_are_no_error() {
        assert_eq!(again("</b><p>a<b>b</p>c</b>"), "<p>a<b>b</b></p>c");
        assert_eq!(again("<P A=1 a=2>x"), "<p a=\"1\">x</p>");
    }

    #[test]
    fn deep_nesting_ends_and_loses_no_text() {
        let deep = 5000;
        let html = format!("{}x{}y", "<div>".repeat(deep), "</div>".repeat(deep));
        let written = again(&html);
        assert_eq!(written.matches("<div>").count(), MAX_DEPTH);
        assert!(written.contains('x') && written.ends_with("</div>y"));
    }

    #[test]
    fn classes_are_found_after_outlook_renamed_them() {
        let tree = Tree::parse("<p class='a x_b'>x");
        let id = tree.find("p").unwrap();
        let p = tree.element(id).unwrap();
        assert!(p.has_class("a") && p.has_class("b") && !p.has_class("c"));
        assert!(tree.find("div").is_none());
        assert!(tree.element(tree.children(id)[0]).is_none());
    }

    proptest! {
        #[test]
        fn sanitised_html_is_written_as_it_was_read(
            html in "(<(p|b|td|table|tr|pre|a href=x|img src='cid:a'|/p|/b|/table|br)>|[a-z<&\" \n]{0,4}){0,20}"
        ) {
            let safe = sanitize(&html, &Policy::default());
            prop_assert_eq!(again(safe.body()), safe.body());
        }
    }
}
