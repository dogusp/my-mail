//! From what an IMAP server says to what my-mail keeps, with a defined answer for everything that is missing or odd.
//!
//! | Missing or odd | What is kept |
//! |---|---|
//! | no date of arrival | the date the sender wrote, else the Unix epoch: the message is shown at the end of the list, never lost |
//! | headers nobody can read | a message without sender and subject |
//! | parts nobody can read | whether there are files is told by the type in the header |
//! | an unusable `Message-ID` | none |
//! | a keyword that is a program's own mark | not shown |

use std::hash::{BuildHasher as _, Hash as _, Hasher as _};

use my_mail_imap::{Flags, Keyword, MessageRecord, Part, PartKind, Structure, Uid, UidValidity};
use my_mail_mime::{MessageView, Mime};
use my_mail_model::{
    CategoryName, Classification, FlagStatus, Importance, InternetId, MeetingMessage, MessagePatch,
    Preview, References, RemoteMessage, ServerId, Subject, Timestamp,
};

use super::ids::message_id;
use crate::sync::{Placed, Whereabouts};

/// The date of a message nobody gives one for.
const NO_DATE: Timestamp = Timestamp::from_unix_millis(0);

/// The categories a message's keywords stand for, each once.
pub(super) fn categories(keywords: &[Keyword]) -> Vec<CategoryName> {
    let mut names: Vec<CategoryName> = Vec::new();
    for keyword in keywords {
        if let Some(name) = keyword.name().and_then(|name| CategoryName::new(&name))
            && !names.iter().any(|known| known.key() == name.key())
        {
            names.push(name);
        }
    }
    names
}

const fn flag(flags: &Flags) -> FlagStatus {
    if flags.flagged {
        FlagStatus::Flagged
    } else {
        FlagStatus::NotFlagged
    }
}

/// What a message's flags say, and nothing else.
pub(super) fn flags_patch(flags: &Flags) -> MessagePatch {
    MessagePatch {
        read: Some(flags.seen),
        draft: Some(flags.draft),
        flag: Some(flag(flags)),
        flag_dates: Some(None),
        categories: Some(categories(&flags.keywords)),
        ..MessagePatch::default()
    }
}

/// A number that is another one, but for a chance nobody meets, when anything of the flags my-mail shows is different.
pub(super) fn flags_digest(state: &std::hash::RandomState, flags: &Flags) -> u64 {
    let mut hasher = state.build_hasher();
    (flags.seen, flags.flagged, flags.draft, flags.deleted).hash(&mut hasher);
    let mut words: Vec<String> = flags
        .keywords
        .iter()
        .map(|word| word.as_str().to_ascii_lowercase())
        .collect();
    words.sort_unstable();
    words.hash(&mut hasher);
    hasher.finish()
}

/// The parts of the message itself, without those of messages attached to it.
pub(super) fn own_parts(structure: &Structure) -> impl Iterator<Item = &Part> {
    let mut inside: Option<usize> = None;
    structure.parts().iter().filter(move |part| {
        if inside.is_some_and(|depth| part.depth > depth) {
            return false;
        }
        inside = (part.kind == PartKind::Message).then_some(part.depth);
        true
    })
}

pub(super) fn parameter<'a>(list: &'a [my_mail_imap::Parameter], name: &str) -> Option<&'a [u8]> {
    list.iter()
        .find(|one| one.name == name || one.name.starts_with(&format!("{name}*")))
        .map(|one| one.value.as_slice())
}

pub(super) fn has_name(part: &Part) -> bool {
    parameter(&part.disposition_parameters, "filename").is_some()
        || parameter(&part.parameters, "name").is_some()
}

/// Whether the part is a file the list shows a clip for, and not a picture inside the text or a signature.
fn is_file(part: &Part) -> bool {
    let is = |media: &str, subtypes: &[&str]| {
        part.media == media && subtypes.contains(&part.subtype.as_str())
    };
    if part.kind == PartKind::Multipart
        || is("text", &["calendar"])
        || is(
            "application",
            &[
                "pgp-signature",
                "pgp-encrypted",
                "pgp-keys",
                "pkcs7-signature",
                "x-pkcs7-signature",
                "ics",
            ],
        )
    {
        return false;
    }
    if part.kind == PartKind::Message || part.disposition.as_deref() == Some("attachment") {
        return true;
    }
    // A picture the text shows has an id to be called by.
    (has_name(part) && part.id.is_none()) || !matches!(part.media.as_str(), "text" | "image")
}

fn has_files(record: &MessageRecord, view: Option<&MessageView<'_>>) -> bool {
    match &record.structure {
        Ok(structure) => own_parts(structure).any(is_file),
        Err(_) => view
            .and_then(|view| view.header("content-type"))
            .is_some_and(|kind| kind.to_ascii_lowercase().starts_with("multipart/mixed")),
    }
}

fn meeting(record: &MessageRecord) -> Option<MeetingMessage> {
    let structure = record.structure.as_ref().ok()?;
    let calendar =
        own_parts(structure).find(|part| part.media == "text" && part.subtype == "calendar")?;
    let method = parameter(&calendar.parameters, "method")?.to_ascii_lowercase();
    match method.as_slice() {
        b"request" => Some(MeetingMessage::Request),
        b"reply" => Some(MeetingMessage::Response),
        // A calendar somebody sends along is a file, and nothing to answer.
        b"publish" => None,
        _ => Some(MeetingMessage::Notice),
    }
}

/// A message as a list needs it. `preview` is empty for one whose first words come later.
pub(super) fn placed(
    folder: &ServerId,
    validity: UidValidity,
    record: &MessageRecord,
    preview: Option<&Preview>,
) -> Placed {
    let mime = Mime::read(record.header.0.clone()).ok();
    let view = mime.as_ref().map(Mime::message);
    let view = view.as_ref();
    let written_at = view.and_then(MessageView::date);
    let ids = |header: &str| {
        view.into_iter()
            .flat_map(|view| view.headers(header).collect::<Vec<_>>())
            .collect::<Vec<_>>()
            .join(" ")
    };
    Placed {
        message: RemoteMessage {
            server_id: message_id(folder, validity, record.uid),
            conversation: record
                .thread_id
                .as_ref()
                .and_then(|id| id.as_str().parse().ok()),
            from: view.and_then(MessageView::from),
            sender: view.and_then(MessageView::sender),
            to: view.map(|view| view.to().mailboxes).unwrap_or_default(),
            cc: view.map(|view| view.cc().mailboxes).unwrap_or_default(),
            subject: view.map_or_else(|| Subject::new(""), MessageView::subject),
            preview: preview.cloned().unwrap_or_default(),
            received_at: record.received.or(written_at).unwrap_or(NO_DATE),
            sent_at: written_at.filter(|_| !record.flags.draft),
            read: record.flags.seen,
            draft: record.flags.draft,
            flag: flag(&record.flags),
            flag_dates: None,
            categories: categories(&record.flags.keywords),
            importance: view.map_or(Importance::Normal, MessageView::importance),
            has_attachments: has_files(record, view),
            meeting: meeting(record),
            classification: Classification::Focused,
            size: record.size,
        },
        place: Some(Whereabouts::Folder(folder.clone())),
        internet_id: view
            .and_then(MessageView::message_id)
            .and_then(|id| InternetId::new(id.as_str())),
        // The one it answers is the last of the row, also when a program left it out there.
        references: References::new(&format!("{} {}", ids("references"), ids("in-reply-to"))),
    }
}

/// A message of which only the first words are new.
pub(super) fn preview_patch(preview: &Preview) -> MessagePatch {
    MessagePatch {
        preview: Some(preview.clone()),
        ..MessagePatch::default()
    }
}

/// The ids of these messages.
pub(super) fn ids<'a>(
    folder: &'a ServerId,
    validity: UidValidity,
    uids: impl Iterator<Item = Uid> + 'a,
) -> impl Iterator<Item = ServerId> + 'a {
    uids.map(move |uid| message_id(folder, validity, uid))
}
