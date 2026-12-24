//! Reading a message: what is where in its bytes, and what a mail program makes of it.

mod content;
mod flowed;
mod message;
mod part;
mod path;
mod protection;
mod shown;
mod tree;

use std::fmt;

pub use content::{
    Block, BodyText, Content, ContentFile, FileRole, MAX_BODY_BYTES, MeetingPart, ProtectedPart,
};
pub use flowed::unflow;
pub use message::{MessageView, decode_header_text};
pub(crate) use part::Counter;
pub use part::{Disposition, Part};
pub use path::{ParsePartPathError, PartPath};
pub use protection::{Protection, Scheme, SignedPart, SmimeKind};
use tree::{Kind, Tree};

/// The largest message read, in bytes. Providers take 150 MB at most, which is about 205 MB as base64.
pub const MAX_MESSAGE_BYTES: usize = 512 * 1024 * 1024;
/// How deeply parts and messages can be in each other. What is deeper stays closed: it is one part.
pub const MAX_DEPTH: usize = 64;
/// The most parts of a message, those of the messages in it included. What follows them stays in the
/// last one.
pub const MAX_PARTS: usize = 10_000;
/// The most header fields of a message, those of all its parts together. The rest is not read.
pub const MAX_HEADER_FIELDS: usize = 20_000;
/// The largest header of a message or a part, in bytes. The fields after it are not read.
pub const MAX_HEADER_BYTES: usize = 1024 * 1024;

/// How many signed or encrypted parts are opened in each other. Every one is read anew, so without a limit
/// a message could be made to take long.
pub const MAX_LAYERS: usize = 8;

/// The bytes are not read as a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReadError {
    /// They are more than [`MAX_MESSAGE_BYTES`].
    #[error("the message is larger than {} MB", MAX_MESSAGE_BYTES / 1024 / 1024)]
    TooLarge,
    /// They do not begin with a header.
    #[error("this is not an email message")]
    NotAMessage,
    /// Too much is signed or encrypted in each other ([`MAX_LAYERS`]).
    #[error("too much is signed or encrypted in each other")]
    TooDeep,
}

/// A message with its bytes as they came.
///
/// They are held once, and everything about them is where it is in them. A header is read and a body is
/// decoded when it is asked for; [`Part::decode_to`] decodes piece by piece.
pub struct Mime {
    bytes: Vec<u8>,
    tree: Tree,
    /// The number of every part, by its place; `None` for a multipart that is a whole message.
    paths: Vec<Option<PartPath>>,
    /// How many protected parts it was in.
    layer: usize,
}

impl fmt::Debug for Mime {
    /// Sizes only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Mime")
            .field("bytes", &self.bytes.len())
            .field("parts", &self.tree.nodes.len())
            .finish_non_exhaustive()
    }
}

impl Mime {
    /// Reads a message, broken or not.
    ///
    /// The header of a part (IMAP's `BODY[1.2.MIME]`) followed by its body (`BODY[1.2]`) is read as a
    /// message too, whose only part it is; so is a header alone (`BODY[HEADER]`, or some of its
    /// fields).
    ///
    /// # Errors
    /// When there is too much of it, or it does not begin like a header.
    pub fn read(bytes: Vec<u8>) -> Result<Self, ReadError> {
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(ReadError::TooLarge);
        }
        let tree = Tree::read(&bytes, true);
        if !tree.is_message(&bytes) {
            return Err(ReadError::NotAMessage);
        }
        Ok(Self::new(bytes, tree, 0))
    }

    /// Reads what was signed or encrypted inside this message: the bytes a signature covers, or what
    /// came out of decrypting. It is a part with its own header, which may be empty.
    ///
    /// # Errors
    /// When it is too large, or [`MAX_LAYERS`] are in each other.
    pub fn read_inside(&self, bytes: Vec<u8>) -> Result<Self, ReadError> {
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(ReadError::TooLarge);
        }
        if self.layer >= MAX_LAYERS {
            return Err(ReadError::TooDeep);
        }
        let tree = Tree::read(&bytes, false);
        Ok(Self::new(bytes, tree, self.layer + 1))
    }

    fn new(bytes: Vec<u8>, tree: Tree, layer: usize) -> Self {
        let paths = numbered(&tree);
        Self {
            bytes,
            tree,
            paths,
            layer,
        }
    }

    /// The bytes, as they came.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Gives the bytes back.
    #[must_use]
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// The message as a whole.
    #[must_use]
    pub const fn message(&self) -> MessageView<'_> {
        MessageView::new(self, 0)
    }

    /// The part with this number.
    #[must_use]
    pub fn part(&self, path: &PartPath) -> Option<Part<'_>> {
        self.paths
            .iter()
            .position(|own| own.as_ref() == Some(path))
            .map(|node| Part::new(self, node))
    }

    /// Every part, multiparts and the parts of messages inside included, in the order they are
    /// written.
    pub fn parts(&self) -> impl Iterator<Item = Part<'_>> {
        (0..self.tree.nodes.len()).map(|node| Part::new(self, node))
    }

    /// Whether some of the message was not read because of a limit ([`MAX_DEPTH`], [`MAX_PARTS`],
    /// [`MAX_HEADER_FIELDS`], [`MAX_HEADER_BYTES`]).
    #[must_use]
    pub fn is_cut(&self) -> bool {
        self.tree.nodes.iter().any(|node| node.is_cut)
    }
}

/// The number of every part. A part comes after the one it is in, so one pass is enough.
fn numbered(tree: &Tree) -> Vec<Option<PartPath>> {
    let mut paths: Vec<Option<PartPath>> = vec![None; tree.nodes.len()];
    let numbers =
        |path: Option<&PartPath>| path.map_or_else(Vec::new, |path| path.numbers().to_vec());
    for (at, node) in tree.nodes.iter().enumerate() {
        let is_whole = node.parent.is_none();
        // The parts of a message are counted below the part that holds it, which for the outermost
        // one is nothing.
        let prefix = if is_whole {
            numbers(
                node.container
                    .and_then(|container| paths[container].as_ref()),
            )
        } else {
            numbers(paths[at].as_ref())
        };
        if node.kind == Kind::Multipart {
            for (number, child) in (1..).zip(&node.children) {
                paths[*child] = Some(PartPath::below(&prefix, number));
            }
        } else if is_whole {
            paths[at] = Some(PartPath::below(&prefix, 1));
        }
    }
    paths
}

#[cfg(test)]
mod tests;
