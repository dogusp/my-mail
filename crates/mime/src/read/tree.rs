//! Where every part of a message begins and ends, found in one pass over its lines.
//!
//! The time is in proportion to the size: every line is looked at once, and only a line that begins
//! with `--` is compared with the boundaries that are open, of which there are at most [`MAX_DEPTH`].
//! Nothing calls itself, so no message can use up the stack.

use std::ops::Range;

use super::{MAX_DEPTH, MAX_HEADER_BYTES, MAX_HEADER_FIELDS, MAX_PARTS};
use crate::charset::header_text;
use crate::header::parameter::Parameters;
use crate::transfer::TransferEncoding;

/// The longest boundary understood. RFC 2046 allows 70 characters.
const MAX_BOUNDARY: usize = 250;

/// A header field: where its name is and where what follows the colon is, line end included.
#[derive(Debug, Clone)]
pub(super) struct Field {
    pub(super) name: Range<usize>,
    pub(super) value: Range<usize>,
}

/// What a part holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// A body.
    Leaf,
    /// Parts.
    Multipart,
    /// A message.
    Message,
    /// It says it is a multipart and there are no parts in it. It is shown as text.
    Broken,
}

/// A part, by the places of its bytes in the whole message.
pub(super) struct Node {
    pub(super) kind: Kind,
    /// The multipart it is in, within its message.
    pub(super) parent: Option<usize>,
    /// The part that holds the message it is the whole of.
    pub(super) container: Option<usize>,
    /// The part that is the whole of the message it is in.
    pub(super) root: usize,
    pub(super) children: Vec<usize>,
    pub(super) start: usize,
    /// Where the body begins, after the empty line.
    pub(super) body: usize,
    pub(super) end: usize,
    /// Which of the fields of the message are its own.
    pub(super) fields: Range<usize>,
    pub(super) content_type: Parameters,
    /// Whether where it begins or ends was guessed.
    pub(super) is_damaged: bool,
    /// Whether a limit left some of it out.
    pub(super) is_cut: bool,
}

#[derive(Default)]
pub(super) struct Tree {
    pub(super) nodes: Vec<Node>,
    pub(super) fields: Vec<Field>,
}

/// How many lines that are no header are skipped above one.
const MAX_SKIPPED: usize = 10;

/// A line that ends a part.
struct Delimiter {
    /// Where the line before it ends, without its line end, which belongs to the delimiter.
    before: usize,
    /// Where the next line begins.
    after: usize,
    /// Which of the open boundaries it is.
    level: usize,
    is_close: bool,
}

/// How a header ends.
struct HeaderEnd {
    fields: Range<usize>,
    body: usize,
    /// The delimiter that cut it.
    delimiter: Option<Delimiter>,
    has_empty_line: bool,
    is_cut: bool,
}

/// A multipart whose close delimiter has not come.
struct Open {
    node: usize,
    boundary: Vec<u8>,
}

struct Builder<'a> {
    bytes: &'a [u8],
    tree: Tree,
    open: Vec<Open>,
    /// The parts whose end is not known, each in the one before.
    unended: Vec<usize>,
    /// Whether the whole is a message, not a part.
    is_message: bool,
}

impl Tree {
    /// The parts of a message, or of a part read on its own.
    pub(super) fn read(bytes: &[u8], is_message: bool) -> Self {
        let mut builder = Builder {
            bytes,
            tree: Self::default(),
            open: Vec::new(),
            unended: Vec::new(),
            is_message,
        };
        builder.build();
        builder.tree
    }

    /// Whether the bytes begin with a header.
    pub(super) fn is_message(&self, bytes: &[u8]) -> bool {
        let has_fields = self
            .nodes
            .first()
            .is_some_and(|root| !root.fields.is_empty());
        has_fields || bytes.starts_with(b"\n") || bytes.starts_with(b"\r\n")
    }
}

impl Builder<'_> {
    fn build(&mut self) {
        // Where the next part begins, the multipart it is in, and the part it is the message of.
        let mut next = Some((0, None::<usize>, None::<usize>));
        while let Some((start, parent, container)) = next {
            if self.tree.nodes.len() >= MAX_PARTS {
                if let Some(node) = parent.or(container) {
                    self.tree.nodes[node].is_cut = true;
                }
                break;
            }
            next = self.part(start, parent, container);
        }
        self.end_all();
    }

    /// Reads one part's header, and gives where the next part begins.
    fn part(
        &mut self,
        start: usize,
        parent: Option<usize>,
        container: Option<usize>,
    ) -> Option<(usize, Option<usize>, Option<usize>)> {
        let is_first = self.is_message && container.is_none() && parent.is_none();
        let header = self.header(start, is_first);
        let node = self.tree.nodes.len();
        let mut content_type = Parameters::default();
        let mut encoding = TransferEncoding::Identity;
        // The first field of a name counts, as in the rest of the header.
        for field in self.tree.fields[header.fields.clone()].iter().rev() {
            let name = &self.bytes[field.name.clone()];
            if name.eq_ignore_ascii_case(b"content-type") {
                let value = header_text(&self.bytes[field.value.clone()], None);
                content_type = Parameters::read(&value);
            } else if name.eq_ignore_ascii_case(b"content-transfer-encoding") {
                let value = header_text(&self.bytes[field.value.clone()], None);
                encoding = TransferEncoding::of_label(&value);
            }
        }
        let is_in_digest = parent
            .is_some_and(|parent| self.tree.nodes[parent].content_type.value == "multipart/digest");
        if content_type.value.is_empty() && is_in_digest {
            "message/rfc822".clone_into(&mut content_type.value);
        }
        let is_multipart = content_type.value.starts_with("multipart/");
        let is_message = matches!(
            content_type.value.as_str(),
            "message/rfc822" | "message/global"
        );
        let boundary = content_type
            .get("boundary")
            .map(str::trim_end)
            .filter(|boundary| !boundary.is_empty() && boundary.len() <= MAX_BOUNDARY)
            .map(|boundary| boundary.as_bytes().to_vec());
        // An encoded message (RFC 2046 forbids it) is a file: IMAP servers do not look into it either.
        let can_open = is_multipart && boundary.is_some()
            || is_message && encoding == TransferEncoding::Identity;
        let is_too_deep = can_open && self.unended.len() + 1 >= MAX_DEPTH;
        let kind = match (is_multipart, is_message && can_open) {
            _ if is_too_deep || header.delimiter.is_some() => {
                if is_multipart {
                    Kind::Broken
                } else {
                    Kind::Leaf
                }
            }
            (true, _) if boundary.is_some() => Kind::Multipart,
            (true, _) => Kind::Broken,
            (_, true) => Kind::Message,
            _ => Kind::Leaf,
        };
        let root = match (parent, container) {
            (Some(parent), _) => self.tree.nodes[parent].root,
            _ => node,
        };
        self.tree.nodes.push(Node {
            kind,
            parent,
            container,
            root,
            children: Vec::new(),
            start,
            body: header.body,
            end: self.bytes.len(),
            fields: header.fields,
            content_type,
            is_damaged: !header.has_empty_line,
            is_cut: header.is_cut || is_too_deep,
        });
        if let Some(parent) = parent {
            self.tree.nodes[parent].children.push(node);
        }
        self.unended.push(node);
        if header.delimiter.is_none() {
            if kind == Kind::Message {
                return Some((header.body, None, Some(node)));
            }
            if kind == Kind::Multipart {
                self.open.push(Open {
                    node,
                    boundary: boundary.unwrap_or_default(),
                });
            }
        }
        let mut delimiter = header
            .delimiter
            .or_else(|| self.next_delimiter(header.body));
        // After a close delimiter comes an epilogue, up to a delimiter of the multipart around it.
        while let Some(found) = delimiter {
            let parent = self.end_before(&found);
            if !found.is_close {
                return Some((found.after, Some(parent), None));
            }
            self.open.truncate(found.level);
            delimiter = self.next_delimiter(found.after);
        }
        None
    }

    /// Ends every part inside the multipart `delimiter` belongs to, and gives that multipart.
    fn end_before(&mut self, delimiter: &Delimiter) -> usize {
        let multipart = self.open[delimiter.level].node;
        // Multiparts in it that were never closed.
        let is_damaged = self.open.len() > delimiter.level + 1;
        self.open.truncate(delimiter.level + 1);
        let mut end = delimiter.before;
        while let Some(node) = self.unended.pop_if(|node| *node != multipart) {
            let node = &mut self.tree.nodes[node];
            // The line end the delimiter takes can be that of the line before the part. The part is
            // then empty, and those around it hold it.
            end = end.max(node.start);
            node.end = end;
            node.body = node.body.min(node.end);
            node.is_damaged |= is_damaged;
        }
        multipart
    }

    /// The end of the message is the end of everything that is still open.
    fn end_all(&mut self) {
        let is_damaged = !self.open.is_empty();
        for node in std::mem::take(&mut self.unended) {
            self.tree.nodes[node].is_damaged |= is_damaged;
        }
        for node in &mut self.tree.nodes {
            if node.kind == Kind::Multipart && node.children.is_empty() {
                node.kind = Kind::Broken;
                node.is_damaged = true;
            }
        }
    }

    /// The line that begins at `start`, with its line end.
    fn line(&self, start: usize) -> &[u8] {
        let rest = &self.bytes[start..];
        let end = rest.iter().position(|byte| *byte == b'\n');
        &rest[..end.map_or(rest.len(), |end| end + 1)]
    }

    fn next_delimiter(&self, start: usize) -> Option<Delimiter> {
        if self.open.is_empty() {
            return None;
        }
        let mut at = start;
        while at < self.bytes.len() {
            let line = self.line(at);
            if let Some(delimiter) = self.delimiter(at, line) {
                return Some(delimiter);
            }
            at += line.len();
        }
        None
    }

    /// Whether the line is a delimiter of an open multipart: `--`, the boundary, `--` when it is the
    /// last, and nothing else but white space (RFC 2046, 5.1.1).
    fn delimiter(&self, at: usize, line: &[u8]) -> Option<Delimiter> {
        let text = line.strip_prefix(b"--")?.trim_ascii_end();
        let (level, is_close) = self
            .open
            .iter()
            .enumerate()
            .rev()
            .find_map(|(level, open)| {
                let rest = text.strip_prefix(open.boundary.as_slice())?;
                (rest.is_empty() || rest == b"--").then_some((level, !rest.is_empty()))
            })?;
        let before = &self.bytes[..at];
        let before = before.strip_suffix(b"\n").unwrap_or(before);
        let before = before.strip_suffix(b"\r").unwrap_or(before);
        Some(Delimiter {
            before: before.len(),
            after: at + line.len(),
            level,
            is_close,
        })
    }

    fn header(&mut self, start: usize, is_first: bool) -> HeaderEnd {
        let first = self.tree.fields.len();
        let mut end = HeaderEnd {
            fields: first..first,
            body: self.bytes.len(),
            delimiter: None,
            has_empty_line: false,
            is_cut: false,
        };
        let mut at = start;
        let mut skipped = 0;
        // Whether the last field is kept, so that its next line belongs to it.
        let mut is_kept = false;
        while at < self.bytes.len() {
            let line = self.line(at);
            let length = line.len();
            if matches!(line, b"\n" | b"\r\n") {
                end.body = at + length;
                end.has_empty_line = true;
                break;
            }
            if let Some(delimiter) = self.delimiter(at, line) {
                end.body = at;
                end.delimiter = Some(delimiter);
                break;
            }
            if line.starts_with(b" ") || line.starts_with(b"\t") {
                // More of the field before; at the start of a header it belongs to nothing.
                if is_kept && at - start + length > MAX_HEADER_BYTES {
                    // Half a field would say something else than the whole.
                    self.tree.fields.pop();
                    is_kept = false;
                    end.is_cut = true;
                }
                if let Some(field) = self.tree.fields.last_mut().filter(|_| is_kept) {
                    field.value.end = at + length;
                }
            } else if let Some(name) = field_name(line) {
                is_kept = at - start + length <= MAX_HEADER_BYTES
                    && self.tree.fields.len() < MAX_HEADER_FIELDS;
                end.is_cut |= !is_kept;
                if is_kept {
                    let colon = name + line[name..].iter().take_while(|b| **b != b':').count();
                    self.tree.fields.push(Field {
                        name: at..at + name,
                        value: at + colon + 1..at + length,
                    });
                }
            } else if line.starts_with(b"From ") || line.starts_with(b">From ") {
                // The line of an mbox file, left in by some program.
                is_kept = false;
            } else if is_first
                && skipped < MAX_SKIPPED
                && self.tree.fields.is_empty()
                && !line
                    .trim_ascii_end()
                    .iter()
                    .any(|byte| byte.is_ascii_control() && *byte != b'\t')
            {
                // Something a program wrote above the header.
                skipped += 1;
                is_kept = false;
            } else {
                // No empty line: the text begins here, as mail servers decide too.
                end.body = at;
                break;
            }
            at += length;
        }
        if at >= self.bytes.len() && is_first {
            // A header alone is whole.
            end.has_empty_line = true;
        }
        end.fields.end = self.tree.fields.len();
        end
    }
}

/// The length of the name a line begins with, when it is a header field. White space before the colon
/// is obsolete and allowed (RFC 5322, 4.5).
fn field_name(line: &[u8]) -> Option<usize> {
    let length = line
        .iter()
        .take_while(|byte| byte.is_ascii_graphic() && **byte != b':')
        .count();
    let rest = line[length..].trim_ascii_start();
    (length > 0 && rest.starts_with(b":")).then_some(length)
}
