//! What a message says of itself, put together from the server's description of its parts, for the one reader of `crates/mime`.
//!
//! Which parts are the text, which stand in it and which are files is decided in one place for every message: a mail opened
//! from a file and one at a server are read alike. A server says only what the parts are, and gives each on its own. So a
//! message is written here that has its parts under the same numbers, with the contents that were fetched and with nothing in
//! the others.

use std::collections::HashMap;
use std::hash::{BuildHasher as _, RandomState};

use my_mail_imap::{Parameter, Part, PartKind, Structure};

use super::map;

/// What was fetched of a message, by the numbers of its parts. Of an attached mail it is the header.
pub(super) type Contents = HashMap<String, Vec<u8>>;

/// The message with these contents. `header` is its own, as the server gave it.
pub(super) fn write(header: &[u8], structure: &Structure, contents: &Contents) -> Vec<u8> {
    let mut out = without_content_fields(header);
    // Nobody who writes a text can know it, so no text ends a part early.
    let secret = RandomState::new();
    let line = |index: usize| {
        let (one, other) = (secret.hash_one((0, index)), secret.hash_one((1, index)));
        format!("{one:016x}{other:016x}")
    };
    // The containers that are open, each with its depth and its boundary.
    let mut open: Vec<(usize, String)> = Vec::new();
    for (index, part) in map::own_parts(structure).enumerate() {
        close(&mut out, &mut open, part.depth);
        if let Some((_, boundary)) = open.last() {
            out.extend_from_slice(format!("\r\n--{boundary}\r\n").as_bytes());
        }
        let boundary = (part.kind == PartKind::Multipart).then(|| line(index));
        fields(&mut out, part, boundary.as_deref());
        out.extend_from_slice(b"\r\n");
        if let Some(boundary) = boundary {
            open.push((part.depth, boundary));
        } else {
            let content = part
                .path
                .as_ref()
                .and_then(|path| contents.get(path.as_str()));
            out.extend_from_slice(content.map_or(&[], Vec::as_slice));
        }
    }
    close(&mut out, &mut open, 0);
    out
}

/// Ends the containers that a part at this depth is not in.
fn close(out: &mut Vec<u8>, open: &mut Vec<(usize, String)>, depth: usize) {
    while let Some((_, boundary)) = open.pop_if(|(own, _)| *own >= depth) {
        out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    }
}

/// The header without what it says of the content, which the structure says too, and without the empty line at its end.
fn without_content_fields(header: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(header.len());
    let mut is_kept = true;
    for line in header.split_inclusive(|byte| *byte == b'\n') {
        if line.trim_ascii().is_empty() {
            break;
        }
        if !line.starts_with(b" ") && !line.starts_with(b"\t") {
            is_kept = !line
                .get(..8)
                .is_some_and(|start| start.eq_ignore_ascii_case(b"content-"));
        }
        if is_kept {
            out.extend_from_slice(line.trim_ascii_end());
            out.extend_from_slice(b"\r\n");
        }
    }
    if out.is_empty() {
        // A message begins with a header; this field says nothing about it.
        out.extend_from_slice(b"MIME-Version: 1.0\r\n");
    }
    out
}

fn is_token(text: &[u8]) -> bool {
    !text.is_empty()
        && text
            .iter()
            .all(|byte| byte.is_ascii_graphic() && !b"()<>@,;:\\\"/[]?=".contains(byte))
}

/// A value on one line.
fn quoted(out: &mut Vec<u8>, value: &[u8]) {
    out.push(b'"');
    for byte in value {
        match byte {
            b'\r' | b'\n' | 0 => out.push(b' '),
            b'"' | b'\\' => out.extend_from_slice(&[b'\\', *byte]),
            _ => out.push(*byte),
        }
    }
    out.push(b'"');
}

fn parameters(out: &mut Vec<u8>, list: &[Parameter], without: Option<&str>) {
    for one in list {
        // A name with a star says that its value is encoded, which quotes would hide.
        if !is_token(one.name.as_bytes()) || Some(one.name.as_str()) == without {
            continue;
        }
        out.extend_from_slice(format!("; {}=", one.name).as_bytes());
        if is_token(&one.value) {
            out.extend_from_slice(&one.value);
        } else {
            quoted(out, &one.value);
        }
    }
}

/// The header fields of a part.
fn fields(out: &mut Vec<u8>, part: &Part, boundary: Option<&str>) {
    let (media, subtype) = if is_token(part.media.as_bytes()) && is_token(part.subtype.as_bytes()) {
        (part.media.as_str(), part.subtype.as_str())
    } else {
        ("application", "octet-stream")
    };
    out.extend_from_slice(format!("Content-Type: {media}/{subtype}").as_bytes());
    parameters(out, &part.parameters, boundary.map(|_| "boundary"));
    if let Some(boundary) = boundary {
        out.extend_from_slice(format!("; boundary=\"{boundary}\"").as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    if is_token(part.encoding.as_bytes()) && part.kind == PartKind::Leaf {
        let line = format!("Content-Transfer-Encoding: {}\r\n", part.encoding);
        out.extend_from_slice(line.as_bytes());
    }
    if let Some(disposition) = &part.disposition {
        let word = if is_token(disposition.as_bytes()) {
            disposition.as_str()
        } else {
            "attachment"
        };
        out.extend_from_slice(format!("Content-Disposition: {word}").as_bytes());
        parameters(out, &part.disposition_parameters, None);
        out.extend_from_slice(b"\r\n");
    }
    if let Some(id) = &part.id {
        out.extend_from_slice(b"Content-ID: ");
        out.extend(
            id.iter()
                .map(|byte| if byte.is_ascii_control() { b' ' } else { *byte }),
        );
        out.extend_from_slice(b"\r\n");
    }
}
