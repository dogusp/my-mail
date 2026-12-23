//! The parsers of untrusted input, reachable from the fuzz targets (`fuzz/`) and nothing else. Built
//! only with the `fuzzing` feature; not part of the crate's API.
//!
//! Each function runs a parser on whatever the fuzzer made and checks what its result promises.

#![allow(
    clippy::missing_panics_doc,
    clippy::panic,
    clippy::unwrap_used,
    reason = "a fuzz target reports a broken promise by panicking"
)]

use crate::command::Command;
use crate::lexer::{Cursor, Frame, Framer, Malformed, Piece};
use crate::mutf7::{self, MailboxName};
use crate::response;
use crate::session::{Event, Session};
use crate::structure::{self, PartKind};

/// Any bytes as the answers of a server.
pub fn response(input: &[u8]) {
    let mut framer = Framer::default();
    let mut at = 0;
    while at < input.len() {
        let Ok((used, frame)) = framer.take(&input[at..]) else {
            return;
        };
        assert!(used > 0, "no progress");
        at += used;
        if let Some(Frame::Answer(pieces)) = frame {
            let _ = response::parse(&pieces, false);
            let _ = response::parse(&pieces, true);
        }
    }
}

fn events(input: &[u8], cuts: &[u8]) -> (Vec<Event>, Option<Malformed>) {
    let mut session = Session::new();
    let mut found = Vec::new();
    let mut rest = input;
    let mut cuts = cuts.iter().cycle();
    while !rest.is_empty() {
        let step = cuts.next().map_or(rest.len(), |cut| usize::from(*cut) + 1);
        let (mut portion, after) = rest.split_at(step.min(rest.len()));
        rest = after;
        while !portion.is_empty() {
            match session.take(portion) {
                Err(error) => return (found, Some(error)),
                Ok((used, event)) => {
                    portion = &portion[used..];
                    if let Some(event) = event {
                        if matches!(event, Event::Greeting(_) | Event::Done(_)) {
                            session.start(Command::new("NOOP", false));
                            while session.outgoing().is_some() {}
                        }
                        found.push(event);
                    }
                }
            }
        }
    }
    (found, None)
}

/// A conversation, whole and cut into portions: both have to say the same.
pub fn session(cuts: &[u8], input: &[u8]) {
    assert_eq!(events(input, cuts), events(input, &[]));
}

/// Any text as the structure of a mail.
pub fn body_structure(input: &[u8]) {
    let pieces = [Piece::Line(input.to_vec())];
    let mut cursor = Cursor::new(&pieces);
    let Ok(structure) = structure::parse(&mut cursor) else {
        return;
    };
    let parts = structure.parts();
    assert!(!parts.is_empty() && parts.len() <= 10_000);
    let mut paths = std::collections::HashSet::new();
    for part in parts {
        assert!(part.depth < 64);
        assert!(part.path.is_some() || part.kind == PartKind::Multipart);
        if let Some(path) = &part.path {
            assert!(paths.insert(path.as_str()), "a number given twice");
            assert!(structure::PartPath::new(path.as_str()).is_some());
        }
    }
}

/// Any bytes as modified UTF-7.
pub fn mutf7(input: &[u8]) {
    if let Some(text) = mutf7::decode(input) {
        assert_eq!(mutf7::decode(mutf7::encode(&text).as_bytes()), Some(text));
    }
}

/// Any bytes as the name of a folder.
pub fn list_name(input: &[u8], utf8: bool) {
    let Some(name) = MailboxName::from_wire(input, utf8) else {
        return;
    };
    if !name.is_inbox() {
        assert_eq!(name.to_wire(utf8), input);
    }
    assert_eq!(
        MailboxName::from_address(&name.address()).as_ref(),
        Ok(&name)
    );
    for delimiter in [None, Some('/'), Some('.')] {
        let (parent, _) = name.split_leaf(delimiter);
        assert_ne!(parent.as_ref(), Some(&name));
    }
    assert!(Command::new("SELECT", utf8).folder(&name).is_ok());
}
