//! A piece of a message's text: what the user wrote, a signature, an edited quote.

use std::collections::HashSet;
use std::fmt;

use my_mail_sanitize::{Policy, RemoteContent, sanitize};

use crate::body::whole_draft;
use crate::document::{self, Block, Document, Inline, Source};
use crate::markup::{ROOT, Tree};
use crate::media::Screen;
use crate::picture::{EmbeddedPicture, PictureSource, take_embedded};
use crate::quote::restore_content_ids;
use crate::sheet::Rules;
use crate::sight::{SameColour, Sight};
use crate::write_html::{self, Target};
use crate::write_text;

/// The most HTML the editor may give, in bytes: what the sanitiser reads of a message.
pub const MAX_EDITOR_BYTES: usize = 8 * 1024 * 1024;

/// The longest HTML that is still kept when it is too long to be sent.
pub const MAX_KEPT_BYTES: usize = 24 * 1024 * 1024;

/// The most tags of a text, start and end tags together, whether it is to be sent or only kept.
///
/// What a text costs is counted in elements more than in bytes: reading one back takes about a kilobyte of
/// memory for each, so 24 MiB of nothing but `<br />` would take gigabytes. This many take a few
/// hundred megabytes, and the editor writes so much around each paragraph that its text is longer than
/// [`MAX_KEPT_BYTES`] before it has as many.
pub const MAX_EDITOR_TAGS: usize = 650_000;

/// How wide a picture is at most when nobody chose its size, in pixels: a line of mail in a reading
/// pane of the usual width.
pub const MAX_PICTURE_WIDTH: u32 = 640;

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
    /// Whether something is missing: the end, because there was more than the sanitiser reads, or what a style sheet may hide,
    /// because it was made so that finding out takes too long.
    pub is_cut: bool,
    /// Pictures that stood in the HTML itself. The fragment shows them by their Content-IDs, so
    /// they have to become attachments of the draft.
    pub embedded: Vec<EmbeddedPicture>,
}

impl Fragment {
    /// Nothing.
    pub(crate) const EMPTY: Self = Self {
        html: String::new(),
        text: String::new(),
        pictures: Vec::new(),
    };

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
    /// When the text is longer than [`MAX_EDITOR_BYTES`] or has more than [`MAX_EDITOR_TAGS`].
    pub fn from_editor(
        html: &str,
        pictures: impl Fn(&str) -> Option<PictureSource>,
    ) -> Result<Converted, TextTooLong> {
        Self::within(MAX_EDITOR_BYTES, html, pictures)
    }

    /// The same for a text that is only kept on this computer: up to [`MAX_KEPT_BYTES`]. A mail with it
    /// may be too long to be sent, but nothing of it is lost: [`SavedBody::read_own`](crate::SavedBody::read_own)
    /// gives it back whole.
    ///
    /// # Errors
    /// When it is longer than that or has more than [`MAX_EDITOR_TAGS`].
    pub fn from_editor_to_keep(
        html: &str,
        pictures: impl Fn(&str) -> Option<PictureSource>,
    ) -> Result<Converted, TextTooLong> {
        Self::within(MAX_KEPT_BYTES, html, pictures)
    }

    fn within(
        limit: usize,
        html: &str,
        pictures: impl Fn(&str) -> Option<PictureSource>,
    ) -> Result<Converted, TextTooLong> {
        // The editor writes a `<` of the text as `&lt;`.
        if html.len() > limit || html.matches('<').count() > MAX_EDITOR_TAGS {
            return Err(TextTooLong);
        }
        let read = document::read_editor(html, &pictures);
        Ok(Converted {
            fragment: Self::new(&read.document),
            pictures_left_out: read.pictures_left_out,
            ..Converted::default()
        })
    }

    /// Plain text, every line on its own.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        Self::new(&document::from_text(text))
    }

    /// HTML another program wrote (a draft from the server, a signature file). It is sanitised
    /// first, and its style sheet is applied as on the screen of a computer.
    #[must_use]
    pub fn from_mail(html: &str) -> Converted {
        Self::from_foreign(html, &whole_draft(), Source::Mail, SameColour::Mended)
    }

    /// The same for a quote: somebody else wrote it, so what its reader does not see is left out.
    pub(crate) fn from_quote(html: &str) -> Converted {
        Self::from_foreign(html, &whole_draft(), Source::Mail, SameColour::LeftOut)
    }

    /// Pasted HTML, sanitised and reduced to its structure (DESIGN §3.2): paragraphs, lists,
    /// quotes, plain tables, links, bold, italic and underlined text. Pictures are left out (a
    /// pasted picture arrives as a picture, not as HTML), and so are sizes, fonts and colours.
    #[must_use]
    pub fn from_paste(html: &str) -> Converted {
        let policy = Policy {
            remote_content: RemoteContent::Block,
            ..Policy::for_writing()
        };
        // The ground it stood on does not come with it, so nothing is said of its colours. They do not come either, nor sizes:
        // all of it is seen once it is there.
        Self::from_foreign(html, &policy, Source::Paste, SameColour::Mended)
    }

    fn from_foreign(
        html: &str,
        policy: &Policy,
        source: Source,
        same_colour: SameColour,
    ) -> Converted {
        let safe = sanitize(html, policy);
        let mut tree = Tree::parse(safe.body());
        let screen = &Screen::COMPUTER;
        let sight = if source == Source::Mail {
            Sight::of(safe.css(), safe.body(), &tree, policy, screen, same_colour)
        } else {
            Sight::default()
        };
        let mut embedded = Vec::new();
        if source == Source::Mail {
            restore_content_ids(&mut tree);
            embedded = take_embedded(&mut tree);
        }
        let rules = Rules::parse(safe.css(), &tree, screen).with_sight(sight);
        let read = document::read(&tree, ROOT, source, &rules, &|src| {
            PictureSource::from_url(src).filter(|_| source == Source::Mail)
        });
        Converted {
            fragment: Self::new(&read.document),
            pictures_left_out: read.pictures_left_out,
            is_cut: safe.report().limits.text_is_missing() || read.is_cut,
            embedded,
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

    fn document(&self) -> Document {
        let tree = Tree::parse(&self.html);
        let pictures = &PictureSource::from_url;
        let rules = Rules::default();
        // It is as long as it is.
        document::read_up_to(usize::MAX, &tree, ROOT, Source::Mail, &rules, pictures).document
    }

    /// The same with a width on every picture that has no size: `width_of` gives the width the
    /// picture itself has, in pixels.
    ///
    /// Outlook for Windows ignores `max-width` and shows a picture without a width as large as it
    /// is, so one wider than [`MAX_PICTURE_WIDTH`] is written with that. Do this before sending.
    #[must_use]
    pub fn with_picture_widths(&self, width_of: impl Fn(&PictureSource) -> Option<u32>) -> Self {
        let mut document = self.document();
        document.for_each_picture(&mut |picture| {
            if picture.width.is_none() && picture.height.is_none() {
                picture.width = width_of(&picture.source)
                    .filter(|width| *width > 0)
                    .map(|width| width.min(MAX_PICTURE_WIDTH));
            }
        });
        Self::new(&document)
    }

    /// The lines as they stand in the editor, without what [`text`](Self::text) adds (the addresses
    /// of links, descriptions of pictures, bullets), and whether each is quoted.
    pub(crate) fn lines(&self) -> Vec<(String, bool)> {
        let document = self.document();
        let mut lines = Vec::new();
        add_lines(&document.blocks, false, &mut lines);
        lines
    }

    /// The HTML for a message: elements for its `<body>`, without a font of its own
    /// except on table cells. Empty when there is nothing to see.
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
        let document = self.document();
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

fn add_lines(blocks: &[Block], is_quoted: bool, lines: &mut Vec<(String, bool)>) {
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => {
                let mut line = String::new();
                for inline in &paragraph.inlines {
                    match inline {
                        Inline::Text(text, _) => line.push_str(text),
                        Inline::Break => line.push('\n'),
                        Inline::Picture(_) => line.push('\u{fffc}'),
                    }
                }
                for line in line.split('\n') {
                    // Quoted by hand.
                    let is_quoted = is_quoted || line.starts_with('>');
                    lines.push((line.to_owned(), is_quoted));
                }
            }
            Block::Quote(blocks) => add_lines(blocks, true, lines),
            Block::List(list) => {
                for item in &list.items {
                    add_lines(item, is_quoted, lines);
                }
            }
            Block::Table(table) => {
                for cell in table.rows.iter().flatten() {
                    add_lines(&cell.blocks, is_quoted, lines);
                }
            }
            Block::Rule => {}
        }
    }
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
