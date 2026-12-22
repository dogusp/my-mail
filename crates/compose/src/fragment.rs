//! A piece of a message's text: what the user wrote, a signature, an edited quote.

use std::collections::HashSet;
use std::fmt;

use my_mail_sanitize::{Policy, sanitize};

use crate::document::{self, Block, Document, Inline, Source};
use crate::markup::{ROOT, Tree};
use crate::picture::PictureSource;
use crate::write_html::{self, Target};
use crate::write_text;

/// The most HTML the editor may give, in bytes: what the sanitiser reads of a message.
pub const MAX_EDITOR_BYTES: usize = 8 * 1024 * 1024;

/// The text in the editor is longer than a message can be. It is not cut: that would lose what the
/// user wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the text is longer than 8 MiB of HTML")]
pub struct TextTooLong;

/// A piece of a message's text, as clean, compact HTML and as plain text.
///
/// However it is made, its HTML holds only what this crate writes itself, so it is safe to show and
/// to send; reading it again ([`from_mail`](Self::from_mail)) gives the same.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Fragment {
    html: String,
    text: String,
    pictures: Vec<PictureSource>,
}

/// A fragment, and what it could not hold.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Converted {
    /// The fragment.
    pub fragment: Fragment,
    /// How many pictures had to be left out, because nothing says what they are.
    pub pictures_left_out: usize,
    /// Whether the end is missing, because there was more than the sanitiser reads.
    pub is_cut: bool,
}

impl Fragment {
    /// What the editor holds: `html` is `QTextDocument::toHtml()` (the `text` of a rich-text
    /// `TextArea`).
    ///
    /// `pictures` says which picture the editor means by the name (`src`) it knows it by. Fonts
    /// other than a monospaced one are left out: the editor offers none, and the message has one
    /// of its own.
    ///
    /// The work follows the length: for more than a few lines, call it on a blocking thread.
    ///
    /// # Errors
    /// When the text is longer than [`MAX_EDITOR_BYTES`].
    pub fn from_editor(
        html: &str,
        pictures: impl Fn(&str) -> Option<PictureSource>,
    ) -> Result<Converted, TextTooLong> {
        if html.len() > MAX_EDITOR_BYTES {
            return Err(TextTooLong);
        }
        let (document, pictures_left_out) = document::read_editor(html, &pictures);
        Ok(Converted {
            fragment: Self::new(&document),
            pictures_left_out,
            is_cut: false,
        })
    }

    /// Plain text, every line on its own.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        Self::new(&document::from_text(text))
    }

    /// HTML another program wrote (a draft from the server, a signature file). It is sanitised
    /// first.
    #[must_use]
    pub fn from_mail(html: &str) -> Converted {
        Self::from_foreign(html, &Policy::allowing_remote_pictures(), Source::Mail)
    }

    /// Pasted HTML, sanitised and reduced to what the editor's buttons can make: bold, italic,
    /// underlined, lists, quotes, links, colours and plain tables. Pictures are left out (a
    /// pasted picture arrives as a picture, not as HTML), and so are sizes, fonts and backgrounds,
    /// with the colours that need them.
    #[must_use]
    pub fn from_paste(html: &str) -> Converted {
        Self::from_foreign(html, &Policy::default(), Source::Paste)
    }

    fn from_foreign(html: &str, policy: &Policy, source: Source) -> Converted {
        let safe = sanitize(html, policy);
        let tree = Tree::parse(safe.body());
        let (document, pictures_left_out) = document::read(&tree, ROOT, source, &|src| {
            document::sanitised_picture(src).filter(|_| source == Source::Mail)
        });
        Converted {
            fragment: Self::new(&document),
            pictures_left_out,
            is_cut: safe.report().limits.text_is_missing(),
        }
    }

    pub(crate) fn new(document: &Document) -> Self {
        if is_blank(&document.blocks) {
            return Self::default();
        }
        let mut pictures = Vec::new();
        collect_pictures(&document.blocks, &mut HashSet::new(), &mut pictures);
        Self {
            html: write_html::write(document, Target::Mail),
            text: write_text::write(document),
            pictures,
        }
    }

    /// The HTML for a message: elements for its `<body>`, without a font of its own. Empty when
    /// there is nothing to see.
    #[must_use]
    pub fn html(&self) -> &str {
        &self.html
    }

    /// The plain text, lines separated by `\n`.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The pictures in it, each once, in order.
    #[must_use]
    pub fn pictures(&self) -> &[PictureSource] {
        &self.pictures
    }

    /// Whether there is nothing to see in it.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.html.is_empty()
    }

    /// The HTML to put in the editor. `name` gives the name (`src`) the editor shows a picture by;
    /// [`from_editor`](Self::from_editor) is asked for it when the text comes back.
    #[must_use]
    pub fn for_editor(&self, name: impl Fn(&PictureSource) -> String) -> String {
        let tree = Tree::parse(&self.html);
        let (document, _) = document::read(&tree, ROOT, Source::Mail, &PictureSource::from_url);
        write_html::write(&document, Target::Editor(&name))
    }
}

impl fmt::Debug for Fragment {
    /// Sizes only: the text must not reach a log.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Fragment")
            .field("html_bytes", &self.html.len())
            .field("text_bytes", &self.text.len())
            .field("pictures", &self.pictures.len())
            .finish()
    }
}

/// Whether the blocks are only empty lines.
fn is_blank(blocks: &[Block]) -> bool {
    blocks.iter().all(|block| match block {
        Block::Paragraph(paragraph) => paragraph.inlines.iter().all(|inline| match inline {
            Inline::Text(text, _) => text.trim().is_empty(),
            Inline::Break => true,
            Inline::Picture(_) => false,
        }),
        Block::Quote(blocks) => is_blank(blocks),
        Block::List(_) | Block::Table(_) | Block::Rule => false,
    })
}

/// Adds the pictures in `blocks` that are not in `seen`.
pub(crate) fn collect_pictures<'a>(
    blocks: &'a [Block],
    seen: &mut HashSet<&'a PictureSource>,
    found: &mut Vec<PictureSource>,
) {
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => {
                for inline in &paragraph.inlines {
                    if let Inline::Picture(picture) = inline
                        && seen.insert(&picture.source)
                    {
                        found.push(picture.source.clone());
                    }
                }
            }
            Block::Quote(blocks) => collect_pictures(blocks, seen, found),
            Block::List(list) => {
                for item in &list.items {
                    collect_pictures(item, seen, found);
                }
            }
            Block::Table(table) => {
                for cell in table.rows.iter().flatten() {
                    collect_pictures(&cell.blocks, seen, found);
                }
            }
            Block::Rule => {}
        }
    }
}
