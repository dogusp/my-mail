//! Writes a [`Document`] as the HTML of a message.
//!
//! The markup is what Outlook (whose Windows program lays mail out with Word), Gmail and phones all
//! show the same: a `div` for a line, as those programs write themselves; margins only on elements
//! where Word honours them (`p`, `blockquote`, lists); old attributes (`align`, `bgcolor`) where
//! they say the same as CSS; the font again on every table cell, where Outlook would use Times New
//! Roman; and no classes, which Gmail renames.

use std::fmt::Write as _;
use std::rc::Rc;

use crate::body::FONT;
use crate::document::{
    Block, Cell, Document, Inline, Kind, List, Paragraph, Picture, STEP, Setting, Table,
};
use crate::markup::{escape_text, write_attribute};
use crate::picture::PictureSource;
use crate::style::{Script, Style};

/// Who reads the HTML.
#[derive(Clone, Copy)]
pub(crate) enum Target<'a> {
    /// The people the message goes to.
    Mail,
    /// The editor (`QTextDocument`), with the names it knows the pictures by.
    Editor(&'a dyn Fn(&PictureSource) -> String),
}

/// Writes `document`.
pub(crate) fn write(document: &Document, target: Target<'_>) -> String {
    let mut writer = Writer {
        target,
        out: String::new(),
    };
    writer.blocks(&document.blocks);
    writer.out
}

struct Writer<'a> {
    target: Target<'a>,
    out: String,
}

impl Writer<'_> {
    fn blocks(&mut self, blocks: &[Block]) {
        let mut rest = blocks;
        while let Some((block, after)) = rest.split_first() {
            rest = after;
            match block {
                Block::Paragraph(paragraph) if paragraph.setting.kind == Kind::Pre => {
                    let lines = blocks_like(paragraph.setting, block, &mut rest);
                    self.preformatted(paragraph.setting, &lines);
                }
                Block::Paragraph(paragraph) => self.paragraph(paragraph),
                Block::List(list) => self.list(list),
                Block::Quote(blocks) => {
                    self.out.push_str(match self.target {
                        Target::Mail => {
                            "<blockquote style=\"margin:0 0 0 6pt;border-left:1.5pt solid #cccccc;\
                             padding:0 0 0 6pt\">"
                        }
                        // Margins on both sides are a quote to `document::read_editor`.
                        Target::Editor(_) => "<blockquote style=\"margin:0 40px\">",
                    });
                    self.blocks(blocks);
                    self.out.push_str("</blockquote>");
                }
                Block::Table(table) => self.table(table),
                Block::Rule => self.out.push_str("<hr>"),
            }
        }
    }

    /// Opens the element of a paragraph and returns its name.
    fn open(&mut self, setting: Setting) -> &'static str {
        let name = match setting.kind {
            // Word ignores the margins of a `div`.
            Kind::Text if setting.spaced || setting.indent > 0 => "p",
            Kind::Text => "div",
            Kind::Heading(level) => {
                ["h1", "h2", "h3", "h4", "h5", "h6"][usize::from(level.clamp(1, 6)) - 1]
            }
            Kind::Pre => "pre",
        };
        self.out.push('<');
        self.out.push_str(name);
        self.setting(setting);
        let mut style = match (setting.kind, setting.spaced) {
            (Kind::Text, false) if setting.indent == 0 => String::new(),
            (_, true) => "margin:12px 0".to_owned(),
            (_, false) => "margin:0".to_owned(),
        };
        if setting.indent > 0 {
            #[allow(clippy::cast_precision_loss)] // At most 8.
            let indent = setting.indent as f32 * STEP;
            // Writing into a `String` cannot fail, here and below.
            let _ = write!(style, ";margin-left:{indent}px");
        }
        // QTextDocument makes ordinary paragraphs of a `pre` that says this.
        if setting.kind == Kind::Pre && matches!(self.target, Target::Mail) {
            style.push_str(";white-space:pre-wrap");
        }
        if !style.is_empty() {
            write_attribute("style", &style, &mut self.out);
        }
        self.out.push('>');
        name
    }

    fn setting(&mut self, setting: Setting) {
        if let Some(align) = setting.align {
            write_attribute("align", align, &mut self.out);
        }
        if setting.rtl {
            write_attribute("dir", "rtl", &mut self.out);
        }
    }

    fn close(&mut self, name: &str) {
        let _ = write!(self.out, "</{name}>");
    }

    fn paragraph(&mut self, paragraph: &Paragraph) {
        let name = self.open(paragraph.setting);
        self.inlines(&paragraph.inlines, paragraph.setting);
        self.last_break(&paragraph.inlines);
        self.close(name);
    }

    /// A line with nothing in it has no height without a break, and a break at the end shows only
    /// with another one.
    fn last_break(&mut self, inlines: &[Inline]) {
        let needed = match (inlines.last(), self.target) {
            (None, _) | (Some(Inline::Break), Target::Mail) => true,
            // The editor shows every break.
            (Some(_), _) => false,
        };
        if needed {
            self.out.push_str("<br>");
        }
    }

    fn preformatted(&mut self, setting: Setting, lines: &[&Paragraph]) {
        let name = self.open(setting);
        // Line feeds at the start of a `pre` are not shown, or not by everybody.
        let empty = lines
            .iter()
            .take_while(|line| line.inlines.is_empty())
            .count();
        self.out.push_str(&"<br>".repeat(empty));
        let lines = &lines[empty..];
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                self.out.push('\n');
            }
            self.inlines(&line.inlines, setting);
        }
        if lines.last().is_some_and(|line| line.inlines.is_empty()) {
            self.out.push('\n');
        }
        self.close(name);
    }

    fn inlines(&mut self, inlines: &[Inline], setting: Setting) {
        let mut link: Option<&Rc<str>> = None;
        for inline in inlines {
            let next = match inline {
                Inline::Text(_, style) => style.link.as_ref(),
                Inline::Picture(picture) => picture.link.as_ref(),
                // A break does not end a link.
                Inline::Break => link,
            };
            if next != link {
                if link.is_some() {
                    self.close("a");
                }
                if let Some(target) = next {
                    self.out.push_str("<a");
                    write_attribute("href", target, &mut self.out);
                    self.out.push('>');
                }
                link = next;
            }
            match inline {
                Inline::Text(text, style) => self.run(text, style, setting),
                Inline::Break => self.out.push_str("<br>"),
                Inline::Picture(picture) => self.picture(picture),
            }
        }
        if link.is_some() {
            self.close("a");
        }
    }

    fn run(&mut self, text: &str, style: &Style, setting: Setting) {
        let mut css = String::new();
        if let Some(size) = style.size {
            let (points, tenth) = (size / 10, size % 10);
            let _ = write!(css, "font-size:{points}");
            if tenth > 0 {
                let _ = write!(css, ".{tenth}");
            }
            css.push_str("pt;");
        }
        if let Some(colour) = style.colour {
            let _ = write!(css, "color:{colour};");
        }
        if let Some(colour) = style.background {
            let _ = write!(css, "background-color:{colour};");
        }
        let heading = matches!(setting.kind, Kind::Heading(_));
        let elements = [
            ("b", style.bold && !heading),
            ("i", style.italic),
            ("u", style.underline),
            ("s", style.strike),
            ("sub", style.script == Some(Script::Sub)),
            ("sup", style.script == Some(Script::Super)),
            ("code", style.mono && setting.kind != Kind::Pre),
        ];
        if !css.is_empty() {
            self.out.push_str("<span");
            write_attribute("style", css.trim_end_matches(';'), &mut self.out);
            self.out.push('>');
        }
        for (name, _) in elements.iter().filter(|(_, used)| *used) {
            let _ = write!(self.out, "<{name}>");
        }
        escape_text(text, &mut self.out);
        for (name, _) in elements.iter().rev().filter(|(_, used)| *used) {
            self.close(name);
        }
        if !css.is_empty() {
            self.close("span");
        }
    }

    fn picture(&mut self, picture: &Picture) {
        self.out.push_str("<img");
        let source = match self.target {
            Target::Mail => picture.source.url(),
            Target::Editor(name) => name(&picture.source),
        };
        write_attribute("src", &source, &mut self.out);
        // Always there: without it a screen reader says the address.
        write_attribute("alt", &picture.alt, &mut self.out);
        for (name, side) in [("width", picture.width), ("height", picture.height)] {
            if let Some(side) = side {
                write_attribute(name, &side.to_string(), &mut self.out);
            }
        }
        if matches!(self.target, Target::Mail) {
            // A phone's screen is narrower than most pictures. Outlook goes by `width` alone, see
            // `Fragment::with_picture_widths`.
            write_attribute("style", "max-width:100%;height:auto", &mut self.out);
        }
        self.out.push('>');
    }

    fn list(&mut self, list: &List) {
        let name = if list.ordered { "ol" } else { "ul" };
        self.out.push('<');
        self.out.push_str(name);
        if let Some(marker) = list.marker {
            write_attribute("type", marker, &mut self.out);
        }
        if list.start != 1 {
            write_attribute("start", &list.start.to_string(), &mut self.out);
        }
        self.out
            .push_str(" style=\"margin-top:0;margin-bottom:0\">");
        for item in &list.items {
            self.item(item);
        }
        self.close(name);
    }

    fn item(&mut self, blocks: &[Block]) {
        self.out.push_str("<li");
        match blocks.split_first() {
            // The line of the bullet itself needs no element of its own.
            Some((Block::Paragraph(first), rest))
                if first.setting.kind == Kind::Text
                    && !first.setting.spaced
                    && first.setting.indent == 0
                    // On the item it would hold for everything else in it too.
                    && (rest.is_empty()
                        || (first.setting.align.is_none() && !first.setting.rtl)) =>
            {
                self.setting(first.setting);
                // QTextDocument gives an item without margins those of a paragraph.
                self.out.push_str(match self.target {
                    Target::Mail => ">",
                    Target::Editor(_) => " style=\"margin:0\">",
                });
                self.inlines(&first.inlines, first.setting);
                self.last_break(&first.inlines);
                self.blocks(rest);
            }
            Some(_) => {
                self.out.push('>');
                self.blocks(blocks);
            }
            None => self.out.push_str("><br>"),
        }
        self.out.push_str("</li>");
    }

    fn table(&mut self, table: &Table) {
        self.out.push_str(if table.bordered {
            "<table border=\"1\" cellspacing=\"0\" cellpadding=\"4\" \
             style=\"border-collapse:collapse\">"
        } else {
            "<table border=\"0\" cellspacing=\"0\" cellpadding=\"4\">"
        });
        for row in &table.rows {
            self.out.push_str("<tr>");
            for cell in row {
                self.cell(cell);
            }
            self.out.push_str("</tr>");
        }
        self.out.push_str("</table>");
    }

    fn cell(&mut self, cell: &Cell) {
        self.out.push_str("<td valign=\"top\"");
        for (name, span) in [("colspan", cell.columns), ("rowspan", cell.rows)] {
            if span > 1 {
                write_attribute(name, &span.to_string(), &mut self.out);
            }
        }
        if let Some(colour) = cell.background {
            write_attribute("bgcolor", &colour.to_string(), &mut self.out);
        }
        if matches!(self.target, Target::Mail) {
            // In Outlook a table does not have the font of what is around it.
            write_attribute("style", FONT, &mut self.out);
        }
        self.out.push('>');
        self.blocks(&cell.blocks);
        self.out.push_str("</td>");
    }
}

/// The preformatted lines from `first` on that are set alike; `rest` is left after them.
fn blocks_like<'a>(
    setting: Setting,
    first: &'a Block,
    rest: &mut &'a [Block],
) -> Vec<&'a Paragraph> {
    let mut lines = Vec::new();
    let mut next = Some(first);
    while let Some(Block::Paragraph(line)) = next
        && line.setting == setting
    {
        if !lines.is_empty() {
            *rest = &rest[1..];
        }
        lines.push(line);
        next = rest.first();
    }
    lines
}
