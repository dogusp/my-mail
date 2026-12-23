//! One part of a message.

use std::fmt;
use std::io::{self, Write};

use my_mail_model::SafeFileName;

use super::tree::{Field, Kind, Node};
use super::{MessageView, Mime, PartPath, Protection};
use crate::charset::{DecodedText, decode_text, header_text};
use crate::header::parameter::Parameters;
use crate::media_type::MediaType;
use crate::transfer::{TransferDecoder, TransferEncoding};

/// How a part asks to be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Disposition {
    /// In the message.
    Inline,
    /// As a file. Every word but `inline` means this (RFC 2183, 2.8).
    Attachment,
}

/// A part of a message.
#[derive(Clone, Copy)]
pub struct Part<'m> {
    mime: &'m Mime,
    at: usize,
}

impl fmt::Debug for Part<'_> {
    /// Its number, type and size.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Part")
            .field("path", &self.path().map(ToString::to_string))
            .field("media_type", &self.media_type().as_str())
            .field("bytes", &self.raw().len())
            .finish_non_exhaustive()
    }
}

impl<'m> Part<'m> {
    /// `at` is one of the parts of `mime`.
    pub(super) const fn new(mime: &'m Mime, at: usize) -> Self {
        Self { mime, at }
    }

    /// Which of the parts of its message it is.
    pub(super) const fn place(&self) -> usize {
        self.at
    }

    fn node(&self) -> &'m Node {
        &self.mime.tree.nodes[self.at]
    }

    pub(super) fn fields(&self) -> &'m [Field] {
        &self.mime.tree.fields[self.node().fields.clone()]
    }

    /// What follows the colon in each field with this name.
    pub(super) fn values(&self, name: &str) -> impl Iterator<Item = &'m [u8]> + use<'m> {
        let bytes = &self.mime.bytes;
        let name = name.to_owned();
        self.fields()
            .iter()
            .filter(move |field| bytes[field.name.clone()].eq_ignore_ascii_case(name.as_bytes()))
            .map(move |field| &bytes[field.value.clone()])
    }

    /// The parameters of a field. Names in it can be in the charset of a computer.
    fn parameters(&self, name: &str) -> Option<Parameters> {
        let value = self.values(name).next()?;
        let label = self.whole().parameter("charset");
        Some(Parameters::read(&header_text(value, label)))
    }

    /// What says in which charset its names are: the whole of its message, or the signed part it is in.
    /// Nothing outside of a signature changes what is inside.
    fn whole(&self) -> Self {
        let mut whole = *self;
        while let Some(parent) = whole.parent() {
            if parent.node().content_type.value == "multipart/signed" {
                break;
            }
            whole = parent;
        }
        whole
    }

    /// The message it was read from.
    pub(super) const fn outside(&self) -> &'m Mime {
        self.mime
    }

    /// Its number; `None` for a multipart that is the whole of a message.
    #[must_use]
    pub fn path(&self) -> Option<&'m PartPath> {
        self.mime.paths[self.at].as_ref()
    }

    /// Its type: `text/plain` when it says none or none that makes sense, or when it should be a
    /// multipart and has no parts; `message/rfc822` in a digest.
    #[must_use]
    pub fn media_type(&self) -> MediaType {
        let node = self.node();
        let is_text = node.kind == Kind::Broken || node.content_type.value.is_empty();
        if is_text {
            return MediaType::known("text/plain");
        }
        node.content_type
            .value
            .parse()
            .unwrap_or_else(|_| match node.content_type.value.as_str() {
                // What old programs write.
                "text" => MediaType::known("text/plain"),
                _ => MediaType::octet_stream(),
            })
    }

    /// A parameter of its type, such as `charset`, `method` or `protocol`; `name` in lower case.
    #[must_use]
    pub fn parameter(&self, name: &str) -> Option<&'m str> {
        self.node().content_type.get(name)
    }

    /// How it asks to be shown, when it does.
    #[must_use]
    pub fn disposition(&self) -> Option<Disposition> {
        let disposition = self.parameters("content-disposition")?;
        match disposition.value.as_str() {
            "" => None,
            "inline" => Some(Disposition::Inline),
            _ => Some(Disposition::Attachment),
        }
    }

    /// Its `Content-ID` without the angle brackets.
    #[must_use]
    pub fn content_id(&self) -> Option<String> {
        let value = header_text(self.values("content-id").next()?, None);
        let is_around = |c: char| c == '<' || c == '>' || c.is_whitespace();
        let id = value.trim_matches(is_around);
        (!id.is_empty()).then(|| id.to_owned())
    }

    /// The name it gives itself, safe to save under on every system. Two parts can have the same;
    /// see [`distinct_names`](crate::distinct_names). A message inside is named by its subject, and what
    /// has no name by its type.
    #[must_use]
    pub fn file_name(&self) -> SafeFileName {
        if let Some(name) = self.given_name() {
            return SafeFileName::new(&name);
        }
        if let Some(message) = self.message() {
            return SafeFileName::with_extension(message.subject().as_str(), "eml");
        }
        SafeFileName::with_extension("", self.media_type().extension().unwrap_or_default())
    }

    /// The name as it is written.
    pub(super) fn given_name(&self) -> Option<String> {
        [
            ("content-disposition", "filename"),
            ("content-type", "name"),
        ]
        .into_iter()
        .find_map(|(field, parameter)| {
            let parameters = self.parameters(field)?;
            let name = parameters.get(parameter)?;
            (!name.trim().is_empty()).then(|| name.to_owned())
        })
    }

    /// Header and body as they came, without the line end that belongs to the boundary after them:
    /// what a signature over this part is made over.
    #[must_use]
    pub fn raw(&self) -> &'m [u8] {
        &self.mime.bytes[self.node().start..self.node().end]
    }

    /// The header as it came, with the empty line after it.
    #[must_use]
    pub fn raw_header(&self) -> &'m [u8] {
        &self.mime.bytes[self.node().start..self.node().body]
    }

    /// The body as it came, still encoded.
    #[must_use]
    pub fn raw_body(&self) -> &'m [u8] {
        &self.mime.bytes[self.node().body..self.node().end]
    }

    /// How the body is encoded.
    #[must_use]
    pub fn transfer_encoding(&self) -> TransferEncoding {
        // The body of a multipart and of a message cannot be encoded (RFC 2045, 6.4).
        if matches!(self.node().kind, Kind::Multipart | Kind::Message) {
            return TransferEncoding::Identity;
        }
        self.values("content-transfer-encoding")
            .next()
            .map_or(TransferEncoding::Identity, |value| {
                TransferEncoding::of_label(&header_text(value, None))
            })
    }

    /// The body without its encoding.
    #[must_use]
    pub fn decode(&self) -> Vec<u8> {
        self.transfer_encoding().decode(self.raw_body())
    }

    /// Writes the body without its encoding, piece by piece.
    ///
    /// # Errors
    /// When writing fails.
    pub fn decode_to(&self, out: impl Write) -> io::Result<()> {
        let mut decoder = TransferDecoder::new(self.transfer_encoding(), out);
        decoder.write_all(self.raw_body())?;
        decoder.finish().map(|_| ())
    }

    /// The size of the body without its encoding, in bytes.
    #[must_use]
    pub fn decoded_len(&self) -> u64 {
        let mut counter = Counter(0);
        // Counting cannot fail.
        let _ = self.decode_to(&mut counter);
        counter.0
    }

    /// The body as text, `None` when it is none (every `text/` type is).
    #[must_use]
    pub fn text(&self) -> Option<DecodedText> {
        self.is_text().then(|| self.text_of(self.raw_body()))
    }

    /// The text of `raw`, which is the body or the start of it.
    pub(super) fn text_of(&self, raw: &[u8]) -> DecodedText {
        decode_text(
            &self.transfer_encoding().decode(raw),
            self.parameter("charset"),
            self.is_html(),
        )
    }

    pub(super) fn is_text(&self) -> bool {
        !self.is_multipart() && self.media_type().main_type() == "text"
    }

    pub(super) fn is_html(&self) -> bool {
        self.media_type().as_str() == "text/html"
    }

    /// Whether it is a multipart.
    #[must_use]
    pub fn is_multipart(&self) -> bool {
        self.node().kind == Kind::Multipart
    }

    /// The parts of a multipart.
    pub fn children(&self) -> impl ExactSizeIterator<Item = Self> + use<'m> {
        let mime = self.mime;
        let children: &'m [usize] = if self.is_multipart() {
            &self.node().children
        } else {
            &[]
        };
        children.iter().map(move |at| Self::new(mime, *at))
    }

    /// The multipart it is in, within its message.
    #[must_use]
    pub fn parent(&self) -> Option<Self> {
        self.node().parent.map(|at| Self::new(self.mime, at))
    }

    /// The message in it, when it is one (`message/rfc822`). One that is encoded, which standards
    /// forbid, is a file like others: [`decode`](Self::decode) it and [read](Mime::read) it.
    #[must_use]
    pub fn message(&self) -> Option<MessageView<'m>> {
        // It comes right after the part it is in, unless there were too many.
        let inside = self.at + 1;
        let node = self.mime.tree.nodes.get(inside)?;
        (node.container == Some(self.at)).then(|| MessageView::new(self.mime, inside))
    }

    /// Whether where it begins or ends was guessed, because the message is broken.
    #[must_use]
    pub fn is_damaged(&self) -> bool {
        self.node().is_damaged
    }

    /// Whether some of it was not read because of a limit.
    #[must_use]
    pub fn is_cut(&self) -> bool {
        self.node().is_cut
    }

    /// Whether it is signed or encrypted, by S/MIME or `OpenPGP`.
    #[must_use]
    pub fn protection(&self) -> Option<Protection<'m>> {
        Protection::of(*self)
    }
}

/// Counts what is written.
pub(crate) struct Counter(pub(crate) u64);

impl Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 += bytes.len() as u64;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
