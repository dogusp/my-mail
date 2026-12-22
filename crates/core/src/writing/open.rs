//! Opening a mail to write: an answer to a message, a draft of the server's, a draft of this
//! computer.
//!
//! What comes out is a draft in memory. An answer is in the store only once the user changed something in
//! it, so its files are [`Fresh`]: described, numbered below zero, and written down with it.

use my_mail_compose::{
    AnswerKind, Attachment, AttachmentId, Draft, DraftSignature, EmbeddedPicture, Fragment,
    Original, OriginalBody, OwnAddresses, PictureSource, Quote, Recipient, Sender, SentAt,
    SignatureId,
};
use my_mail_graph::{BodyContent, GraphClient, GraphError, MessageBody, MessageRecord};
use my_mail_model::{
    AccountId, ClaimedAddress, DisplayName, Mailbox as Person, SafeFileName, ServerId, Timestamp,
};
use my_mail_store::{
    BodyKind, DraftFile, DraftRow, MessageToRead, NewDraft, NewDraftFile, Origin, ServerCopy,
    Store, StoreError,
};

use super::courier::{Trouble, is_changed, new_key};
use super::record::{
    Answered, Fields, Revived, graph_id, importance_number, revive, revive_text, seen, written,
};
use crate::mail::Mailbox;

/// A file of a draft that is not in the store yet.
#[derive(Debug, Clone)]
pub(super) struct Fresh {
    /// Below zero.
    pub(super) id: i64,
    pub(super) name: SafeFileName,
    pub(super) media_type: String,
    pub(super) size: u64,
    pub(super) content_id: Option<String>,
    pub(super) origin: Option<Origin>,
    /// Its content, for a picture that stood in the text itself.
    pub(super) bytes: Option<Vec<u8>>,
}

impl Fresh {
    pub(super) fn attachment(&self) -> Attachment {
        Attachment {
            id: AttachmentId(self.id),
            name: self.name.clone(),
            size: self.size,
            content_id: self.content_id.clone(),
        }
    }

    /// The file for the store. Blocks when it has content.
    pub(super) fn into_new(self, store: &Store) -> Result<NewDraftFile, my_mail_store::CopyError> {
        let copy = self
            .bytes
            .as_ref()
            .map(|bytes| store.copy_for_draft(&mut bytes.as_slice(), u64::MAX, &|| true))
            .transpose()?;
        Ok(NewDraftFile {
            name: self.name,
            media_type: self.media_type,
            size: self.size,
            content_id: self.content_id,
            copy,
            server_id: None,
            origin: self.origin,
        })
    }
}

/// A mail that is open.
pub(super) struct Opening {
    pub(super) draft: Draft,
    /// What it answers, whom a plain reply goes to and whose text is quoted.
    pub(super) extra: Extra,
    /// Its files that are not in the store.
    pub(super) fresh: Vec<Fresh>,
    /// What is stored of it.
    pub(super) row: Option<DraftRow>,
    pub(super) is_copy: bool,
}

/// What a draft carries beside the compose crate's.
#[derive(Debug, Clone, Default)]
pub(super) struct Extra {
    pub(super) answers: Option<Answered>,
    pub(super) sender_only: Vec<String>,
    pub(super) quote_from: String,
    pub(super) quote_at: Option<Timestamp>,
}

impl Extra {
    pub(super) fn of(fields: &Fields) -> Self {
        Self {
            answers: fields.answers.clone(),
            sender_only: fields.sender_only.clone(),
            quote_from: fields.quote_from.clone(),
            quote_at: fields.quote_at.map(Timestamp::from_unix_millis),
        }
    }
}

/// The user's signatures with what they say.
pub(super) type Known = Vec<(SignatureId, Fragment)>;

/// Numbers the pictures that stood in a text and need to be files.
fn embedded(pictures: Vec<EmbeddedPicture>, fresh: &mut Vec<Fresh>) {
    for picture in pictures {
        let extension = picture.media_type.rsplit('/').next().unwrap_or("png");
        fresh.push(Fresh {
            id: next_id(fresh),
            name: SafeFileName::new(&format!("picture.{extension}")),
            size: picture.bytes.len() as u64,
            media_type: picture.media_type,
            content_id: Some(picture.content_id),
            origin: None,
            bytes: Some(picture.bytes),
        });
    }
}

fn next_id(fresh: &[Fresh]) -> i64 {
    fresh.iter().map(|file| file.id).min().unwrap_or(0).min(0) - 1
}

/// The minutes the user's clock was ahead of UTC at `time`.
fn offset_minutes(time: Timestamp) -> i32 {
    jiff::Timestamp::from_millisecond(time.unix_millis())
        .map(|time| jiff::tz::TimeZone::system().to_offset(time).seconds() / 60)
        .unwrap_or_default()
}

fn stopped() -> Trouble {
    Trouble::Store(StoreError::Interrupted)
}

/// An attachment as both sides know it.
struct Part {
    id: ServerId,
    name: SafeFileName,
    media_type: String,
    size: u64,
    is_inline: bool,
    content_id: Option<String>,
}

/// The parts of a message on the server.
async fn parts<M: Mailbox>(
    client: &GraphClient<M>,
    message: &my_mail_graph::MessageId,
) -> Result<Vec<Part>, GraphError> {
    let attachments = client.attachments(message).await?;
    Ok(attachments
        .into_iter()
        .filter_map(|attachment| {
            Some(Part {
                id: attachment.id.as_str().parse().ok()?,
                name: attachment.file_name(),
                media_type: attachment.media_type,
                size: attachment.size,
                is_inline: attachment.is_inline,
                content_id: attachment.content_id,
            })
        })
        .collect())
}

fn people(people: Vec<my_mail_graph::Mailbox>) -> Vec<Person> {
    people
        .into_iter()
        .map(|person| Person {
            name: DisplayName::new(&person.name),
            address: ClaimedAddress::new(&person.address),
        })
        .collect()
}

/// The text of a message that is answered.
struct Text {
    kind: BodyKind,
    content: String,
    reply_to: Vec<Person>,
    parts: Vec<Part>,
}

impl Text {
    fn kept(body: my_mail_store::KeptBody) -> Self {
        Self {
            kind: body.kind,
            content: body.content,
            reply_to: body.reply_to,
            parts: body
                .attachments
                .into_iter()
                .map(|file| Part {
                    id: file.server_id,
                    name: file.file_name,
                    media_type: file.media_type,
                    size: file.size,
                    is_inline: file.is_inline,
                    content_id: file.content_id,
                })
                .collect(),
        }
    }
}

async fn text_of<M: Mailbox>(
    store: &Store,
    client: Option<&GraphClient<M>>,
    message: &MessageToRead,
) -> Result<Text, Trouble> {
    let kept = store
        .body(message.message.id)
        .await
        .unwrap_or_else(|error| {
            // The server has it too.
            tracing::warn!(%error, "a kept body could not be read");
            None
        });
    let kept = match kept {
        Some((body, true)) => return Ok(Text::kept(body)),
        Some((body, false)) => Some(Text::kept(body)),
        None => None,
    };
    match (fetched(client, message).await, kept) {
        // An older text is better than none, and it is the one the user has read.
        (Err(error), Some(kept)) => {
            tracing::debug!(%error, "an answer quotes the text that is here");
            Ok(kept)
        }
        (fetched, _) => fetched,
    }
}

/// The text as the server has it.
async fn fetched<M: Mailbox>(
    client: Option<&GraphClient<M>>,
    message: &MessageToRead,
) -> Result<Text, Trouble> {
    let gone = || GraphError::InvalidInput("the message's id is none");
    let client = client.ok_or_else(gone)?;
    let id = graph_id(&message.message.server_id).ok_or_else(gone)?;
    let Some(body) = client.message_body(&id).await? else {
        return Err(Trouble::File(super::view::FileFault::Gone));
    };
    let (kind, content) = match body.content {
        BodyContent::Html(html) => (BodyKind::Html, html),
        BodyContent::Text(text) => (BodyKind::Text, text),
    };
    let has_parts = body.has_attachments
        || message.message.has_attachments
        || content.to_ascii_lowercase().contains("cid:");
    Ok(Text {
        kind,
        content,
        reply_to: people(body.reply_to),
        parts: if has_parts {
            parts(client, &id).await?
        } else {
            Vec::new()
        },
    })
}

/// Opens an answer to `message` from `from`, whose account also receives mail at `aliases`.
///
/// The mail goes from the account's own address, whichever of its addresses the message came to: Graph's
/// draft has no other sender yet.
pub(super) async fn answer<M: Mailbox>(
    store: Store,
    client: Option<GraphClient<M>>,
    message: MessageToRead,
    kind: AnswerKind,
    from: Sender,
    aliases: Vec<String>,
    signature: DraftSignature,
) -> Result<Opening, Trouble> {
    let text = text_of(&store, client.as_ref(), &message).await?;
    tokio::task::spawn_blocking(move || {
        build_answer(message, text, kind, &from, &aliases, signature)
    })
    .await
    .map_err(|_| stopped())
}

fn build_answer(
    message: MessageToRead,
    text: Text,
    kind: AnswerKind,
    from: &Sender,
    aliases: &[String],
    signature: DraftSignature,
) -> Opening {
    let summary = message.message;
    let sent_at = summary.sent_at.unwrap_or(summary.received_at);
    let original = Original {
        from: summary.from.clone(),
        sender: summary.sender.clone(),
        reply_to: text.reply_to,
        to: message.to,
        cc: message.cc,
        list_post: None,
        subject: summary.subject.clone(),
        sent: Some(SentAt::new(sent_at, offset_minutes(sent_at))),
        message_id: None,
        references: Vec::new(),
        body: match text.kind {
            BodyKind::Html => OriginalBody::Html(&text.content),
            BodyKind::Text => OriginalBody::Text(&text.content),
        },
    };
    let aliases = aliases
        .iter()
        .filter_map(|alias| {
            Some(Recipient::from(
                alias.parse::<my_mail_model::EmailAddress>().ok()?,
            ))
        })
        .collect();
    let own = OwnAddresses::new(from.address.clone(), aliases);
    let mut draft = Draft::answer(&original, summary.id, kind, from.account, &own, signature);
    draft.from = from.clone();
    let mut quote = Quote::new(&original, kind);
    let mut fresh = Vec::new();
    let pictures = quote.take_embedded();
    let shown: Vec<&str> = quote
        .pictures()
        .iter()
        .filter_map(|picture| match picture {
            PictureSource::Inline(id) => Some(id.as_str()),
            PictureSource::Remote(_) => None,
        })
        .collect();
    for part in text.parts {
        let is_shown = part
            .content_id
            .as_ref()
            .is_some_and(|id| shown.contains(&id.as_str()));
        if is_shown || (kind == AnswerKind::Forward && !part.is_inline) {
            fresh.push(Fresh {
                id: next_id(&fresh),
                name: part.name,
                media_type: part.media_type,
                size: part.size,
                content_id: part.content_id.filter(|_| is_shown),
                origin: Some(Origin {
                    account: summary.account,
                    message: summary.server_id.clone(),
                    attachment: part.id,
                }),
                bytes: None,
            });
        }
    }
    embedded(pictures, &mut fresh);
    draft.quote = Some(quote);
    draft.attachments = fresh.iter().map(Fresh::attachment).collect();
    let sender_only = if kind == AnswerKind::ReplyAll {
        written(&original.answer_recipients(AnswerKind::Reply, &own).to)
    } else {
        Vec::new()
    };
    let author = summary.from.as_ref().or(summary.sender.as_ref());
    Opening {
        extra: Extra {
            answers: Some(Answered {
                kind: kind.into(),
                account: summary.account.to_string(),
                message: summary.id.raw(),
                server_id: summary.server_id.to_string(),
            }),
            sender_only,
            quote_from: author.map(|who| who.label().to_owned()).unwrap_or_default(),
            quote_at: Some(sent_at),
        },
        draft,
        fresh,
        row: None,
        is_copy: false,
    }
}

/// Opens a message in Drafts. When it is `here` already, that one is opened if it has something the
/// server does not, or is as the server has it, or the server cannot be asked; otherwise it was changed
/// on another device and is read anew.
pub(super) async fn message<M: Mailbox>(
    store: Store,
    client: GraphClient<M>,
    server_id: ServerId,
    here: Option<my_mail_model::DraftId>,
    from: Sender,
    known: Known,
) -> Result<Option<Opening>, Trouble> {
    let row = match here {
        Some(draft) => store.draft(draft).await?,
        None => None,
    };
    if let Some(row) = row {
        let is_ahead = row.saved_revision < row.revision
            || row.dropped
            || row.outbox.is_some()
            || row
                .files
                .iter()
                .any(|file| file.dropped || file.server_id.is_none());
        let is_newer_there = !is_ahead
            && match &row.server {
                Some(copy) => is_changed(&client, copy).await.unwrap_or_else(|error| {
                    tracing::debug!(%error, "a draft is opened as it is here");
                    false
                }),
                None => false,
            };
        if !is_newer_there {
            let sender = |account| (account == from.account).then_some(from);
            return stored(store, row.id, sender, known).await;
        }
        store.delete_draft(row.id).await?;
    }
    from_server(store, client, server_id, from, known).await
}

/// The text of a draft of the server's, as HTML.
fn html_of(body: &MessageBody) -> String {
    match &body.content {
        BodyContent::Html(html) => html.clone(),
        BodyContent::Text(text) => {
            my_mail_compose::Body::new(&Fragment::from_text(text), None, None).html
        }
    }
}

/// The fields of a draft of the server's.
fn fields_of(record: &MessageRecord, body: &MessageBody) -> Fields {
    let list = |people: &[my_mail_graph::Mailbox]| -> Vec<String> {
        people
            .iter()
            .map(|person| {
                my_mail_compose::RecipientEntry::from(&Person {
                    name: DisplayName::new(&person.name),
                    address: ClaimedAddress::new(&person.address),
                })
                .to_string()
            })
            .collect()
    };
    Fields {
        subject: record.subject.clone(),
        to: list(&record.to),
        cc: list(&record.cc),
        bcc: list(&body.bcc),
        importance: importance_number(match record.importance {
            my_mail_graph::Importance::Low => my_mail_model::Importance::Low,
            my_mail_graph::Importance::High => my_mail_model::Importance::High,
            _ => my_mail_model::Importance::Normal,
        }),
        ..Fields::default()
    }
}

/// Opens a draft from the server and keeps it here. One that is too long to be written back whole is
/// opened as a copy, which is a new draft.
pub(super) async fn from_server<M: Mailbox>(
    store: Store,
    client: GraphClient<M>,
    server_id: ServerId,
    from: Sender,
    known: Known,
) -> Result<Option<Opening>, Trouble> {
    let Some(id) = graph_id(&server_id) else {
        return Ok(None);
    };
    let (record, body) = tokio::try_join!(client.fetch_message(&id), client.message_body(&id))?;
    let Some((record, body)) = record.zip(body) else {
        return Ok(None);
    };
    if !record.is_draft {
        // It was sent meanwhile.
        return Ok(None);
    }
    let html = html_of(&body);
    let has_parts = body.has_attachments
        || record.has_attachments
        || html.to_ascii_lowercase().contains("cid:");
    let parts = if has_parts {
        parts(&client, &id).await?
    } else {
        Vec::new()
    };
    let fields = fields_of(&record, &body);
    let read = {
        let (fields, html, from) = (fields.clone(), html.clone(), from.clone());
        tokio::task::spawn_blocking(move || revive_text(&fields, &html, from, &known, Vec::new()))
            .await
            .map_err(|_| stopped())?
    };
    let mut opening = Opening {
        draft: read.draft,
        extra: Extra::default(),
        fresh: Vec::new(),
        row: None,
        is_copy: read.is_cut,
    };
    if read.is_cut {
        for part in parts {
            opening.fresh.push(Fresh {
                id: next_id(&opening.fresh),
                name: part.name,
                media_type: part.media_type,
                size: part.size,
                content_id: part.content_id.filter(|_| part.is_inline),
                origin: Some(Origin {
                    account: from.account,
                    message: server_id.clone(),
                    attachment: part.id,
                }),
                bytes: None,
            });
        }
        embedded(read.embedded, &mut opening.fresh);
        opening.draft.attachments = opening.fresh.iter().map(Fresh::attachment).collect();
        return Ok(Some(opening));
    }
    let copy = ServerCopy {
        id: server_id,
        seen_at: body.modified_at,
        seen: Some(seen(&record, &body)),
    };
    let draft = store
        .add_draft(NewDraft {
            account: from.account,
            key: new_key(),
            fields: Fields {
                signature: super::record::mark(&opening.draft.signature),
                ..fields
            }
            .write(),
            body: html,
            server: Some(copy),
        })
        .await?;
    for part in parts {
        let file = NewDraftFile {
            name: part.name,
            media_type: part.media_type,
            size: part.size,
            content_id: part.content_id.filter(|_| part.is_inline),
            copy: None,
            server_id: Some(part.id),
            origin: None,
        };
        store.add_draft_file(draft, file).await?;
    }
    // Pictures of another program's are files of ours from now on; the next saving takes them there.
    let mut fresh = Vec::new();
    embedded(read.embedded, &mut fresh);
    opening.fresh = fresh;
    opening.row = store.draft(draft).await?;
    opening.draft.attachments = opening
        .row
        .iter()
        .flat_map(|row| row.files.iter().map(super::record::attachment))
        .chain(opening.fresh.iter().map(Fresh::attachment))
        .collect();
    Ok(Some(opening))
}

/// Opens a draft of this computer.
pub(super) async fn stored(
    store: Store,
    draft: my_mail_model::DraftId,
    sender: impl FnOnce(AccountId) -> Option<Sender>,
    known: Known,
) -> Result<Option<Opening>, Trouble> {
    let Some((row, body)) = store.whole_draft(draft).await? else {
        return Ok(None);
    };
    let Some(from) = sender(row.account).filter(|_| !row.dropped) else {
        return Ok(None);
    };
    let fields = Fields::read(&row.fields);
    let extra = Extra::of(&fields);
    let (row, read) = tokio::task::spawn_blocking(move || {
        let read = revive(&row, &fields, &body, from, &known);
        (row, read)
    })
    .await
    .map_err(|_| stopped())?;
    let Revived {
        draft,
        embedded: pictures,
        is_cut,
    } = read;
    if is_cut {
        // We wrote it, within the limits of what is read.
        tracing::error!("a stored draft cannot be read whole");
    }
    let mut fresh = Vec::new();
    embedded(pictures, &mut fresh);
    Ok(Some(Opening {
        draft,
        extra,
        fresh,
        row: Some(row),
        is_copy: false,
    }))
}

/// Where the content of a picture in the text is.
#[derive(Debug, Clone)]
pub(super) enum PictureAt {
    /// In memory.
    Here(Vec<u8>),
    /// A copy on this computer.
    Stored(String),
    /// An attachment on the server.
    Server(Origin),
}

/// Where the picture `file` of a stored draft is.
pub(super) fn picture_of(row: &DraftRow, file: &DraftFile) -> Option<PictureAt> {
    if let Some(stored) = &file.stored {
        return Some(PictureAt::Stored(stored.clone()));
    }
    let own = row
        .server
        .as_ref()
        .zip(file.server_id.as_ref())
        .map(|(copy, id)| Origin {
            account: row.account,
            message: copy.id.clone(),
            attachment: id.clone(),
        });
    own.or_else(|| file.origin.clone()).map(PictureAt::Server)
}

/// Reads a picture, if it is one and can be had.
pub(super) async fn picture<M: Mailbox>(
    store: Store,
    client: Option<GraphClient<M>>,
    at: PictureAt,
) -> Option<my_mail_pictures::Picture> {
    let limit = my_mail_pictures::MAX_PICTURE_BYTES as u64;
    let bytes = match at {
        PictureAt::Here(bytes) => bytes,
        PictureAt::Stored(name) => tokio::task::spawn_blocking(move || {
            use std::io::Read as _;
            let mut bytes = Vec::new();
            let file = store.open_draft_file(&name).ok()?;
            file.take(limit).read_to_end(&mut bytes).ok()?;
            Some(bytes)
        })
        .await
        .ok()??,
        PictureAt::Server(origin) => {
            let message = graph_id(&origin.message)?;
            let attachment = my_mail_graph::AttachmentId::from_stored(origin.attachment.as_str())?;
            let mut bytes = Vec::new();
            client?
                .download_attachment(&message, &attachment, &mut bytes, limit, |_| {})
                .await
                .inspect_err(|error| tracing::debug!(%error, "a picture of a draft is missing"))
                .ok()?;
            bytes
        }
    };
    my_mail_pictures::Picture::read(bytes).ok()
}
