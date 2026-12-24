//! What a message says of itself, put together from Gmail's description of its parts, for the one reader of `crates/mime`.
//!
//! As at an IMAP server, which parts are the text and which are files is decided in one place for every message. Gmail gives a message
//! taken apart: the text is there, and of a file only what it is. So a message is written here with its parts in the same order,
//! hence under the numbers `crates/mime` gives them, and those numbers are the ids of the files.

use std::collections::HashMap;
use std::hash::{BuildHasher as _, RandomState};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_gmail::{Part, PartBody};
use my_mail_mime::Mime;

/// A line of base64: 76 letters (RFC 2045, 6.8).
const LINE: usize = 57;
/// The fields of a part that say what it is.
const FIELDS: [&str; 5] = [
    "content-type",
    "content-disposition",
    "content-id",
    "content-location",
    "content-description",
];
/// What the kind of a container depends on.
const PARAMETERS: [&str; 4] = ["protocol", "type", "start", "report-type"];

/// What was fetched of a message, by the numbers of its parts.
pub(super) type Contents = HashMap<String, Vec<u8>>;

/// A part that is no container, with what matters of where it is.
pub(super) struct Leaf<'a> {
    /// Its number.
    pub(super) path: String,
    pub(super) part: &'a Part,
    /// It lies in a multipart whose parts all say the same (`alternative`).
    pub(super) is_a_version: bool,
    /// And one of the others is HTML.
    pub(super) has_html_beside: bool,
    /// It stands on its own between others, not in a letter with its pictures (`related`), or it is the letter.
    pub(super) stands_alone: bool,
}

/// The parts of a message that are no containers, in their order.
pub(super) fn leaves(root: &Part) -> Vec<Leaf<'_>> {
    let mut all = Vec::new();
    if is_container(root) {
        add(root, "", &mut all);
    } else {
        all.push(Leaf {
            path: "1".to_owned(),
            part: root,
            is_a_version: false,
            has_html_beside: false,
            stands_alone: true,
        });
    }
    all
}

fn add<'a>(container: &'a Part, prefix: &str, all: &mut Vec<Leaf<'a>>) {
    let is_alternative = container.media_type == "multipart/alternative";
    let has_html = is_alternative
        && own(container).any(|part| part.media_type == "text/html" && part.file_name.is_none());
    for (index, part) in container.parts.iter().enumerate() {
        let path = format!("{prefix}{}", index + 1);
        if is_container(part) {
            add(part, &format!("{path}."), all);
        } else {
            all.push(Leaf {
                path,
                part,
                is_a_version: is_alternative,
                has_html_beside: has_html,
                stands_alone: index == 0 || container.media_type != "multipart/related",
            });
        }
    }
}

/// A part with all that is in it, but not what is in messages attached to it.
fn own(part: &Part) -> impl Iterator<Item = &Part> {
    let mut open = vec![part];
    std::iter::from_fn(move || {
        let part = open.pop()?;
        if is_container(part) {
            open.extend(part.parts.iter().rev());
        }
        Some(part)
    })
}

fn is_container(part: &Part) -> bool {
    part.media_type.starts_with("multipart/")
}

fn is_mail(part: &Part) -> bool {
    matches!(
        part.media_type.as_str(),
        "message/rfc822" | "message/global"
    )
}

/// Whether it is an attached mail of which Gmail did not say what it is about.
pub(super) fn is_nameless_mail(part: &Part) -> bool {
    is_mail(part) && part.file_name.is_none() && part.parts.is_empty()
}

/// The message with what Gmail sent along and with these contents.
pub(super) fn write(root: &Part, contents: &Contents) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, value) in root.headers.iter() {
        let is_of_content = name
            .get(..8)
            .is_some_and(|start| start.eq_ignore_ascii_case("content-"));
        if !is_of_content {
            field(&mut out, name, value);
        }
    }
    field(&mut out, "MIME-Version", "1.0");
    let writer = Writer {
        // Nobody who writes a text can know it, so no text ends a part early.
        secret: RandomState::new(),
        contents,
    };
    writer.part(
        &mut out,
        root,
        "",
        if is_container(root) { "" } else { "1" },
    );
    out
}

struct Writer<'a> {
    secret: RandomState,
    contents: &'a Contents,
}

impl Writer<'_> {
    /// `prefix` is what the numbers of the parts inside begin with.
    fn part(&self, out: &mut Vec<u8>, part: &Part, prefix: &str, path: &str) {
        if !is_container(part) {
            self.leaf(out, part, path);
            return;
        }
        let boundary = format!(
            "{:016x}{:016x}",
            self.secret.hash_one((0, path)),
            self.secret.hash_one((1, path))
        );
        let mut kind = if is_kind(&part.media_type) {
            part.media_type.clone()
        } else {
            "multipart/mixed".to_owned()
        };
        for (name, value) in parameters(part) {
            kind = format!("{kind}; {name}=\"{value}\"");
        }
        field(
            out,
            "Content-Type",
            &format!("{kind}; boundary=\"{boundary}\""),
        );
        out.extend_from_slice(b"\r\n");
        for (index, inner) in part.parts.iter().enumerate() {
            out.extend_from_slice(format!("\r\n--{boundary}\r\n").as_bytes());
            let path = format!("{prefix}{}", index + 1);
            self.part(out, inner, &format!("{path}."), &path);
        }
        out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    }

    fn leaf(&self, out: &mut Vec<u8>, part: &Part, path: &str) {
        let mut has_type = false;
        for (name, value) in part.headers.iter() {
            let lower = name.to_ascii_lowercase();
            if FIELDS.contains(&lower.as_str()) {
                has_type |= lower == "content-type";
                field(out, name, value);
            }
        }
        if !has_type && is_kind(&part.media_type) {
            field(out, "Content-Type", &part.media_type);
        }
        if is_mail(part) {
            // Only its name depends on it. A message cannot be encoded.
            out.extend_from_slice(b"\r\n");
            if let Some(start) = self.contents.get(path) {
                out.extend_from_slice(start);
            } else if let Some(mail) = part.parts.first() {
                out.extend_from_slice(&mail.headers.to_message_header());
            }
            return;
        }
        field(out, "Content-Transfer-Encoding", "base64");
        out.extend_from_slice(b"\r\n");
        let content = match (&part.body, self.contents.get(path)) {
            (_, Some(content)) | (PartBody::Here(content), None) => content.as_slice(),
            (PartBody::Empty | PartBody::Apart(_), None) => &[],
        };
        for line in content.chunks(LINE) {
            out.extend_from_slice(STANDARD.encode(line).as_bytes());
            out.extend_from_slice(b"\r\n");
        }
    }
}

/// A field on one line.
fn field(out: &mut Vec<u8>, name: &str, value: &str) {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic() && b != b':') {
        return;
    }
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b": ");
    out.extend(value.bytes().map(|byte| match byte {
        b'\r' | b'\n' | 0 => b' ',
        byte => byte,
    }));
    out.extend_from_slice(b"\r\n");
}

/// Whether a media type can be written as it is.
fn is_kind(kind: &str) -> bool {
    let is_token = |text: &str| {
        !text.is_empty()
            && text
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?=".contains(&byte))
    };
    kind.split_once('/')
        .is_some_and(|(main, sub)| is_token(main) && is_token(sub))
}

/// What a container says of itself beside its boundary.
fn parameters(part: &Part) -> Vec<(&'static str, String)> {
    let Some(kind) = part.headers.get("content-type") else {
        return Vec::new();
    };
    let mut header = Vec::new();
    field(&mut header, "Content-Type", kind);
    header.extend_from_slice(b"\r\n");
    let Ok(mime) = Mime::read(header) else {
        return Vec::new();
    };
    let message = mime.message();
    PARAMETERS
        .into_iter()
        .filter_map(|name| {
            let value = message.parameter(name)?;
            Some((name, value.replace(['"', '\\', '\r', '\n'], "")))
        })
        .collect()
}
