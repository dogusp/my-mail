//! A message body as what it says rather than how some program wrote it: paragraphs, lists,
//! quotes, tables and pictures, with the few kinds of formatting mail being written has. One
//! reader makes it from HTML, one writer makes mail HTML from it (`write_html`) and one plain text
//! (`write_text`), so nothing of a program's markup reaches a message.

use std::cell;
use std::rc::Rc;

use my_mail_sanitize::{BODY_ELEMENT, Shown};

use crate::link::link_target;
use crate::markup::{Element, Node, NodeId, ROOT, Tree};
use crate::picture::PictureSource;
use crate::sheet::Rules;
use crate::sight::SameColour;
use crate::style::{Declarations, Rgb, Script, Side, Style, colour, font_size};

/// How far a quote level or an indentation step moves text, in pixels: what `QTextDocument` uses.
pub(crate) const STEP: f32 = 40.0;

/// The least margin that is a space between paragraphs, in pixels: Word writes `.0001pt` for none.
const MIN_SPACE: f32 = 3.0;

/// The most steps text is indented.
const MAX_INDENT: usize = 8;

/// The largest width or height of a picture, in pixels.
const MAX_PICTURE_SIDE: u32 = 10_000;

/// The most columns or rows a cell covers (HTML's own limit for columns).
const MAX_SPAN: u32 = 1000;

/// A message body.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Document {
    pub(crate) blocks: Vec<Block>,
}

impl Document {
    /// Calls `change` for every picture.
    pub(crate) fn for_each_picture(&mut self, change: &mut dyn FnMut(&mut Picture)) {
        for_each_picture(&mut self.blocks, change);
    }
}

fn for_each_picture(blocks: &mut [Block], change: &mut dyn FnMut(&mut Picture)) {
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => {
                for inline in &mut paragraph.inlines {
                    if let Inline::Picture(picture) = inline {
                        change(picture);
                    }
                }
            }
            Block::Quote(blocks) => for_each_picture(blocks, change),
            Block::List(list) => {
                for item in &mut list.items {
                    for_each_picture(item, change);
                }
            }
            Block::Table(table) => {
                for cell in table.rows.iter_mut().flatten() {
                    for_each_picture(&mut cell.blocks, change);
                }
            }
            Block::Rule => {}
        }
    }
}

/// Something that starts on a line of its own.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Block {
    Paragraph(Paragraph),
    List(List),
    Quote(Vec<Block>),
    Table(Table),
    Rule,
}

/// What a paragraph is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Kind {
    #[default]
    Text,
    Heading(u8),
    /// A line of preformatted text.
    Pre,
}

/// How a paragraph is set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Setting {
    pub(crate) kind: Kind,
    /// `right`, `center` or `justify`.
    pub(crate) align: Option<&'static str>,
    pub(crate) rtl: bool,
    /// Steps from the left.
    pub(crate) indent: usize,
    /// Whether there is space above and below it.
    pub(crate) spaced: bool,
}

/// A paragraph.
#[derive(Debug, PartialEq, Eq, Default)]
pub(crate) struct Paragraph {
    pub(crate) setting: Setting,
    /// A break at the end is a line of its own.
    pub(crate) inlines: Vec<Inline>,
}

/// Something in a line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Inline {
    /// Text. Spaces that HTML would swallow are no-break spaces.
    Text(String, Style),
    Break,
    Picture(Picture),
}

/// A picture.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Picture {
    pub(crate) source: PictureSource,
    pub(crate) alt: String,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    pub(crate) link: Option<Rc<str>>,
}

/// A list.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct List {
    pub(crate) ordered: bool,
    /// The number of the first item.
    pub(crate) start: i32,
    /// The kind of numbers or bullets, when it is not the usual one.
    pub(crate) marker: Option<&'static str>,
    pub(crate) items: Vec<Vec<Block>>,
}

/// A table.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Table {
    pub(crate) bordered: bool,
    pub(crate) rows: Vec<Vec<Cell>>,
}

/// A cell of a table.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Cell {
    pub(crate) columns: u32,
    pub(crate) rows: u32,
    pub(crate) background: Option<Rgb>,
    pub(crate) blocks: Vec<Block>,
}

/// Whose HTML is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// The editor's (`QTextDocument::toHtml`): every space counts, line feeds are only between
    /// elements, and a quote is a paragraph with margins on both sides.
    Editor,
    /// A message's, sanitised.
    Mail,
    /// Pasted, sanitised: reduced to what the editor's buttons can make.
    Paste,
}

/// The most lines of preformatted text that are read from outside. Elements have a limit of their
/// own, but each of these costs as much and only two bytes of the message.
pub(crate) const MAX_PREFORMATTED_LINES: usize = 200_000;

/// What was read.
#[derive(Debug, Default)]
pub(crate) struct Read {
    pub(crate) document: Document,
    /// How many pictures nothing was known about.
    pub(crate) pictures_left_out: usize,
    /// Whether something is missing: lines, because there were too many, or what may be hidden and could not be told.
    pub(crate) is_cut: bool,
}

/// Reads the HTML in `root`, which looks as `rules` say. `pictures` gives the picture a `src` stands for; without one the
/// picture is left out and counted.
pub(crate) fn read(
    tree: &Tree,
    root: NodeId,
    source: Source,
    rules: &Rules,
    pictures: &dyn Fn(&str) -> Option<PictureSource>,
) -> Read {
    read_up_to(MAX_PREFORMATTED_LINES, tree, root, source, rules, pictures)
}

/// The same with another limit for the lines of preformatted text: [`usize::MAX`] for what was
/// written here, which is as long as it is.
pub(crate) fn read_up_to(
    most_lines: usize,
    tree: &Tree,
    root: NodeId,
    source: Source,
    rules: &Rules,
    pictures: &dyn Fn(&str) -> Option<PictureSource>,
) -> Read {
    let mut reader = Reader::new(most_lines, tree, source, rules, pictures);
    let mut out = reader.builder();
    let flow = Flow {
        keeps_spaces: source == Source::Editor,
        ..Flow::default()
    };
    reader.children(root, &flow, &mut out);
    reader.finish(out)
}

/// Reads some `nodes` of a message, in the look of its body alone, whatever else they stand in. The rules count for them as they
/// stand in `tree`: beside what is not read, and in what may be hidden.
pub(crate) fn read_nodes(
    most_lines: usize,
    tree: &Tree,
    nodes: &[NodeId],
    rules: &Rules,
    pictures: &dyn Fn(&str) -> Option<PictureSource>,
) -> Read {
    let mut reader = Reader::new(most_lines, tree, Source::Mail, rules, pictures);
    let mut out = reader.builder();
    let mut flow = Flow::default();
    let body = tree.find(BODY_ELEMENT);
    if let Some((id, element)) = body.and_then(|id| Some((id, tree.element(id)?))) {
        let css = reader.css(id);
        reader.style_of(element, &css, &mut flow);
        flow.setting = reader.setting(element, &css, &flow);
    }
    let parents = tree.parents();
    // Those that are side by side stand in the same.
    let mut around = None;
    for node in nodes {
        let parent = parents[*node];
        if around.as_ref().is_none_or(|(id, _)| *id != parent) {
            around = Some((parent, reader.inside(parent, &parents, &flow)));
        }
        let Some((_, Some(flow))) = &around else {
            continue;
        };
        match tree.node(*node) {
            Node::Text(text) => reader.text(text, parent, flow, &mut out),
            Node::Element(element) => reader.element(*node, element, flow, &mut out),
        }
    }
    reader.finish(out)
}

/// Whether nothing around the node `id`, nor it itself, is hidden.
pub(crate) fn is_shown(tree: &Tree, id: NodeId, rules: &Rules) -> bool {
    let parents = tree.parents();
    let around = std::iter::successors(Some(id), |id| (*id != ROOT).then(|| parents[*id]));
    around.into_iter().all(|id| !rules.of(id, tree).is_hidden())
}

/// Plain text: every line a paragraph.
pub(crate) fn from_text(text: &str) -> Document {
    let mut out = Builder::default();
    let (style, setting) = (Style::default(), Setting::default());
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    for line in text.lines() {
        for c in line.chars() {
            match c {
                '\t' => (0..4).for_each(|_| out.push(' ', &style, setting)),
                c if is_dropped(c) => {}
                c => out.push(c, &style, setting),
            }
        }
        out.paragraph(setting);
        out.close();
    }
    Document {
        blocks: out.finish(),
    }
}

/// Reads what the editor gives as its HTML.
pub(crate) fn read_editor(html: &str, pictures: &dyn Fn(&str) -> Option<PictureSource>) -> Read {
    // A list item whose number or bullet is formatted gets two `style` attributes from
    // QTextDocument, `<li style="…;" style="…">`, and an HTML parser keeps only the first. A quote
    // inside a value or a text is written `&quot;`, so this is found nowhere else.
    let html = html.replace(";\" style=\"", "; ");
    let tree = Tree::parse(&html);
    let root = tree.find("body").unwrap_or(ROOT);
    // Its style sheet is the same for every document and says nothing about this one.
    read(&tree, root, Source::Editor, &Rules::default(), pictures)
}

/// What an element hands down to what is in it.
#[derive(Debug, Clone, Default)]
struct Flow {
    style: Style,
    setting: Setting,
    keeps_spaces: bool,
    /// Text and pictures are there and not seen (`visibility`).
    is_unseen: bool,
    /// How many quote levels of the editor's margins are already accounted for.
    level: usize,
}

struct Reader<'a> {
    tree: &'a Tree,
    rules: &'a Rules,
    source: Source,
    pictures: &'a dyn Fn(&str) -> Option<PictureSource>,
    left_out: usize,
    most_lines: usize,
    /// How many lines of preformatted text were read.
    lines: cell::Cell<usize>,
    /// Text was left out of which it is not known whether it is seen.
    is_cut: cell::Cell<bool>,
}

impl<'a> Reader<'a> {
    fn new(
        most_lines: usize,
        tree: &'a Tree,
        source: Source,
        rules: &'a Rules,
        pictures: &'a dyn Fn(&str) -> Option<PictureSource>,
    ) -> Self {
        Self {
            most_lines,
            tree,
            rules,
            source,
            pictures,
            left_out: 0,
            lines: cell::Cell::new(0),
            is_cut: cell::Cell::new(false),
        }
    }

    fn finish(self, out: Builder) -> Read {
        Read {
            document: Document {
                blocks: out.finish(),
            },
            pictures_left_out: self.left_out,
            is_cut: self.is_cut.get()
                || self.lines.get() > self.most_lines
                || self.rules.left_something_out(),
        }
    }

    /// What the style sheet and its attributes `style` and `hidden` say about an element.
    fn css(&self, id: NodeId) -> Declarations<'a> {
        self.rules.of(id, self.tree)
    }

    /// Whether an element is left out with all that is in it. The editor hides nothing.
    fn is_hidden(&self, css: &Declarations<'_>) -> bool {
        self.source != Source::Editor && css.is_hidden()
    }

    /// `flow` in the element `id`, as far as what it stands in hides something; `None` when all of it is.
    fn inside(&self, id: NodeId, parents: &[NodeId], flow: &Flow) -> Option<Flow> {
        let mut flow = if id == ROOT {
            flow.clone()
        } else {
            self.inside(parents[id], parents, flow)?
        };
        let css = self.css(id);
        flow.is_unseen = css.is_unseen().unwrap_or(flow.is_unseen);
        (!css.is_hidden()).then_some(flow)
    }

    fn builder(&self) -> Builder {
        Builder {
            last_break_counts: self.source == Source::Editor,
            joins_quotes: self.source == Source::Editor,
            ..Builder::default()
        }
    }

    fn children(&mut self, id: NodeId, flow: &Flow, out: &mut Builder) {
        let tree = self.tree;
        for child in tree.children(id) {
            match tree.node(*child) {
                Node::Text(text) => self.text(text, id, flow, out),
                Node::Element(element) => self.element(*child, element, flow, out),
            }
        }
    }

    /// Whether text in the element `id` is read; `None` when it is not.
    fn seen_in(&self, id: NodeId) -> Option<Shown> {
        let sight = self.rules.sight();
        let shown = sight.shown(id);
        match shown {
            Shown::Seen => Some(shown),
            Shown::SameColour => (sight.same_colour == SameColour::Mended).then_some(shown),
            Shown::Hidden => None,
            Shown::TooMuchWork => {
                self.is_cut.set(true);
                None
            }
        }
    }

    /// Reads a text that stands in the element `id`.
    fn text(&self, text: &str, id: NodeId, flow: &Flow, out: &mut Builder) {
        let Some(shown) = self.seen_in(id).filter(|_| !flow.is_unseen) else {
            return;
        };
        let mut style = flow.style.clone();
        if shown == Shown::SameColour {
            // Black where it is not on a dark ground.
            let is_dark = style.colour.is_some_and(|colour| !colour.is_light());
            style.colour = is_dark.then_some(Rgb(255, 255, 255));
        }
        if flow.setting.kind != Kind::Text {
            style.size = None;
        }
        match flow.setting.kind {
            Kind::Text => {}
            Kind::Heading(_) => style.bold = true,
            Kind::Pre => style.mono = true,
        }
        if self.source == Source::Paste {
            style = style.reduced();
        }
        let style = style.settled();
        for c in text.chars() {
            match c {
                '\n' if self.source == Source::Editor => {}
                '\n' if flow.keeps_spaces => {
                    if flow.setting.kind == Kind::Pre {
                        self.lines.set(self.lines.get() + 1);
                        if self.lines.get() > self.most_lines {
                            return;
                        }
                    }
                    out.line_break(flow.setting);
                }
                '\u{2028}' | '\u{2029}' => out.line_break(flow.setting),
                '\t' if flow.setting.kind == Kind::Pre => out.push(c, &style, flow.setting),
                '\t' if flow.keeps_spaces => {
                    (0..4).for_each(|_| out.push(' ', &style, flow.setting));
                }
                ' ' if flow.keeps_spaces => out.push(' ', &style, flow.setting),
                ' ' | '\n' | '\t' | '\r' | '\u{c}' => out.space(&style),
                c if is_dropped(c) => {}
                c => out.push(c, &style, flow.setting),
            }
        }
    }

    fn element(&mut self, id: NodeId, element: &Element, outer: &Flow, out: &mut Builder) {
        let css = self.css(id);
        if self.is_hidden(&css) {
            return;
        }
        let mut flow = outer.clone();
        self.style_of(element, &css, &mut flow);
        match element.name.as_str() {
            "br" => out.line_break(flow.setting),
            "hr" => out.block(self.level(&css, &flow), Block::Rule),
            "img" if flow.is_unseen => {}
            "img" => self.picture(id, element, &css, &flow, out),
            "table" => self.table(id, &css, &flow, out),
            "ul" | "ol" | "menu" | "dir" => self.list(id, element, &flow, out),
            "blockquote" => {
                let mut quoted = self.builder();
                self.children(id, &flow, &mut quoted);
                let blocks = quoted.finish();
                if !blocks.is_empty() {
                    out.block(0, Block::Quote(blocks));
                }
            }
            name if is_block(name) => {
                out.close();
                flow.setting = self.setting(element, &css, &flow);
                let level = self.level(&css, &flow);
                out.level = level;
                if name == "pre" {
                    self.preformatted(id, &flow, out);
                } else {
                    self.children(id, &flow, out);
                }
                out.close();
                out.level = 0;
            }
            _ => self.children(id, &flow, out),
        }
    }

    /// Adds what the element and its attributes say about text to `flow`.
    fn style_of(&self, element: &Element, css: &Declarations<'_>, flow: &mut Flow) {
        let style = &mut flow.style;
        match element.name.as_str() {
            "b" | "strong" | "th" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => style.bold = true,
            "i" | "em" | "cite" | "var" | "dfn" | "address" => style.italic = true,
            "u" | "ins" => style.underline = true,
            "s" | "strike" | "del" => style.strike = true,
            "code" | "kbd" | "samp" | "tt" => style.mono = true,
            "sub" => style.script = Some(Script::Sub),
            "sup" => style.script = Some(Script::Super),
            "mark" => style.background = Some(Rgb(255, 255, 0)),
            "a" => {
                if let Some(target) = element.attr("href").and_then(link_target) {
                    style.link = Some(target.into());
                }
            }
            "font" => {
                let named = element
                    .attr("color")
                    .and_then(|value| colour(&value.to_ascii_lowercase()));
                style.colour = named.or(style.colour);
                let size = element.attr("size").and_then(font_size);
                style.size = size.or(style.size);
            }
            _ => {}
        }
        style.apply(css);
        if element.name == BODY_ELEMENT {
            // The colour of the page is not one behind the words, unless they need it.
            style.background = style.background.filter(|colour| !colour.is_light());
        }
        if let Some(keeps) = css.keeps_spaces()
            && self.source != Source::Editor
        {
            flow.keeps_spaces = keeps;
        }
        if let Some(is_unseen) = css.is_unseen()
            && self.source != Source::Editor
        {
            flow.is_unseen = is_unseen;
        }
        match element.attr("dir") {
            Some(dir) if dir.eq_ignore_ascii_case("rtl") => flow.setting.rtl = true,
            Some(dir) if dir.eq_ignore_ascii_case("ltr") => flow.setting.rtl = false,
            _ => {}
        }
        let align = css.get("text-align").or_else(|| element.attr("align"));
        if element.name == "center" {
            flow.setting.align = Some("center");
        } else if let Some(align) = align
            && !matches!(element.name.as_str(), "img" | "table" | "hr")
        {
            flow.setting.align = ["right", "center", "justify"]
                .into_iter()
                .find(|known| align.eq_ignore_ascii_case(known));
        }
    }

    /// How the paragraph an element makes is set.
    fn setting(&self, element: &Element, css: &Declarations<'_>, flow: &Flow) -> Setting {
        let mut setting = flow.setting;
        let mut heading = false;
        match element.name.as_str() {
            "pre" => setting.kind = Kind::Pre,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                heading = true;
                if self.source != Source::Paste {
                    setting.kind = Kind::Heading(element.name.as_bytes()[1] - b'0');
                }
            }
            "dd" => setting.indent += 1,
            _ => {}
        }
        let margin = css
            .margin(Side::Top)
            .into_iter()
            .chain(css.margin(Side::Bottom))
            .reduce(f32::max);
        setting.spaced = setting.kind != Kind::Pre
            && margin.map_or(heading || element.name == "p", |margin| margin >= MIN_SPACE);
        let left = css.margin(Side::Left).unwrap_or_default();
        let quoted = if self.source == Source::Editor {
            quote_level(css)
        } else {
            0
        };
        setting.indent += steps(left) - quoted.min(steps(left));
        if let Some(indent) = css.get("-qt-block-indent") {
            setting.indent += indent.parse::<usize>().unwrap_or_default().min(MAX_INDENT);
        }
        setting.indent = setting.indent.min(MAX_INDENT);
        setting
    }

    /// The quote level the editor gives a block, less what is accounted for.
    fn level(&self, css: &Declarations<'_>, flow: &Flow) -> usize {
        if self.source == Source::Editor {
            quote_level(css).saturating_sub(flow.level)
        } else {
            0
        }
    }

    fn preformatted(&mut self, id: NodeId, flow: &Flow, out: &mut Builder) {
        let mut flow = flow.clone();
        flow.keeps_spaces = true;
        let tree = self.tree;
        let mut children = tree.children(id);
        // The line feed right after `<pre>` is no line.
        if let Some((first, rest)) = children.split_first()
            && let Node::Text(text) = tree.node(*first)
        {
            self.text(text.strip_prefix('\n').unwrap_or(text), id, &flow, out);
            children = rest;
        }
        for child in children {
            match tree.node(*child) {
                Node::Text(text) => self.text(text, id, &flow, out),
                Node::Element(element) => self.element(*child, element, &flow, out),
            }
        }
    }

    fn picture(
        &mut self,
        id: NodeId,
        element: &Element,
        css: &Declarations<'_>,
        flow: &Flow,
        out: &mut Builder,
    ) {
        let source = element.attr("src").and_then(|src| (self.pictures)(src));
        let Some(source) = source else {
            self.left_out += 1;
            return;
        };
        let pixels = |text: &str| {
            let digits = text.strip_suffix("px").unwrap_or(text).trim();
            let side = digits.parse::<u32>().ok()?;
            (1..=MAX_PICTURE_SIDE).contains(&side).then_some(side)
        };
        let side = |name: &str| {
            let from_css = css.get(name).and_then(pixels);
            from_css.or_else(|| element.attr(name).and_then(pixels))
        };
        // Its words are read when it is seen; the size and the colour of a text beside it say nothing about that.
        let alt = element.attr("alt").filter(|_| self.seen_in(id).is_some());
        let alt = alt.unwrap_or_default();
        // QTextDocument does not read `&quot;` in an attribute, so a description has none.
        let alt = alt
            .chars()
            .filter(|c| !is_dropped(*c))
            .map(|c| match c {
                '"' => '\'',
                c if c.is_control() => ' ',
                c => c,
            })
            .collect::<String>();
        let picture = Picture {
            source,
            alt: alt.split_whitespace().collect::<Vec<_>>().join(" "),
            width: side("width"),
            height: side("height"),
            link: flow.style.link.clone(),
        };
        out.inline(Inline::Picture(picture), flow.setting);
    }

    fn list(&mut self, id: NodeId, element: &Element, flow: &Flow, out: &mut Builder) {
        let ordered = element.name == "ol";
        let mut items: Vec<Vec<Block>> = Vec::new();
        let mut level = None;
        let tree = self.tree;
        for child in tree.children(id) {
            match tree.node(*child) {
                Node::Element(item) if item.name == "li" => {
                    let css = self.css(*child);
                    if self.is_hidden(&css) {
                        continue;
                    }
                    let own = self.level(&css, flow);
                    level = Some(level.map_or(own, |level: usize| level.min(own)));
                    let mut inner = flow.clone();
                    self.style_of(item, &css, &mut inner);
                    inner.level += own;
                    inner.setting.spaced = false;
                    inner.setting.indent = 0;
                    let mut content = self.builder();
                    if self.source == Source::Editor {
                        let mark = match item.attr("class") {
                            Some("checked") => "\u{2611} ",
                            Some("unchecked") => "\u{2610} ",
                            _ => "",
                        };
                        self.text(mark, *child, &inner, &mut content);
                    }
                    self.children(*child, &inner, &mut content);
                    items.push(content.finish());
                }
                // Not in an item, though it should be: it goes with the one before it.
                node => {
                    let mut content = self.builder();
                    match node {
                        Node::Text(text) => self.text(text, id, flow, &mut content),
                        Node::Element(element) => {
                            self.element(*child, element, flow, &mut content);
                        }
                    }
                    let blocks = content.finish();
                    if blocks.is_empty() {
                        continue;
                    }
                    match items.last_mut() {
                        Some(item) => item.extend(blocks),
                        None => items.push(blocks),
                    }
                }
            }
        }
        if items.is_empty() {
            return;
        }
        let start = element.attr("start").and_then(|start| start.parse().ok());
        let known: &[&'static str] = if ordered {
            &["a", "A", "i", "I"]
        } else {
            &["circle", "square"]
        };
        let marker = element
            .attr("type")
            .and_then(|kind| known.iter().copied().find(|known| *known == kind));
        let list = Block::List(List {
            ordered,
            start: if ordered { start.unwrap_or(1) } else { 1 },
            marker,
            items,
        });
        out.block(level.unwrap_or_default(), list);
    }

    fn table(&mut self, id: NodeId, css: &Declarations<'_>, flow: &Flow, out: &mut Builder) {
        let mut flow = flow.clone();
        flow.level = 0;
        flow.setting = Setting {
            rtl: flow.setting.rtl,
            ..Setting::default()
        };
        out.close();
        let border = self.tree.element(id).and_then(|table| table.attr("border"));
        let mut table = Table {
            bordered: css.has_border() || border.is_some_and(|width| !matches!(width, "0" | "")),
            rows: Vec::new(),
        };
        self.rows(id, &flow, &mut table, out);
        table.rows.retain(|row| !row.is_empty());
        match table.rows.as_mut_slice() {
            [] => {}
            [row] if row.len() == 1 && self.source == Source::Paste => {
                out.blocks.append(&mut row[0].blocks);
            }
            _ => out.block(0, Block::Table(table)),
        }
    }

    /// Reads the rows in `id`: the table itself or one of its groups.
    fn rows(&mut self, id: NodeId, flow: &Flow, table: &mut Table, out: &mut Builder) {
        let tree = self.tree;
        for child in tree.children(id) {
            let Node::Element(element) = tree.node(*child) else {
                continue;
            };
            let css = self.css(*child);
            if self.is_hidden(&css) {
                continue;
            }
            let mut inner = flow.clone();
            self.style_of(element, &css, &mut inner);
            match element.name.as_str() {
                "thead" | "tbody" | "tfoot" => self.rows(*child, &inner, table, out),
                "tr" => {
                    let row = self.cells(*child, &inner, table);
                    table.rows.push(row);
                }
                "caption" => {
                    self.children(*child, &inner, out);
                    out.close();
                }
                _ => {}
            }
        }
    }

    fn cells(&mut self, row: NodeId, flow: &Flow, table: &mut Table) -> Vec<Cell> {
        let mut cells = Vec::new();
        let tree = self.tree;
        for child in tree.children(row) {
            let Some(element) = tree.element(*child) else {
                continue;
            };
            let css = self.css(*child);
            if !matches!(element.name.as_str(), "td" | "th") || self.is_hidden(&css) {
                continue;
            }
            let mut inner = flow.clone();
            // A cell has its background itself; its text does not repeat it.
            inner.style.background = None;
            self.style_of(element, &css, &mut inner);
            let own = inner.style.background.take().or_else(|| {
                let value = element.attr("bgcolor")?.to_ascii_lowercase();
                colour(&value)
            });
            table.bordered |= css.has_border();
            let span = |name: &str| {
                let value = element.attr(name).and_then(|value| value.parse().ok());
                value.unwrap_or(1).clamp(1, MAX_SPAN)
            };
            let mut content = self.builder();
            self.children(*child, &inner, &mut content);
            cells.push(Cell {
                columns: span("colspan"),
                rows: span("rowspan"),
                background: own.filter(|_| self.source != Source::Paste),
                blocks: content.finish(),
            });
        }
        cells
    }
}

/// How many steps a margin is.
fn steps(margin: f32) -> usize {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // From 0 to 32.
    let steps = (margin / STEP).round().clamp(0.0, 32.0) as usize;
    steps
}

/// How deep the editor quotes a block: `QTextDocument` turns `<blockquote>` into margins on both
/// sides and writes it that way.
fn quote_level(css: &Declarations<'_>) -> usize {
    let left = css.margin(Side::Left).unwrap_or_default();
    let right = css.margin(Side::Right).unwrap_or_default();
    steps(left.min(right))
}

/// Characters that never reach a message: controls, the overrides that show text backwards, byte
/// order marks (all of which the sanitiser removes too) and the editor's stand-in for an object.
fn is_dropped(c: char) -> bool {
    matches!(c, '\u{202D}' | '\u{202E}' | '\u{FEFF}' | '\u{FFFC}')
        || (c.is_control() && c != '\n' && c != '\t')
}

fn is_block(name: &str) -> bool {
    matches!(
        name,
        "address"
            | "article"
            | "aside"
            | "body"
            | "caption"
            | "center"
            | "dd"
            | "div"
            | "dl"
            | "dt"
            | "figcaption"
            | "figure"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hgroup"
            | "li"
            | "main"
            | "nav"
            | "p"
            | "pre"
            | "section"
            | "tbody"
            | "td"
            | "tfoot"
            | "th"
            | "thead"
            | "tr"
            | BODY_ELEMENT
    )
}

/// Collects blocks, with the paragraph that is open.
#[derive(Default)]
struct Builder {
    blocks: Vec<Block>,
    open: Option<Paragraph>,
    /// How deep the open paragraph is quoted.
    level: usize,
    /// White space that counts once something follows it, with the style it has.
    pending_space: Option<Style>,
    /// Whether a break after the last text of a paragraph makes another line, as in the editor. In
    /// HTML it does not.
    last_break_counts: bool,
    /// Two quotes with nothing between them are one: the editor has margins only, which do not say where one ends. In a message
    /// they are two, perhaps of two people, and stay so.
    joins_quotes: bool,
}

impl Builder {
    fn paragraph(&mut self, setting: Setting) -> &mut Paragraph {
        self.open.get_or_insert_with(|| Paragraph {
            setting,
            inlines: Vec::new(),
        })
    }

    fn write(&mut self, c: char, style: &Style, setting: Setting) {
        let paragraph = self.paragraph(setting);
        if let Some(Inline::Text(text, own)) = paragraph.inlines.last_mut()
            && own == style
        {
            text.push(c);
        } else {
            let text = Inline::Text(c.to_string(), style.clone());
            paragraph.inlines.push(text);
        }
    }

    fn push(&mut self, c: char, style: &Style, setting: Setting) {
        self.flush_space(setting);
        self.write(c, style, setting);
    }

    fn flush_space(&mut self, setting: Setting) {
        if let Some(style) = self.pending_space.take() {
            self.write(' ', &style, setting);
        }
    }

    /// White space of the source, which shows as one space between two things and not at all at
    /// either end of a line.
    fn space(&mut self, style: &Style) {
        let after_something = self
            .open
            .as_ref()
            .and_then(|open| open.inlines.last())
            .is_some_and(|last| match last {
                Inline::Break => false,
                Inline::Text(text, _) => !text.ends_with(' '),
                Inline::Picture(_) => true,
            });
        if after_something && self.pending_space.is_none() {
            self.pending_space = Some(style.clone());
        }
    }

    fn inline(&mut self, inline: Inline, setting: Setting) {
        self.flush_space(setting);
        self.paragraph(setting).inlines.push(inline);
    }

    fn line_break(&mut self, setting: Setting) {
        self.pending_space = None;
        if setting.kind == Kind::Pre {
            // Every line is a paragraph, as in the editor.
            self.paragraph(setting);
            self.close();
        } else {
            self.paragraph(setting).inlines.push(Inline::Break);
        }
    }

    /// Ends the open paragraph, if there is one.
    fn close(&mut self) {
        self.pending_space = None;
        if let Some(mut paragraph) = self.open.take() {
            if paragraph.setting.kind != Kind::Pre {
                // An empty line is written as a break; it is the line, not a second one.
                let alone = paragraph.inlines.len() == 1;
                if matches!(paragraph.inlines.last(), Some(Inline::Break))
                    && (alone || !self.last_break_counts)
                {
                    paragraph.inlines.pop();
                }
                keep_spaces(&mut paragraph.inlines);
            }
            push_at(&mut self.blocks, self.level, Block::Paragraph(paragraph));
        }
    }

    fn block(&mut self, level: usize, block: Block) {
        self.close();
        self.add(level, block);
    }

    fn add(&mut self, level: usize, block: Block) {
        if level == 0 && !self.joins_quotes {
            self.blocks.push(block);
        } else {
            push_at(&mut self.blocks, level, block);
        }
    }

    fn finish(mut self) -> Vec<Block> {
        self.close();
        self.blocks
    }
}

/// Adds `block` inside `level` quotes, in those at the end when there are any, as the editor sees them ([`Builder::joins_quotes`]).
fn push_at(blocks: &mut Vec<Block>, level: usize, block: Block) {
    if level == 0 {
        match (blocks.last_mut(), block) {
            (Some(Block::Quote(before)), Block::Quote(more)) => {
                for block in more {
                    push_at(before, 0, block);
                }
            }
            (_, block) => blocks.push(block),
        }
        return;
    }
    if !matches!(blocks.last(), Some(Block::Quote(_))) {
        blocks.push(Block::Quote(Vec::new()));
    }
    if let Some(Block::Quote(inner)) = blocks.last_mut() {
        push_at(inner, level - 1, block);
    }
}

/// Turns the spaces HTML would swallow into no-break spaces: those at either end of a line and
/// every second one of several.
fn keep_spaces(inlines: &mut [Inline]) {
    // Whether a space here would be at the start of a line or after another.
    let mut swallowed = true;
    for index in 0..inlines.len() {
        // What follows the text of this inline: nothing on this line?
        let line_ends = matches!(inlines.get(index + 1), None | Some(Inline::Break));
        match &mut inlines[index] {
            Inline::Break => swallowed = true,
            Inline::Picture(_) => swallowed = false,
            Inline::Text(text, _) => {
                if !text.contains(' ') {
                    swallowed = false;
                    continue;
                }
                let mut kept = String::with_capacity(text.len() + 8);
                let mut chars = text.chars().peekable();
                while let Some(c) = chars.next() {
                    let at_end = line_ends && chars.peek().is_none();
                    if c == ' ' && !swallowed && !at_end {
                        kept.push(' ');
                        swallowed = true;
                    } else {
                        kept.push(if c == ' ' { '\u{a0}' } else { c });
                        swallowed = false;
                    }
                }
                *text = kept;
            }
        }
    }
}
