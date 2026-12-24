//! The first words of messages, as the list shows them: the server's own where it makes them, and otherwise from the
//! beginning of the part with the text.

use std::collections::HashMap;

use my_mail_imap::{
    Connection, FolderRef, ImapError, MessageRecord, Part, PartPath, Preview as Raw, Uid,
};
use my_mail_mime::{TransferEncoding, decode_text};
use my_mail_model::Preview;
use my_mail_sanitize::{Limits, plain_text};

use super::map;

/// The part to take the words from: plain text if there is some, and no file.
fn text_part(record: &MessageRecord) -> Option<&Part> {
    let structure = record.structure.as_ref().ok()?;
    let texts: Vec<&Part> = map::own_parts(structure)
        .filter(|part| {
            part.media == "text"
                && part.path.is_some()
                && part.disposition.as_deref() != Some("attachment")
                && !map::has_name(part)
        })
        .collect();
    ["plain", "html"]
        .iter()
        .find_map(|subtype| texts.iter().find(|part| part.subtype == *subtype).copied())
}

fn read(raw: Raw, part: &Part) -> Preview {
    match raw {
        Raw::Text(text) => Preview::new(&text),
        Raw::Raw(bytes) => Preview::new(&words(&bytes, part)),
    }
}

/// The words in the beginning of a part.
fn words(bytes: &[u8], part: &Part) -> String {
    let is_html = part.subtype == "html";
    let charset = part
        .parameters
        .iter()
        .find(|one| one.name == "charset")
        .map(|one| String::from_utf8_lossy(&one.value).into_owned());
    // It ends in the middle, which each of these takes as it is.
    let decoded = TransferEncoding::of_label(&part.encoding).decode(bytes);
    let text = decode_text(&decoded, charset.as_deref(), is_html).text;
    if is_html {
        plain_text(&text, &Limits::default())
    } else {
        text.trim_end_matches('\u{FFFD}').to_owned()
    }
}

/// The first words of these messages, at most 500. One without a text has none.
///
/// A server that refuses this does not keep the messages out: they are shown without.
pub(super) async fn of(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    records: &[MessageRecord],
) -> Result<HashMap<Uid, Preview>, ImapError> {
    let parts: HashMap<Uid, &Part> = records
        .iter()
        .filter(|record| !record.flags.deleted)
        .filter_map(|record| Some((record.uid, text_part(record)?)))
        .collect();
    let mut wanted: Vec<(Uid, PartPath)> = parts
        .iter()
        .filter_map(|(uid, part)| Some((*uid, part.path.clone()?)))
        .collect();
    if wanted.is_empty() {
        return Ok(HashMap::new());
    }
    wanted.sort_by_key(|(uid, _)| *uid);
    let found = match connection.previews(folder, &wanted).await {
        Err(error @ (ImapError::Refused(_) | ImapError::Unavailable(_))) => {
            tracing::debug!(%error, "the first words of some messages could not be read");
            return Ok(HashMap::new());
        }
        other => other?,
    };
    let owned: Vec<(Uid, Raw, Part)> = found
        .into_iter()
        .filter_map(|(uid, raw)| Some((uid, raw, (*parts.get(&uid)?).clone())))
        .collect();
    // Reading hundreds of beginnings of HTML takes a while.
    tokio::task::spawn_blocking(move || {
        owned
            .into_iter()
            .map(|(uid, raw, part)| (uid, read(raw, &part)))
            .collect()
    })
    .await
    .map_err(|_| ImapError::Interrupted)
}

/// The texts of these messages, at most 500, each up to `most` bytes of it. One whose text the server does not give is left
/// out.
pub(super) async fn texts(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    records: &[&MessageRecord],
    most: usize,
) -> Result<HashMap<Uid, String>, ImapError> {
    let parts: HashMap<Uid, Part> = records
        .iter()
        .filter_map(|record| Some((record.uid, text_part(record)?.clone())))
        .collect();
    let mut wanted: Vec<(Uid, PartPath)> = parts
        .iter()
        .filter_map(|(uid, part)| Some((*uid, part.path.clone()?)))
        .collect();
    if wanted.is_empty() {
        return Ok(HashMap::new());
    }
    wanted.sort_by_key(|(uid, _)| *uid);
    let found = match connection.beginnings(folder, &wanted, most).await {
        Err(error @ (ImapError::Refused(_) | ImapError::Unavailable(_))) => {
            tracing::debug!(%error, "the texts of some messages could not be read");
            return Ok(HashMap::new());
        }
        other => other?,
    };
    tokio::task::spawn_blocking(move || {
        found
            .into_iter()
            .filter_map(|(uid, bytes)| Some((uid, words(&bytes, parts.get(&uid)?))))
            .collect()
    })
    .await
    .map_err(|_| ImapError::Interrupted)
}
