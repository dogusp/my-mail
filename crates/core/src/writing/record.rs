//! How a mail being written is written down, and how it goes to Microsoft Graph.
//!
//! In the store a draft is its text, as the HTML it is sent with, and everything else as JSON
//! ([`Fields`]). The HTML is what the server gets too, so there is one form to test: what
//! [`SavedBody::read`] takes apart. A recipient that is no address is only in the JSON, as it was typed.
//!
//! A message on its way is written as [`OutboxRow`]. A state nobody can read (a newer version, a
//! damaged file) is read as "it may have been sent", which never sends anything.

use my_mail_compose::{
    AnswerKind, Answering, Attachment, AttachmentId, AttemptId, DraftSignature, EmbeddedPicture,
    FailureReason, Field, Fragment, MessageIdHeader, OutboxItem, PictureSource, Recipient,
    RecipientEntry, RecipientGroup, RecipientList, Record, SavedBody, Sender, SignatureId, State,
    ThreadHeaders, Wait, parse_address_list,
};
use my_mail_graph::{BodyContent, Importance as GraphImportance, Mailbox as GraphMailbox};
use my_mail_model::{
    Account, ContactGroupId, Importance, InternetId, MessageId, ServerId, Subject, Timestamp,
    address_key,
};
use my_mail_store::{Agreed, DraftFile, DraftRow, OutboxRow, ParcelRow, ParcelState};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::view::{DraftKind, Missing};

/// Everything of a draft but its text and its files.
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub(super) struct Fields {
    pub(super) subject: String,
    pub(super) to: Vec<String>,
    pub(super) cc: Vec<String>,
    pub(super) bcc: Vec<String>,
    /// Which of these people came as a group.
    pub(super) groups: Vec<GroupMark>,
    /// Whom a plain reply would go to, in an answer to everybody.
    pub(super) sender_only: Vec<String>,
    pub(super) signature: SignatureMark,
    pub(super) importance: i8,
    pub(super) answers: Option<Answered>,
    /// What a draft another program wrote says of its conversation: which message of ours it answers is not known.
    pub(super) thread: Thread,
    pub(super) quote_from: String,
    /// In Unix milliseconds.
    pub(super) quote_at: Option<i64>,
    /// The text is longer than a mail can be: it stays on this computer until it is shorter.
    pub(super) is_too_long: bool,
    /// It is no mail of the user's, but a copy of one that was made past the store and is to be thrown away.
    pub(super) is_past: bool,
    /// Of which texts a part is missing.
    pub(super) missing: Missing,
    /// What the user said of its encryption.
    pub(super) protection: super::guard::Kept,
}

/// A group of contacts in a field. Its people stand in the field like everybody else, one text each, so whoever reads only these misses
/// nobody; this says which of them are the group.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct GroupMark {
    field: FieldWord,
    /// Where in the field its first one stands, and how many there are.
    at: usize,
    people: usize,
    id: i64,
    name: String,
    #[serde(default)]
    left_out: Vec<String>,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
enum FieldWord {
    To,
    Cc,
    Bcc,
}

impl From<Field> for FieldWord {
    fn from(field: Field) -> Self {
        match field {
            Field::To => Self::To,
            Field::Cc => Self::Cc,
            Field::Bcc => Self::Bcc,
        }
    }
}

impl GroupMark {
    /// The group with `people`, the texts it marks. `None` when these are not what was written.
    fn read(&self, people: &[String]) -> Option<RecipientGroup> {
        let one = |text: &String| match parse_address_list(text).entries.as_slice() {
            [RecipientEntry::Valid(one)] => Some(one.clone()),
            _ => None,
        };
        let id = ContactGroupId::from_raw(self.id)?;
        let people = people.iter().map(one).collect::<Option<Vec<_>>>()?;
        let left_out = self.left_out.iter().filter_map(one);
        let group = RecipientGroup::new(id, &self.name, people, left_out);
        (!group.people().is_empty()).then_some(group)
    }
}

/// What the signature in the text is.
#[derive(Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(super) enum SignatureMark {
    #[default]
    None,
    Kept(i64),
    Changed,
    Removed,
}

/// The message a draft answers.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub(super) struct Answered {
    pub(super) kind: AnswerWord,
    /// The account whose message it is.
    pub(super) account: String,
    /// Our number of it.
    pub(super) message: i64,
    /// The server's id, from which it makes the answer; so replies stay in their conversation.
    pub(super) server_id: String,
    /// The same for a mail that is made here: what it says of its conversation itself.
    #[serde(default)]
    pub(super) thread: Thread,
}

/// `In-Reply-To` and `References` of an answer, as they are written in its header.
#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub(super) struct Thread {
    in_reply_to: Option<String>,
    references: Vec<String>,
}

impl std::fmt::Debug for Thread {
    /// How many: ids name servers and sometimes people.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Thread({} references)", self.references.len())
    }
}

impl Thread {
    /// Of a draft at a server, as it says it itself.
    pub(super) fn named(in_reply_to: &[InternetId], references: &[InternetId]) -> Self {
        let text = |id: &InternetId| format!("<{}>", id.as_str());
        Self {
            in_reply_to: in_reply_to.first().map(text),
            references: references.iter().map(text).collect(),
        }
    }
}

impl From<&ThreadHeaders> for Thread {
    fn from(headers: &ThreadHeaders) -> Self {
        let text = |id: &MessageIdHeader| id.as_str().to_owned();
        Self {
            in_reply_to: headers.in_reply_to.as_ref().map(text),
            references: headers.references.iter().map(text).collect(),
        }
    }
}

impl From<&Thread> for ThreadHeaders {
    /// What is no id is left out.
    fn from(thread: &Thread) -> Self {
        let id = |text: &String| text.parse().ok();
        Self {
            in_reply_to: thread.in_reply_to.as_ref().and_then(id),
            references: thread.references.iter().filter_map(id).collect(),
        }
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub(super) enum AnswerWord {
    Reply,
    ReplyAll,
    Forward,
}

impl From<AnswerKind> for AnswerWord {
    fn from(kind: AnswerKind) -> Self {
        match kind {
            AnswerKind::Reply => Self::Reply,
            AnswerKind::ReplyAll => Self::ReplyAll,
            AnswerKind::Forward => Self::Forward,
        }
    }
}

impl From<AnswerWord> for AnswerKind {
    fn from(kind: AnswerWord) -> Self {
        match kind {
            AnswerWord::Reply => Self::Reply,
            AnswerWord::ReplyAll => Self::ReplyAll,
            AnswerWord::Forward => Self::Forward,
        }
    }
}

impl AnswerWord {
    pub(super) const fn for_graph(self) -> my_mail_graph::AnswerKind {
        match self {
            Self::Reply => my_mail_graph::AnswerKind::Reply,
            Self::ReplyAll => my_mail_graph::AnswerKind::ReplyAll,
            Self::Forward => my_mail_graph::AnswerKind::Forward,
        }
    }
}

/// What a draft is, by what it answers.
pub(super) fn kind_of(draft: &my_mail_compose::Draft) -> DraftKind {
    match draft.answering.as_ref().map(|answering| answering.kind) {
        None => DraftKind::New,
        Some(AnswerKind::Reply) => DraftKind::Reply,
        Some(AnswerKind::ReplyAll) => DraftKind::ReplyAll,
        Some(AnswerKind::Forward) => DraftKind::Forward,
    }
}

/// A field as it is written: one text for each entry, and for each of a group's people.
pub(super) fn written(list: &RecipientList) -> Vec<String> {
    let texts = |entry: &RecipientEntry| match entry {
        RecipientEntry::Group(group) => group.people().iter().map(ToString::to_string).collect(),
        entry => vec![entry.to_string()],
    };
    list.entries().iter().flat_map(texts).collect()
}

/// Where the groups of a draft stand in its fields as [`written`] writes them.
pub(super) fn marked(draft: &my_mail_compose::Draft) -> Vec<GroupMark> {
    let mut marks = Vec::new();
    let fields = [
        (Field::To, &draft.to),
        (Field::Cc, &draft.cc),
        (Field::Bcc, &draft.bcc),
    ];
    for (field, list) in fields {
        let mut at = 0;
        for entry in list.entries() {
            let RecipientEntry::Group(group) = entry else {
                at += 1;
                continue;
            };
            let people = group.people().len();
            if people > 0 {
                marks.push(GroupMark {
                    field: field.into(),
                    at,
                    people,
                    id: group.id().raw(),
                    name: group.name().as_str().to_owned(),
                    left_out: group.left_out().iter().map(ToString::to_string).collect(),
                });
            }
            at += people;
        }
    }
    marks
}

/// A field as it was written. A person's text is one entry each.
pub(super) fn read_list(list: &[String]) -> RecipientList {
    list.iter()
        .flat_map(|text| parse_address_list(text).entries)
        .collect()
}

impl Fields {
    /// A field as it was written, with its groups. A mark that doesn't fit is passed over: then they are people.
    fn field(&self, field: Field) -> RecipientList {
        let texts = match field {
            Field::To => &self.to,
            Field::Cc => &self.cc,
            Field::Bcc => &self.bcc,
        };
        let mut list = RecipientList::new();
        let mut at = 0;
        while let Some(text) = texts.get(at) {
            let mut marks = self.groups.iter();
            let mark = marks.find(|mark| mark.field == field.into() && mark.at == at);
            let group = mark.filter(|mark| mark.people > 0).and_then(|mark| {
                let end = at.checked_add(mark.people)?;
                Some((mark.read(texts.get(at..end)?)?, end))
            });
            if let Some((group, end)) = group {
                list.push(group);
                at = end;
            } else {
                list.extend(parse_address_list(text).entries);
                at += 1;
            }
        }
        list
    }

    pub(super) fn read(json: &str) -> Self {
        serde_json::from_str(json).unwrap_or_else(|error| {
            // Its text is still there; that is what must not be lost.
            tracing::error!(line = error.line(), "the fields of a draft cannot be read");
            Self::default()
        })
    }

    pub(super) fn write(&self) -> String {
        // Only texts and numbers: this cannot fail.
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The people, everybody once.
    pub(super) fn people(&self) -> Vec<RecipientEntry> {
        let mut all = RecipientList::new();
        for list in [&self.to, &self.cc, &self.bcc] {
            all.extend(read_list(list).entries().iter().cloned());
        }
        all.entries().to_vec()
    }

    /// Whether nobody else sees that `who` gets it.
    pub(super) fn is_only_in_bcc(&self, who: &Recipient) -> bool {
        let is_in = |list: &[String]| {
            let list = read_list(list);
            list.recipients().any(|one| one.key() == who.key())
        };
        is_in(&self.bcc) && !is_in(&self.to) && !is_in(&self.cc)
    }

    /// Whether somebody was typed as a recipient who is no address yet. The server's version lacks that.
    pub(super) fn has_loose_recipient(&self) -> bool {
        let mut lists = [&self.to, &self.cc, &self.bcc].into_iter();
        lists.any(|list| read_list(list).invalid().next().is_some())
    }

    /// The draft for Microsoft Graph with this text: what no address is stays here, and so does a subject that is hidden.
    pub(super) fn for_graph(&self, body: &str) -> my_mail_graph::Draft {
        let mut seen = std::collections::HashSet::new();
        let mut people = |list: &[String]| -> Vec<GraphMailbox> {
            read_list(list)
                .recipients()
                .filter(|person| seen.insert(person.key()))
                .map(|person| GraphMailbox {
                    name: person.name().as_str().to_owned(),
                    address: person.address().to_string(),
                })
                .collect()
        };
        my_mail_graph::Draft {
            subject: self.protection.subject_outside(&self.subject).to_owned(),
            body: BodyContent::Html(body.to_owned()),
            to: people(&self.to),
            cc: people(&self.cc),
            bcc: people(&self.bcc),
            reply_to: Vec::new(),
            importance: match self.importance {
                ..=-1 => GraphImportance::Low,
                0 => GraphImportance::Normal,
                1.. => GraphImportance::High,
            },
            read_receipt: false,
        }
    }
}

/// The importance as it is written.
pub(super) const fn importance_number(importance: Importance) -> i8 {
    match importance {
        Importance::Low => -1,
        Importance::Normal => 0,
        Importance::High => 1,
    }
}

const fn importance(number: i8) -> Importance {
    match number {
        ..=-1 => Importance::Low,
        0 => Importance::Normal,
        1.. => Importance::High,
    }
}

/// Whom mail of `account` is from.
pub(super) fn sender(account: &Account) -> Sender {
    Sender {
        account: account.id,
        address: Recipient::new(account.display_name.as_str(), account.address.clone()),
    }
}

/// A file as the compose crate knows it.
pub(super) fn attachment(file: &DraftFile) -> Attachment {
    Attachment {
        id: AttachmentId(file.id),
        name: file.name.clone(),
        size: file.size,
        content_id: file.content_id.clone(),
    }
}

/// A stored draft, read again.
pub(super) struct Revived {
    pub(super) draft: my_mail_compose::Draft,
    /// Pictures another program put into the text; they have to become files.
    pub(super) embedded: Vec<EmbeddedPicture>,
    /// The end is missing: it must not be written over what it was read from.
    pub(super) is_cut: bool,
}

/// Reads a draft from what is stored of it. Blocks: it sanitises.
pub(super) fn revive(
    row: &DraftRow,
    fields: &Fields,
    body: &str,
    from: Sender,
    known: &[(SignatureId, Fragment)],
) -> Revived {
    let files = row.files.iter().filter(|file| !file.dropped);
    let saved = SavedBody::read_own(body);
    revive_saved(fields, saved, from, known, files.map(attachment).collect())
}

/// The same for one that comes from the server and is not stored yet.
pub(super) fn revive_text(
    fields: &Fields,
    body: &str,
    from: Sender,
    known: &[(SignatureId, Fragment)],
) -> Revived {
    revive_saved(fields, SavedBody::read(body), from, known, Vec::new())
}

fn revive_saved(
    fields: &Fields,
    saved: SavedBody,
    from: Sender,
    known: &[(SignatureId, Fragment)],
    attachments: Vec<Attachment>,
) -> Revived {
    let signature = match (fields.signature, saved.signature) {
        (SignatureMark::Removed, _) => DraftSignature::Removed,
        (SignatureMark::Kept(id), Some(content)) if !content.is_empty() => DraftSignature::Kept {
            id: SignatureId(id),
            content,
        },
        (SignatureMark::Changed, Some(content)) => DraftSignature::Changed(content),
        // A draft of the server's, which says nothing of ours.
        (SignatureMark::None, Some(content)) => DraftSignature::restored(content, known),
        (_, _) => DraftSignature::None,
    };
    let answering = fields.answers.as_ref().and_then(|answers| {
        Some(Answering {
            kind: answers.kind.into(),
            message: MessageId::from_raw(answers.message)?,
            headers: ThreadHeaders::from(&answers.thread),
        })
    });
    Revived {
        is_cut: saved.written.is_cut,
        embedded: saved.embedded,
        draft: my_mail_compose::Draft {
            to: fields.field(Field::To),
            cc: fields.field(Field::Cc),
            bcc: fields.field(Field::Bcc),
            subject: Subject::new(&fields.subject),
            written: saved.written.fragment,
            signature,
            quote: saved.quote,
            attachments,
            importance: importance(fields.importance),
            answering,
            ..my_mail_compose::Draft::new(from, DraftSignature::None)
        },
    }
}

/// The signature's mark.
pub(super) const fn mark(signature: &DraftSignature) -> SignatureMark {
    match signature {
        DraftSignature::None => SignatureMark::None,
        DraftSignature::Kept { id, .. } => SignatureMark::Kept(id.0),
        DraftSignature::Changed(_) => SignatureMark::Changed,
        DraftSignature::Removed => SignatureMark::Removed,
    }
}

/// The name an editor knows a picture by.
pub(super) fn picture_name(source: &PictureSource) -> String {
    let (kind, what) = match source {
        PictureSource::Inline(id) => ("part", id),
        PictureSource::Remote(url) => ("remote", url),
    };
    let escaped: String = url::form_urlencoded::byte_serialize(what.as_bytes()).collect();
    format!("{PICTURES}{kind}/{escaped}")
}

/// Below what the pictures of the editors are.
const PICTURES: &str = "image://compose/";

/// The picture an editor knows by `name`; `None` for one it did not get from here.
pub(super) fn picture_source(name: &str) -> Option<PictureSource> {
    let (kind, escaped) = name.strip_prefix(PICTURES)?.split_once('/')?;
    // One value without a name, read back the way it was written.
    let what = url::form_urlencoded::parse(format!("x={escaped}").as_bytes())
        .next()?
        .1
        .into_owned();
    match kind {
        "part" => Some(PictureSource::Inline(what)),
        "remote" => Some(PictureSource::Remote(what)),
        _ => None,
    }
}

/// The hash of what a mail says, whatever the markup around it: the subject, the people in each field,
/// and the text with its links and pictures. Exchange writes the HTML it is given in its own form, so
/// this is what tells whether a draft of the server's is what we asked it to write. A change of the
/// formatting alone does not show. `None` for a text that cannot be read whole, or that holds
/// pictures itself, which nothing we write does.
///
/// Blocks: it sanitises.
fn words(
    subject: &str,
    people: [&mut dyn Iterator<Item = &str>; 3],
    body: &BodyContent,
) -> Option<[u8; 32]> {
    let mut hash = Sha256::new();
    let mut add = |part: &str| {
        // Spaces and line ends are the form's.
        let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    };
    add(subject);
    for field in people {
        let field: std::collections::BTreeSet<String> = field.map(address_key).collect();
        add(&field.into_iter().collect::<Vec<_>>().join(","));
    }
    let html = match body {
        BodyContent::Text(text) => {
            add(text);
            return Some(hash.finalize().into());
        }
        BodyContent::Html(html) => html,
    };
    let saved = SavedBody::read(html);
    if saved.written.is_cut || !saved.embedded.is_empty() {
        return None;
    }
    let (signature, quote) = (saved.signature.as_ref(), saved.quote.as_ref());
    let texts = [
        Some(saved.written.fragment.text()),
        signature.map(Fragment::text),
        quote.map(my_mail_compose::Quote::text),
    ];
    // In one: which of them is which is said by classes, which may get lost.
    add(&texts.into_iter().flatten().collect::<Vec<_>>().join(" "));
    let pictures = saved.written.fragment.pictures().iter();
    let pictures = pictures
        .chain(signature.into_iter().flat_map(Fragment::pictures))
        .chain(quote.into_iter().flat_map(my_mail_compose::Quote::pictures));
    for picture in pictures {
        add(&picture_name(picture));
    }
    Some(hash.finalize().into())
}

/// The [`words`] of a draft for the server. Blocks.
pub(super) fn words_sent(draft: &my_mail_graph::Draft) -> Option<[u8; 32]> {
    let of = |people: &'_ [GraphMailbox]| -> Vec<String> {
        people.iter().map(|person| person.address.clone()).collect()
    };
    let (to, cc, bcc) = (of(&draft.to), of(&draft.cc), of(&draft.bcc));
    words(
        &draft.subject,
        [
            &mut to.iter().map(String::as_str),
            &mut cc.iter().map(String::as_str),
            &mut bcc.iter().map(String::as_str),
        ],
        &draft.body,
    )
}

/// The [`words`] of a message as the server says it. Blocks.
pub(super) fn words_there(
    record: &my_mail_graph::MessageRecord,
    body: &my_mail_graph::MessageBody,
) -> Option<[u8; 32]> {
    words(
        &record.subject,
        [
            &mut record.to.iter().map(|person| &*person.address),
            &mut record.cc.iter().map(|person| &*person.address),
            &mut body.bcc.iter().map(|person| &*person.address),
        ],
        &body.content,
    )
}

/// The hash of what the server says of a draft. A new date alone is no change by somebody.
pub(super) fn seen(
    record: &my_mail_graph::MessageRecord,
    body: &my_mail_graph::MessageBody,
) -> [u8; 32] {
    let mut hash = Sha256::new();
    let mut add = |part: &str| {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    };
    add(&record.subject);
    for (field, people) in [("to", &record.to), ("cc", &record.cc), ("bcc", &body.bcc)] {
        add(field);
        for person in people {
            add(&address_key(&person.address));
        }
    }
    match &body.content {
        BodyContent::Html(content) | BodyContent::Text(content) => add(content),
    }
    hash.finalize().into()
}

/// The first server id that is one.
pub(super) fn graph_id(id: &ServerId) -> Option<my_mail_graph::MessageId> {
    my_mail_graph::MessageId::from_stored(id.as_str())
}

/// The words for why a message was not sent.
const REASONS: [(FailureReason, &str); 20] = [
    (FailureReason::RecipientRefused, "recipient"),
    (FailureReason::TooLarge, "too_large"),
    (FailureReason::SendingNotAllowed, "not_allowed"),
    (FailureReason::FromRefused, "from"),
    (FailureReason::InternationalAddress, "international"),
    (FailureReason::AttachmentFailed, "attachment"),
    (FailureReason::FileDamaged, "file_damaged"),
    (FailureReason::Refused, "refused"),
    (FailureReason::TriedTooOften, "too_often"),
    (FailureReason::SentElsewhere, "sent_elsewhere"),
    (FailureReason::DeletedElsewhere, "deleted_elsewhere"),
    (FailureReason::GoneFromServer, "gone_from_server"),
    (FailureReason::NotAsAgreed, "not_agreed"),
    (FailureReason::KeyringLocked, "keyring_locked"),
    (FailureReason::NoKeyring, "no_keyring"),
    (FailureReason::KeyLocked, "key_locked"),
    (FailureReason::KeyUnusable, "key_unusable"),
    (FailureReason::KeyOver, "key_over"),
    (FailureReason::RecipientKey, "recipient_key"),
    (FailureReason::NoEncryption, "no_encryption"),
];

/// The word for a reason, as it is written down.
pub(super) fn reason_word(reason: FailureReason) -> &'static str {
    let word = REASONS.iter().find(|(known, _)| *known == reason);
    word.map_or("refused", |(_, word)| word)
}

/// The reason a word stands for.
pub(super) fn reason_of(word: &str) -> Option<FailureReason> {
    let known = REASONS.iter().find(|(_, known)| *known == word);
    known.map(|(reason, _)| *reason)
}

/// A message on its way, for the store.
pub(super) fn write_outbox(item: &OutboxItem, queued_at: Timestamp, agreed: Agreed) -> OutboxRow {
    let Record {
        state,
        attempts,
        counted,
        unanswered,
        uploads_pending,
    } = item.record();
    let state = match state {
        State::Held { until } => format!("held:{}", until.unix_millis()),
        State::Queued(Wait::Nothing) => "queued".to_owned(),
        State::Queued(Wait::Connection) => "queued:connection".to_owned(),
        State::Queued(Wait::SignIn) => "queued:sign_in".to_owned(),
        State::Queued(Wait::Until(time)) => format!("queued:{}", time.unix_millis()),
        State::Queued(Wait::Reached(time)) => format!("queued:reached:{}", time.unix_millis()),
        State::Sending(attempt) => format!("sending:{}", attempt.raw()),
        State::Unknown(attempt) => format!("unknown:{}", attempt.raw()),
        State::Failed(reason) => format!("failed:{}", reason_word(reason)),
        State::Sent => "sent".to_owned(),
        State::TakenBack => "taken_back".to_owned(),
    };
    OutboxRow {
        state,
        attempts,
        counted,
        unanswered,
        uploads_pending,
        queued_at,
        agreed,
    }
}

/// A message as it was written down before my-mail ended, by whatever way it did. Of one that was sealed as `parcels` the mark says whether
/// the last attempt can have sent it; of any other one that was being sent nobody knows.
pub(super) fn read_outbox(row: &OutboxRow, parcels: &[ParcelRow]) -> OutboxItem {
    let state = state(&row.state).unwrap_or_else(|| {
        tracing::error!("where a message of the outbox is cannot be read; it may have been sent");
        State::Unknown(AttemptId::from_raw(row.attempts.max(1)))
    });
    let record = Record {
        state,
        attempts: row.attempts,
        counted: row.counted,
        unanswered: row.unanswered,
        uploads_pending: row.uploads_pending,
    };
    // Of one that goes in several parts, those that are out say nothing of the last attempt.
    let mut left = parcels.iter().filter(|one| one.state != ParcelState::Sent);
    if !parcels.is_empty() && left.all(|one| one.marked_at.is_none()) {
        OutboxItem::restored_unsent(record)
    } else {
        OutboxItem::restored(record)
    }
}

fn state(text: &str) -> Option<State> {
    let (word, rest) = text.split_once(':').unwrap_or((text, ""));
    let time = || rest.parse().ok().map(Timestamp::from_unix_millis);
    let attempt = || rest.parse().ok().map(AttemptId::from_raw);
    Some(match (word, rest) {
        ("held", _) => State::Held { until: time()? },
        ("queued", "") => State::Queued(Wait::Nothing),
        ("queued", "connection") => State::Queued(Wait::Connection),
        ("queued", "sign_in") => State::Queued(Wait::SignIn),
        ("queued", rest) => State::Queued(match rest.strip_prefix("reached:") {
            Some(time) => Wait::Reached(Timestamp::from_unix_millis(time.parse().ok()?)),
            None => Wait::Until(time()?),
        }),
        ("sending", _) => State::Sending(attempt()?),
        ("unknown", _) => State::Unknown(attempt()?),
        ("failed", word) => State::Failed(reason_of(word)?),
        ("sent", "") => State::Sent,
        ("taken_back", "") => State::TakenBack,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use my_mail_compose::{Draft, UndoWindow};
    use proptest::prelude::*;

    use super::*;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    fn row(state: &str, attempts: u32) -> OutboxRow {
        OutboxRow {
            state: state.to_owned(),
            attempts,
            counted: 0,
            unanswered: false,
            uploads_pending: false,
            queued_at: at(1),
            agreed: agreed(),
        }
    }

    fn agreed() -> Agreed {
        Agreed {
            version: 1,
            account: my_mail_model::AccountId::from_bytes([1; 16]).unwrap(),
            files: Vec::new(),
            protection: my_mail_store::Protection::None,
        }
    }

    #[test]
    fn every_state_is_read_as_it_was_written() {
        let one = AttemptId::from_raw(1);
        let states = [
            State::Held { until: at(77) },
            State::Queued(Wait::Nothing),
            State::Queued(Wait::Connection),
            State::Queued(Wait::SignIn),
            State::Queued(Wait::Until(at(5))),
            State::Queued(Wait::Reached(at(6))),
            State::Sending(one),
            State::Unknown(one),
            State::Sent,
            State::TakenBack,
        ];
        let failed = REASONS.map(|(reason, _)| State::Failed(reason));
        for state_was in states.into_iter().chain(failed) {
            let item = OutboxItem::restored(Record {
                state: State::Queued(Wait::Nothing),
                attempts: 1,
                counted: 0,
                unanswered: false,
                uploads_pending: false,
            });
            // Through the text alone: `restored` changes some on purpose.
            let text = if let State::Held { until } = state_was {
                format!("held:{}", until.unix_millis())
            } else {
                let record = Record {
                    state: state_was,
                    ..item.record()
                };
                write_outbox(&OutboxItem::restored(record), at(1), agreed()).state
            };
            let expected = OutboxItem::restored(Record {
                state: state_was,
                ..item.record()
            });
            assert_eq!(read_outbox(&row(&text, 1), &[]).state(), expected.state());
        }
        assert_eq!(
            state("queued:reached:6"),
            Some(State::Queued(Wait::Reached(at(6)))),
            "a start forgets the pause, so the text is read by itself"
        );
        let held = OutboxItem::new(at(0), UndoWindow::Seconds5, false);
        assert_eq!(
            state(&write_outbox(&held, at(1), agreed()).state),
            Some(held.state())
        );
    }

    #[test]
    fn what_was_being_sent_or_cannot_be_read_may_have_been_sent() {
        for text in [
            "sending:2",
            "sending",
            "",
            "flying",
            "queued:soon",
            "queued:reached:",
            "queued:reached:soon",
            "failed:x",
            "sent:1",
        ] {
            let item = read_outbox(&row(text, 2), &[]);
            assert!(matches!(item.state(), State::Unknown(_)), "{text}");
            assert!(!item.is_ready(at(i64::MAX)), "{text}");
        }
    }

    #[test]
    fn a_picture_name_leads_back_to_the_picture() {
        for source in [
            PictureSource::Inline("a b/é@example.com".into()),
            PictureSource::Remote("https://example.com/x?a=1&b=%20#c".into()),
        ] {
            let name = picture_name(&source);
            assert!(name.starts_with("image://compose/") && !name.contains(['"', ' ', '&']));
            assert_eq!(picture_source(&name), Some(source));
        }
        for foreign in [
            "",
            "https://example.com/x.png",
            "image://other/part/a",
            "image://compose/x/a",
        ] {
            assert_eq!(picture_source(foreign), None, "{foreign}");
        }
    }

    #[test]
    fn an_address_written_in_another_way_is_no_change_of_a_draft() {
        let sent = |address: &str| {
            let draft = my_mail_graph::Draft {
                to: vec![GraphMailbox {
                    name: String::new(),
                    address: address.to_owned(),
                }],
                ..Fields::default().for_graph("<p>x</p>")
            };
            words_sent(&draft).expect("words")
        };
        let written = sent("Mara@m\u{fc}nchen.example");
        assert_eq!(written, sent("mara@xn--mnchen-3ya.example"));
        assert_ne!(written, sent("mara@munchen.example"));
        assert_ne!(sent("kim@example.com"), sent("\u{212a}im@example.com"));
    }

    #[test]
    fn fields_nobody_can_read_are_empty() {
        let read = Fields::read("{\"subject\": 5}");
        assert!(read.subject.is_empty() && read.to.is_empty());
        // What a newer version adds is no problem.
        assert_eq!(Fields::read("{\"subject\":\"A\",\"new\":1}").subject, "A");
    }

    #[test]
    fn an_entry_that_is_no_address_stays_here() {
        let fields = Fields {
            to: vec!["mara@".into(), "Mara <mara@example.com>".into()],
            cc: vec!["MARA@example.com".into()],
            ..Fields::default()
        };
        let graph = fields.for_graph("<p>x</p>");
        assert_eq!(graph.to.len(), 1);
        assert_eq!((graph.to[0].name.as_str(), graph.cc.len()), ("Mara", 0));
        assert_eq!(fields.people().len(), 2);
        assert_eq!(written(&read_list(&fields.to)), fields.to);
    }

    #[test]
    fn a_group_is_written_as_its_people_and_read_as_a_group() {
        let person = |name: &str| {
            let address = format!("{name}@example.com").parse().unwrap();
            Recipient::new(name, address)
        };
        let id = ContactGroupId::from_raw(4).unwrap();
        let team = [person("ann"), person("ben")];
        let group = RecipientGroup::new(id, "Platform team", team, [person("cem")]);
        let from = Sender {
            account: my_mail_model::AccountId::random(),
            address: person("me"),
        };
        let mut draft = Draft::new(from.clone(), DraftSignature::None);
        // Ann is there by herself too, and what is no address stays one entry.
        draft.to.extend([
            RecipientEntry::from(person("ann")),
            RecipientEntry::from(group.clone()),
        ]);
        draft.to.add_text("mara@");
        draft.bcc.push(group);
        let fields = Fields {
            to: written(&draft.to),
            cc: written(&draft.cc),
            bcc: written(&draft.bcc),
            groups: marked(&draft),
            ..Fields::default()
        };
        assert_eq!(
            fields.to,
            [
                "ann <ann@example.com>",
                "ann <ann@example.com>",
                "ben <ben@example.com>",
                "mara@"
            ]
        );
        let read = Fields::read(&fields.write());
        let revived = revive_text(&read, "", from.clone(), &[]).draft;
        assert_eq!((&revived.to, &revived.bcc), (&draft.to, &draft.bcc));
        // The server gets every one of them once, and Bcc whoever isn't in To.
        let graph = fields.for_graph("<p>x</p>");
        assert_eq!((graph.to.len(), graph.bcc.len()), (2, 0));

        // A version that knows no groups, or a mark that fits nothing: the people are there all the same.
        let mut odd = fields.clone();
        for change in [
            |mark: &mut GroupMark| mark.people = 9,
            |mark: &mut GroupMark| mark.people = usize::MAX,
            |mark: &mut GroupMark| mark.people = 0,
            |mark: &mut GroupMark| mark.at = 2,
            |mark: &mut GroupMark| mark.id = 0,
        ] {
            odd.groups.clone_from(&fields.groups);
            change(&mut odd.groups[0]);
            let read = revive_text(&odd, "", from.clone(), &[]).draft;
            assert_eq!(read.to.groups().count(), 0);
            assert_eq!(read.to.recipients().count(), 2);
        }
        odd.groups.clear();
        let read = revive_text(&odd, "", from, &[]).draft;
        assert_eq!(read.bcc.recipients().count(), 2);
    }

    proptest! {
        #[test]
        fn a_draft_survives_being_written_down(
            text in "[ a-zA-Z0-9<>&\"'\\n é]{0,60}",
            subject in "[ -~]{0,30}",
            names in prop::collection::vec("[^\\x00-\\x1f]{0,12}", 0..4),
        ) {
            let from = Sender {
                account: my_mail_model::AccountId::random(),
                address: Recipient::new("Me", "me@example.com".parse().unwrap()),
            };
            let mut draft = Draft::new(from.clone(), DraftSignature::Kept {
                id: SignatureId(3),
                content: Fragment::from_text("Me"),
            });
            draft.written = Fragment::from_text(&text);
            draft.subject = Subject::new(&subject);
            for (number, name) in names.iter().enumerate() {
                let address = format!("p{number}@example.com").parse().unwrap();
                draft.to.push(Recipient::new(name, address));
            }
            let fields = Fields {
                subject: draft.subject.to_string(),
                to: written(&draft.to),
                signature: mark(&draft.signature),
                ..Fields::default()
            };
            let fields = Fields::read(&fields.write());
            let read = revive_text(&fields, &draft.body().html, from, &[]);
            prop_assert_eq!(&read.draft.written, &draft.written);
            prop_assert_eq!(&read.draft.signature, &draft.signature);
            prop_assert_eq!(&read.draft.subject, &draft.subject);
            prop_assert_eq!(&read.draft.to, &draft.to);
            prop_assert!(!read.is_cut && read.embedded.is_empty());
        }
    }
}
