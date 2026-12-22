//! Writes a [`Document`] as plain text: the alternative for programs that show no HTML, and what
//! is looked through for words such as "attached".

use crate::document::{Block, Document, Inline, List, Paragraph, Table};

/// How deep quotes and lists add to the start of a line; deeper ones do not.
const MAX_NESTING: usize = 32;

/// Writes `document`, lines ending in `\n`, without one after the last.
pub(crate) fn write(document: &Document) -> String {
    let mut writer = Writer::default();
    writer.blocks(&document.blocks);
    let end = writer.out.trim_end_matches('\n').len();
    writer.out.truncate(end);
    writer.out
}

#[derive(Default)]
struct Writer {
    out: String,
    /// What every line starts with.
    prefix: String,
    nesting: usize,
    /// What the next line starts with instead, when it is the first of a list item: the bullet or
    /// number, with what is before and after it.
    first_prefix: Option<String>,
    /// Whether the block before wants a blank line after it.
    gap: bool,
    /// Whether nothing was written since the quote, item or text began.
    at_start: bool,
}

impl Writer {
    fn line(&mut self, line: &str) {
        let start = self.out.len();
        match self.first_prefix.take() {
            Some(prefix) => self.out.push_str(&prefix),
            None => self.out.push_str(&self.prefix),
        }
        self.out.push_str(line);
        let end = self.out.trim_end_matches([' ', '\t']).len().max(start);
        self.out.truncate(end);
        self.out.push('\n');
        self.at_start = false;
    }

    /// A blank line between what was and what comes, if either wants one.
    fn space(&mut self, wanted: bool) {
        if (self.gap || wanted) && !self.at_start && !self.out.is_empty() {
            self.line("");
        }
        self.gap = false;
    }

    /// Writes `blocks` with `first` added to the prefix of the first line and `addition` to that of
    /// the others.
    fn nested(&mut self, first: &str, addition: &str, blocks: &[Block]) {
        let before = self.prefix.len();
        if self.nesting < MAX_NESTING {
            if self.first_prefix.is_some() || first != addition {
                let prefix = self.first_prefix.take();
                let prefix = prefix.unwrap_or_else(|| self.prefix.clone());
                self.first_prefix = Some(prefix + first);
            }
            self.prefix.push_str(addition);
        }
        self.nesting += 1;
        let at_start = std::mem::replace(&mut self.at_start, true);
        self.blocks(blocks);
        self.at_start &= at_start;
        self.nesting -= 1;
        if self.first_prefix.is_some() {
            // A list item with nothing in it still has its bullet.
            self.line("");
        }
        self.prefix.truncate(before);
        self.gap = false;
    }

    fn blocks(&mut self, blocks: &[Block]) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    self.space(paragraph.setting.spaced);
                    for line in inline_text(paragraph).split('\n') {
                        self.line(line);
                    }
                    self.gap = paragraph.setting.spaced;
                }
                Block::List(list) => self.list(list),
                Block::Quote(blocks) => {
                    self.space(false);
                    self.nested("> ", "> ", blocks);
                }
                Block::Table(table) => {
                    self.space(false);
                    self.table(table);
                }
                Block::Rule => {
                    self.space(false);
                    self.line("----------");
                }
            }
        }
    }

    fn list(&mut self, list: &List) {
        self.space(false);
        for (number, item) in (i64::from(list.start)..).zip(&list.items) {
            let marker = if list.ordered {
                format!("{number}. ")
            } else {
                "- ".to_owned()
            };
            let addition = " ".repeat(marker.len());
            self.nested(&marker, &addition, item);
        }
    }

    fn table(&mut self, table: &Table) {
        for row in &table.rows {
            let lines = row
                .iter()
                .map(|cell| match cell.blocks.as_slice() {
                    [] => Some(String::new()),
                    [Block::Paragraph(only)] => Some(inline_text(only).replace('\n', " ")),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>();
            if let Some(cells) = lines {
                self.line(&cells.join("\t"));
            } else {
                // A table for the layout: what is in it, one after the other.
                for cell in row {
                    self.blocks(&cell.blocks);
                }
            }
        }
    }
}

/// The text of a paragraph, with the address behind a link that does not show it.
fn inline_text(paragraph: &Paragraph) -> String {
    let mut out = String::new();
    // The link the text is in, and where its text began.
    let mut link: Option<(&str, usize)> = None;
    for inline in &paragraph.inlines {
        let target = match inline {
            Inline::Text(_, style) => style.link.as_deref(),
            Inline::Picture(picture) => picture.link.as_deref(),
            Inline::Break => link.map(|(target, _)| target),
        };
        if target != link.map(|(target, _)| target) {
            end_link(link, &mut out);
            link = target.map(|target| (target, out.len()));
        }
        match inline {
            Inline::Text(text, _) => {
                out.extend(text.chars().map(|c| if c == '\u{a0}' { ' ' } else { c }));
            }
            Inline::Break => out.push('\n'),
            Inline::Picture(picture) if picture.alt.is_empty() => {}
            Inline::Picture(picture) => {
                out.push('[');
                out.push_str(&picture.alt);
                out.push(']');
            }
        }
    }
    end_link(link, &mut out);
    out
}

fn end_link(link: Option<(&str, usize)>, out: &mut String) {
    let Some((target, start)) = link else {
        return;
    };
    let plain = |address: &str| {
        let address = address
            .trim()
            .trim_start_matches("mailto:")
            .trim_start_matches("https://")
            .trim_start_matches("http://");
        address.trim_end_matches('/').to_lowercase()
    };
    if plain(&out[start..]) != plain(target) {
        if !out[start..].is_empty() && !out.ends_with(char::is_whitespace) {
            out.push(' ');
        }
        out.push('<');
        out.push_str(target.trim_start_matches("mailto:"));
        out.push('>');
    }
}
