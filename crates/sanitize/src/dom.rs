//! The tree a message is parsed into: a flat arena that html5ever's tree builder fills. Nodes are
//! linked by index (parent, siblings, first and last child), so every operation the tree builder
//! asks for takes constant time and dropping a deep tree does not recurse.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use html5ever::interface::{ElemName, ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::StrTendril;
use html5ever::{Attribute, LocalName, Namespace, QualName, ns};

/// The index of a node in its [`Dom`].
pub(crate) type NodeId = usize;

/// The document node, always the first.
pub(crate) const DOCUMENT: NodeId = 0;

/// The most attributes one element is given. The HTML standard adds the attributes of every
/// further `<body>` and `<html>` tag to the first one; without a bound a message made of
/// `<body>` tags would cost quadratic time.
pub(crate) const MAX_ATTRIBUTES: usize = 256;

/// What a node is.
#[derive(Debug)]
pub(crate) enum NodeData {
    /// The document, or the separate document that holds a `<template>`'s content.
    Document,
    /// An element of any namespace.
    Element {
        name: QualName,
        attrs: Vec<Attribute>,
    },
    /// Text.
    Text(String),
    /// A processing instruction or a comment, should the tree builder make one: the parser is given
    /// none.
    Ignored,
}

/// One node and its links.
#[derive(Debug)]
pub(crate) struct Node {
    pub(crate) data: NodeData,
    parent: Option<NodeId>,
    previous: Option<NodeId>,
    pub(crate) next: Option<NodeId>,
    pub(crate) first_child: Option<NodeId>,
    last_child: Option<NodeId>,
}

impl Node {
    fn new(data: NodeData) -> Self {
        Self {
            data,
            parent: None,
            previous: None,
            next: None,
            first_child: None,
            last_child: None,
        }
    }

    /// The name of an HTML element; `None` for everything else, SVG and `MathML` included.
    pub(crate) fn html_name(&self) -> Option<&str> {
        match &self.data {
            NodeData::Element { name, .. } if name.ns == ns!(html) => Some(&name.local),
            _ => None,
        }
    }

    /// What it stands in.
    pub(crate) const fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// The element's attributes; empty for other nodes.
    pub(crate) fn attrs(&self) -> &[Attribute] {
        match &self.data {
            NodeData::Element { attrs, .. } => attrs,
            _ => &[],
        }
    }
}

/// The value of an attribute without a namespace.
pub(crate) fn attribute<'a>(attrs: &'a [Attribute], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|attr| attr.name.ns == ns!() && &*attr.name.local == name)
        .map(|attr| &*attr.value)
}

/// The tree under construction.
#[derive(Debug)]
pub(crate) struct Dom {
    nodes: RefCell<Vec<Node>>,
    elements: Cell<usize>,
    /// How much the tree builder asked for: it looks at names and compares nodes in every walk over
    /// its open elements, which is what costs time in a hostile message.
    work: Cell<u64>,
    /// How many elements of each name (in lower case) can be open: those created, without those
    /// said to be closed. The tree builder does not say it of all, so it is never too few.
    maybe_open: RefCell<HashMap<LocalName, usize>>,
}

impl Dom {
    pub(crate) fn new() -> Self {
        Self {
            nodes: RefCell::new(vec![Node::new(NodeData::Document)]),
            elements: Cell::new(0),
            work: Cell::new(0),
            maybe_open: RefCell::new(HashMap::new()),
        }
    }

    /// How much work was asked for so far, in steps of a few nanoseconds.
    pub(crate) fn work(&self) -> u64 {
        self.work.get()
    }

    /// Notes work.
    pub(crate) fn add_work(&self, steps: u64) {
        self.work.set(self.work.get().saturating_add(steps));
    }

    /// Whether an element of this name (in lower case) can be open.
    pub(crate) fn may_be_open(&self, name: &LocalName) -> bool {
        self.maybe_open
            .borrow()
            .get(name)
            .is_some_and(|count| *count > 0)
    }

    /// How many elements were created so far.
    pub(crate) fn elements(&self) -> usize {
        self.elements.get()
    }

    fn add(&self, data: NodeData) -> NodeId {
        let mut nodes = self.nodes.borrow_mut();
        nodes.push(Node::new(data));
        nodes.len() - 1
    }

    /// Inserts `child` (a node or text) under `parent`, before `before` or at the end. Text joins
    /// the text node in front of it.
    fn insert(&self, parent: NodeId, before: Option<NodeId>, child: NodeOrText<NodeId>) {
        let previous = {
            let nodes = self.nodes.borrow();
            before.map_or(nodes[parent].last_child, |id| nodes[id].previous)
        };
        let id = match child {
            NodeOrText::AppendNode(id) => {
                self.detach(id);
                id
            }
            NodeOrText::AppendText(text) => {
                if let Some(previous) = previous
                    && let NodeData::Text(existing) = &mut self.nodes.borrow_mut()[previous].data
                {
                    existing.push_str(&text);
                    return;
                }
                self.add(NodeData::Text(text.into()))
            }
        };
        let mut nodes = self.nodes.borrow_mut();
        // Detaching `id` can have changed what stands in front of `before`.
        let previous = before.map_or(nodes[parent].last_child, |id| nodes[id].previous);
        nodes[id].parent = Some(parent);
        nodes[id].previous = previous;
        nodes[id].next = before;
        match previous {
            Some(previous) => nodes[previous].next = Some(id),
            None => nodes[parent].first_child = Some(id),
        }
        match before {
            Some(before) => nodes[before].previous = Some(id),
            None => nodes[parent].last_child = Some(id),
        }
    }

    fn detach(&self, id: NodeId) {
        let mut nodes = self.nodes.borrow_mut();
        let Some(parent) = nodes[id].parent.take() else {
            return;
        };
        let previous = nodes[id].previous.take();
        let next = nodes[id].next.take();
        match previous {
            Some(previous) => nodes[previous].next = next,
            None => nodes[parent].first_child = next,
        }
        match next {
            Some(next) => nodes[next].previous = previous,
            None => nodes[parent].last_child = previous,
        }
    }
}

/// The work of making an element, in the steps of [`Dom::work`].
const CREATION: u64 = 20;

/// A name as a tag has it: SVG's `foreignObject` ends with `</foreignobject>`.
fn lower_case(name: &LocalName) -> LocalName {
    if name.bytes().any(|byte| byte.is_ascii_uppercase()) {
        LocalName::from(name.to_ascii_lowercase())
    } else {
        name.clone()
    }
}

/// An element's name, copied out of the arena: the tree builder may hold it while it changes the
/// tree. Names are interned, so the copy is a pointer.
#[derive(Debug)]
pub(crate) struct Name {
    ns: Namespace,
    local: LocalName,
}

impl ElemName for Name {
    fn ns(&self) -> &Namespace {
        &self.ns
    }

    fn local_name(&self) -> &LocalName {
        &self.local
    }
}

impl TreeSink for Dom {
    type Handle = NodeId;
    type Output = Vec<Node>;
    type ElemName<'a> = Name;

    fn finish(self) -> Vec<Node> {
        self.nodes.into_inner()
    }

    fn parse_error(&self, _message: Cow<'static, str>) {}

    fn get_document(&self) -> NodeId {
        DOCUMENT
    }

    fn elem_name(&self, target: &NodeId) -> Name {
        self.add_work(1);
        match &self.nodes.borrow()[*target].data {
            NodeData::Element { name, .. } => Name {
                ns: name.ns.clone(),
                local: name.local.clone(),
            },
            // The tree builder only asks about elements; no element has an empty name.
            _ => Name {
                ns: ns!(),
                local: LocalName::from(""),
            },
        }
    }

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<Attribute>,
        _flags: ElementFlags,
    ) -> NodeId {
        self.elements.set(self.elements.get() + 1);
        self.add_work(CREATION);
        *self
            .maybe_open
            .borrow_mut()
            .entry(lower_case(&name.local))
            .or_default() += 1;
        self.add(NodeData::Element { name, attrs })
    }

    fn create_comment(&self, _text: StrTendril) -> NodeId {
        self.add(NodeData::Ignored)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> NodeId {
        self.add(NodeData::Ignored)
    }

    fn append(&self, parent: &NodeId, child: NodeOrText<NodeId>) {
        self.insert(*parent, None, child);
    }

    fn append_based_on_parent_node(
        &self,
        element: &NodeId,
        prev_element: &NodeId,
        child: NodeOrText<NodeId>,
    ) {
        let parent = self.nodes.borrow()[*element].parent;
        match parent {
            Some(parent) => self.insert(parent, Some(*element), child),
            None => self.insert(*prev_element, None, child),
        }
    }

    fn append_doctype_to_document(&self, _: StrTendril, _: StrTendril, _: StrTendril) {}

    fn get_template_contents(&self, _target: &NodeId) -> NodeId {
        // A document of its own that nothing links to: a template's content is not part of the
        // message, and no walk over the tree meets it.
        self.add(NodeData::Document)
    }

    fn same_node(&self, x: &NodeId, y: &NodeId) -> bool {
        self.add_work(1);
        x == y
    }

    fn pop(&self, node: &NodeId) {
        if let NodeData::Element { name, .. } = &self.nodes.borrow()[*node].data
            && let Some(count) = self
                .maybe_open
                .borrow_mut()
                .get_mut(&lower_case(&name.local))
        {
            *count = count.saturating_sub(1);
        }
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &NodeId, new_node: NodeOrText<NodeId>) {
        let parent = self.nodes.borrow()[*sibling].parent;
        if let Some(parent) = parent {
            self.insert(parent, Some(*sibling), new_node);
        }
    }

    fn add_attrs_if_missing(&self, target: &NodeId, attrs: Vec<Attribute>) {
        if let NodeData::Element {
            attrs: existing, ..
        } = &mut self.nodes.borrow_mut()[*target].data
        {
            for attr in attrs {
                if existing.len() >= MAX_ATTRIBUTES {
                    return;
                }
                if existing.iter().all(|other| other.name != attr.name) {
                    existing.push(attr);
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &NodeId) {
        self.detach(*target);
    }

    fn reparent_children(&self, node: &NodeId, new_parent: &NodeId) {
        loop {
            let child = self.nodes.borrow()[*node].first_child;
            let Some(child) = child else {
                return;
            };
            self.insert(*new_parent, None, NodeOrText::AppendNode(child));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(content: &str) -> NodeOrText<NodeId> {
        NodeOrText::AppendText(content.into())
    }

    fn element(dom: &Dom) -> NodeId {
        let name = QualName::new(None, ns!(html), LocalName::from("p"));
        dom.create_element(name, Vec::new(), ElementFlags::default())
    }

    fn children(dom: &Dom, parent: NodeId) -> Vec<NodeId> {
        let nodes = dom.nodes.borrow();
        let mut forwards = Vec::new();
        let mut next = nodes[parent].first_child;
        while let Some(id) = next {
            assert_eq!(nodes[id].parent, Some(parent));
            forwards.push(id);
            next = nodes[id].next;
        }
        let mut backwards = Vec::new();
        let mut previous = nodes[parent].last_child;
        while let Some(id) = previous {
            backwards.push(id);
            previous = nodes[id].previous;
        }
        backwards.reverse();
        assert_eq!(forwards, backwards);
        forwards
    }

    #[test]
    fn nodes_are_linked_both_ways() {
        let dom = Dom::new();
        let (a, b, c) = (element(&dom), element(&dom), element(&dom));
        dom.append(&DOCUMENT, NodeOrText::AppendNode(a));
        dom.append(&DOCUMENT, NodeOrText::AppendNode(c));
        dom.append_before_sibling(&c, NodeOrText::AppendNode(b));
        assert_eq!(children(&dom, DOCUMENT), [a, b, c]);
        // Moving a node takes it out of where it was, also right in front of itself.
        dom.append_before_sibling(&c, NodeOrText::AppendNode(b));
        assert_eq!(children(&dom, DOCUMENT), [a, b, c]);
        dom.append_before_sibling(&a, NodeOrText::AppendNode(c));
        assert_eq!(children(&dom, DOCUMENT), [c, a, b]);
        dom.remove_from_parent(&a);
        dom.remove_from_parent(&a);
        assert_eq!(children(&dom, DOCUMENT), [c, b]);
        dom.append_before_sibling(&a, text("lost: no parent"));
        dom.append(&a, NodeOrText::AppendNode(b));
        dom.reparent_children(&DOCUMENT, &a);
        assert_eq!(children(&dom, DOCUMENT), [0_usize; 0]);
        assert_eq!(children(&dom, a), [b, c]);
        assert_eq!(dom.elements(), 3);
    }

    #[test]
    fn text_joins_the_text_in_front_of_it() {
        let dom = Dom::new();
        let a = element(&dom);
        dom.append(&DOCUMENT, text("one "));
        dom.append(&DOCUMENT, text("two"));
        dom.append(&DOCUMENT, NodeOrText::AppendNode(a));
        dom.append_before_sibling(&a, text(" three"));
        dom.append_based_on_parent_node(&a, &DOCUMENT, text(" four"));
        let ids = children(&dom, DOCUMENT);
        assert_eq!(ids.len(), 2);
        assert!(
            matches!(&dom.nodes.borrow()[ids[0]].data, NodeData::Text(t) if t == "one two three four")
        );
        let detached = element(&dom);
        dom.append_based_on_parent_node(&detached, &a, text("inside"));
        assert_eq!(children(&dom, a).len(), 1);
    }

    #[test]
    fn later_tags_add_a_bounded_number_of_attributes() {
        let dom = Dom::new();
        let a = element(&dom);
        let attr = |name: String| Attribute {
            name: QualName::new(None, ns!(), LocalName::from(name)),
            value: "x".into(),
        };
        dom.add_attrs_if_missing(&a, vec![attr("a".into()), attr("a".into())]);
        assert_eq!(dom.nodes.borrow()[a].attrs().len(), 1);
        dom.add_attrs_if_missing(&a, (0..1000).map(|n| attr(format!("b{n}"))).collect());
        let nodes = dom.finish();
        assert_eq!(nodes[a].attrs().len(), MAX_ATTRIBUTES);
        assert_eq!(attribute(nodes[a].attrs(), "a"), Some("x"));
        assert_eq!(attribute(nodes[a].attrs(), "zz"), None);
        assert_eq!(nodes[a].html_name(), Some("p"));
        assert_eq!(nodes[DOCUMENT].html_name(), None);
        assert_eq!(nodes[DOCUMENT].attrs().len(), 0);
    }

    #[test]
    fn names_that_can_be_open_are_counted() {
        let dom = Dom::new();
        let p = LocalName::from("p");
        assert!(!dom.may_be_open(&p));
        let (a, _b) = (element(&dom), element(&dom));
        dom.pop(&a);
        assert!(dom.may_be_open(&p));
        dom.pop(&a);
        dom.pop(&DOCUMENT);
        assert!(!dom.may_be_open(&p));
        let name = QualName::new(None, ns!(svg), LocalName::from("foreignObject"));
        dom.create_element(name, Vec::new(), ElementFlags::default());
        assert!(dom.may_be_open(&LocalName::from("foreignobject")));
        let work = dom.work();
        dom.elem_name(&a);
        assert!(!dom.same_node(&a, &DOCUMENT));
        assert_eq!(dom.work(), work + 2);
    }

    #[test]
    fn only_elements_have_names() {
        let dom = Dom::new();
        assert_eq!(&**dom.elem_name(&DOCUMENT).local_name(), "");
        let a = element(&dom);
        assert_eq!(&**dom.elem_name(&a).local_name(), "p");
        assert_ne!(dom.get_template_contents(&a), DOCUMENT);
    }
}
