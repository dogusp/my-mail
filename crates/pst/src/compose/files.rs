//! The files of a message, and the messages attached to it ([MS-OXCMSG] 2.2.2).

use std::io::{Read, Seek};

use my_mail_mime::MediaType;
use my_mail_model::SafeFileName;

use super::{Composer, MAX_DEPTH, MAX_PARTS, add, id};
use crate::error::{Damage, Fault, whole};
use crate::ids::{ATTACHMENT, ATTACHMENTS};
use crate::ltp::{Props, Table, Value};
use crate::ndb::Node;
use crate::{LossKind, text};

/// The largest file.
pub(super) const MAX_FILE: u64 = 2 * 1024 * 1024 * 1024;

const NAME: u16 = 0x3001;
const DATA: u16 = 0x3701;
const SHORT_NAME: u16 = 0x3704;
const METHOD: u16 = 0x3705;
const LONG_NAME: u16 = 0x3707;
const SHORT_PLACE: u16 = 0x3708;
const LONG_PLACE: u16 = 0x370d;
const TYPE: u16 = 0x370e;
const CONTENT_ID: u16 = 0x3712;
const FLAGS: u16 = 0x3714;
/// `attRenderedInBody`.
const IN_TEXT: i64 = 4;

/// Where the bytes of a part are from.
#[derive(Debug)]
pub(super) enum Source {
    /// A property of the attachment.
    Property { props: Box<Props>, id: u16 },
    /// Here.
    Bytes(Vec<u8>),
    /// A message, whose text is not all ASCII when `is_encoded`: it goes as a file.
    Message { node: Node, is_encoded: bool },
}

/// Something that goes with a message.
#[derive(Debug)]
pub(super) struct Part {
    pub(super) name: SafeFileName,
    pub(super) media_type: MediaType,
    /// The type as the file says it, with its parameters.
    pub(super) full_type: Option<String>,
    pub(super) content_id: Option<String>,
    /// Whether Outlook shows it in the text.
    pub(super) is_in_text: bool,
    pub(super) source: Source,
}

/// How an attachment is there (`PidTagAttachMethod`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Method {
    Data,
    Link,
    Message,
    Object,
}

/// The name of an attachment as the table has it, and the node it is in.
pub(super) type Attached = (Option<Value>, Option<Node>);

/// A type a file can have in a message. Those that say how the message itself is built are none for a file
/// ([MS-OXCMAIL] 2.1.3.4.2).
fn media_type(written: Option<&str>, name: &str) -> MediaType {
    let written = written
        .and_then(|text| text.split(';').next()?.trim().parse::<MediaType>().ok())
        .unwrap_or_else(|| MediaType::of_file_name(name));
    let is_structure = matches!(written.main_type(), "multipart" | "message")
        || matches!(
            written.as_str(),
            "application/applefile" | "application/mac-binhex40"
        );
    if is_structure {
        MediaType::octet_stream()
    } else {
        written
    }
}

impl<R: Read + Seek> Composer<'_, R> {
    /// What goes with a message. What is not there any more is lost by its name.
    pub(super) fn files(
        &mut self,
        props: &Props,
        page: Option<u32>,
        flags: i64,
        depth: usize,
    ) -> Result<Vec<Part>, Fault> {
        let nodes = self.attached(props, flags)?;
        let mut parts = Vec::new();
        for (row_name, node) in nodes {
            self.parts += 1;
            if self.parts > MAX_PARTS {
                self.lose(LossKind::File, None);
                break;
            }
            let name = row_name.and_then(|name| name.text(page));
            let props = match node {
                Some(node) => whole(Props::open(self.ndb, node))?,
                None => Err(Damage::MissingNode),
            };
            if let Ok(props) = props {
                parts.extend(self.file(props, page, name, depth)?);
            } else {
                self.absent(LossKind::File, None, name.as_deref());
                self.lose_one(LossKind::File, name);
            }
        }
        Ok(parts)
    }

    /// What the message has attached, with the name that stands in its table where there is nothing else.
    pub(super) fn attached(&mut self, props: &Props, flags: i64) -> Result<Vec<Attached>, Fault> {
        let nodes = if let Ok(nodes) = whole(self.attachments(props.sub))? {
            nodes
        } else {
            // The table is broken, but the files may be there: each is a node of its own in the message ([MS-PST] 2.4.6).
            self.lose(LossKind::File, None);
            let nodes = whole(self.ndb.sub_nodes(props.sub, ATTACHMENT, MAX_PARTS))?;
            let nodes = nodes.unwrap_or_default().into_iter();
            nodes.map(|(_, node)| (None, Some(node))).collect()
        };
        // `mfHasAttach` ([MS-PST] 2.4.6)
        if nodes.is_empty() && flags & 0x10 != 0 {
            self.lose(LossKind::File, None);
        }
        Ok(nodes)
    }

    /// Remembers what is not in the message, so that two that differ only in it have different numbers. The names in the
    /// list of losses are cut.
    fn absent(&mut self, what: LossKind, place: Option<&str>, name: Option<&str>) {
        add(&mut self.absent, &format!("{what:?}"));
        add(&mut self.absent, place.unwrap_or_default());
        add(&mut self.absent, name.unwrap_or_default());
    }

    /// The attachments the table names, with the name that stands there.
    fn attachments(&mut self, sub: u64) -> Result<Vec<Attached>, Fault> {
        let mut found = Vec::new();
        let Some(node) = self.ndb.sub_node(sub, ATTACHMENTS)? else {
            // Without a table there may still be some.
            let nodes = self.ndb.sub_nodes(sub, ATTACHMENT, MAX_PARTS)?;
            return Ok(nodes
                .into_iter()
                .map(|(_, node)| (None, Some(node)))
                .collect());
        };
        let table = Table::open(self.ndb, node)?;
        let mut first = 0;
        loop {
            let rows = table.row_ids(self.ndb, first)?;
            let Some((last, _)) = rows.last() else {
                return Ok(found);
            };
            first = u64::from(*last) + 1;
            for (nid, row) in rows {
                if found.len() > MAX_PARTS {
                    return Ok(found);
                }
                let node = whole(self.ndb.sub_node(sub, nid))?.unwrap_or_default();
                let mut name = None;
                if node.is_none()
                    && let Ok(row) = whole(table.row(self.ndb, row))?
                {
                    for id in [LONG_NAME, SHORT_NAME, NAME] {
                        name = name.or(whole(table.cell(self.ndb, &row, id))?.unwrap_or_default());
                    }
                }
                found.push((name, node));
            }
        }
    }

    /// One attachment.
    pub(super) fn file(
        &mut self,
        props: Props,
        page: Option<u32>,
        row_name: Option<String>,
        depth: usize,
    ) -> Result<Option<Part>, Fault> {
        let mut name = None;
        for id in [LONG_NAME, SHORT_NAME, NAME] {
            name = match name {
                None => self.text(&props, id, page)?,
                known => known,
            };
        }
        let name = name.or(row_name);
        let method = match self.number(&props, METHOD)? {
            Some(2 | 3 | 4 | 7) => Method::Link,
            Some(5) => Method::Message,
            Some(6) => Method::Object,
            _ => Method::Data,
        };
        if method == Method::Message {
            return self.attached_message(&props, page, name, depth);
        }
        // A link with a copy of the file is as good as the file.
        let is_there = props.has(DATA) && {
            let start = props.stream(self.ndb, DATA, MAX_FILE, &mut |_| Err(Damage::Limit.into()));
            match whole(start)? {
                // Stopped after its first bytes, or empty.
                Err(Damage::Limit) | Ok(Some((_, None))) => true,
                Ok(_) | Err(_) => false,
            }
        };
        if !is_there {
            let place = match method {
                Method::Link => match self.text(&props, LONG_PLACE, page)? {
                    None => self.text(&props, SHORT_PLACE, page)?,
                    place => place,
                },
                _ => None,
            };
            let what = if method == Method::Link {
                LossKind::Link
            } else {
                LossKind::File
            };
            self.absent(what, place.as_deref(), name.as_deref());
            self.lose_one(what, place.or(name));
            return Ok(None);
        }
        let full_type = self.text(&props, TYPE, page)?;
        let content_id = self.text(&props, CONTENT_ID, page)?.map(|id| {
            let id = id.trim();
            id.trim_start_matches('<').trim_end_matches('>').to_owned()
        });
        let flags = self.number(&props, FLAGS)?.unwrap_or_default();
        let name = match (name, method) {
            (Some(name), _) => SafeFileName::new(&name),
            (None, Method::Object) => SafeFileName::new("object.ole"),
            (None, _) => SafeFileName::new(""),
        };
        Ok(Some(Part {
            media_type: media_type(full_type.as_deref(), name.as_str()),
            name,
            full_type,
            content_id: content_id.filter(|id| !id.is_empty()),
            is_in_text: flags & IN_TEXT != 0,
            source: Source::Property {
                props: Box::new(props),
                id: DATA,
            },
        }))
    }

    /// The message in an attachment; `None` when it cannot be read.
    pub(super) fn message_in(&mut self, props: &Props) -> Result<Option<(Node, Props)>, Fault> {
        let node = match self.get(props, DATA, LossKind::Details)? {
            Some(Value::Object(nid)) => {
                whole(self.ndb.sub_node(props.sub, nid))?.unwrap_or_default()
            }
            _ => None,
        };
        let Some(node) = node else {
            return Ok(None);
        };
        let inside = whole(Props::open(self.ndb, node))?.ok();
        Ok(inside.map(|inside| (node, inside)))
    }

    /// A message that is attached.
    fn attached_message(
        &mut self,
        props: &Props,
        page: Option<u32>,
        name: Option<String>,
        depth: usize,
    ) -> Result<Option<Part>, Fault> {
        let inside = if depth < MAX_DEPTH {
            self.message_in(props)?
        } else {
            None
        };
        let Some((node, inside)) = inside else {
            self.absent(LossKind::Message, None, name.as_deref());
            self.lose_one(LossKind::Message, name);
            return Ok(None);
        };
        let name = if let Some(name) = name {
            name
        } else {
            let subject = self.text(&inside, id::SUBJECT, page)?;
            subject.map_or_else(
                || "message".to_owned(),
                |all| text::subject(&all).to_owned(),
            )
        };
        let is_encoded = !self.is_seven_bit(&inside)?;
        let media_type = if is_encoded {
            MediaType::octet_stream()
        } else {
            "message/rfc822"
                .parse()
                .unwrap_or_else(|_| MediaType::octet_stream())
        };
        Ok(Some(Part {
            name: SafeFileName::with_extension(&name, "eml"),
            media_type,
            full_type: None,
            content_id: None,
            is_in_text: false,
            source: Source::Message { node, is_encoded },
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_of_files() {
        for (written, name, expected) in [
            (Some("image/PNG"), "a", "image/png"),
            (Some("text/plain; charset=x"), "a.pdf", "text/plain"),
            (Some("nonsense"), "a.pdf", "application/pdf"),
            (None, "a.eml", "application/octet-stream"),
            (Some("message/rfc822"), "a.eml", "application/octet-stream"),
            (Some("multipart/mixed"), "a", "application/octet-stream"),
            (
                Some("application/applefile"),
                "a",
                "application/octet-stream",
            ),
            (None, "a", "application/octet-stream"),
        ] {
            assert_eq!(media_type(written, name).as_str(), expected);
        }
    }
}
