//! Writing the tree of a message as sanitised HTML: only what is on the allow-lists is written,
//! every value is checked, escaped and written anew. One walk over the tree, without recursion.

use std::fmt::Write as _;

use html5ever::Attribute;

use crate::css::{
    Context, Display, Drawn, Known, Size, Style, StyleSheets, THICKEST_LINE, is_colour,
    write_string,
};
use crate::dom::{DOCUMENT, Node, NodeData, NodeId, attribute};
use crate::found::Found;
use crate::links::LinkText;
use crate::names::{
    BODY_ELEMENT, allowed_element, attribute_allowed, dropped_with_content, grows, is_block,
    is_reserved, is_void,
};
use crate::policy::Policy;
use crate::report::LimitsReached;
use crate::text::{clean_attribute, clean_chars};
use crate::urls::{ImageSource, LinkTarget, first_candidate, image_source, is_remote, link_target};

/// The result of a walk.
pub(crate) struct Written {
    /// The [`BODY_ELEMENT`] and what is in it.
    pub(crate) body: String,
    /// The rules of the message's style sheets.
    pub(crate) css: String,
    pub(crate) found: Found,
    /// In the order the links start.
    pub(crate) links: Vec<LinkText>,
}

/// Writes the message in `nodes`. `source_len` is the length of the HTML it was parsed from. In the
/// `last_rounds` a value that is not yet as it would be written is left out.
pub(crate) fn write(
    nodes: &[Node],
    source_len: usize,
    policy: &Policy,
    last_rounds: bool,
    reached: &mut LimitsReached,
) -> Written {
    let write_with = |known: Known, reached: &mut LimitsReached| {
        let mut writer = Writer {
            nodes,
            policy,
            last_rounds,
            reached,
            out: String::new(),
            found: Found::default(),
            sheets: StyleSheets::with(known),
            sheets_in_head: 0,
            links: Vec::new(),
            open_links: Vec::new(),
            seen: Seen::default(),
            steps: Vec::new(),
            depth: 0,
            elements: 0,
            // The attributes of one tag are parsed once and written once, unless the parser opened
            // a formatting element again (`<b><p>x</b><p>y`). Only hostile mail repeats much that
            // way.
            attribute_bytes_left: source_len.saturating_mul(2),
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
        };
        (written, known)
    };
    let (written, known) = write_with(Known::default(), reached);
    match known {
        // A sheet in the body counts for what stands before it too.
        Some(known) => write_with(known, reached).0,
        None => written,
    }
}

/// What is left to do, the next thing last.
enum Step {
    /// Write a node, then its next siblings.
    Siblings(NodeId),
    /// Look through nodes that are not written, and their next siblings. The flag says whether
    /// style sheets count there.
    Dropped(NodeId, bool),
    /// A line under what was written.
    Separator,
    /// Write an end tag.
    Close(&'static str),
    /// The innermost link ends.
    EndLink,
    /// What stood in an element is over: things are as visible as before it. The flag says whether
    /// it was a block, and the name whether what follows stands beside it.
    Leave(Seen, bool, &'static str),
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
    /// The text takes less room than its length says.
    dense: bool,
    /// In a cell of a table.
    in_cell: bool,
    /// How wide the bars of the quotes around it are together, in pixels.
    bars: f64,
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

struct Writer<'a> {
    nodes: &'a [Node],
    policy: &'a Policy,
    last_rounds: bool,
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
    steps: Vec<Step>,
    /// How many elements are open inside the body.
    depth: usize,
    elements: usize,
    attribute_bytes_left: usize,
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
            self.body_attributes(self.nodes[html].attrs(), self.nodes[container].attrs());
            self.out.push('>');
            self.steps.extend(first.map(Step::Siblings));
            self.run();
        } else {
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
                Step::Separator => self.found.separator(),
                Step::EndLink => {
                    self.open_links.pop();
                }
                Step::Leave(seen, block, name) => {
                    self.seen = seen;
                    if block {
                        self.block_edge(name);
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
                    Some(name) => self.element(name, attrs, node.first_child),
                    // Its content stays.
                    None => self.steps.extend(node.first_child.map(Step::Siblings)),
                }
            }
        }
    }

    /// Writes an allowed element's start tag and plans the rest of it.
    fn element(&mut self, name: &'static str, attrs: &[Attribute], first_child: Option<NodeId>) {
        let content = first_child.map(Step::Siblings);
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
        let look = self.look(name, attrs);
        let mut tag = format!("<{name}");
        let mut target = None;
        if name == "img" {
            let kept = self.image(attrs, &look, &mut tag);
            self.seen = outside;
            if !kept {
                return;
            }
        } else {
            for attr in attrs {
                self.attribute(name, attr, &look, &mut tag);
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
        let block = match look.size.display {
            Some(display) => display == Display::Block,
            None => is_block(name) || matches!(name, "br" | "td" | "th"),
        };
        if block {
            self.block_edge(name);
        }
        let underlined = name != "img" && self.lines(name, attrs, &look);
        if is_void(name) {
            self.seen = outside;
            return;
        }
        self.depth += 1;
        self.steps.push(Step::Leave(outside, block, name));
        if underlined {
            self.steps.push(Step::Separator);
        }
        self.steps.push(Step::Close(name));
        if let Some(target) = target {
            self.open_links.push(self.links.len());
            self.links.push(LinkText::new(target));
            self.steps.push(Step::EndLink);
        }
        self.steps.extend(content);
    }

    /// Reads what styles say about an element and enters it.
    fn look(&mut self, name: &str, attrs: &[Attribute]) -> Look {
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
        Look {
            shows_nothing: size.is_pixel() || self.is_never_seen(),
            style,
            size,
        }
    }

    /// A block begins or ends.
    fn block_edge(&mut self, name: &str) {
        self.link_text("\n");
        // The cells of a row stand beside each other.
        if !matches!(name, "td" | "th") {
            self.found.new_line();
        }
    }

    /// Notes the lines an element draws; whether there is one under it, which is yet to come.
    fn lines(&mut self, name: &str, attrs: &[Attribute], look: &Look) -> bool {
        self.found.side_by_side |= look.style.puts_side_by_side();
        let flow = look.style.flow();
        self.found.boxes |= flow.overlays || (flow.fixed_height && !grows(name));
        self.seen.dense |= flow.dense
            || matches!(name, "pre" | "nobr" | "small" | "sub" | "sup" | "h5" | "h6")
            || attribute(attrs, "nowrap").is_some();
        self.seen.in_cell |= matches!(name, "td" | "th");
        let number = |name| attribute(attrs, name).map(|value| dimension(value).unwrap_or(1.0));
        let given = |name, nothing: &str| {
            attribute(attrs, name).is_some_and(|value| !value.trim().eq_ignore_ascii_case(nothing))
        };
        self.found.boxes |= match name {
            "table" => {
                number("border").is_some_and(|border| border != 0.0)
                    || given("frame", "void")
                    || given("rules", "none")
            }
            // Black on yellow in every browser.
            "mark" => true,
            "hr" => {
                look.size.maybe_higher
                    || look
                        .size
                        .height
                        .is_some_and(|height| height > THICKEST_LINE)
                    || number("size").is_some_and(|size| size > THICKEST_LINE)
            }
            _ => false,
        };
        let drawn = look.style.frame().drawn();
        if name == "hr" {
            // Its own border is the line, on however many of its sides.
            self.found.boxes |= drawn == Drawn::Box && look.style.frame().is_thick();
            self.found.separator();
            return false;
        }
        let quotes =
            matches!(name, "blockquote" | "div") && look.size.display != Some(Display::Inline);
        match drawn {
            Drawn::Nothing => {}
            // The lines of cells make a grid.
            _ if matches!(name, "td" | "th" | "tr") => self.found.boxes = true,
            Drawn::Top => self.found.separator(),
            Drawn::Bottom => return true,
            Drawn::Left | Drawn::Right if quotes => {
                self.seen.bars += look.style.frame().width();
                self.found.boxes |= self.seen.in_cell;
                self.found.quote_bar(drawn == Drawn::Left, self.seen.bars);
            }
            Drawn::Left | Drawn::Right | Drawn::Box => self.found.boxes = true,
        }
        false
    }

    /// Notes a picture that can be a bar of ours as a whole.
    fn picture_as_a_box(&mut self, attrs: &[Attribute], look: &Look, source: &ImageSource) {
        if matches!(source, ImageSource::Refused | ImageSource::RefusedRemote) {
            return;
        }
        self.found.boxes |= look.style.frame().drawn() != Drawn::Nothing
            || attribute(attrs, "border")
                .and_then(dimension)
                .is_some_and(|border| border != 0.0);
        let size = &look.size;
        let unsure = size.maybe_wider || self.sheets.known.widths_elsewhere;
        let own = match source {
            ImageSource::Data { width, height, .. } => {
                Some((f64::from(*width), f64::from(*height)))
            }
            _ => None,
        };
        let width = size.width.filter(|_| !unsure);
        let height = size.height.filter(|_| !size.maybe_higher);
        let (width, height) = match (width, height, own) {
            // The other side follows the one that is given.
            (Some(width), None, Some((w, h))) => (Some(width), Some(width * h / w.max(1.0))),
            (None, Some(height), Some((w, h))) if !unsure => {
                (Some(height * w / h.max(1.0)), Some(height))
            }
            (None, None, Some((w, h))) if !unsure => (Some(w), Some(h)),
            given => (given.0, given.1),
        };
        self.found.picture_of_size(width, height);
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
            _ => {
                // Only colours of text and backgrounds decide about the paper, as in CSS.
                if name == "bgcolor" || (element == "font" && name == "color") {
                    self.found.sets_colours |= is_colour(raw);
                }
                Some(clean_attribute(raw))
            }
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
        // `srcset` offers the same picture in other sizes. One is enough, and the fewer addresses
        // there are, the fewer can be told apart by the sender.
        let raw = attribute(attrs, "src")
            .filter(|src| !src.trim_ascii().is_empty())
            .or_else(|| attribute(attrs, "srcset").map(first_candidate))
            .unwrap_or("");
        let source = image_source(raw, self.policy);
        if source.is_remote() && self.shows_nothing(&look.size) {
            self.found.remote.tracking_pixels += 1;
            return false;
        }
        self.picture_as_a_box(attrs, look, &source);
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
        }
        true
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
    fn body_attributes(&mut self, html: &[Attribute], body: &[Attribute]) {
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
        self.found.boxes |= look.style.frame().drawn() != Drawn::Nothing;
        self.found.side_by_side |= look.style.puts_side_by_side();
        let flow = look.style.flow();
        self.found.boxes |= flow.overlays || flow.fixed_height;
        self.seen.dense |= flow.dense;
        for attr in body.iter().filter(|attr| &*attr.name.local != "style") {
            self.attribute(BODY_ELEMENT, attr, &look, &mut tag);
        }
        for attr in html {
            let name = &*attr.name.local;
            if matches!(name, "dir" | "lang") && attribute(body, name).is_none() {
                self.attribute(BODY_ELEMENT, attr, &look, &mut tag);
            }
        }
        let css = look.style.write(
            &mut Context {
                policy: self.policy,
                found: &mut self.found,
            },
            false,
        );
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
        let max = self.policy.limits.max_output_bytes;
        let start = self.out.len();
        let mut link_text = (!self.open_links.is_empty()).then(String::new);
        if !self.seen.text_is_hidden() && !self.seen.dense {
            self.found.read(text);
        }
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

/// A `width` or `height` attribute in pixels, read as browsers do: the digits at its start.
fn dimension(value: &str) -> Option<f64> {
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
