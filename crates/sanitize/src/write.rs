//! Writing the tree of a message as sanitised HTML: only what is on the allow-lists is written,
//! every value is checked, escaped and written anew. One walk over the tree, without recursion.

use std::fmt::Write as _;

use html5ever::Attribute;

use crate::aloud::{Aloud, Gap, ReadAloud};
use crate::css::{
    Context, Display, Known, Place, Resize, Scale, Shown, Sight, Size, Style, StyleSheets,
    write_string,
};
use crate::dom::{DOCUMENT, Node, NodeData, NodeId, attribute};
use crate::found::Found;
use crate::links::LinkText;
use crate::names::{
    BODY_ELEMENT, allowed_element, attribute_allowed, dropped_with_content, is_block, is_reserved,
    is_void,
};
use crate::plain;
use crate::policy::{Policy, Purpose};
use crate::report::LimitsReached;
use crate::text::{Drawing, clean_attribute, clean_chars};
use crate::urls::{LinkTarget, first_candidate, image_source, is_remote, link_target};

/// The result of a walk.
pub(crate) struct Written {
    /// The [`BODY_ELEMENT`] and what is in it.
    pub(crate) body: String,
    /// The rules of the message's style sheets.
    pub(crate) css: String,
    pub(crate) found: Found,
    /// In the order the links start.
    pub(crate) links: Vec<LinkText>,
    /// Everything in it is on the list of a plain message ([`crate::plain`]), and it is written as one.
    pub(crate) plain: bool,
    /// What a screen reader says of it.
    aloud: ReadAloud,
    /// See [`shown`].
    shown: Vec<Shown>,
}

/// What the message is looked through for, besides being written.
#[derive(Clone, Copy)]
enum Besides {
    /// So many bytes of its text for a screen reader.
    Aloud(usize),
    /// The same, and whether nothing in it is unseen.
    Certain(usize),
    /// What is seen of each element.
    Shown,
}

/// Writes the message in `nodes`. `source_len` is the length of the HTML it was parsed from. In the
/// `last_rounds` a value that is not yet as it would be written is left out.
///
/// For our viewer it is written as a plain message first. What is not one stops at the first thing that is not on the
/// list, and is written as its sender made it.
pub(crate) fn write(
    nodes: &[Node],
    source_len: usize,
    policy: &Policy,
    last_rounds: bool,
    reached: &mut LimitsReached,
) -> Written {
    if policy.purpose == Purpose::Writing {
        return write_as(nodes, source_len, policy, last_rounds, false, None, reached);
    }
    let mut reached_plain = *reached;
    let written = write_as(
        nodes,
        source_len,
        policy,
        last_rounds,
        true,
        None,
        &mut reached_plain,
    );
    if written.plain {
        *reached = reached_plain;
        return written;
    }
    write_as(nodes, source_len, policy, last_rounds, false, None, reached)
}

/// The text of the message in `nodes` for a screen reader: what is seen of it, `most` bytes at most.
pub(crate) fn aloud(nodes: &[Node], source_len: usize, policy: &Policy, most: usize) -> ReadAloud {
    let reached = &mut LimitsReached::default();
    // As it was made: a plain message leaves out nothing that is read.
    write_as(
        nodes,
        source_len,
        policy,
        false,
        false,
        Some(Besides::Aloud(most)),
        reached,
    )
    .aloud
}

/// The text that is seen; `None` when that cannot be told, or there is more than `most` bytes of it.
pub(crate) fn certain(
    nodes: &[Node],
    source_len: usize,
    policy: &Policy,
    most: usize,
) -> Option<String> {
    let reached = &mut LimitsReached::default();
    let besides = Some(Besides::Certain(most));
    let written = write_as(nodes, source_len, policy, false, false, besides, reached);
    let is_certain = !written.shown.contains(&Shown::TooMuchWork);
    (is_certain && written.aloud.is_whole).then_some(written.aloud.text)
}

/// What is seen of the text in each element of the message, in their order, the body first.
pub(crate) fn shown(nodes: &[Node], source_len: usize, policy: &Policy) -> Vec<Shown> {
    let reached = &mut LimitsReached::default();
    write_as(
        nodes,
        source_len,
        policy,
        false,
        false,
        Some(Besides::Shown),
        reached,
    )
    .shown
}

/// Writes the message as a `plain` one, or as its sender made it. The result says when it is not plain;
/// then there is not all of it. What it is looked through for `besides` is collected.
fn write_as(
    nodes: &[Node],
    source_len: usize,
    policy: &Policy,
    last_rounds: bool,
    plain: bool,
    besides: Option<Besides>,
    reached: &mut LimitsReached,
) -> Written {
    let write_with = |known: Known, reached: &mut LimitsReached| {
        let mut writer = Writer {
            nodes,
            policy,
            last_rounds,
            plain,
            beyond_plain: false,
            reached,
            out: String::new(),
            found: Found::default(),
            sheets: StyleSheets::with(known, plain),
            sheets_in_head: 0,
            links: Vec::new(),
            open_links: Vec::new(),
            seen: Seen::default(),
            aloud: match besides {
                Some(Besides::Aloud(most) | Besides::Certain(most)) => Some(Aloud::new(most)),
                _ => None,
            },
            shown: Vec::new(),
            steps: Vec::new(),
            depth: 0,
            elements: 0,
            // The attributes of one tag are parsed once and written once, unless the parser opened
            // a formatting element again (`<b><p>x</b><p>y`). Only hostile mail repeats much that
            // way.
            attribute_bytes_left: source_len.saturating_mul(2),
            drawing: Drawing::default(),
            at_start_of_pre: false,
            full: false,
        };
        writer.message();
        writer.reached.css |= writer.sheets.too_large;
        let sheet_in_body = writer.sheets.count > writer.sheets_in_head;
        let known = sheet_in_body.then_some(writer.sheets.known);
        let written = Written {
            body: writer.out,
            css: writer.sheets.css,
            found: writer.found,
            links: writer.links,
            plain: plain && !writer.beyond_plain,
            aloud: writer.aloud.map(Aloud::finish).unwrap_or_default(),
            shown: writer.shown,
        };
        (written, known)
    };
    let first = match besides {
        Some(besides) => Known::for_reading(!matches!(besides, Besides::Aloud(_))),
        None => Known::default(),
    };
    let (written, known) = write_with(first, reached);
    match known {
        // A sheet in the body counts for what stands before it too.
        Some(known) if written.plain || !plain => write_with(known, reached).0,
        _ => written,
    }
}

/// What is left to do, the next thing last.
enum Step {
    /// Write a node, then its next siblings.
    Siblings(NodeId),
    /// Look through nodes that are not written, and their next siblings. The flag says whether
    /// style sheets count there.
    Dropped(NodeId, bool),
    /// Write an end tag.
    Close(&'static str),
    /// The innermost link ends.
    EndLink,
    /// What stood in an element is over: things are as visible as before it. What stands between it and
    /// what follows comes with it.
    Leave(Seen, Gap),
}

/// What hides the place in the message that is being written, as far as styles tell.
#[derive(Clone, Copy, Default)]
#[allow(clippy::struct_excessive_bools)] // Independent facts, not a state.
struct Seen {
    /// `display: none`, here or around it.
    gone: bool,
    /// `visibility: hidden`.
    invisible: bool,
    /// The text is too small to read.
    unreadable: bool,
    /// What is seen, for a screen reader.
    sight: Sight,
    /// How many lists it is in, for a screen reader.
    lists: usize,
    /// In a table, for a plain message.
    in_cell: bool,
    /// How small or large the text is, for a plain message.
    scale: Scale,
}

impl Seen {
    fn text_is_hidden(self) -> bool {
        self.gone || self.invisible || self.unreadable
    }

    /// The same inside an element.
    fn inside(self, size: &Size, attrs: &[Attribute]) -> Self {
        Self {
            gone: self.gone
                || size.display.map_or_else(
                    || attribute(attrs, "hidden").is_some(),
                    |display| display == Display::Gone,
                ),
            invisible: size.visible.map_or(self.invisible, |visible| !visible),
            unreadable: size.readable.map_or(self.unreadable, |readable| !readable),
            ..self
        }
    }
}

/// What was read of an element's `style` before its attributes are written.
struct Look {
    style: Style,
    size: Size,
    /// Whether a picture behind it would show nothing.
    shows_nothing: bool,
}

#[allow(clippy::struct_excessive_bools)] // Independent facts, not a state.
struct Writer<'a> {
    nodes: &'a [Node],
    policy: &'a Policy,
    last_rounds: bool,
    /// The message is written as a plain one.
    plain: bool,
    /// It is not: what is written of it is of no use.
    beyond_plain: bool,
    reached: &'a mut LimitsReached,
    out: String,
    found: Found,
    sheets: StyleSheets,
    /// Before those that follow something may have been written.
    sheets_in_head: usize,
    links: Vec<LinkText>,
    /// The links that are open, by their place in `links`, the innermost last: a table inside a
    /// link may hold links of its own.
    open_links: Vec<usize>,
    seen: Seen,
    aloud: Option<Aloud>,
    /// What is seen in each element so far.
    shown: Vec<Shown>,
    steps: Vec<Step>,
    /// How many elements are open inside the body.
    depth: usize,
    elements: usize,
    attribute_bytes_left: usize,
    /// Whether the text so far draws, for a plain message.
    drawing: Drawing,
    /// Whether nothing was written since a `<pre>` tag: the parser drops a line feed there.
    at_start_of_pre: bool,
    /// Whether a limit was reached: nothing more is written, only closed.
    full: bool,
}

impl<'a> Writer<'a> {
    /// The children of a node that are not only white space.
    fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + use<'a> {
        let nodes = self.nodes;
        std::iter::successors(nodes[id].first_child, |id| nodes[*id].next).filter(
            |id| !matches!(&nodes[*id].data, NodeData::Text(text) if text.trim_ascii().is_empty()),
        )
    }

    fn child_named(&self, id: NodeId, name: &str) -> Option<NodeId> {
        self.children(id)
            .find(|child| self.nodes[*child].html_name() == Some(name))
    }

    /// Writes the whole message.
    fn message(&mut self) {
        let html = self.child_named(DOCUMENT, "html");
        if let Some(head) = html.and_then(|html| self.child_named(html, "head")) {
            if let Some(first) = self.nodes[head].first_child {
                self.steps.push(Step::Dropped(first, true));
            }
            self.run();
        }
        self.sheets_in_head = self.sheets.count;
        self.out.push('<');
        self.out.push_str(BODY_ELEMENT);
        if let Some(html) = html
            && let Some(body) = self.child_named(html, "body")
        {
            let (container, first) = match self.stand_in(body) {
                // One of our own results; its style sheet was read with the head.
                Some(inner) => (inner, self.nodes[inner].first_child),
                None => (body, self.nodes[body].first_child),
            };
            if let Some(rules) = &mut self.sheets.known.sight {
                rules.look_over(self.nodes, container, self.attribute_bytes_left);
            }
            self.body_attributes(self.nodes[html].attrs(), container);
            self.shown.push(self.seen.sight.shown());
            self.out.push('>');
            self.steps.extend(first.map(Step::Siblings));
            self.run();
        } else {
            self.shown.push(Shown::Seen);
            self.out.push('>');
        }
        self.out.push_str("</");
        self.out.push_str(BODY_ELEMENT);
        self.out.push('>');
    }

    /// The body's stand-in, when the body holds nothing else: then the message is a result of
    /// ours. A message that is written that way itself only gets what its body would.
    fn stand_in(&self, body: NodeId) -> Option<NodeId> {
        let mut children = self.children(body);
        let only = children.next()?;
        (self.nodes[only].html_name() == Some(BODY_ELEMENT)
            && children.next().is_none()
            && self.nodes[body].attrs().is_empty())
        .then_some(only)
    }

    fn run(&mut self) {
        while let Some(step) = self.steps.pop() {
            match step {
                Step::Siblings(id) => {
                    if self.full {
                        continue;
                    }
                    self.steps.extend(self.nodes[id].next.map(Step::Siblings));
                    self.node(id);
                }
                Step::Dropped(id, sheets) => {
                    let next = self.nodes[id].next;
                    self.steps
                        .extend(next.map(|next| Step::Dropped(next, sheets)));
                    self.dropped(id, sheets);
                }
                Step::Close(name) => {
                    self.depth -= 1;
                    self.at_start_of_pre = false;
                    self.out.push_str("</");
                    self.out.push_str(name);
                    self.out.push('>');
                }
                Step::EndLink => {
                    self.open_links.pop();
                }
                Step::Leave(seen, gap) => {
                    // It is over as something that is there, or was not.
                    self.edge(gap);
                    self.seen = seen;
                    if let Some(aloud) = &mut self.aloud {
                        aloud.close_lists(seen.lists);
                    }
                }
            }
        }
    }

    fn node(&mut self, id: NodeId) {
        let nodes = self.nodes;
        let node = &nodes[id];
        match &node.data {
            NodeData::Text(text) => self.text(text),
            NodeData::Document | NodeData::Ignored => {}
            NodeData::Element { attrs, .. } => {
                // SVG and `MathML` have no HTML name.
                let Some(name) = node.html_name() else {
                    return self.dropped(id, false);
                };
                if name == "style" || dropped_with_content(name) {
                    return self.dropped(id, true);
                }
                match allowed_element(name) {
                    Some(name) => self.element(name, attrs, id),
                    // Its content stays.
                    None => self.steps.extend(node.first_child.map(Step::Siblings)),
                }
            }
        }
    }

    /// Writes an allowed element's start tag and plans the rest of it.
    fn element(&mut self, name: &'static str, attrs: &[Attribute], id: NodeId) {
        let content = self.nodes[id].first_child.map(Step::Siblings);
        if self.depth >= self.policy.limits.max_depth && !is_void(name) {
            self.reached.depth = true;
            self.steps.extend(content);
            return;
        }
        if self.elements >= self.policy.limits.max_elements {
            self.reached.elements = true;
            self.full = true;
            return;
        }
        let cost: usize = attrs.iter().map(|attr| attr.value.len()).sum();
        let Some(left) = self.attribute_bytes_left.checked_sub(cost) else {
            self.reached.output = true;
            self.full = true;
            return;
        };
        self.attribute_bytes_left = left;

        let outside = self.seen;
        let look = self.look(name, attrs, id);
        self.shown.push(if name == "img" {
            self.picture_shown(&look.size)
        } else {
            self.seen.sight.shown()
        });
        let mut name = name;
        let mut tag = String::from("<");
        let mut target = None;
        if self.plain && !self.is_tracker(name, attrs, &look) {
            let Some(written) = self.plain_element(name, attrs, &look, id, &mut tag) else {
                return self.give_up();
            };
            name = written;
        } else {
            tag.push_str(name);
        }
        if name == "img" {
            let kept = self.image(attrs, &look, &mut tag);
            self.seen = outside;
            if !kept {
                return;
            }
        } else {
            if !self.plain {
                for attr in attrs {
                    self.attribute(name, attr, &look, &mut tag);
                }
            }
            if name == "a"
                && let Some(LinkTarget::Url(url)) = attribute(attrs, "href").and_then(link_target)
            {
                // The viewer opens links itself; should one ever be followed, the page learns
                // nothing about where it was.
                tag.push_str(" rel=\"noopener noreferrer\"");
                target = Some(url);
            }
        }
        tag.push('>');
        // The end tags of what is open come on top; they are bounded by the depth.
        if self.out.len() + tag.len() > self.policy.limits.max_output_bytes {
            self.reached.output = true;
            self.full = true;
            return;
        }
        self.out.push_str(&tag);
        self.elements += 1;
        self.at_start_of_pre = name == "pre";
        let gap = match look.size.display {
            Some(Display::Block) => Gap::Line,
            None if is_block(name) || name == "br" => Gap::Line,
            None if matches!(name, "td" | "th") => Gap::Cell,
            Some(_) | None => Gap::None,
        };
        self.edge(gap);
        self.read_list(name, attrs);
        if is_void(name) {
            self.seen = outside;
            return;
        }
        self.depth += 1;
        self.steps.push(Step::Leave(outside, gap));
        self.steps.push(Step::Close(name));
        if let Some(target) = target {
            self.open_links.push(self.links.len());
            self.links.push(LinkText::new(target));
            self.steps.push(Step::EndLink);
        }
        self.steps.extend(content);
    }

    /// Reads what styles say about an element and enters it.
    fn look(&mut self, name: &str, attrs: &[Attribute], id: NodeId) -> Look {
        let style = attribute(attrs, "style").map_or_else(Style::default, |css| {
            Style::of_attribute(css, &mut self.found)
        });
        let given = if matches!(name, "img" | "table" | "td" | "th") {
            Size {
                width: attribute(attrs, "width").and_then(dimension),
                height: attribute(attrs, "height").and_then(dimension),
                ..Size::default()
            }
        } else {
            Size::default()
        };
        let size = given
            .overridden_by(self.sheets.size_of(name, attrs))
            .overridden_by(style.size);
        self.seen = self.seen.inside(&size, attrs);
        self.see(id, &style);
        Look {
            shows_nothing: size.is_pixel() || self.is_never_seen(),
            style,
            size,
        }
    }

    /// Notes what is seen inside an element, for a screen reader.
    fn see(&mut self, id: NodeId, style: &Style) {
        if let Some(rules) = &mut self.sheets.known.sight {
            self.seen.sight = self.seen.sight.inside(rules, self.nodes, id, style);
        }
    }

    /// Something begins or ends that stands apart from what is around it.
    fn edge(&mut self, gap: Gap) {
        if gap >= Gap::Cell {
            self.link_text("\n");
        }
        if !self.seen.sight.gone
            && let Some(aloud) = &mut self.aloud
        {
            aloud.gap(gap);
        }
    }

    /// Notes a list or an item of one, for a screen reader.
    fn read_list(&mut self, name: &str, attrs: &[Attribute]) {
        let is_read = self.is_read();
        let Some(aloud) = &mut self.aloud else {
            return;
        };
        let number = |name| attribute(attrs, name).and_then(|number| number.trim().parse().ok());
        match name {
            "ol" => aloud.open_list(Some(number("start").unwrap_or(1))),
            "ul" => aloud.open_list(None),
            "li" if is_read => aloud.item(number("value")),
            _ => {}
        }
        self.seen.lists = aloud.depth();
    }

    /// Whether a screen reader is to say what is written now.
    fn is_read(&self) -> bool {
        self.seen.sight.is_seen()
    }

    /// The message is not plain: nothing more is written of it as one.
    fn give_up(&mut self) {
        self.beyond_plain = true;
        self.full = true;
        self.steps.clear();
    }

    /// Whether an element is a remote picture that shows nothing, of which nothing is left.
    fn is_tracker(&self, name: &str, attrs: &[Attribute], look: &Look) -> bool {
        name == "img"
            && self.shows_nothing(&look.size)
            && image_source(picture_of(attrs), self.policy).is_remote()
    }

    /// Writes the name and the attributes of an element as a plain message has them, enters it and
    /// returns what it is written as; `None` when it is not on the list.
    fn plain_element(
        &mut self,
        name: &'static str,
        attrs: &[Attribute],
        look: &Look,
        id: NodeId,
        tag: &mut String,
    ) -> Option<&'static str> {
        let nodes = self.nodes;
        if name == "hr" {
            // Outlook on the web puts one above the message that was answered.
            return plain::starts_with_a_label(nodes, nodes[id].next).then(|| {
                tag.push_str("br");
                "br"
            });
        }
        let in_link = name == "a" || !self.open_links.is_empty();
        let in_table = plain::is_of_a_table(name);
        let style = look.style.plain(Place {
            in_sheet: false,
            block: is_block(name),
            cell: in_table,
            link: in_link,
        })?;
        let written = plain::element(name, &style, self.seen.in_cell, || {
            plain::starts_with_a_label(nodes, nodes[id].first_child)
        })?;
        tag.push_str(written);
        self.seen.in_cell |= in_table;
        let has_size = name == "font" && attribute(attrs, "size").is_some();
        self.seen.scale = self
            .seen
            .scale
            .inside(name)?
            .after(has_size.then_some(Resize::To))?
            .after(style.step)?;
        for attr in attrs {
            if &*attr.name.local == "style" && attr.name.ns.is_empty() {
                if !style.css.is_empty() && self.is_final(&style.css, &attr.value) {
                    push_attribute("style", &style.css, tag);
                }
            } else if plain::attribute(written, attr, in_link)? {
                self.attribute(written, attr, look, tag);
            }
        }
        Some(written)
    }

    /// Whether what is written now is hidden, and no rule could show it at another width.
    fn is_never_seen(&self) -> bool {
        (self.seen.gone || self.seen.invisible) && !self.sheets.reveals()
    }

    /// Adds to the text of the innermost link: a click goes there, not to one around it.
    fn link_text(&mut self, text: &str) {
        if let Some(index) = self.open_links.last() {
            self.links[*index].push(text, self.seen.text_is_hidden());
        }
    }

    /// Writes one attribute if it is allowed and something is left of its value.
    fn attribute(&mut self, element: &str, attr: &Attribute, look: &Look, tag: &mut String) {
        let name = &*attr.name.local;
        let raw = &*attr.value;
        if !attr.name.ns.is_empty() {
            return;
        }
        let value = match name {
            // Two that change nothing about what a screen reader says of the content itself.
            "role" => matches!(raw, "presentation" | "none").then(|| raw.to_owned()),
            "aria-hidden" => (raw == "true").then(|| raw.to_owned()),
            _ if !attribute_allowed(element, name) => None,
            "href" => link_target(raw).map(|target| match target {
                LinkTarget::Url(url) => url.into(),
                LinkTarget::Fragment(name) => name,
            }),
            "background" => self.found.background(raw, self.policy, look.shows_nothing),
            // Not `until-found`, which searching the page would show.
            "hidden" => Some(String::new()),
            "class" => {
                let classes = clean_attribute(raw);
                let kept: Vec<&str> = classes
                    .split_ascii_whitespace()
                    .filter(|class| !is_reserved(class))
                    .collect();
                (!kept.is_empty()).then(|| kept.join(" "))
            }
            "id" | "name" => {
                let value = clean_attribute(raw);
                (!value.is_empty() && !is_reserved(&value)).then_some(value)
            }
            "style" => {
                let css = look.style.write(
                    &mut Context {
                        policy: self.policy,
                        found: &mut self.found,
                    },
                    look.shows_nothing,
                );
                (!css.is_empty()).then_some(css)
            }
            "dir" => {
                let value = raw.to_ascii_lowercase();
                matches!(&*value, "ltr" | "rtl" | "auto").then_some(value)
            }
            _ => Some(clean_attribute(raw)),
        };
        if let Some(value) = value.filter(|value| self.is_final(value, raw)) {
            push_attribute(name, &value, tag);
        }
    }

    /// Whether a value may be written: in the last rounds only one that did not change, so a value
    /// that never settles is lost alone and does not cost the message its markup.
    fn is_final(&self, value: &str, raw: &str) -> bool {
        !self.last_rounds || value == raw
    }

    /// Writes the attributes of an `<img>`; `false` when the picture is not kept at all.
    fn image(&mut self, attrs: &[Attribute], look: &Look, tag: &mut String) -> bool {
        let raw = picture_of(attrs);
        let source = image_source(raw, self.policy);
        if source.is_remote() && self.shows_nothing(&look.size) {
            self.found.remote.tracking_pixels += 1;
            return false;
        }
        let mut url = self
            .found
            .picture(source)
            .filter(|url| self.is_final(url, raw));
        for attr in attrs {
            if &*attr.name.local == "src" {
                if let Some(url) = url.take() {
                    push_attribute("src", &url, tag);
                }
            } else {
                self.attribute("img", attr, look, tag);
            }
        }
        if let Some(url) = url {
            push_attribute("src", &url, tag);
        }
        if let Some(alt) = attribute(attrs, "alt").filter(|alt| !alt.trim().is_empty())
            && !self.shows_nothing(&look.size)
        {
            self.link_text(&format!(" {alt} "));
            if matches!(
                self.picture_shown(&look.size),
                Shown::Seen | Shown::TooMuchWork
            ) && let Some(aloud) = &mut self.aloud
            {
                aloud.words(&clean_attribute(alt));
            }
        }
        true
    }

    /// Whether a picture is seen, and with it the words that stand for it.
    fn picture_shown(&self, size: &Size) -> Shown {
        self.seen.sight.shown_as_picture(self.shows_nothing(size))
    }

    /// Whether a picture is at most one pixel large or hidden.
    fn shows_nothing(&self, size: &Size) -> bool {
        let tiny = |length: Option<f64>| length.is_some_and(|length| length <= 1.0);
        self.is_never_seen()
            || size.width == Some(0.0)
            || size.height == Some(0.0)
            // With one side given, the other follows it.
            || (tiny(size.width) && (tiny(size.height) || size.height.is_none()))
            || (tiny(size.height) && size.width.is_none())
    }

    /// Writes the attributes of the body's stand-in: those of any element, and the old ones for
    /// colours, which only `<body>` knows, as a style.
    fn body_attributes(&mut self, html: &[Attribute], id: NodeId) {
        let body = self.nodes[id].attrs();
        let mut tag = String::new();
        let mut style = String::new();
        for (name, property) in [("bgcolor", "background-color"), ("text", "color")] {
            if let Some(colour) = attribute(body, name) {
                let colour = colour.trim_ascii();
                let bare =
                    matches!(colour.len(), 3 | 6) && colour.bytes().all(|b| b.is_ascii_hexdigit());
                // Reading the style again checks the value.
                let hash = if bare { "#" } else { "" };
                let _ = write!(style, "{property}:{hash}{colour};");
            }
        }
        if let Some(url) = attribute(body, "background") {
            style.push_str("background-image:url(");
            write_string(url, &mut style);
            style.push_str(");");
        }
        let own = attribute(body, "style").unwrap_or("");
        let settled = !self.last_rounds || style.is_empty();
        style.push_str(own);
        let look = Look {
            style: Style::of_attribute(&style, &mut self.found),
            size: Size::default(),
            shows_nothing: false,
        };
        self.see(id, &look.style);
        let plain = if self.plain {
            let place = Place {
                block: true,
                ..Place::default()
            };
            let style = look.style.plain(place).filter(|style| style.line.is_none());
            let scale = style
                .as_ref()
                .and_then(|style| Scale::default().after(style.step));
            let (Some(style), Some(scale)) = (style, scale) else {
                return self.give_up();
            };
            self.seen.scale = scale;
            Some(style.css)
        } else {
            None
        };
        for attr in body.iter().filter(|attr| &*attr.name.local != "style") {
            if self.plain && plain::attribute(BODY_ELEMENT, attr, false).is_none() {
                return self.give_up();
            }
            self.attribute(BODY_ELEMENT, attr, &look, &mut tag);
        }
        for attr in html {
            let name = &*attr.name.local;
            if matches!(name, "dir" | "lang") && attribute(body, name).is_none() {
                self.attribute(BODY_ELEMENT, attr, &look, &mut tag);
            }
        }
        let css = plain.unwrap_or_else(|| {
            look.style.write(
                &mut Context {
                    policy: self.policy,
                    found: &mut self.found,
                },
                false,
            )
        });
        if !css.is_empty() && settled && self.is_final(&css, own) {
            push_attribute("style", &css, &mut tag);
        }
        if tag.len() > self.policy.limits.max_output_bytes {
            self.reached.output = true;
        } else {
            self.out.push_str(&tag);
        }
    }

    fn text(&mut self, text: &str) {
        if self.plain && self.drawing.draws(text) {
            return self.give_up();
        }
        let max = self.policy.limits.max_output_bytes;
        let start = self.out.len();
        if self.is_read()
            && let Some(aloud) = &mut self.aloud
        {
            let clean: String = clean_chars(text).collect();
            aloud.text(&clean, self.seen.sight.keeps_lines);
            self.full |= aloud.is_full();
        }
        let mut link_text = (!self.open_links.is_empty()).then(String::new);
        for c in clean_chars(text) {
            if std::mem::take(&mut self.at_start_of_pre) && c == '\n' {
                self.at_start_of_pre = true;
                continue;
            }
            let escaped = escape(c, false);
            if self.out.len() + escaped.map_or(c.len_utf8(), str::len) > max {
                self.reached.output = true;
                self.full = true;
                break;
            }
            match escaped {
                Some(escaped) => self.out.push_str(escaped),
                None => self.out.push(c),
            }
            if let Some(link_text) = &mut link_text {
                // A line feed is a space here; as a mark it would stand for the end of a block.
                link_text.push(if c == '\n' { ' ' } else { c });
            }
        }
        if let Some(text) = link_text.filter(|_| self.out.len() > start) {
            self.link_text(&text);
        }
    }

    /// Looks at a node that is not written: style sheets count (when `sheets` says so), and so do
    /// the remote addresses the message wanted to load.
    fn dropped(&mut self, id: NodeId, sheets: bool) {
        let nodes = self.nodes;
        let node = &nodes[id];
        if let NodeData::Element { attrs, name } = &node.data {
            if fetches(&name.local, attrs) {
                self.found.remote.other += 1;
            }
            if sheets && node.html_name() == Some("style") {
                return self.style_sheet(id, attrs);
            }
        }
        // Inside other elements that are left out a style sheet is not one of the message's.
        let sheets = sheets && matches!(node.html_name(), Some("noscript"));
        self.steps
            .extend(node.first_child.map(|first| Step::Dropped(first, sheets)));
    }

    fn style_sheet(&mut self, id: NodeId, attrs: &[Attribute]) {
        let kind = attribute(attrs, "type").map_or("", str::trim_ascii);
        if !(kind.is_empty() || kind.eq_ignore_ascii_case("text/css")) {
            return;
        }
        let nodes = self.nodes;
        let mut context = Context {
            policy: self.policy,
            found: &mut self.found,
        };
        // The parser puts the text of a `<style>` into one node.
        if let Some(text) = nodes[id].first_child
            && let NodeData::Text(css) = &nodes[text].data
        {
            self.sheets.add(
                css,
                attribute(attrs, "media"),
                self.last_rounds,
                &mut context,
            );
        }
        if self.sheets.beyond_plain {
            self.give_up();
        }
    }
}

/// Whether an element that is left out would have fetched something from the network.
fn fetches(name: &str, attrs: &[Attribute]) -> bool {
    match name {
        // Links, not fetched by themselves; and what is relative to a base is refused anyway.
        "a" | "area" | "base" => false,
        "link" => {
            attribute(attrs, "href").is_some_and(is_remote)
                && attribute(attrs, "rel").is_some_and(|rel| {
                    rel.split_ascii_whitespace().any(|rel| {
                        let rel = rel.to_ascii_lowercase();
                        matches!(
                            &*rel,
                            "stylesheet"
                                | "icon"
                                | "apple-touch-icon"
                                | "manifest"
                                | "preload"
                                | "modulepreload"
                                | "prefetch"
                                | "prerender"
                                | "preconnect"
                                | "dns-prefetch"
                        )
                    })
                })
        }
        "meta" => {
            attribute(attrs, "http-equiv").is_some_and(|name| name.eq_ignore_ascii_case("refresh"))
                && attribute(attrs, "content")
                    .and_then(|content| content.split_once('='))
                    .is_some_and(|(_, url)| is_remote(url.trim_matches(['\'', '"', ' '])))
        }
        // `srcset` is not here: a `<source>` in a `<picture>` offers what its `<img>` shows.
        _ => attrs.iter().any(|attr| {
            matches!(
                &*attr.name.local,
                "src" | "href" | "data" | "poster" | "background" | "code" | "codebase" | "archive"
            ) && is_remote(&attr.value)
        }),
    }
}

/// The address of an `<img>`'s picture. `srcset` offers the same picture in other sizes: one is enough,
/// and the fewer addresses there are, the fewer can be told apart by the sender.
fn picture_of(attrs: &[Attribute]) -> &str {
    attribute(attrs, "src")
        .filter(|src| !src.trim_ascii().is_empty())
        .or_else(|| attribute(attrs, "srcset").map(first_candidate))
        .unwrap_or("")
}

/// A `width` or `height` attribute in pixels, read as browsers do: the digits at its start.
pub(crate) fn dimension(value: &str) -> Option<f64> {
    let value = value.trim_ascii_start();
    let digits = value.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    if digits.starts_with('%') {
        return None;
    }
    value[..value.len() - digits.len()].parse().ok()
}

fn push_attribute(name: &str, value: &str, tag: &mut String) {
    tag.push(' ');
    tag.push_str(name);
    tag.push_str("=\"");
    for c in value.chars() {
        match escape(c, true) {
            Some(escaped) => tag.push_str(escaped),
            None => tag.push(c),
        }
    }
    tag.push('"');
}

/// How a character is written when not as itself (the HTML standard's serialisation, with `<` and
/// `>` escaped in attributes too).
fn escape(c: char, in_attribute: bool) -> Option<&'static str> {
    match c {
        '&' => Some("&amp;"),
        '<' => Some("&lt;"),
        '>' => Some("&gt;"),
        '\u{a0}' => Some("&nbsp;"),
        '"' if in_attribute => Some("&quot;"),
        _ => None,
    }
}
