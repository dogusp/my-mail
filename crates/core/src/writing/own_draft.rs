//! The message that an encrypted draft is at its server, which only its writer can open, and back.
//!
//! - **Nothing of it is readable there** but whom it is to in To and Cc and when it was written, as of any encrypted mail. Its subject, its
//!   text, its files and everybody in Bcc stand inside.
//! - **It is known by a mark** that stands outside and inside, and belongs to its `Message-ID` ([`mark_of`]). What has none is a draft of
//!   another program: opened here, the next version would take its place without what this program does not know of. It stays as it is.
//! - What counts is said inside: whatever stands around it can be written by anybody.
//! - What the message can't say to whoever writes on goes along as a [`Note`], inside. It has nothing of this computer: no numbers of
//!   files or accounts, and not which keys the user agreed to.
//! - Opened, it is never written down here readable either ([`keep`]).

use std::collections::HashMap;

use my_mail_compose::{MessageIdHeader, RecipientEntry, Sender};
use my_mail_mime::{
    Attached, FileContent, Mime, Outgoing, Protection as Around, Seed, SentTime, SmimeKind,
};
use my_mail_model::{AccountId, InternetId, Mailbox as Person, ServerId, Timestamp};
use my_mail_provider::{Client, DownloadError, loose_file, read_loose};
use my_mail_store::{
    BodyKind, DraftRow, DraftText, NewDraft, NewDraftCopy, NewDraftFile, ServerCopy,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::closing::{self, Closer, NotClosed};
use super::guard::Kept;
use super::open::{self, Extra, Found, Fresh, Known, Opening, Part, Stock};
use super::protecting::{kept_bytes, not_opened};
use super::record::{Fields, Thread, importance_number, mark as signature_mark};
use super::seal::{self, Bytes, NotSealed};
use super::server_draft::{Trouble, new_key};
use super::versions::files_in;
use super::view::FileFault;
use crate::mail::Mailbox;
use crate::protection::{NotProtected, Protects};

/// The header a draft of ours is known by.
const MARK: &str = "x-my-mail-draft";
/// The one with the [`Note`].
const NOTE: &str = "x-my-mail-note";

/// What belongs to a draft beside what the message says.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Note {
    /// What the user said of its encryption, without what is only so on one computer.
    kept: Kept,
    /// The files that are of an encrypted message, by their content.
    secret_files: Vec<String>,
    /// How many files go along. Without all of them it is not opened: the next version would take the place of the one that has them.
    files: Option<usize>,
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    bytes.iter().fold(String::new(), |mut all, byte| {
        // A text takes whatever is written to it.
        let _ = write!(all, "{byte:02x}");
        all
    })
}

fn sum(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The mark of the version with this `Message-ID`.
fn mark_of(id: &InternetId) -> [u8; 16] {
    let sum = sum(id.as_str().as_bytes());
    std::array::from_fn(|at| sum[at])
}

fn id_of(id: &MessageIdHeader) -> Option<InternetId> {
    InternetId::new(id.as_str())
}

async fn blocking<T: Send + 'static, E: Send + 'static>(
    stopped: E,
    work: impl FnOnce() -> Result<T, E> + Send + 'static,
) -> Result<T, E> {
    match tokio::task::spawn_blocking(work).await {
        Ok(done) => done,
        Err(error) => {
            tracing::error!(%error, "work on an encrypted draft failed");
            Err(stopped)
        }
    }
}

// ----- Making it -----

impl Note {
    /// For a draft whose files have these sums.
    fn of(kept: Kept, sums: &HashMap<i64, [u8; 32]>, files: usize) -> Self {
        let secret = kept.secret_files.iter().filter_map(|file| sums.get(file));
        Self {
            secret_files: secret.map(|sum| hex(sum)).collect(),
            files: Some(files),
            kept: Kept {
                secret_files: Vec::new(),
                agreed_keys: Vec::new(),
                ..kept
            },
        }
    }

    /// What was noted, for files with these sums and numbers.
    fn into_kept(self, files: impl Iterator<Item = (String, i64)>) -> Kept {
        let secret = files.filter(|(sum, _)| self.secret_files.contains(sum));
        Kept {
            secret_files: secret.map(|(_, file)| file).collect(),
            agreed_keys: Vec::new(),
            ..self.kept
        }
    }

    /// `None` when it can't be read.
    fn read(text: &str) -> Option<Self> {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;

        let text: String = text.split_whitespace().collect();
        serde_json::from_slice(&STANDARD.decode(text).ok()?).ok()
    }

    /// Of a draft that says nothing of it: it is encrypted because the user wanted that, and what it quotes may have been.
    fn unknown() -> Self {
        Self {
            kept: Kept {
                is_decided: true,
                is_secret: true,
                ..Kept::default()
            },
            secret_files: Vec::new(),
            files: None,
        }
    }
}

/// Makes the version of the encrypted draft `row` that goes to its server: whoever is no address is not in it, nor a file that
/// isn't among [`files_in`].
/// `None` when nothing of it was written down yet.
pub(super) async fn make(
    closer: &Closer,
    row: &DraftRow,
    text: DraftText,
    from: Sender,
) -> Result<Option<(InternetId, Bytes)>, NotSealed> {
    let text = closing::text(Some(&closer.protects), text).await;
    let Some(text) = text.map_err(|error| not_opened(error, None))? else {
        return Ok(None);
    };
    let mut contents = HashMap::new();
    let mut sums = HashMap::new();
    let files = files_in(row);
    for file in row.files.iter().filter(|file| files.contains(&file.id)) {
        let bytes = closer.read(file).await;
        let bytes = bytes.map_err(|error| not_opened(error, Some(file.id)))?;
        sums.insert(file.id, sum(&bytes));
        contents.insert(file.id, bytes);
    }
    let kept = Fields::read(&row.fields).protection;
    let row = row.clone();
    let (message, internet_id, count) = blocking(NotSealed::Stopped, move || {
        let mut draft = seal::read(&row, &text, from)?;
        draft
            .attachments
            .retain(|file| contents.contains_key(&file.id.0));
        seal::only_what_goes(&mut draft);
        let text = seal::body_of(&draft)?;
        let now = Timestamp::now();
        let time = SentTime::new(now, open::offset_minutes(now));
        let seed = Seed::random().map_err(seal::refused)?;
        let made = Outgoing::from_draft(&draft, text, time, seed, |file| {
            // Only files that were read are left.
            Attached::File(FileContent::Bytes(
                contents.remove(&file.id.0).unwrap_or_default(),
            ))
        });
        let message = made.map_err(seal::refused)?;
        let id = message.message_id().map_err(|_| NotSealed::Sender)?;
        let id = id_of(&id).ok_or(NotSealed::Sender)?;
        Ok((message, id, draft.attachments.len()))
    })
    .await?;
    let note = Note::of(kept, &sums, count);
    let note = serde_json::to_vec(&note).map_err(|error| NotSealed::Disk(error.into()))?;
    let account = closer.account.clone();
    let made = closer
        .protects
        .draft(account, message, mark_of(&internet_id), note);
    let bytes = kept_bytes(&closer.store, made.await?).await?;
    Ok(Some((internet_id, bytes)))
}

// ----- Reading it -----

/// An encrypted message, as it lies at a server.
pub(super) struct Closed {
    around: Mime,
    /// The mark that stands outside.
    mark: Option<String>,
    internet_id: Option<InternetId>,
    /// What is encrypted.
    data: Vec<u8>,
}

/// What is in a draft of ours.
pub(super) struct Inside {
    mime: Mime,
    note: Note,
    internet_id: InternetId,
}

impl Closed {
    /// `None` for a message that isn't encrypted as a whole. Blocks.
    fn read(bytes: Vec<u8>) -> Option<Self> {
        let around = Mime::read(bytes)
            .inspect_err(|error| tracing::debug!(%error, "a draft can't be read"))
            .ok()?;
        let message = around.message();
        let data = match message.protection()? {
            Around::PgpEncrypted { data }
            | Around::Smime {
                kind: SmimeKind::Enveloped | SmimeKind::AuthEnveloped,
                data,
            } => data.decode(),
            Around::Signed { .. } | Around::Smime { .. } => return None,
        };
        let mark = message.header(MARK).map(|mark| mark.trim().to_owned());
        let internet_id = message.message_id().as_ref().and_then(id_of);
        Some(Self {
            mark,
            internet_id,
            data,
            around,
        })
    }

    pub(super) const fn internet_id(&self) -> Option<&InternetId> {
        self.internet_id.as_ref()
    }

    /// Opens it if it is a draft of ours. `may_lack_mark`: the server may have left out a header it does not know, so what stands inside
    /// says alone whose it is; elsewhere nothing without the mark is opened.
    pub(super) async fn open(
        self,
        protects: Option<&dyn Protects>,
        may_lack_mark: bool,
    ) -> Result<Inside, Trouble> {
        let Self {
            around, mark, data, ..
        } = self;
        if mark.is_none() && !may_lack_mark {
            return Err(Trouble::Encrypted);
        }
        let opened = match protects {
            Some(protects) => protects.open(data).await,
            None => Err(NotProtected::NotHere),
        };
        let opened = opened.map_err(|error| match error {
            // For none of our keys, and nothing says that it is ours.
            NotProtected::Unreadable | NotProtected::NotHere if mark.is_none() => {
                Trouble::Encrypted
            }
            error => Trouble::Closed(error),
        })?;
        blocking(open::stopped(), move || {
            let mime = around.read_inside(opened);
            let mime = mime.map_err(|_| Trouble::Encrypted)?;
            let message = mime.message();
            let internet_id = message.message_id().as_ref().and_then(id_of);
            let internet_id = internet_id.ok_or(Trouble::Encrypted)?;
            let own = hex(&mark_of(&internet_id));
            let is_ours = message.header(MARK).is_some_and(|its| its.trim() == own)
                && mark.is_none_or(|mark| mark == own);
            if !is_ours {
                return Err(Trouble::Encrypted);
            }
            let note = message.header(NOTE).as_deref().and_then(Note::read);
            Ok(Inside {
                note: note.unwrap_or_else(Note::unknown),
                internet_id,
                mime,
            })
        })
        .await
    }
}

/// The sum of what is encrypted in a message, however a server wrote it down again. `None` when nothing is. Blocks.
fn payload(bytes: Vec<u8>) -> Option<[u8; 32]> {
    let mut data = Closed::read(bytes)?.data;
    data.retain(|byte| !byte.is_ascii_whitespace());
    Some(sum(&data))
}

/// The same, as text.
pub(super) async fn payload_of(bytes: Vec<u8>) -> Result<Option<String>, Trouble> {
    blocking(open::stopped(), move || {
        Ok(payload(bytes).map(|sum| hex(&sum)))
    })
    .await
}

/// A whole message of its server.
pub(super) async fn source<M: Mailbox>(
    client: &Client<M>,
    id: &ServerId,
) -> Result<Vec<u8>, Trouble> {
    let mut bytes = Vec::new();
    let limit = my_mail_seal::MESSAGE as u64;
    let read = client.source(id, &mut bytes, limit).await;
    read.map_err(|error| match error {
        DownloadError::Provider(error) => match Trouble::from(error) {
            Trouble::Provider(error) => Trouble::Server(error),
            trouble => trouble,
        },
        DownloadError::TooLarge { .. } => Trouble::File(FileFault::TooLarge),
        DownloadError::Write(_) => Trouble::File(FileFault::DiskFull),
    })?;
    Ok(bytes)
}

/// Reads an encrypted draft from its server. `Trouble::Encrypted`: it is none.
pub(super) async fn fetch<M: Mailbox>(
    client: &Client<M>,
    id: &ServerId,
) -> Result<Closed, Trouble> {
    read(source(client, id).await?).await
}

/// The same of a message that is here.
pub(super) async fn read(bytes: Vec<u8>) -> Result<Closed, Trouble> {
    blocking(open::stopped(), move || {
        Closed::read(bytes).ok_or(Trouble::Encrypted)
    })
    .await
}

// ----- Opening it for writing -----

/// Where it was found.
pub(super) struct Place {
    pub(super) id: ServerId,
    /// Whether it is in Drafts, so that the next version takes its place. Otherwise it is opened as a copy.
    pub(super) is_there: bool,
    pub(super) is_deleted: bool,
    pub(super) size: u64,
    /// [`NewDraftCopy::remote`].
    pub(super) remote: Option<String>,
}

/// What a draft says, before its text is read.
struct Said {
    fields: Fields,
    html: String,
    parts: Vec<Part>,
}

fn list(people: &[Person]) -> Vec<String> {
    let entries = people.iter().map(RecipientEntry::from);
    entries.map(|entry| entry.to_string()).collect()
}

/// Reads what is inside. Blocks.
fn said(mime: &Mime) -> Result<Said, Trouble> {
    let (body, files) = read_loose(mime);
    if !body.is_whole {
        return Err(Trouble::Unreadable);
    }
    let html = match body.kind {
        BodyKind::Html => body.content,
        BodyKind::Text => open::html_of_text(&body.content),
    };
    let message = mime.message();
    let names = body.names.unwrap_or_default();
    let fields = Fields {
        subject: message.subject().as_str().to_owned(),
        to: list(&message.to().mailboxes),
        cc: list(&message.cc().mailboxes),
        bcc: list(&message.bcc().mailboxes),
        importance: importance_number(message.importance()),
        thread: Thread::named(&names.in_reply_to, &names.references),
        ..Fields::default()
    };
    let mut parts = Vec::new();
    for file in files {
        // A draft without one of its files would take the place of the one with it.
        let bytes = loose_file(mime, &file.server_id).ok_or(Trouble::Unreadable)?;
        parts.push(Part {
            id: file.server_id,
            name: file.file_name,
            media_type: file.media_type,
            size: bytes.len() as u64,
            content_id: file.content_id,
            bytes: Some(bytes),
        });
    }
    Ok(Said {
        fields,
        html,
        parts,
    })
}

fn not_kept(error: NotClosed) -> Trouble {
    match error {
        NotClosed::Keys(error) => Trouble::Closed(error),
        NotClosed::Store(error) => Trouble::Store(error),
        NotClosed::File(trouble) => trouble,
        NotClosed::Damaged | NotClosed::Stopped => Trouble::Unreadable,
    }
}

/// Opens a draft of ours for writing on. It is kept here encrypted; of one that is only a copy nothing is written down before the user
/// changes it.
pub(super) async fn keep(
    here_is: Stock,
    account_name: String,
    inside: Inside,
    place: Place,
    from: Sender,
    known: Known,
) -> Result<Option<Found>, Trouble> {
    let protects = here_is.protects.clone().ok_or(NotProtected::NotHere);
    let closer = Closer {
        store: here_is.store.clone(),
        protects: protects.map_err(Trouble::Closed)?,
        account: account_name,
    };
    let Inside {
        mime,
        note,
        internet_id,
    } = inside;
    let said = blocking(open::stopped(), move || said(&mime)).await?;
    let Said {
        fields,
        html,
        parts,
    } = said;
    let (read, parts) = open::read_text(&fields, &html, from.clone(), known.clone(), parts).await?;
    let is_whole = note.files.is_none_or(|count| count == parts.len());
    if !is_whole || read.is_cut || !read.embedded.is_empty() {
        // Nothing we make is so.
        return Err(Trouble::Unreadable);
    }
    let fields = Fields {
        signature: signature_mark(&read.draft.signature),
        ..fields
    };
    if !place.is_there {
        return Ok(Some(copy(
            read.draft,
            fields,
            note,
            parts,
            place.is_deleted,
        )));
    }
    let account = from.account;
    let id = add(
        &closer,
        account,
        &html,
        fields,
        (note, internet_id),
        parts,
        place,
    )
    .await?;
    let sender = |its: AccountId| (its == account).then_some(from);
    let opening = open::stored(here_is, id, sender, known).await?;
    Ok(opening.map(|opening| Found::Ready(Box::new(opening))))
}

/// Writes down a draft that was opened from Drafts, closed for the key its account uses now.
async fn add(
    closer: &Closer,
    account: AccountId,
    html: &str,
    mut fields: Fields,
    (note, internet_id): (Note, InternetId),
    parts: Vec<Part>,
    place: Place,
) -> Result<my_mail_model::DraftId, Trouble> {
    let mut files = Vec::new();
    let mut sums = Vec::new();
    for part in parts {
        let bytes = part.bytes.unwrap_or_default();
        sums.push(hex(&sum(&bytes)));
        let (copy, key) = closer.close(bytes).await.map_err(not_kept)?;
        files.push(NewDraftFile {
            name: part.name,
            media_type: part.media_type,
            size: part.size,
            content_id: part.content_id,
            copy: Some(copy),
            sealed_for: Some(key),
            server_id: None,
            origin: None,
            hidden: None,
        });
    }
    let text = html.as_bytes().to_vec();
    let sealed = closer.protects.close(closer.account.clone(), text).await;
    let sealed = sealed.map_err(Trouble::Closed)?;
    let new = NewDraft {
        account,
        key: new_key(),
        // They are written once its files have their numbers.
        fields: String::new(),
        body: String::new(),
        server: Some(ServerCopy {
            id: place.id,
            seen_at: None,
            seen: None,
        }),
    };
    let version = NewDraftCopy {
        internet_id,
        size: place.size,
        // These two are filled in with its files.
        revision: 1,
        files: Vec::new(),
        is_readable: false,
        remote: place.remote,
    };
    let written = move |numbers: &[i64]| {
        let files = sums.into_iter().zip(numbers.iter().copied());
        fields.protection = note.into_kept(files);
        fields.write()
    };
    let text = (sealed.bytes, sealed.key);
    let added = closer
        .store
        .add_opened_sealed_draft(new, text, files, version, written);
    Ok(added.await?)
}

/// One that lies somewhere else than in Drafts, in memory alone.
fn copy(
    mut draft: my_mail_compose::Draft,
    mut fields: Fields,
    note: Note,
    parts: Vec<Part>,
    is_deleted: bool,
) -> Found {
    let mut fresh = Vec::new();
    let mut sums = Vec::new();
    for (part, number) in parts.into_iter().zip(1_i64..) {
        let bytes = part.bytes.unwrap_or_default();
        sums.push((hex(&sum(&bytes)), -number));
        fresh.push(Fresh {
            id: -number,
            name: part.name,
            media_type: part.media_type,
            size: part.size,
            content_id: part.content_id,
            origin: None,
            bytes: Some(bytes),
            stored: None,
            is_sealed: false,
            sha256: None,
            hidden: None,
        });
    }
    fields.protection = note.into_kept(sums.into_iter());
    draft.attachments = fresh.iter().map(Fresh::attachment).collect();
    Found::Ready(Box::new(Opening {
        draft,
        extra: Extra::of(&fields),
        fresh,
        row: None,
        is_copy: true,
        is_deleted,
        is_secret: true,
    }))
}

#[cfg(test)]
mod tests;
