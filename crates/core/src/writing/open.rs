//! Opening a mail to write: an answer to a message, a draft of the server's, a draft of this
//! computer.
//!
//! What comes out is a draft in memory. An answer is in the store only once the user changed something in
//! it, so its files are [`Fresh`]: described, numbered below zero, and written down with it.

use my_mail_compose::{
    AnswerKind, Attachment, AttachmentId, Draft, DraftSignature, EmbeddedPicture, Fragment,
    MessageIdHeader, Original, OriginalBody, OwnAddresses, PictureSource, Quote, Recipient, Sender,
    SentAt, SignatureId,
};
use my_mail_graph::{BodyContent, DraftKey, GraphClient, GraphError, MessageBody, MessageRecord};
use my_mail_model::{
    AccountId, ClaimedAddress, DisplayName, InternetId, Mailbox as Person, SafeFileName, ServerId,
    Timestamp,
};
use my_mail_provider::{Body, Client};
use my_mail_store::{
    BodyKind, DraftFile, DraftRow, MessageToRead, NewDraft, NewDraftFile, Origin, ServerCopy,
    Store, StoreError,
};

use super::courier::Way;
use super::record::{
    Answered, Fields, Revived, Thread, graph_id, importance_number, revive, revive_text, seen,
    written,
};
use super::server_draft::{Now, Trouble, compare, is_in_bin, new_key};
use super::view::Missing;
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
    /// The copy it had in a stored draft that is gone, which stays on the disk until the next start.
    pub(super) stored: Option<String>,
    /// What was noted of that copy ([`my_mail_store::DraftFile::sha256`]).
    pub(super) sha256: Option<[u8; 32]>,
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
        let copy = match (&self.bytes, &self.stored) {
            (Some(bytes), _) => {
                Some(store.copy_for_draft(&mut bytes.as_slice(), u64::MAX, &|| true)?)
            }
            (None, Some(stored)) => match store.open_draft_file(stored) {
                Ok(mut source) => {
                    let copy = store.copy_for_draft(&mut source, u64::MAX, &|| true)?;
                    let is_it = copy.is_what_was_noted(self.sha256);
                    if !is_it {
                        tracing::error!("a file of a draft that is gone has changed on the disk");
                    }
                    is_it.then_some(copy)
                }
                Err(error) => {
                    // It keeps its place, where it is shown as one to attach again.
                    tracing::error!(%error, "a file of a draft that is gone is gone, too");
                    None
                }
            },
            (None, None) => None,
        };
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
    /// Whether the server has it in Deleted Items: the user who opens it from there knows that.
    pub(super) is_deleted: bool,
}

/// What was found to be opened.
pub(super) enum Found {
    Ready(Box<Opening>),
    /// It is this draft of ours, which the server made a moment ago and which does not know its message yet.
    Ours(my_mail_model::DraftId),
    /// The server has a newer version than this computer: it takes the place of the draft that was
    /// compared with it, if nothing happened to that meanwhile.
    Newer {
        old: Box<DraftRow>,
        fetched: Box<Fetched>,
    },
}

/// A draft of the server's that is not in the store.
pub(super) struct Fetched {
    account: AccountId,
    fields: Fields,
    html: String,
    copy: ServerCopy,
    parts: Vec<Part>,
    read: Revived,
    is_deleted: bool,
}

/// What a draft carries beside the compose crate's.
#[derive(Debug, Clone, Default)]
pub(super) struct Extra {
    pub(super) answers: Option<Answered>,
    pub(super) sender_only: Vec<String>,
    pub(super) quote_from: String,
    pub(super) quote_at: Option<Timestamp>,
    pub(super) missing: Missing,
}

impl Extra {
    pub(super) fn of(fields: &Fields) -> Self {
        Self {
            answers: fields.answers.clone(),
            sender_only: fields.sender_only.clone(),
            quote_from: fields.quote_from.clone(),
            quote_at: fields.quote_at.map(Timestamp::from_unix_millis),
            missing: fields.missing,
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
            stored: None,
            sha256: None,
        });
    }
}

/// The Content-IDs of the pictures a text shows.
fn inline(pictures: &[PictureSource]) -> Vec<String> {
    pictures
        .iter()
        .filter_map(|picture| match picture {
            PictureSource::Inline(id) => Some(id.clone()),
            PictureSource::Remote(_) => None,
        })
        .collect()
}

fn next_id(fresh: &[Fresh]) -> i64 {
    fresh.iter().map(|file| file.id).min().unwrap_or(0).min(0) - 1
}

/// The minutes the user's clock was ahead of UTC at `time`.
pub(super) fn offset_minutes(time: Timestamp) -> i32 {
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
                content_id: attachment.content_id,
            })
        })
        .collect())
}

/// The same of any provider's.
async fn all_parts<M: Mailbox>(
    client: &Client<M>,
    message: &ServerId,
) -> Result<Vec<Part>, Trouble> {
    if let Client::Graph(client) = client {
        let id = graph_id(message).ok_or(GraphError::InvalidInput("the message's id is none"))?;
        return Ok(parts(client, &id).await?);
    }
    let attachments = client.attachments(message).await?;
    Ok(attachments
        .into_iter()
        .map(|file| Part {
            id: file.server_id,
            name: file.file_name,
            media_type: file.media_type,
            size: file.size,
            content_id: file.content_id,
        })
        .collect())
}

/// The text of a message that is answered.
struct Text {
    kind: BodyKind,
    content: String,
    reply_to: Vec<Person>,
    /// Its `Message-ID`, as far as somebody knows it.
    internet_id: Option<InternetId>,
    /// What came before it in the conversation, the oldest first.
    references: Vec<InternetId>,
    parts: Vec<Part>,
}

impl Text {
    /// The text the server gave, its files not among it. One that ends early is none to answer with or to forward: whoever
    /// gets it would take it for all there is.
    fn whole(body: Body) -> Result<Self, Trouble> {
        if !body.is_whole {
            return Err(Trouble::Partial);
        }
        let names = body.names.unwrap_or_default();
        Ok(Self {
            kind: body.kind,
            content: body.content,
            reply_to: body.reply_to,
            internet_id: names.internet_id,
            // Without `References` the one it answers stands for them (RFC 5322, 3.6.4), if it is one.
            references: match (names.references.is_empty(), names.in_reply_to.len()) {
                (true, 1) => names.in_reply_to,
                _ => names.references,
            },
            parts: Vec::new(),
        })
    }

    fn kept(body: my_mail_store::KeptBody) -> Self {
        Self {
            kind: body.kind,
            content: body.content,
            reply_to: body.reply_to,
            internet_id: None,
            references: Vec::new(),
            parts: body
                .attachments
                .into_iter()
                .map(|file| Part {
                    id: file.server_id,
                    name: file.file_name,
                    media_type: file.media_type,
                    size: file.size,
                    content_id: file.content_id,
                })
                .collect(),
        }
    }
}

async fn text_of<M: Mailbox>(
    store: &Store,
    client: Option<&Client<M>>,
    message: &MessageToRead,
    kind: AnswerKind,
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
        // A forward takes every file along, so "no files" is asked about once more: it may have been kept
        // before the list was asked for each time (`reading/load.rs`).
        Some((body, true)) if kind != AnswerKind::Forward || !body.attachments.is_empty() => {
            return Ok(Text::kept(body));
        }
        Some((body, true)) => {
            let mut text = Text::kept(body);
            if let Some(client) = client {
                match all_parts(client, &message.message.server_id).await {
                    Ok(parts) => text.parts = parts,
                    Err(error) => tracing::debug!(%error, "the files of a forward are as kept"),
                }
            }
            return Ok(text);
        }
        Some((body, false)) => Some(Text::kept(body)),
        None => None,
    };
    better(fetched(client, message, kind).await, kept)
}

/// What the server gave, or the older text that is here: that is better than none, and it is the one the user has read.
fn better(fetched: Result<Text, Trouble>, kept: Option<Text>) -> Result<Text, Trouble> {
    match (fetched, kept) {
        (Err(error), Some(kept)) => {
            tracing::debug!(%error, "an answer quotes the text that is here");
            Ok(kept)
        }
        (fetched, _) => fetched,
    }
}

/// The text as the server has it.
async fn fetched<M: Mailbox>(
    client: Option<&Client<M>>,
    message: &MessageToRead,
    answer: AnswerKind,
) -> Result<Text, Trouble> {
    let gone = || GraphError::InvalidInput("the message's id is none");
    let client = client.ok_or_else(gone)?;
    let id = &message.message.server_id;
    let Some(body) = client.body(id).await? else {
        return Err(Trouble::File(super::view::FileFault::Gone));
    };
    let mut text = Text::whole(body)?;
    // Microsoft does not count those of the text; a forward takes them along.
    let has_parts = answer == AnswerKind::Forward
        || message.message.has_attachments
        || text.content.to_ascii_lowercase().contains("cid:");
    if has_parts {
        text.parts = all_parts(client, id).await?;
    }
    Ok(text)
}

/// Opens an answer to `message` from `from`, whose account also receives mail at `aliases`.
///
/// The mail goes from the account's own address, whichever of its addresses the message came to: Graph's
/// draft has no other sender yet.
pub(super) async fn answer<M: Mailbox>(
    store: Store,
    client: Option<Client<M>>,
    message: MessageToRead,
    kind: AnswerKind,
    from: Sender,
    aliases: Vec<String>,
    signature: DraftSignature,
) -> Result<Opening, Trouble> {
    let mut text = text_of(&store, client.as_ref(), &message, kind).await?;
    if text.internet_id.is_none() {
        text.internet_id = name_of(&store, &message).await;
    }
    tokio::task::spawn_blocking(move || {
        build_answer(message, text, kind, &from, &aliases, signature)
    })
    .await
    .map_err(|_| stopped())
}

/// The `Message-ID` that is known of a message without its header: a text that is kept has none. It is enough for the answer
/// to be shown with what it answers.
async fn name_of(store: &Store, message: &MessageToRead) -> Option<InternetId> {
    let id = &message.message.server_id;
    let known = store.internet_ids(message.message.account, vec![id.clone()]);
    match known.await {
        Ok(mut known) => known.remove(id),
        Err(error) => {
            tracing::warn!(%error, "an answer does not name what it answers");
            None
        }
    }
}

/// An id as it stands in a header; `None` for one that cannot, as a stranger's can have any letters.
fn in_header(id: &InternetId) -> Option<MessageIdHeader> {
    format!("<{}>", id.as_str()).parse().ok()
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
        message_id: text.internet_id.as_ref().and_then(in_header),
        references: text.references.iter().filter_map(in_header).collect(),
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
    let shown = inline(quote.pictures());
    for part in text.parts {
        let is_shown = part
            .content_id
            .as_ref()
            .is_some_and(|id| shown.contains(id));
        // One that is not in the text is a file to see and to take out, whatever its sender called it.
        if is_shown || kind == AnswerKind::Forward {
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
                stored: None,
                sha256: None,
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
    let answering = draft.answering.as_ref();
    let thread = answering.map(|answering| Thread::from(&answering.headers));
    let author = summary.from.as_ref().or(summary.sender.as_ref());
    Opening {
        extra: Extra {
            answers: Some(Answered {
                kind: kind.into(),
                account: summary.account.to_string(),
                message: summary.id.raw(),
                server_id: summary.server_id.to_string(),
                thread: thread.unwrap_or_default(),
            }),
            sender_only,
            quote_from: author.map(|who| who.label().to_owned()).unwrap_or_default(),
            quote_at: Some(sent_at),
            // Found out when it is shown.
            missing: Missing::default(),
        },
        draft,
        fresh,
        row: None,
        is_copy: false,
        is_deleted: false,
    }
}

/// Opens a message in Drafts. When it is `here` already, that one is opened if it has something the
/// server does not, or is as the server has it, or the server cannot be asked; otherwise it was changed
/// on another device and is read anew. While the server is asked the user may open and change the one
/// that is here, so whether it makes room is decided by the hub ([`Found::Newer`]).
pub(super) async fn message<M: Mailbox>(
    store: Store,
    client: GraphClient<M>,
    server_id: ServerId,
    here: Option<my_mail_model::DraftId>,
    unmade: Vec<(my_mail_model::DraftId, DraftKey)>,
    from: Sender,
    known: Known,
) -> Result<Option<Found>, Trouble> {
    for (draft, key) in unmade {
        if let Some(found) = client.find_draft(&key).await?
            && found.message.id.as_str() == server_id.as_str()
        {
            return Ok(Some(Found::Ours(draft)));
        }
    }
    let row = match here {
        Some(draft) => store.draft(draft).await?,
        None => None,
    };
    let Some(row) = row else {
        let Some(fetched) = fetch(&store, &client, server_id, from, known).await? else {
            return Ok(None);
        };
        return Ok(Some(Found::Ready(Box::new(keep(&store, fetched).await?))));
    };
    let is_ahead = row.saved_revision < row.revision
        || row.dropped
        || row.outbox.is_some()
        // Only a draft that the server keeps is opened from there.
        || !Way::ServerDraft.has_all(&row.files);
    let mut is_deleted = false;
    if !is_ahead {
        match compare(&store, &client, &row, true).await {
            Ok(Now::Draft {
                is_same: true,
                is_deleted: in_bin,
                ..
            }) => is_deleted = in_bin,
            Ok(Now::Draft { is_same: false, .. } | Now::Sent | Now::Gone) => {
                let fetched = fetch(&store, &client, server_id, from, known).await?;
                return Ok(fetched.map(|fetched| Found::Newer {
                    old: Box::new(row),
                    fetched: Box::new(fetched),
                }));
            }
            Err(error) => tracing::debug!(%error, "a draft is opened as it is here"),
        }
    }
    let sender = |account| (account == from.account).then_some(from);
    let opening = stored(store, row.id, sender, known).await?;
    Ok(opening.map(|opening| {
        Found::Ready(Box::new(Opening {
            is_deleted,
            ..opening
        }))
    }))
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

/// Reads a draft from the server; `None` when there is none, or it was sent.
async fn fetch<M: Mailbox>(
    store: &Store,
    client: &GraphClient<M>,
    server_id: ServerId,
    from: Sender,
    known: Known,
) -> Result<Option<Fetched>, Trouble> {
    let Some(id) = graph_id(&server_id) else {
        return Ok(None);
    };
    // The files are asked for whatever the message says: Microsoft counts only some of them.
    let answers = tokio::try_join!(client.whole_message(&id), parts(client, &id));
    let (record, body, parts) = match answers {
        Ok((Some((record, body)), parts)) => (record, body, parts),
        Ok(_) | Err(GraphError::NotFound(_)) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !record.is_draft {
        return Ok(None);
    }
    let account = from.account;
    let is_deleted = match &record.folder_id {
        Some(folder) => is_in_bin(store, client, account, folder).await?,
        None => false,
    };
    let html = html_of(&body);
    let fields = fields_of(&record, &body);
    let (read, shown) = {
        let (fields, html) = (fields.clone(), html.clone());
        tokio::task::spawn_blocking(move || {
            let read = revive_text(&fields, &html, from, &known);
            let shown = read.draft.body().inline_parts;
            (read, shown)
        })
        .await
        .map_err(|_| stopped())?
    };
    // One that the text does not show is a file to see: as a picture of the text it would be hidden,
    // and left out when the mail is sent.
    let parts = parts
        .into_iter()
        .map(|part| Part {
            content_id: part.content_id.filter(|id| shown.contains(id)),
            ..part
        })
        .collect();
    Ok(Some(Fetched {
        account,
        fields,
        html,
        copy: ServerCopy {
            id: server_id,
            seen_at: body.modified_at,
            seen: Some(seen(&record, &body)),
        },
        parts,
        read,
        is_deleted,
    }))
}

impl Fetched {
    /// Whether it is opened as a copy, which is a new draft: it is too long to be written back whole.
    pub(super) const fn is_cut(&self) -> bool {
        self.read.is_cut
    }
}

/// Keeps a draft of the server's here, unless it is opened as a copy.
pub(super) async fn keep(store: &Store, fetched: Fetched) -> Result<Opening, Trouble> {
    let is_cut = fetched.is_cut();
    let Fetched {
        account,
        fields,
        html,
        copy,
        parts,
        read,
        is_deleted,
    } = fetched;
    let mut opening = Opening {
        draft: read.draft,
        extra: Extra::default(),
        fresh: Vec::new(),
        row: None,
        is_copy: is_cut,
        is_deleted,
    };
    if is_cut {
        for part in parts {
            opening.fresh.push(Fresh {
                id: next_id(&opening.fresh),
                name: part.name,
                media_type: part.media_type,
                size: part.size,
                content_id: part.content_id,
                origin: Some(Origin {
                    account,
                    message: copy.id.clone(),
                    attachment: part.id,
                }),
                bytes: None,
                stored: None,
                sha256: None,
            });
        }
        embedded(read.embedded, &mut opening.fresh);
        opening.draft.attachments = opening.fresh.iter().map(Fresh::attachment).collect();
        return Ok(opening);
    }
    let draft = store
        .add_draft(NewDraft {
            account,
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
            content_id: part.content_id,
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
    Ok(opening)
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
        // Nothing we keep is ([`my_mail_compose::SavedBody::read_own`]). Should it happen all the same, it
        // is not opened: the next saving would write what is left over what is there.
        tracing::error!("a stored draft cannot be read whole; it stays as it is");
        return Err(Trouble::Unreadable);
    }
    let mut fresh = Vec::new();
    embedded(pictures, &mut fresh);
    Ok(Some(Opening {
        draft,
        extra,
        fresh,
        row: Some(row),
        is_copy: false,
        is_deleted: false,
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
    client: Option<Client<M>>,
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
            let mut bytes = Vec::new();
            client?
                .download(
                    &origin.message,
                    Some(&origin.attachment),
                    &mut bytes,
                    limit,
                    |_| {},
                )
                .await
                .inspect_err(|error| tracing::debug!(%error, "a picture of a draft is missing"))
                .ok()?;
            bytes
        }
    };
    my_mail_pictures::Picture::read(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ProblemReason;

    fn body(kind: BodyKind, content: &str, is_whole: bool) -> Body {
        Body {
            kind,
            content: content.to_owned(),
            reply_to: Vec::new(),
            bcc: Vec::new(),
            names: None,
            web_link: None,
            meeting: None,
            invitation: None,
            is_whole,
        }
    }

    /// An answer quotes the whole text and a forward sends it on, so the beginning of one is not opened. The reason is one
    /// of those that another try helps with.
    #[test]
    fn a_text_that_came_in_part_is_not_answered_or_forwarded() {
        for (kind, content) in [
            (BodyKind::Html, "<p>Words</p><div"),
            (BodyKind::Text, "Words"),
        ] {
            let text = Text::whole(body(kind, content, true));
            assert_eq!(text.ok().map(|text| text.content), Some(content.to_owned()));
            let part = Text::whole(body(kind, content, false));
            let problem = part.err().map(|trouble| trouble.problem());
            assert_eq!(
                problem.map(|problem| problem.reason),
                Some(ProblemReason::NoAnswer)
            );
        }
    }

    /// Of a message that was read before, the text that is here is whole, if older.
    #[test]
    fn the_whole_text_that_is_here_goes_before_a_part_of_the_newer_one() {
        let kept = || Text::whole(body(BodyKind::Text, "All of it", true)).ok();
        let text = better(Text::whole(body(BodyKind::Text, "All", false)), kept());
        assert_eq!(
            text.ok().map(|text| text.content).as_deref(),
            Some("All of it")
        );
        assert!(matches!(
            better(Text::whole(body(BodyKind::Text, "All", false)), None),
            Err(Trouble::Partial)
        ));
        let newer = better(
            Text::whole(body(BodyKind::Text, "All, and more", true)),
            kept(),
        );
        assert_eq!(
            newer.ok().map(|text| text.content).as_deref(),
            Some("All, and more")
        );
    }
}
