//! Opening a mail to write: an answer to a message, a draft of the server's, a draft of this
//! computer.
//!
//! What comes out is a draft in memory. An answer is in the store only once the user changed something in
//! it, so its files are [`Fresh`]: described, numbered below zero, and written down with it.

use std::sync::Arc;

use my_mail_compose::{
    AnswerKind, Attachment, AttachmentId, Draft, DraftSignature, EmbeddedPicture, Fragment,
    MessageIdHeader, Original, OriginalBody, OwnAddresses, PictureSource, Quote, Recipient, Sender,
    SentAt, SignatureId,
};
use my_mail_graph::{BodyContent, DraftKey, GraphClient, GraphError, MessageBody, MessageRecord};
use my_mail_model::{
    AccountId, ClaimedAddress, DisplayName, FolderRole, InternetId, Mailbox as Person,
    MessageProtection, Place, SafeFileName, ServerId, Subject, Timestamp, Whereabouts,
};
use my_mail_provider::gmail_post::GmailPost;
use my_mail_provider::{Body, Client};
use my_mail_store::{
    BodyKind, DraftFile, DraftRow, HiddenPeople, KeptBody, KeyKind, MessageToRead, NewDraft,
    NewDraftCopy, NewDraftFile, Origin, ServerCopy, Store, StoreError,
};

use super::closing::{self, Closer, NotClosed};
use super::courier::Way;
use super::guard::{HiddenSubject, Kept, LeftOut, covered};
use super::mailing::{AtMicrosoft, Looks};
use super::own_draft;
use super::record::{
    Answered, Fields, Revived, Thread, graph_id, importance_number, revive, revive_text, seen,
    written,
};
use super::server_draft::{Now, Trouble, compare, is_in_bin, new_key};
use super::versions::{folder_at, remote_at_office};
use super::view::Missing;
use crate::mail::Mailbox;
use crate::protection::{
    Asked, EncryptionMark, Opened, Opens, OwnState, People, Protects, SubjectInside, Wish,
    is_inside,
};
use crate::reading::{FileMail, is_named_closed, protected_by};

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
    /// Whether that copy is encrypted, as the draft was.
    pub(super) is_sealed: bool,
    /// What was noted of that copy ([`my_mail_store::DraftFile::sha256`]).
    pub(super) sha256: Option<[u8; 32]>,
    /// Whom that copy names in Bcc.
    pub(super) hidden: Option<HiddenPeople>,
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

    /// The file for the store, with its copy as that is: [`Self::is_sealed`] is seen to by [`super::closing`]. Blocks when it has content.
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
            sealed_for: None,
            copy,
            server_id: None,
            origin: self.origin,
            hidden: self.hidden,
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
    /// It is a copy of an encrypted draft: nothing of it is written down readable.
    pub(super) is_secret: bool,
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
    /// Which version of itself it is, where each is a message of its own.
    version: Option<NewDraftCopy>,
    /// It is opened as a copy, however long it is.
    is_apart: bool,
}

/// What a draft carries beside the compose crate's.
#[derive(Debug, Clone, Default)]
pub(super) struct Extra {
    pub(super) answers: Option<Answered>,
    pub(super) thread: Thread,
    pub(super) sender_only: Vec<String>,
    pub(super) quote_from: String,
    pub(super) quote_at: Option<Timestamp>,
    pub(super) missing: Missing,
    /// What is known of its encryption.
    pub(super) protection: Kept,
}

impl Extra {
    pub(super) fn of(fields: &Fields) -> Self {
        Self {
            answers: fields.answers.clone(),
            thread: fields.thread.clone(),
            sender_only: fields.sender_only.clone(),
            quote_from: fields.quote_from.clone(),
            quote_at: fields.quote_at.map(Timestamp::from_unix_millis),
            missing: fields.missing,
            protection: fields.protection.clone(),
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
            is_sealed: false,
            sha256: None,
            hidden: None,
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

pub(super) fn stopped() -> Trouble {
    Trouble::Store(StoreError::Interrupted)
}

/// An attachment as both sides know it.
pub(super) struct Part {
    pub(super) id: ServerId,
    pub(super) name: SafeFileName,
    pub(super) media_type: String,
    pub(super) size: u64,
    pub(super) content_id: Option<String>,
    /// Its content, when no server has it.
    pub(super) bytes: Option<Vec<u8>>,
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
                bytes: None,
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
            bytes: None,
        })
        .collect())
}

/// The text of a message that is answered.
struct Text {
    kind: BodyKind,
    content: String,
    /// Where answers go, as it stands outside.
    reply_to: Vec<Person>,
    /// Whom the answer goes to, as a signed or encrypted message says inside. **What stands outside doesn't count then**: a server can
    /// have written somebody in who would get the answer. Naming nobody, it goes to the sender alone: so it is where a protected message
    /// couldn't be looked at.
    people: Option<People>,
    /// Its `Message-ID`, as far as somebody knows it.
    internet_id: Option<InternetId>,
    /// What came before it in the conversation, the oldest first.
    references: Vec<InternetId>,
    parts: Vec<Part>,
    /// What it is about, when a signed or encrypted message says that inside and it counts ([`Opened::subject_beside`]).
    subject: Option<Subject>,
    /// Whether only its readers know that.
    is_subject_hidden: bool,
    /// When it came encrypted.
    secret: Option<Secret>,
    /// Whether only a part of it came encrypted, which is not in the text.
    lacks_part: bool,
}

impl Text {
    /// What it is about, as it says inside.
    fn is_about(&mut self, inside: Option<SubjectInside>) {
        self.is_subject_hidden = inside.as_ref().is_some_and(|inside| inside.is_hidden);
        self.subject = inside.map(|inside| inside.subject);
    }

    fn with(mut self, secret: Secret) -> Self {
        self.secret = Some(secret);
        self
    }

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
            references: references(names.references, names.in_reply_to),
            parts: Vec::new(),
            people: None,
            subject: None,
            is_subject_hidden: false,
            secret: None,
            lacks_part: false,
        })
    }

    fn kept(body: my_mail_store::KeptBody) -> Self {
        Self {
            kind: body.kind,
            content: body.content,
            reply_to: body.reply_to,
            internet_id: None,
            references: Vec::new(),
            people: None,
            subject: None,
            is_subject_hidden: false,
            secret: None,
            lacks_part: false,
            parts: body
                .attachments
                .into_iter()
                .map(|file| Part {
                    id: file.server_id,
                    name: file.file_name,
                    media_type: file.media_type,
                    size: file.size,
                    content_id: file.content_id,
                    bytes: None,
                })
                .collect(),
        }
    }
}

/// What came before a message. Without `References` the one it answers stands for them (RFC 5322, 3.6.4), if it is one.
fn references(references: Vec<InternetId>, in_reply_to: Vec<InternetId>) -> Vec<InternetId> {
    match (references.is_empty(), in_reply_to.len()) {
        (true, 1) => in_reply_to,
        _ => references,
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
    // Microsoft does not count those of the text; a forward takes them along. Its list never says either that a message is signed or
    // encrypted: only the files do.
    let is_untold = matches!(client, Client::Graph(_)) && message.message.protection.is_none();
    let has_parts = answer == AnswerKind::Forward
        || is_untold
        || message.message.has_attachments
        || text.content.to_ascii_lowercase().contains("cid:");
    if has_parts {
        text.parts = all_parts(client, id).await?;
    }
    Ok(text)
}

/// Where the drafts of this computer are, and what opens the encrypted ones.
#[derive(Clone)]
pub(super) struct Stock {
    pub(super) store: Store,
    pub(super) protects: Option<Arc<dyn Protects>>,
}

/// Where an answer finds what it answers.
pub(super) struct Around<M> {
    pub(super) store: Store,
    pub(super) client: Option<Client<M>>,
    pub(super) opens: Option<Arc<dyn Opens>>,
    pub(super) protects: Option<Arc<dyn Protects>>,
}

/// The text of an answer to an encrypted message of which nothing is quoted.
fn nothing_of(left_out: LeftOut, is_smime: Option<bool>, reply_to: &[Person]) -> Text {
    Text {
        kind: BodyKind::Text,
        content: String::new(),
        reply_to: reply_to.to_vec(),
        internet_id: None,
        references: Vec::new(),
        parts: Vec::new(),
        people: None,
        subject: None,
        is_subject_hidden: false,
        secret: Some(Secret {
            is_smime,
            left_out: Some(left_out),
            is_unsigned: false,
        }),
        lacks_part: false,
    }
}

/// What an answer takes from the inside of a message.
enum Inside {
    Text(Box<Text>),
    /// It was looked at, and nothing protects it as a whole: what stands outside counts, as for any mail.
    Nothing,
    /// It could not be looked at.
    Unknown,
}

impl Inside {
    /// It stayed closed. Of an encrypted one nothing is quoted.
    fn closed(is_encrypted: bool, reply_to: &[Person]) -> Self {
        if is_encrypted {
            nothing_of(LeftOut::Closed, None, reply_to).into()
        } else {
            Self::Unknown
        }
    }
}

impl From<Text> for Inside {
    fn from(text: Text) -> Self {
        Self::Text(Box::new(text))
    }
}

/// What the files of a message say of its protection.
fn told_by(parts: &[Part]) -> Option<MessageProtection> {
    let files = parts.iter();
    protected_by(files.map(|part| (&*part.media_type, part.name.as_str())))
}

/// What is quoted of a message that came encrypted. Of one that stays closed, or that must not be quoted, there is a text with nothing
/// in it: **what would be quoted instead is the text of whoever put it around the encrypted one**.
///
/// One that is signed alone, or whose files say that something in it is protected (`is_told`), is fetched as it came where that isn't
/// here: only its own headers say whom the answer goes to.
async fn secret_text<M: Mailbox>(
    store: &Store,
    client: Option<&Client<M>>,
    opens: Option<&dyn Opens>,
    protects: Option<&dyn Protects>,
    message: &MessageToRead,
    account: &my_mail_model::EmailAddress,
    is_told: bool,
) -> Inside {
    let summary = &message.message;
    let warn = |error: StoreError| {
        tracing::warn!(%error, "it cannot be read whether an answered message was encrypted");
    };
    let is_encrypted = summary.protection == Some(MessageProtection::Encrypted);
    let kept = store.body(summary.id).await.map_err(warn).ok().flatten();
    let mut source = store.source(summary.id).await.map_err(warn).ok().flatten();
    let mut outer = kept.map(|(outer, _)| outer);
    let is_here = source.is_some() && outer.is_some();
    let is_told = is_told
        || !is_encrypted
            && outer.as_ref().is_some_and(|outer| {
                let files = outer.attachments.iter();
                protected_by(files.map(|file| (&*file.media_type, &*file.name))).is_some()
            });
    let needs_whole = is_signed(message) || is_told;
    if needs_whole
        && !is_here
        && opens.is_some()
        && let Some(client) = client
    {
        match as_it_came(client, &summary.server_id, outer.take()).await {
            Ok((around, whole)) => (outer, source) = (Some(around), Some(whole)),
            Err(error) => {
                tracing::debug!(%error, "a protected message that is answered could not be fetched");
                return Inside::Unknown;
            }
        }
    }
    let Some(outer) = outer else {
        return Inside::closed(is_encrypted, &[]);
    };
    // The text alone says nothing of who has to do with a message that is signed.
    if source.is_none() && (needs_whole || !crate::protection::has_written(&outer)) {
        return Inside::closed(is_encrypted, &outer.reply_to);
    }
    let asked = Asked {
        message: summary.id,
        source: source.map(Arc::new),
        outer: Arc::new(outer),
        arrived: summary.received_at,
        account: account.to_string(),
        shown_from: summary
            .from
            .as_ref()
            .map(|from| from.address.as_str().to_owned()),
        chosen: store.chosen_keys(summary.id).await.unwrap_or_else(|error| {
            warn(error);
            Vec::new()
        }),
        trying: None,
        wanted: Vec::new(),
    };
    opened_text((opens, protects), asked, is_encrypted, account).await
}

fn is_signed(message: &MessageToRead) -> bool {
    message.message.protection == Some(MessageProtection::Signed)
}

/// A message as its server has it, and what is shown of it outside, if that isn't here either.
async fn as_it_came<M: Mailbox>(
    client: &Client<M>,
    id: &ServerId,
    outer: Option<KeptBody>,
) -> Result<(KeptBody, Vec<u8>), Trouble> {
    let source = own_draft::source(client, id).await?;
    if let Some(outer) = outer {
        return Ok((outer, source));
    }
    let gone = || Trouble::File(super::view::FileFault::Gone);
    let body = client.body(id).await?.ok_or_else(gone)?;
    let outer = KeptBody {
        kind: body.kind,
        content: body.content,
        reply_to: body.reply_to,
        bcc: Vec::new(),
        web_link: None,
        // Its files are those inside.
        attachments: Vec::new(),
        meeting: None,
    };
    Ok((outer, source))
}

/// The same for a message that is a file.
async fn secret_file(
    mail: &FileMail,
    opens: Option<&dyn Opens>,
    protects: Option<&dyn Protects>,
    account: &my_mail_model::EmailAddress,
) -> Inside {
    let protection = mail.read.message.protection;
    let is_encrypted = protection == Some(MessageProtection::Encrypted);
    let source = if protection.is_none() {
        if !crate::protection::has_written(&mail.body) {
            return Inside::Nothing;
        }
        None
    } else if mail.bytes().len() > my_mail_seal::MESSAGE {
        return Inside::closed(is_encrypted, &mail.body.reply_to);
    } else {
        Some(Arc::new(mail.bytes().to_vec()))
    };
    let asked = Asked {
        message: mail.id(),
        source,
        outer: Arc::clone(&mail.body),
        // As it is read (`reading/from_file.rs`): no server says when it arrived, or for which account.
        arrived: Timestamp::now(),
        account: String::new(),
        // It is read from the same bytes.
        shown_from: None,
        chosen: Vec::new(),
        trying: None,
        wanted: Vec::new(),
    };
    opened_text((opens, protects), asked, is_encrypted, account).await
}

/// Opens what is `asked`, and gives what of it is quoted in an answer from `account`; as [`secret_text`].
async fn opened_text(
    (opens, protects): (Option<&dyn Opens>, Option<&dyn Protects>),
    asked: Asked,
    is_encrypted: bool,
    account: &my_mail_model::EmailAddress,
) -> Inside {
    // Where the message says nothing of it inside, whom the answer goes to stands outside.
    let reply_to = asked.outer.reply_to.clone();
    let Some(opens) = opens else {
        return Inside::closed(is_encrypted, &reply_to);
    };
    let Some((opened, found)) = opens.open(asked).await else {
        return if is_encrypted {
            Inside::closed(true, &reply_to)
        } else {
            Inside::Nothing
        };
    };
    let people = opened.people.clone();
    let kind = opened.view.details.kind;
    let is_smime = kind.map(|kind| kind == KeyKind::Smime);
    let (rules, body) = (opened.rules, opened.body.clone());
    let is_closed = body.is_none() && (is_encrypted || opened.is_encrypted());
    if !rules.is_quoted_encrypted && !is_closed {
        // It is signed alone, or only a part of it is encrypted.
        let Some(body) = body else {
            return Inside::Unknown;
        };
        let mut text = Text::kept((*body).clone());
        text.reply_to = reply_to;
        text.people = people;
        text.is_about(found.subject);
        text.lacks_part = opened.view.encryption == Some(EncryptionMark::Partly);
        fill(opened, &mut text.parts).await;
        return text.into();
    }
    let closed = |left_out| {
        Inside::from(Text {
            people: people.clone(),
            ..nothing_of(left_out, is_smime, &reply_to)
        })
    };
    if !has_key(protects, account).await {
        return closed(LeftOut::NoKey);
    }
    let Some(body) = body else {
        return closed(LeftOut::Closed);
    };
    if rules.is_never_quoted || !opened.is_encrypted() {
        return closed(LeftOut::Uncertain);
    }
    let is_unsigned = opened.view.signature.is_none();
    let mut text = Text::kept((*body).clone());
    text.reply_to = reply_to;
    text.people = people;
    text.is_about(found.subject);
    fill(opened, &mut text.parts).await;
    text.with(Secret {
        is_smime,
        left_out: None,
        is_unsigned,
    })
    .into()
}

/// Gives those of `parts` that were inside a protected message their content: no server has them.
async fn fill(opened: Opened, parts: &mut [Part]) {
    let inside = parts.iter().filter(|part| is_inside(&part.id));
    let ids: Vec<ServerId> = inside.map(|part| part.id.clone()).collect();
    // They are decoded.
    let read = tokio::task::spawn_blocking(move || {
        let read = |id: ServerId| opened.file(&id).map(|bytes| (id, bytes));
        ids.into_iter()
            .filter_map(read)
            .collect::<Vec<(ServerId, Vec<u8>)>>()
    });
    let read = read.await.unwrap_or_else(|error| {
        tracing::error!(%error, "the files of a protected message were not read");
        Vec::new()
    });
    for (id, bytes) in read {
        if let Some(part) = parts.iter_mut().find(|part| part.id == id) {
            part.bytes = Some(bytes);
        }
    }
}

/// Whether the account can encrypt an answer. When that can't be found out it counts as if it could: the answer then stops until it can.
async fn has_key(protects: Option<&dyn Protects>, account: &my_mail_model::EmailAddress) -> bool {
    let Some(protects) = protects else {
        return false;
    };
    let wish = Wish {
        account: account.to_string(),
        people: Vec::new(),
        answers: None,
    };
    let standing = protects.standing(wish).await;
    standing.map_or(true, |standing| standing.own != OwnState::None)
}

/// What is to be known of a text that came out of an encrypted message.
struct Secret {
    is_smime: Option<bool>,
    left_out: Option<LeftOut>,
    is_unsigned: bool,
}

/// Opens an answer to `message` from `from`, whose account also receives mail at `aliases`.
///
/// The mail goes from the account's own address, whichever of its addresses the message came to: Graph's
/// draft has no other sender yet.
pub(super) async fn answer<M: Mailbox>(
    around: Around<M>,
    message: MessageToRead,
    kind: AnswerKind,
    from: Sender,
    aliases: Vec<String>,
    signature: DraftSignature,
) -> Result<Opening, Trouble> {
    let mut text = quoted(&around, &message, kind, from.address.address()).await?;
    if text.internet_id.is_none() {
        text.internet_id = name_of(&around.store, &message).await;
    }
    tokio::task::spawn_blocking(move || {
        build_answer(message, text, kind, &from, &aliases, signature)
    })
    .await
    .map_err(|_| stopped())
}

/// What an answer to `message` from `account` quotes, and what is known with it.
async fn quoted<M: Mailbox>(
    around: &Around<M>,
    message: &MessageToRead,
    kind: AnswerKind,
    account: &my_mail_model::EmailAddress,
) -> Result<Text, Trouble> {
    let (store, client) = (&around.store, around.client.as_ref());
    let (opens, protects) = (around.opens.as_deref(), around.protects.as_deref());
    let look = |is_told| secret_text(store, client, opens, protects, message, account, is_told);
    let is_unknown = match look(false).await {
        Inside::Text(text) => return Ok(*text),
        Inside::Nothing => false,
        Inside::Unknown => true,
    };
    let mut text = text_of(store, client, message, kind).await?;
    if is_signed(message) {
        text.people = Some(People::default());
        return Ok(text);
    }
    // Not every list says that a message is protected. Its files do, and they are known only now.
    let told = told_by(&text.parts).filter(|_| is_unknown);
    let Some(told) = told else {
        return Ok(text);
    };
    match look(true).await {
        Inside::Text(text) => Ok(*text),
        Inside::Nothing => Ok(text),
        Inside::Unknown => {
            if told == MessageProtection::Encrypted {
                text = nothing_of(LeftOut::Closed, None, &[]);
            }
            text.people = Some(People::default());
            Ok(text)
        }
    }
}

/// What opens encrypted mail, and what encrypts it.
type Locks = (Option<Arc<dyn Opens>>, Option<Arc<dyn Protects>>);

/// The same for a message that is a file. Its own files are copied out of it: no server has them.
pub(super) async fn answer_file(
    mail: Arc<FileMail>,
    (opens, protects): Locks,
    kind: AnswerKind,
    from: Sender,
    aliases: Vec<String>,
    signature: DraftSignature,
) -> Result<Opening, Trouble> {
    let address = from.address.address();
    let secret = secret_file(&mail, opens.as_deref(), protects.as_deref(), address).await;
    tokio::task::spawn_blocking(move || {
        let outside = || Text::kept(KeptBody::clone(&mail.body));
        let mut text = match secret {
            Inside::Text(text) => *text,
            Inside::Nothing => outside(),
            Inside::Unknown => {
                let is_signed = mail.read.message.protection == Some(MessageProtection::Signed);
                Text {
                    people: is_signed.then(People::default),
                    ..outside()
                }
            }
        };
        let (own, others) = (&mail.names.references, &mail.names.in_reply_to);
        text.internet_id.clone_from(&mail.names.internet_id);
        text.references = references(own.clone(), others.clone());
        let has_pictures = text.content.to_ascii_lowercase().contains("cid:");
        text.parts.retain_mut(|part| {
            let goes_along =
                kind == AnswerKind::Forward || has_pictures && part.content_id.is_some();
            if goes_along && part.bytes.is_none() {
                part.bytes = mail.file(&part.id);
            }
            goes_along && part.bytes.is_some()
        });
        build_answer(mail.to_read(), text, kind, &from, &aliases, signature)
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

/// What is known of the answer to a message that came as `secret`, of which
/// `lacks_part` says that only a part was encrypted.
fn first_kept(secret: Option<&Secret>, lacks_part: bool, kind: AnswerKind) -> Kept {
    let left_out = secret.and_then(|secret| secret.left_out);
    Kept {
        is_secret: secret.is_some() && left_out.is_none(),
        left_out: left_out.or(lacks_part.then_some(LeftOut::Part)),
        // Only an answer goes back to whoever sent it.
        is_unsigned: kind != AnswerKind::Forward && secret.is_some_and(|one| one.is_unsigned),
        answers_smime: secret.and_then(|secret| secret.is_smime),
        is_answer: secret.is_some(),
        ..Kept::default()
    }
}

#[allow(clippy::too_many_lines, reason = "one step after the other")]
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
    let is_told_inside = |subject: &Subject| *subject != summary.subject;
    let hides_subject = summary.hides_subject
        || text.is_subject_hidden && text.subject.as_ref().is_some_and(is_told_inside);
    let subject = text.subject.unwrap_or_else(|| summary.subject.clone());
    let people = text.people.unwrap_or(People {
        reply_to: text.reply_to,
        to: message.to,
        cc: message.cc,
    });
    let original = Original {
        from: summary.from.clone(),
        sender: summary.sender.clone(),
        reply_to: people.reply_to,
        to: people.to,
        cc: people.cc,
        list_post: None,
        subject,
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
    let secret = text.secret;
    let left_out = secret.as_ref().and_then(|secret| secret.left_out);
    let is_secret = secret.is_some() && left_out.is_none();
    let mut quote = if hides_subject && !is_secret {
        // What is quoted here goes readable, too, so it says nothing of the hidden subject.
        Quote::new(&covered(&original), kind)
    } else {
        Quote::new(&original, kind)
    };
    let is_left_out = left_out.is_some();
    let mut protection = first_kept(secret.as_ref(), text.lacks_part, kind);
    protection.hidden_subject = hides_subject.then(|| HiddenSubject::of(&original, kind));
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
            let id = next_id(&fresh);
            if is_secret {
                protection.secret_files.push(id);
            }
            fresh.push(Fresh {
                id,
                name: part.name,
                media_type: part.media_type,
                size: part.size,
                content_id: part.content_id.filter(|_| is_shown),
                // What was inside a protected message is on no server.
                origin: (part.bytes.is_none() && !is_inside(&part.id)).then(|| Origin {
                    account: summary.account,
                    message: summary.server_id.clone(),
                    attachment: part.id,
                }),
                bytes: part.bytes,
                stored: None,
                is_sealed: false,
                sha256: None,
                hidden: None,
            });
        }
    }
    embedded(pictures, &mut fresh);
    draft.quote = (!is_left_out).then_some(quote);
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
            thread: Thread::default(),
            sender_only,
            quote_from: author.map(|who| who.label().to_owned()).unwrap_or_default(),
            quote_at: Some(sent_at),
            // Found out when it is shown.
            missing: Missing::default(),
            protection,
        },
        draft,
        fresh,
        row: None,
        is_copy: false,
        is_deleted: false,
        is_secret: false,
    }
}

/// Opens a message in Drafts. When it is `here` already, that one is opened if it has something the
/// server does not, or is as the server has it, or the server cannot be asked; otherwise it was changed
/// on another device and is read anew. While the server is asked the user may open and change the one
/// that is here, so whether it makes room is decided by the hub ([`Found::Newer`]).
pub(super) async fn message<M: Mailbox>(
    here_is: Stock,
    client: GraphClient<M>,
    server_id: ServerId,
    here: Option<my_mail_model::DraftId>,
    unmade: Vec<(my_mail_model::DraftId, DraftKey)>,
    from: Sender,
    known: Known,
) -> Result<Option<Found>, Trouble> {
    let store = here_is.store.clone();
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
        let fetched = fetch(
            &store,
            &client,
            server_id.clone(),
            from.clone(),
            known.clone(),
        );
        return match fetched.await {
            Ok(Some(fetched)) => {
                let opening = keep(&store, fetched).await?;
                Ok(Some(Found::Ready(Box::new(opening))))
            }
            Ok(None) => Ok(None),
            Err(Trouble::Encrypted) => own_message(here_is, client, server_id, from, known).await,
            Err(error) => Err(error),
        };
    };
    let is_ahead = row.saved_revision < row.revision
        || row.dropped
        || row.outbox.is_some()
        || row.protection != my_mail_store::Protection::None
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
    let opening = stored(here_is, row.id, sender, known).await?;
    Ok(opening.map(|opening| {
        Found::Ready(Box::new(Opening {
            is_deleted,
            ..opening
        }))
    }))
}

/// Opens an encrypted draft in Drafts at Microsoft, when it is ours.
async fn own_message<M: Mailbox>(
    here_is: Stock,
    client: GraphClient<M>,
    server_id: ServerId,
    from: Sender,
    known: Known,
) -> Result<Option<Found>, Trouble> {
    let Some(id) = graph_id(&server_id) else {
        return Ok(None);
    };
    let store = &here_is.store;
    // First how it is seen, then what it is: were it changed in between, it counts as changed later.
    let Looks::Draft(seen) = AtMicrosoft::look(&client, store, from.account, &id).await? else {
        return Ok(None);
    };
    let bytes = AtMicrosoft::whole(&client, &id).await?;
    let size = bytes.len() as u64;
    let payload = own_draft::payload_of(bytes.clone()).await?;
    let payload = payload.ok_or(Trouble::Encrypted)?;
    let closed = own_draft::read(bytes).await?;
    if let Some(name) = closed.internet_id()
        && let Some(draft) = store
            .draft_of_version(from.account, name.clone(), size)
            .await?
    {
        return Ok(Some(Found::Ours(draft)));
    }
    let inside = closed.open(here_is.protects.as_deref(), true).await?;
    let place = own_draft::Place {
        id: server_id,
        is_there: !seen.is_deleted,
        is_deleted: seen.is_deleted,
        size,
        remote: Some(remote_at_office(payload, &seen)),
    };
    let name = from.address.address().to_string();
    own_draft::keep(here_is, name, inside, place, from, known).await
}

/// Opens a message in Drafts of a server where each version is a message of its own, so that one that is `here` is as it is there.
#[allow(clippy::too_many_lines, reason = "one step after the other")]
pub(super) async fn version<M: Mailbox>(
    here_is: Stock,
    client: Client<M>,
    server_id: ServerId,
    here: Option<my_mail_model::DraftId>,
    from: Sender,
    known: Known,
) -> Result<Option<Found>, Trouble> {
    if let Some(draft) = here {
        let sender = |account| (account == from.account).then_some(from);
        let opening = stored(here_is, draft, sender, known).await?;
        return Ok(opening.map(|opening| Found::Ready(Box::new(opening))));
    }
    let store = here_is.store.clone();
    let account = from.account;
    let mailbox = match &client {
        Client::Imap(mailbox) => Some(mailbox),
        _ => None,
    };
    let drafts = folder_at(&store, account, mailbox, FolderRole::Drafts).await?;
    let bin = folder_at(&store, account, mailbox, FolderRole::DeletedItems).await?;
    let record = client.message(&server_id).await;
    let Some(record) = record.map_err(|error| Trouble::Server(error.into_error()))? else {
        return Ok(None);
    };
    let Some(body) = client.body(&server_id).await.map_err(Trouble::Server)? else {
        return Ok(None);
    };
    if !body.is_whole {
        return Err(Trouble::Partial);
    }
    let is_encrypted =
        body.is_protected && record.message.protection == Some(MessageProtection::Encrypted);
    let names = body.names.clone();
    let size = names.as_ref().and_then(|names| names.size);
    let size = size.or(record.message.size);
    let name = names.as_ref().and_then(|names| names.internet_id.clone());
    if let (Some(name), Some(size)) = (name, size)
        && let Some(draft) = store.draft_of_version(account, name, size).await?
    {
        return Ok(Some(Found::Ours(draft)));
    }
    let (is_there, is_deleted, remote) = match (&client, &record.place) {
        (Client::Gmail(mailbox), _) => {
            let at = GmailPost::new(mailbox).draft_of(&server_id).await?;
            if at.is_none() && !record.message.draft {
                // It was sent.
                return Ok(None);
            }
            (at.is_some(), false, at.map(|at| at.to_text()))
        }
        (_, Some(Whereabouts::Folder(folder))) => {
            let is_in = |known: &Option<ServerId>| known.as_ref() == Some(folder);
            (is_in(&drafts), is_in(&bin), None)
        }
        (_, Some(Whereabouts::Places(places))) => {
            let is_aside = places.contains(Place::Bin) || places.contains(Place::Spam);
            let is_there = places.contains(Place::Drafts) && !is_aside;
            (is_there, places.contains(Place::Bin), None)
        }
        _ => (false, false, None),
    };
    if is_encrypted {
        if !is_there && !is_deleted {
            // Anybody can encrypt something for our key. A draft of ours lies in Drafts.
            return Err(Trouble::Encrypted);
        }
        let closed = own_draft::fetch(&client, &server_id).await?;
        let inside = closed.open(here_is.protects.as_deref(), false).await?;
        let place = own_draft::Place {
            id: server_id,
            is_there,
            is_deleted,
            size: size.unwrap_or_default(),
            remote,
        };
        let name = from.address.address().to_string();
        return own_draft::keep(here_is, name, inside, place, from, known).await;
    }
    // Who is in Bcc and what it answers would be lost with the next version.
    let names = names.ok_or(Trouble::Unreadable)?;
    let parts = all_parts(&client, &server_id).await?;
    // A signature, or an encrypted part, would be lost with it: such a draft stays, and this is another.
    let is_replaced = is_there && !body.is_protected;
    let version = names.internet_id.clone().zip(size);
    let version = version.filter(|_| is_replaced);
    let version = version.map(|(internet_id, size)| NewDraftCopy {
        internet_id,
        size,
        // These two are filled in with its files.
        revision: 1,
        files: Vec::new(),
        is_readable: true,
        remote,
    });
    let html = match body.kind {
        BodyKind::Html => body.content,
        BodyKind::Text => html_of_text(&body.content),
    };
    let list = |people: &[Person]| -> Vec<String> {
        let entries = people.iter().map(my_mail_compose::RecipientEntry::from);
        entries.map(|entry| entry.to_string()).collect()
    };
    let message = &record.message;
    let fields = Fields {
        subject: message.subject.as_str().to_owned(),
        to: list(&message.to),
        cc: list(&message.cc),
        bcc: list(&body.bcc),
        importance: importance_number(message.importance),
        thread: Thread::named(&names.in_reply_to, &names.references),
        ..Fields::default()
    };
    let (read, parts) = read_text(&fields, &html, from, known, parts).await?;
    let fetched = Fetched {
        account,
        fields,
        html,
        copy: ServerCopy {
            id: server_id,
            seen_at: None,
            seen: None,
        },
        parts,
        read,
        is_deleted,
        is_apart: version.is_none(),
        version,
    };
    Ok(Some(Found::Ready(Box::new(keep(&store, fetched).await?))))
}

/// Reads the text of a draft of the server's. Of its parts only what the text shows is a picture of it: any other is a file to see, or it
/// would be hidden, and left out when the mail is sent.
pub(super) async fn read_text(
    fields: &Fields,
    html: &str,
    from: Sender,
    known: Known,
    parts: Vec<Part>,
) -> Result<(Revived, Vec<Part>), Trouble> {
    let (fields, html) = (fields.clone(), html.to_owned());
    let (read, shown) = tokio::task::spawn_blocking(move || {
        let read = revive_text(&fields, &html, from, &known);
        let shown = read.draft.body().inline_parts;
        (read, shown)
    })
    .await
    .map_err(|_| stopped())?;
    let parts = parts.into_iter().map(|part| Part {
        content_id: part.content_id.filter(|id| shown.contains(id)),
        ..part
    });
    Ok((read, parts.collect()))
}

/// A text without any markup, as HTML.
pub(super) fn html_of_text(text: &str) -> String {
    my_mail_compose::Body::new(&Fragment::from_text(text), None, None).html
}

/// The text of a draft of the server's, as HTML.
fn html_of(body: &MessageBody) -> String {
    match &body.content {
        BodyContent::Html(html) => html.clone(),
        BodyContent::Text(text) => html_of_text(text),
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

/// Whether a message at Microsoft is encrypted, by all of it.
async fn is_closed<M: Mailbox>(
    client: &GraphClient<M>,
    id: &my_mail_graph::MessageId,
) -> Result<bool, Trouble> {
    let bytes = AtMicrosoft::whole(client, id).await?;
    Ok(own_draft::payload_of(bytes).await?.is_some())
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
    let files = parts
        .iter()
        .map(|part| (&*part.media_type, part.name.as_str()));
    let protection = protected_by(files);
    let (read, parts) = read_text(&fields, &html, from, known, parts).await?;
    // With a text beside it, it is only a file that somebody attached.
    let has_text = read.draft.quote.is_some() || !read.draft.written.text().trim().is_empty();
    let is_named_closed = parts.iter().any(|part| is_named_closed(part.name.as_str()));
    if !has_text
        && (protection == Some(MessageProtection::Encrypted)
            || is_named_closed && is_closed(client, &id).await?)
    {
        return Err(Trouble::Encrypted);
    }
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
        version: None,
        // The next saving would take its signature or its encrypted part away: it stays, and this is another.
        is_apart: protection.is_some(),
    }))
}

impl Fetched {
    /// Whether it is opened as a copy, which is a new draft: it is too long to be written back whole, or cannot be found there again.
    pub(super) const fn is_cut(&self) -> bool {
        self.read.is_cut || self.is_apart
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
        version,
        is_apart: _,
    } = fetched;
    let mut opening = Opening {
        draft: read.draft,
        extra: Extra::of(&fields),
        fresh: Vec::new(),
        row: None,
        is_copy: is_cut,
        is_deleted,
        is_secret: false,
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
                is_sealed: false,
                sha256: None,
                hidden: None,
            });
        }
        embedded(read.embedded, &mut opening.fresh);
        opening.draft.attachments = opening.fresh.iter().map(Fresh::attachment).collect();
        return Ok(opening);
    }
    let message = copy.id.clone();
    let new = NewDraft {
        account,
        key: new_key(),
        fields: Fields {
            signature: super::record::mark(&opening.draft.signature),
            ..fields
        }
        .write(),
        body: html,
        server: Some(copy),
    };
    let is_version = version.is_some();
    let files = parts.into_iter().map(|part| NewDraftFile {
        name: part.name,
        media_type: part.media_type,
        size: part.size,
        content_id: part.content_id,
        sealed_for: None,
        copy: None,
        server_id: (!is_version).then(|| part.id.clone()),
        // The next version has it too: it is fetched from this one.
        origin: is_version.then(|| Origin {
            account,
            message: message.clone(),
            attachment: part.id,
        }),
        hidden: None,
    });
    let draft = if let Some(version) = version {
        let files = files.collect();
        store.add_opened_draft(new, files, version).await?
    } else {
        let draft = store.add_draft(new).await?;
        for file in files {
            store.add_draft_file(draft, file).await?;
        }
        draft
    };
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
    here_is: Stock,
    draft: my_mail_model::DraftId,
    sender: impl FnOnce(AccountId) -> Option<Sender>,
    known: Known,
) -> Result<Option<Opening>, Trouble> {
    let Stock { store, protects } = here_is;
    let Some((row, text)) = store.draft_and_text(draft).await? else {
        return Ok(None);
    };
    let body = closing::text(protects.as_ref(), text).await;
    let body = body.map_err(|error| match error {
        NotClosed::Store(error) => Trouble::Store(error),
        NotClosed::Keys(error) => Trouble::Closed(error),
        _ => Trouble::Unreadable,
    })?;
    // Nothing of it was kept before my-mail ended: it says so.
    let is_lost = body.is_none();
    let body = body.unwrap_or_default();
    let Some(from) = sender(row.account).filter(|_| !row.dropped) else {
        return Ok(None);
    };
    let fields = Fields::read(&row.fields);
    let mut extra = Extra::of(&fields);
    extra.missing.text |= is_lost;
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
        is_secret: false,
    }))
}

/// Where the content of a picture in the text is.
#[derive(Debug, Clone)]
pub(super) enum PictureAt {
    /// In memory.
    Here(Vec<u8>),
    /// A copy on this computer.
    Stored(String),
    /// The same, encrypted.
    Closed(Box<DraftFile>),
    /// An attachment on the server.
    Server(Origin),
}

/// Where the picture `file` of a stored draft is.
pub(super) fn picture_of(row: &DraftRow, file: &DraftFile) -> Option<PictureAt> {
    if file.stored.is_some() && file.sealed_size.is_some() {
        return Some(PictureAt::Closed(Box::new(file.clone())));
    }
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
    closer: Option<Closer>,
    at: PictureAt,
) -> Option<my_mail_pictures::Picture> {
    let limit = my_mail_pictures::MAX_PICTURE_BYTES as u64;
    let bytes = match at {
        PictureAt::Here(bytes) => bytes,
        PictureAt::Closed(file) => {
            let read = closer?.read(&file).await;
            read.inspect_err(|error| tracing::warn!(%error, "a picture of a draft stays closed"))
                .ok()?
        }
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
            is_protected: false,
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
