//! The writing hub: the mails that are open.
//!
//! **What is written goes to the store first.** Two seconds after the last change the interface is
//! asked for the text; it is written down, and only then does anything of it go to the server
//! ([`parcels`](super::parcels)). A mail nobody changed is not written at all.
//!
//! **A window goes when its text is safe.** Closing, sending and moving to another account wait for
//! the store; when it refuses, the window stays and says so.
//!
//! **Whatever is typed while the window is there belongs to the mail.** Send, Close and Discard therefore do
//! nothing at once: they are noted ([`After`]) and done by [`Hub::go_on`] when nothing the user said before is
//! left to be heard, the files are copied and the editor gave its newest text. Each step in between lets
//! the hub hear again, so nothing that comes meanwhile is missed (ARCHITECTURE §9.12, "What waits").
//!
//! **Quitting loses nothing.** What cannot be finished is kept as it is: a file that was still being copied
//! stays in its draft as one to attach again, and a text that is too long to be sent is written down
//! all the same.
//!
//! **The interface hears what is.** After every input the state of each mail, the outbox and the toasts
//! are worked out anew and told when they are different from what was told last.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Read, Seek as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use my_mail_compose::{
    AttachmentWords, Blocker, Draft, DraftSignature, EmbeddedPicture, Field, Fragment,
    PictureSource, Quote, Recipient, RecipientGroup, RecipientList, SavedBody, Sender, SignatureId,
    Warning, check, large_audience, new_content_id,
};
use my_mail_graph::{GraphClient, GraphError, MAX_ATTACHMENT_BYTES};
use my_mail_model::{
    AccountId, ClaimedAddress, ContactGroupId, DraftId, EmailAddress, FolderRole, MessageId,
    SafeFileName, ServerId, Subject, Timestamp,
};
use my_mail_pictures::{MAX_PICTURE_BYTES, Picture};
use my_mail_provider::{Client, ProviderError};
use my_mail_store::{
    Copied, CopyError, DraftFile, DraftRow, DraftText, DraftWriting, HiddenPeople, NewDraft,
    NewDraftFile, NotOnServer, OwnKeyId, Protection, SealedFrom, Store, StoreError, Touched,
    Withheld,
};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, Id, JoinSet};
use tokio::time::Instant;

use super::attached::{self, WithoutBcc, is_message, regular};
use super::closed_for::{self, Anew, ClosedFor};
use super::closing::{self, Closer, Made, NotClosed, Work};
use super::courier::Way;
use super::guard::{self, Guard, KeysChange, People};
use super::listening::Listening;
use super::open::{self, Extra, Fetched, Found, Fresh, Opening, PictureAt};
use super::parcels::{GivenBack, GivingBack, Parcel};
use super::people::People as Known;
use super::record::{
    Fields, SignatureMark, importance_number, kind_of, mark, marked, picture_name, picture_source,
    read_list, sender, written,
};
use super::server_draft::{
    End, Other, Past, PastChange, Thrown, Trouble, new_key, save_past_store,
};
use super::signatures::Shelf;
use super::versions;
use super::view::{
    Closed, ComposeId, Content, DraftKind, DraftState, FileFault, FileProgress, FileRow, HiddenIn,
    MailTask, Missing, Notice, OutboxMessage, OutboxTask, PictureFrom, Question, SaveState,
    SendBlocker, ShownSignature, SignatureChange, Start, WritingCommand, WritingEvent,
};
use super::whom;
use super::{Input, OrderState, Parts, WritingConfig};
use crate::accounts::manager;
use crate::accounts::tokens::Mailboxes;
use crate::event::EventSink;
use crate::keys::ForDrafts;
use crate::mail::clients::Clients;
use crate::mail::{self, Mailbox};
use crate::notify;
use crate::protection::{NotProtected, Opens, Protects};
use crate::reading::files::Copies;
use crate::reading::{self, FromFiles, Problem, is_from_file};
use crate::{ProblemReason, Settings};

mod hidden;

use hidden::{TakingOut, Without};

/// After how long the people of the user's mail are counted again.
const PEOPLE_AGE: Duration = Duration::from_mins(10);

/// How many people are held for suggestions.
const PEOPLE: u32 = 5_000;

/// How long a mail that could not be written down waits for the next attempt.
const STORE_AGAIN: Duration = Duration::from_secs(5);

/// How long the server's own copies of drafts stay here after their last change.
const KEPT_DAYS: i64 = 7;

/// An account mail can be sent from.
pub(super) struct Own<M> {
    pub(super) id: AccountId,
    pub(super) mailbox: M,
    pub(super) sender: Sender,
}

/// A file on its way into a mail, or one that did not make it.
struct Loose {
    id: i64,
    /// The place it has in the stored draft from the start, so that it is missed there whenever my-mail
    /// ends. `None` when that could not be written down.
    row: Option<i64>,
    name: SafeFileName,
    size: u64,
    /// `None` while it is copied.
    end: Option<FileProgress>,
    from: PictureFrom,
    in_text: bool,
    go_on: Arc<AtomicBool>,
}

/// What the user wants done with the window, once its text and files are here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    Send {
        anyway: bool,
    },
    Close,
    Discard,
    /// Its account was removed and there is no other.
    NoAccount,
}

/// Whether the texts of the editors are longer than a mail can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Length {
    Usual,
    /// Too long to be sent, and kept on this computer all the same.
    Kept,
    /// Too long even for that. The user knows, and it is only in the editor.
    NotKept,
}

/// The HTML of the three editors.
struct Texts {
    body: String,
    signature: Option<String>,
    quote: Option<String>,
}

/// The same as it was read.
struct ReadTexts {
    written: Fragment,
    signature: Option<Fragment>,
    quote: ReadQuote,
}

enum ReadQuote {
    /// The user did not change it.
    AsBefore,
    TakenOut,
    Changed(Quote),
}

impl Texts {
    /// Reads them with `read`. Blocks.
    fn read<E>(&self, read: impl Fn(&str) -> Result<Fragment, E>) -> Result<ReadTexts, E> {
        let quote = self.quote.as_deref().map(&read).transpose()?;
        Ok(ReadTexts {
            written: read(&self.body)?,
            signature: self.signature.as_deref().map(&read).transpose()?,
            quote: match quote {
                None => ReadQuote::AsBefore,
                Some(quote) if quote.is_empty() => ReadQuote::TakenOut,
                Some(quote) => ReadQuote::Changed(Quote::edited(&quote)),
            },
        })
    }
}

/// A mail that is open.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(super) struct Window {
    pub(super) draft: Draft,
    /// As it was opened.
    pub(super) created: Draft,
    extra: Extra,
    fresh: Vec<Fresh>,
    pub(super) id: Option<DraftId>,
    /// Whether it is stored because of what was done in this window.
    made_here: bool,
    is_copy: bool,
    signature_chosen: bool,
    /// The editor has more than we do.
    dirty: bool,
    /// We have more than the store.
    unsaved: bool,
    /// Something was changed since it was opened.
    touched: bool,
    unsaved_since: Option<Instant>,
    save_at: Option<Instant>,
    kept_at: Option<Timestamp>,
    fault: Option<Problem>,
    length: Length,
    /// Whether `draft` has a text that is too long to be sent. Not so when it is the one before a text that
    /// could not be kept.
    is_long: bool,
    loose: Vec<Loose>,
    last_id: i64,
    after: Option<After>,
    /// What the user was told that changes what Send does, and when: whoever pressed it before that is told again.
    news: Option<(Instant, SendBlocker)>,
    /// Whether what can be asked or refused before sending was.
    is_checked: bool,
    /// Whether it was looked up, since Send was pressed, who is in its groups now.
    has_groups_read: bool,
    /// Until when the text that was asked for is waited for.
    text_by: Option<Instant>,
    /// It is being saved past the store, to be closed then.
    leaving: bool,
    /// The user went on with it since that began.
    went_on: bool,
    /// The copy that was saved past the store.
    past: Option<Past>,
    widths: HashMap<String, u32>,
    mention: Option<String>,
    told: Option<DraftState>,
    /// Whether it is signed or encrypted.
    pub(super) guard: Guard,
    /// How the stored draft is kept.
    kept_as: Protection,
    /// The text that is stored encrypted, so that it is not made once more for a new subject.
    closed_text: Option<String>,
    /// It is being encrypted or opened, to be written down then.
    is_closing: bool,
    /// Why that failed the last time, until it is tried again.
    not_closed: Option<Problem>,
    /// What was copied for it while its files were being changed.
    held: Vec<(i64, Taken)>,
    /// The people in the Bcc of its files are being taken out.
    taking_out: Option<TakingOut>,
}

impl Window {
    pub(super) const fn is_touched(&self) -> bool {
        self.touched
    }

    fn field(&mut self, field: Field) -> &mut RecipientList {
        match field {
            Field::To => &mut self.draft.to,
            Field::Cc => &mut self.draft.cc,
            Field::Bcc => &mut self.draft.bcc,
        }
    }

    fn next_id(&mut self) -> i64 {
        self.last_id -= 1;
        self.last_id
    }

    fn fields(&self) -> Fields {
        Fields {
            subject: self.draft.subject.to_string(),
            to: written(&self.draft.to),
            cc: written(&self.draft.cc),
            bcc: written(&self.draft.bcc),
            groups: marked(&self.draft),
            sender_only: self.extra.sender_only.clone(),
            signature: mark(&self.draft.signature),
            importance: importance_number(self.draft.importance),
            answers: self.extra.answers.clone(),
            thread: self.extra.thread.clone(),
            quote_from: self.extra.quote_from.clone(),
            quote_at: self.extra.quote_at.map(Timestamp::unix_millis),
            is_too_long: self.is_long,
            is_past: false,
            missing: self.missing(),
            protection: self.guard.kept.clone(),
        }
    }

    /// Of which texts a part is missing. Without a quote nothing of it is.
    fn missing(&self) -> Missing {
        let has_quote = self.draft.quote.is_some();
        Missing {
            text: self.extra.missing.text,
            quote: self.extra.missing.quote && has_quote,
            sent_quote: self.extra.missing.sent_quote && has_quote,
        }
    }

    /// Notes that `draft` is given a text, which is as long as a mail can be or not. That is stored with it.
    fn takes_text(&mut self, is_long: bool) {
        self.length = if is_long { Length::Kept } else { Length::Usual };
        self.unsaved |= self.is_long != is_long;
        self.is_long = is_long;
    }

    /// Whether something the user wrote or added is not in the store. What was written and taken back
    /// again is nothing.
    fn has_more_than_store(&self) -> bool {
        self.dirty
            || self.length == Length::NotKept
            || !self.loose.is_empty()
            || (self.unsaved && !(self.id.is_none() && self.draft.is_untouched(&self.created)))
    }

    /// Whether something of it is being encrypted: until that is done nothing else of it is written down.
    pub(super) const fn is_closing(&self) -> bool {
        self.is_closing
    }

    pub(super) const fn begins_closing(&mut self) {
        self.is_closing = true;
    }

    pub(super) fn is_copying(&self) -> bool {
        self.loose.iter().any(|loose| loose.end.is_none())
    }

    /// Whether the next step of what it waits for can be made.
    fn is_ready(&self) -> bool {
        let Some(after) = self.after else {
            return false;
        };
        if self.is_closing {
            return false;
        }
        if self.leaving {
            // What comes of that is known first.
            return false;
        }
        if self.dirty && self.text_by.is_some() {
            return false;
        }
        match after {
            After::Send { .. } => {
                !(self.guard.is_asking() || (self.is_checked && self.is_copying()))
            }
            After::Close | After::NoAccount => !self.is_copying(),
            After::Discard => true,
        }
    }

    /// Adds the pictures of a signature that is in the text now.
    fn add_pictures(&mut self, pictures: Vec<EmbeddedPicture>) {
        for picture in pictures {
            let is_there = self
                .draft
                .attachments
                .iter()
                .any(|file| file.content_id.as_ref() == Some(&picture.content_id));
            if is_there {
                continue;
            }
            let extension = picture.media_type.rsplit('/').next().unwrap_or("png");
            let fresh = Fresh {
                id: self.next_id(),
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
            };
            self.draft.attachments.push(fresh.attachment());
            self.fresh.push(fresh);
        }
    }
}

/// What is being opened.
struct Coming {
    what: Option<Start>,
    /// The server's draft it is, whichever way it is opened.
    there: Option<(AccountId, ServerId)>,
    work: AbortHandle,
}

type OpeningEnd = Result<Option<Found>, Trouble>;

/// The copy of a mail past the store, and what another device made of the one before.
type PastEnd = Result<(Past, Option<PastChange>), Trouble>;

/// What a file became when it was copied.
pub(super) struct Taken {
    copy: Copied,
    /// Of what it is made, when the copy is encrypted.
    sealed_from: Option<SealedFrom>,
    media_type: String,
    picture: Option<Picture>,
    /// Whom it names in Bcc.
    hidden: Option<HiddenPeople>,
}

/// What a task has to say.
pub(super) enum Report<M> {
    Opened(ComposeId, Box<OpeningEnd>),
    Picture {
        compose: ComposeId,
        content_id: String,
        picture: Option<Picture>,
    },
    Copied(ComposeId, i64, Result<Taken, FileProgress>),
    /// Files without the people in their Bcc, to be put in the place of those with them.
    WithoutHidden(ComposeId, Result<Vec<Without>, NotClosed>),
    /// Who is in the Bcc of the files that are asked about.
    Hidden(ComposeId, Result<Vec<HiddenIn>, NotClosed>),
    /// A draft was encrypted or opened, to be written down.
    Closed(ComposeId, Box<Result<Made, NotClosed>>),
    /// Which key each account's drafts are to be encrypted with, as of which news.
    ClosingKeys(u64, closed_for::Keys),
    /// A draft was encrypted for another key of ours, to be written down.
    ClosedAnew(DraftId, Box<Result<Option<Anew>, NotClosed>>),
    /// What a mail could be protected with.
    Standing(ComposeId, Box<guard::Answer>),
    /// The user opened a key, or said something of keys. Whether it is so now.
    KeysChanged(KeysChange, bool),
    PastStore(ComposeId, Problem, Box<PastEnd>),
    SignaturePicture(SignatureId, Option<Picture>),
    /// The version another device made of a draft was to be deleted.
    OtherDropped(DraftId, Other, Result<Thrown, Trouble>),
    /// A copy that was saved past the store and is not needed any more, with the subject of its mail.
    PastDropped(Box<Leftover>, Result<Option<PastChange>, Trouble>),
    /// One of the parcels'.
    Ended(DraftId, End<M>),
    /// What was left at Gmail was taken away, or not yet.
    GivenBack(GivenBack),
    /// The files of a mail whose copies are damaged or gone.
    Damaged(DraftId, Vec<i64>),
    /// A message is out. Whether it has something else than what was compared right before, and its subject.
    Went(DraftId, Option<String>, bool),
}

/// The folders a saved draft shows in, a sent message, and a draft that was thrown away.
pub(super) const SAVED: &[FolderRole] = &[FolderRole::Drafts];
pub(super) const SENT: &[FolderRole] = &[FolderRole::Drafts, FolderRole::SentItems];
pub(super) const DISCARDED: &[FolderRole] = &[FolderRole::Drafts, FolderRole::DeletedItems];

pub(super) struct Hub<M> {
    pub(super) config: WritingConfig,
    pub(super) store: Store,
    pub(super) clients: Clients<M>,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(super) network: watch::Receiver<Connectivity>,
    pub(super) settings: watch::Receiver<Settings>,
    notify: Option<mpsc::UnboundedSender<notify::Input>>,
    mail: mpsc::UnboundedSender<mail::Input>,
    pub(super) reading: Option<mpsc::UnboundedSender<reading::Input>>,
    /// The calendar's hub, once it said where it hears.
    pub(super) calendar: Option<mpsc::UnboundedSender<crate::calendar::Input>>,
    from_files: FromFiles,
    /// What was dragged out of my-mail or opened.
    copies: Copies,
    /// The accounts' own hub.
    manager: Option<mpsc::WeakUnboundedSender<manager::Input>>,
    pub(super) events: EventSink,
    /// Those that are shown, in order.
    pub(super) accounts: Vec<Own<M>>,
    /// Those that were removed while the store could not say what there is instead: what is open in them goes on
    /// with another as soon as it can.
    left: Vec<AccountId>,
    shelf: Shelf,
    signatures_asked: bool,
    pub(super) windows: BTreeMap<ComposeId, Window>,
    coming: HashMap<ComposeId, Coming>,
    pub(super) parcels: BTreeMap<DraftId, Parcel<M>>,
    pub(super) tasks: JoinSet<Report<M>>,
    pub(super) progress: mpsc::UnboundedSender<(DraftId, i64, u64)>,
    progressed: mpsc::UnboundedReceiver<(DraftId, i64, u64)>,
    people: Option<(Instant, Known)>,
    words: AttachmentWords,
    told_outbox: Vec<OutboxMessage>,
    told_unsent: u32,
    /// What was told of the mails about meetings.
    pub(super) told_orders: BTreeMap<DraftId, OrderState>,
    /// What was stored when my-mail started is read.
    pub(super) is_restored: bool,
    /// Whether anybody hears what is said.
    pub(super) listening: Listening,
    /// When the store is read again, after it could not be: without the accounts and the drafts nothing
    /// that waits would ever go on.
    pub(super) read_again_at: Option<Instant>,
    /// When stopping ends, once it began.
    pub(super) stop_at: Option<Instant>,
    /// When nothing was waiting to be heard, the last time: what is heard now was said after that.
    all_heard_at: Instant,
    /// The accounts whose outgoing server refused what they sign in with: it is not shown there again.
    pub(super) refused_outlets: BTreeSet<AccountId>,
    /// The accounts whose outgoing server said that it takes no letters outside ASCII before the `@`.
    ascii_only: BTreeSet<AccountId>,
    /// The orders that are noted beside the database as ones that count no more.
    pub(super) withheld: Withheld,
    /// The copies made past the store that are a draft too many and could not be thrown away yet.
    leftovers: Vec<Leftover>,
    /// What lies at Gmail and is not to go any more.
    pub(super) giving_back: GivingBack,
    pub(super) protects: Option<Arc<dyn Protects>>,
    opens: Option<Arc<dyn Opens>>,
    pub(super) key_news: Option<watch::Receiver<u64>>,
    keys_say: Option<mpsc::UnboundedReceiver<ForDrafts>>,
    /// Which of our keys opens the encrypted drafts.
    pub(super) closed_for: ClosedFor,
}

/// A mail that was put in the outbox and whose window is still there.
struct Queued {
    compose: ComposeId,
    draft: DraftId,
    /// Its files that do not go along, for the text does not show them.
    unused: Vec<i64>,
}

impl Queued {
    /// Whether the mail may be another one after `command`. Not so for Close and for Send once more, which take
    /// nothing back.
    fn is_changed_by(&self, command: &WritingCommand) -> bool {
        match command {
            WritingCommand::Edited { compose }
            | WritingCommand::Content { compose, .. }
            | WritingCommand::SetSubject { compose, .. }
            | WritingCommand::SetAccount { compose, .. }
            | WritingCommand::SetSignature { compose, .. }
            | WritingCommand::RemoveQuote { compose }
            | WritingCommand::SetProtection { compose, .. }
            | WritingCommand::SendReadable { compose }
            | WritingCommand::AddRecipients { compose, .. }
            | WritingCommand::RemoveRecipient { compose, .. }
            | WritingCommand::AddGroup { compose, .. }
            | WritingCommand::LeaveOut { compose, .. }
            | WritingCommand::ReplyToSenderOnly { compose }
            | WritingCommand::AttachFiles { compose, .. }
            | WritingCommand::AttachPicture { compose, .. }
            | WritingCommand::PictureAsFile { compose, .. }
            | WritingCommand::RemoveFile { compose, .. }
            | WritingCommand::TryFileAgain { compose, .. }
            | WritingCommand::TakeHiddenOut { compose, .. }
            | WritingCommand::LeaveHiddenIn { compose, .. }
            | WritingCommand::Discard { compose }
            | WritingCommand::Close {
                compose,
                lose: true,
            } => *compose == self.compose,
            // Nobody was told yet that it is in the outbox: they are about the draft it was.
            WritingCommand::DiscardDraft { draft }
            | WritingCommand::DropOtherVersion { draft }
            | WritingCommand::TakeBack { draft, .. }
            | WritingCommand::TakeMeetingBack { draft }
            | WritingCommand::Look { draft }
            | WritingCommand::SendAgain { draft }
            | WritingCommand::WasSent { draft }
            | WritingCommand::CopyAgain { draft }
            | WritingCommand::UnlockToSend { draft, .. }
            | WritingCommand::SendWithoutFiles { draft, .. }
            | WritingCommand::DeleteUnsent { draft } => *draft == self.draft,
            WritingCommand::Open { .. }
            | WritingCommand::Send { .. }
            | WritingCommand::Save { .. }
            | WritingCommand::ShowHidden { .. }
            // They say nothing of how it goes that was not said before.
            | WritingCommand::DontOffer { .. }
            | WritingCommand::KeepQuote { .. }
            | WritingCommand::AlwaysEncrypt { .. }
            | WritingCommand::UseNewKeys { .. }
            | WritingCommand::UnlockForWriting { .. }
            | WritingCommand::TryProtectionAgain { .. }
            | WritingCommand::Close { lose: false, .. }
            | WritingCommand::UndoDiscard { .. }
            | WritingCommand::Suggest { .. }
            | WritingCommand::FindPeople { .. }
            | WritingCommand::Listen
            | WritingCommand::QueryOutbox
            | WritingCommand::QueryOutboxText { .. }
            | WritingCommand::QuerySignatures
            | WritingCommand::AddSignature { .. }
            | WritingCommand::RenameSignature { .. }
            | WritingCommand::ChangeSignature { .. }
            | WritingCommand::AttachSignaturePicture { .. }
            | WritingCommand::RemoveSignature { .. }
            | WritingCommand::UndoRemoveSignature
            | WritingCommand::ChooseSignature { .. } => false,
        }
    }
}

/// The mail here that a [`Notice`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mail {
    /// There is none any more.
    None,
    Draft(DraftId),
    /// What is, or was, written in this window. It may not be stored.
    In(ComposeId),
}

/// A copy that was made past the store, once the mail is written down here or not wanted.
pub(super) struct Leftover {
    past: Past,
    /// The window of its mail.
    compose: ComposeId,
    /// The draft that has all of it, if there was one: then it is deleted for good.
    mail: Option<DraftId>,
    subject: String,
    tries: usize,
    /// When it is thrown away, or that is tried again.
    at: Instant,
}

/// Runs `work` on a blocking thread. `None` only when it panicked.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(work)
        .await
        .inspect_err(|_| tracing::error!("work on a mail failed"))
        .ok()
}

pub(super) fn stopped_problem() -> Problem {
    Problem {
        reason: ProblemReason::Unexpected,
        details: String::new(),
    }
}

impl<M: Mailbox> Hub<M> {
    pub(super) fn new(parts: Parts<M>) -> Self {
        let (progress, progressed) = mpsc::unbounded_channel();
        Self {
            config: parts.config,
            store: parts.store,
            clients: parts.clients,
            mailboxes: parts.mailboxes,
            network: parts.network,
            settings: parts.settings,
            notify: parts.notify,
            mail: parts.mail,
            reading: parts.reading,
            calendar: None,
            from_files: parts.from_files,
            copies: parts.copies,
            manager: parts.accounts,
            events: parts.events,
            accounts: Vec::new(),
            left: Vec::new(),
            shelf: Shelf::default(),
            signatures_asked: false,
            windows: BTreeMap::new(),
            coming: HashMap::new(),
            parcels: BTreeMap::new(),
            tasks: JoinSet::new(),
            progress,
            progressed,
            people: None,
            words: AttachmentWords::english(),
            told_outbox: Vec::new(),
            told_unsent: 0,
            told_orders: BTreeMap::new(),
            is_restored: false,
            listening: Listening::default(),
            read_again_at: None,
            stop_at: None,
            all_heard_at: Instant::now(),
            refused_outlets: BTreeSet::new(),
            ascii_only: BTreeSet::new(),
            withheld: Withheld::default(),
            leftovers: Vec::new(),
            giving_back: GivingBack::default(),
            protects: parts.protects,
            opens: parts.opens,
            key_news: parts.key_news,
            keys_say: parts.keys_say,
            closed_for: ClosedFor::default(),
        }
    }

    /// What the account's own page says has changed.
    pub(super) fn show_account(&self, account: AccountId) {
        let accounts = self
            .manager
            .as_ref()
            .and_then(mpsc::WeakUnboundedSender::upgrade);
        if let Some(accounts) = accounts {
            // Nobody has the page open once they have ended.
            let _ = accounts.send(manager::Input::Command(crate::Command::ShowAccount {
                account,
            }));
        }
    }

    /// Tells the interface. What says that another device sent a mail goes by [`Self::tell_of_another`] alone, which every test checks here.
    pub(super) fn emit(&self, event: WritingEvent) {
        debug_assert!(
            !matches!(&event, WritingEvent::Notice(notice) if notice.says_it_was_sent()),
            "Send is not stopped by this"
        );
        self.say(event);
    }

    pub(super) fn is_offline(&self) -> bool {
        *self.network.borrow() == Connectivity::Offline
    }

    pub(super) fn undo_window(&self) -> my_mail_compose::UndoWindow {
        self.settings.borrow().undo_send
    }

    pub(super) fn own(&self, account: AccountId) -> Option<&Own<M>> {
        self.accounts.iter().find(|own| own.id == account)
    }

    pub(super) fn client(&self, account: AccountId) -> Option<Result<Client<M>, ProviderError>> {
        let own = self.own(account)?;
        Some(self.clients.mailbox(account, &own.mailbox))
    }

    /// The client of an account whose server has the drafts, for what is done with one of them there. An error for any
    /// other account.
    pub(super) fn drafts_at(
        &self,
        account: AccountId,
    ) -> Option<Result<GraphClient<M>, GraphError>> {
        let own = self.own(account)?;
        Some(self.clients.get(account, &own.mailbox))
    }

    /// How a mail leaves `account`. One that is not here sends nothing, and its mails are taken for what needs the most:
    /// the server has to have all of it.
    pub(super) fn way(&self, account: AccountId) -> Way {
        self.own(account)
            .map_or(Way::ServerDraft, |own| Way::from(&own.mailbox.at()))
    }

    /// The accounts are others now, or somewhere else.
    fn find_ways(&mut self) {
        for own in &self.accounts {
            let way = Way::from(&own.mailbox.at());
            let parcels = self.parcels.values_mut();
            for parcel in parcels.filter(|parcel| parcel.row.account == own.id) {
                parcel.goes(way);
            }
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    #[allow(clippy::too_many_lines, reason = "one loop over all that can happen")]
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        match Shelf::load(&self.store).await {
            Ok(loaded) => self.shelf = loaded,
            Err(error) => {
                tracing::error!(%error, "the signatures cannot be read");
                self.listening.no_signatures = Some(Problem::from_store(&error));
            }
        }
        self.follow_accounts().await;
        self.tidy().await;
        self.restore().await;
        let mut stopped: Vec<oneshot::Sender<()>> = Vec::new();
        let (mut accounts_change, mut network_changes, mut inputs_come) = (true, true, true);
        let mut settings_change = true;
        let mut key_news = self.key_news.clone();
        let mut keys_say = self.keys_say.take();
        loop {
            // One reading of the clock for a round: what is due at it is done, the rest wakes the next.
            let now = Instant::now();
            self.due(now).await;
            self.advance_all(now).await;
            self.see_to_keys();
            self.ask_of_keys();
            self.tell(now);
            if let Some(stop_at) = self.stop_at
                && (now >= stop_at || (self.tasks.is_empty() && self.next_ready().is_none()))
            {
                break;
            }
            let wake = self.next_wake(now);
            let ready = self.next_ready();
            let is_all_heard = inputs.is_empty();
            if is_all_heard {
                self.all_heard_at = Instant::now();
            }
            tokio::select! {
                biased;
                input = inputs.recv(), if inputs_come => {
                    if let Some(input) = input {
                        if is_all_heard {
                            // It came just now.
                            self.all_heard_at = Instant::now();
                        }
                        self.hear(input, &mut stopped).await;
                    } else {
                        inputs_come = false;
                        self.stop().await;
                    }
                }
                changed = self.mailboxes.changed(), if accounts_change => {
                    accounts_change = changed.is_ok();
                    self.follow_accounts().await;
                }
                changed = self.network.changed(), if network_changes => {
                    network_changes = changed.is_ok();
                    if *self.network.borrow_and_update() == Connectivity::Online {
                        self.connected();
                    }
                }
                // Whether every mail is signed, and encrypting offered: the next round asks.
                changed = self.settings.changed(), if settings_change => {
                    settings_change = changed.is_ok();
                }
                changed = async {
                    match &mut key_news {
                        Some(news) => news.changed().await,
                        None => std::future::pending().await,
                    }
                } => {
                    if changed.is_err() {
                        key_news = None;
                    }
                    // Whoever writes is asked again by the number; what waits in the outbox is tried.
                    self.keys_changed();
                }
                said = async {
                    match &mut keys_say {
                        Some(keys) => keys.recv().await,
                        None => std::future::pending().await,
                    }
                } => match said {
                    Some(said) => self.hear_of_key(said),
                    None => keys_say = None,
                },
                Some(ended) = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => {
                    match ended {
                        Ok((id, report)) => self.report(id, report).await,
                        Err(error) => {
                            if !self.lost_anew(error.id()).await {
                                self.lost(error.id()).await;
                            }
                        }
                    }
                }
                Some((draft, file, sent)) = self.progressed.recv() => {
                    if let Some(parcel) = self.parcels.get_mut(&draft) {
                        parcel.progressed(file, sent);
                    }
                }
                // The last one: what the user said before is heard first.
                () = std::future::ready(()), if ready.is_some() => {
                    if let Some(compose) = ready
                        && let Some(queued) = self.go_on(compose).await
                    {
                        self.hear_once_more(queued, &mut inputs, &mut stopped).await;
                    }
                }
                () = tokio::time::sleep_until(wake.unwrap_or(now)), if wake.is_some() => {}
            }
        }
        self.hold_unfinished().await;
        // What was cut off is written down as such, and goes on at the next start. A file that was still
        // being copied has its place in its draft, where it is shown as one to attach again.
        for loose in self.windows.values().flat_map(|window| &window.loose) {
            loose.go_on.store(false, Ordering::Relaxed);
        }
        self.end_tasks().await;
        for reply in stopped {
            let _ = reply.send(());
        }
    }

    /// Ends whatever still runs. What came of a sending and was not heard yet is written down before my-mail is gone: otherwise it would
    /// have to ask the user about a mail of which it knew.
    async fn end_tasks(&mut self) {
        self.tasks.abort_all();
        while let Some(ended) = self.tasks.join_next_with_id().await {
            if let Ok((id, report)) = ended
                && let Report::Ended(_, End::Sent { .. } | End::Handed { .. }) = &report
            {
                self.report(id, report).await;
                self.tasks.abort_all();
            }
        }
    }

    async fn hear(&mut self, input: Input, stopped: &mut Vec<oneshot::Sender<()>>) {
        match input {
            Input::Command(command) => self.command(command).await,
            Input::Meeting(task) => self.meeting(task).await,
            Input::NotOnServer { account, reply } => {
                let _ = reply.send(self.not_on_server(account).await);
            }
            Input::Shutdown(reply) => {
                stopped.push(reply);
                self.stop().await;
            }
        }
    }

    /// The mail is in the outbox and its window still there: what was said while that was written, which a slow disk
    /// draws out, is heard before the window goes. When it is about this mail, the mail is taken out of the outbox
    /// again, and Send goes on from there with what came. Nothing else is done meanwhile, so the message does not
    /// leave before this has ended. It ends as soon as nothing was said during a write.
    async fn hear_once_more(
        &mut self,
        queued: Queued,
        inputs: &mut mpsc::UnboundedReceiver<Input>,
        stopped: &mut Vec<oneshot::Sender<()>>,
    ) {
        while let Ok(input) = inputs.try_recv() {
            match &input {
                // Whatever was still to be said was said before that.
                Input::Shutdown(_) => {
                    self.let_go(queued).await;
                    return self.hear(input, stopped).await;
                }
                Input::Command(command) if queued.is_changed_by(command) => {
                    self.take_out(queued.draft).await;
                    return self.hear(input, stopped).await;
                }
                Input::Command(_) | Input::NotOnServer { .. } | Input::Meeting(_) => {
                    self.hear(input, stopped).await;
                }
            }
        }
        self.let_go(queued).await;
    }

    /// The window of a mail that is in the outbox goes. Only then are the pictures deleted that its text does not
    /// show: until then the user may have brought one back.
    async fn let_go(&mut self, queued: Queued) {
        self.close_window(queued.compose, Closed::Sending(queued.draft));
        if !queued.unused.is_empty() {
            self.leave_behind_unused(queued.draft, queued.unused).await;
        }
    }

    /// What is not needed any more goes. Only at the start: later on, a copy that no draft names yet is one that is being made.
    async fn tidy(&mut self) {
        let week_ago = Timestamp::now().unix_millis() - KEPT_DAYS * 24 * 3600 * 1000;
        let tidied = match self.store.drafts().await {
            Ok(rows) => {
                let only_here = |row: &&DraftRow| versions::has_more_here(row);
                let keep = rows.iter().filter(only_here).map(|row| row.id).collect();
                let week_ago = Timestamp::from_unix_millis(week_ago);
                self.store.tidy_drafts(week_ago, keep).await
            }
            Err(error) => Err(error),
        };
        if let Err(error) = tidied {
            tracing::warn!(%error, "old drafts could not be tidied up");
        }
    }

    /// What was not finished when my-mail ended. Again after a while, when it cannot be read.
    async fn restore(&mut self) {
        // Without knowing which orders count no more, none is taken up.
        let found = match self.store.withheld().await {
            Ok(withheld) => self.store.drafts().await.map(|rows| (rows, withheld)),
            Err(error) => Err(error),
        };
        match found {
            Ok((rows, withheld)) => {
                for row in rows {
                    let way = self.way(row.account);
                    // One that was opened before they could be read is known already.
                    self.parcels
                        .entry(row.id)
                        .or_insert_with(|| Parcel::new(row, way));
                }
                self.is_restored = true;
                self.withhold_known(withheld).await;
                self.leave_behind_known().await;
                self.say_held_back().await;
                let ids: Vec<_> = self.parcels.keys().copied().collect();
                for id in ids {
                    self.look_for_damage(id);
                }
            }
            Err(error) => {
                tracing::error!(%error, "the drafts of this computer cannot be read");
                self.read_again_at = Some(Instant::now() + self.config.retry_after);
            }
        }
    }

    /// my-mail ends while Send still waits for a file: the message is put in the outbox as one that was not
    /// sent, where the user finds it at the next start, with the file to attach again.
    async fn hold_unfinished(&mut self) {
        for compose in self.window_ids() {
            if let Some((id, missing)) = self.hold_send(compose).await
                && !missing.is_empty()
            {
                self.cut_off(id, missing).await;
            }
        }
    }

    /// Puts a mail for which Send still waits in the outbox and closes its window, for my-mail ends. Says which
    /// files are not whole. `None` when there is none, or it could not be sent as it is.
    async fn hold_send(&mut self, compose: ComposeId) -> Option<(DraftId, Vec<i64>)> {
        let window = self.windows.get(&compose)?;
        let After::Send { anyway } = window.after? else {
            return None;
        };
        if window.dirty {
            // The interface gives its texts before it ends. An older one is not sent in its place.
            tracing::error!("a mail is a draft again: its last words never came");
            return None;
        }
        let missing = window.loose.iter().filter_map(|loose| loose.row).collect();
        if !self.is_standing_known(compose) {
            // Nobody knows whether it was to go encrypted: it stays a draft.
            self.hold_back(compose).await;
            return None;
        }
        if self.blocker(compose).is_some()
            || (!anyway && self.question(compose).is_some())
            || self.keep(compose).await.is_err()
        {
            return None;
        }
        if self
            .windows
            .get(&compose)
            .is_none_or(|window| window.unsaved || window.is_closing)
        {
            // What was written last is not kept yet: it stays a draft.
            return None;
        }
        let queued = self.queue(compose).await.ok()?;
        let id = queued.draft;
        self.let_go(queued).await;
        Some((id, missing))
    }

    /// Keeps everything and lets what can go out go out, for a moment. The interface gave its texts before.
    async fn stop(&mut self) {
        if self.stop_at.is_some() {
            return;
        }
        for (_, coming) in self.coming.drain() {
            coming.work.abort();
        }
        let now = Instant::now();
        self.stop_at = Some(now + self.config.quit_patience);
        for compose in self.window_ids() {
            if let Err(problem) = self.keep(compose).await {
                self.past_store(compose, problem);
            }
        }
        for parcel in self.parcels.values_mut() {
            parcel.end_search();
            parcel.hurry(now);
        }
        self.giving_back.end();
        // Nothing here knows of them after the next start, unless they can be written down now.
        for leftover in &mut self.leftovers {
            leftover.at = now;
        }
    }

    fn window_ids(&self) -> Vec<ComposeId> {
        self.windows.keys().copied().collect()
    }

    // ----- Accounts -----

    async fn follow_accounts(&mut self) {
        let mailboxes = self.mailboxes.borrow_and_update().clone();
        let known = match self.store.accounts().await {
            Ok(known) => known,
            Err(error) => {
                tracing::error!(%error, "the accounts to write from cannot be read");
                self.read_again_at = Some(Instant::now() + self.config.retry_after);
                return self.follow_mailboxes(&mailboxes).await;
            }
        };
        let mut accounts = Vec::new();
        for account in &known {
            if let Some((_, mailbox)) = mailboxes.iter().find(|(id, _)| *id == account.id) {
                accounts.push(Own {
                    id: account.id,
                    mailbox: mailbox.clone(),
                    sender: sender(account),
                });
            }
        }
        let before = std::mem::replace(&mut self.accounts, accounts);
        self.closed_for.has_news();
        self.find_ways();
        let renewed: Vec<AccountId> = self
            .accounts
            .iter()
            .filter(|own| {
                let was = before.iter().find(|one| one.id == own.id);
                was.is_none_or(|was| !was.mailbox.is_same(&own.mailbox))
            })
            .map(|own| own.id)
            .collect();
        for account in renewed {
            self.signed_in(account);
        }
        let mut left = std::mem::take(&mut self.left);
        left.extend(before.iter().map(|own| own.id));
        for account in left {
            if self.own(account).is_none() {
                self.account_left(account).await;
            }
        }
        for account in self.accounts.iter().map(|own| own.id).collect::<Vec<_>>() {
            self.read_what_it_takes(account).await;
        }
        self.people = None;
        if let Err(error) = self.shelf.reload_choices(&self.store).await {
            tracing::error!(%error, "the signatures' choices cannot be read");
        }
        if self.signatures_asked {
            self.tell_signatures();
        }
    }

    /// Reads what the outgoing server of `account` said the last time that it takes.
    pub(super) async fn read_what_it_takes(&mut self, account: AccountId) {
        match self.store.post_takes(account).await {
            Ok(Some(takes)) if !takes.international => {
                self.ascii_only.insert(account);
            }
            Ok(_) => {
                self.ascii_only.remove(&account);
            }
            // The server says it again when a mail goes there.
            Err(error) => tracing::warn!(%error, "what a server takes could not be read"),
        }
    }

    /// What the mailboxes alone say of the accounts: nothing goes out from one that was removed, and one that was
    /// signed in again goes on with that.
    async fn follow_mailboxes(&mut self, mailboxes: &Mailboxes<M>) {
        let mut renewed = Vec::new();
        let mut left = Vec::new();
        self.accounts.retain_mut(|own| {
            let mailbox = mailboxes.iter().find(|(id, _)| *id == own.id);
            let Some((_, mailbox)) = mailbox else {
                left.push(own.id);
                return false;
            };
            if !mailbox.is_same(&own.mailbox) {
                own.mailbox = mailbox.clone();
                renewed.push(own.id);
            }
            true
        });
        self.find_ways();
        for account in renewed {
            self.signed_in(account);
        }
        for account in left {
            self.halt_account(account).await;
            self.left.push(account);
        }
    }

    /// What of `account` would be lost with it. The mails are only written down by this task, so none is
    /// missed or counted twice meanwhile.
    async fn not_on_server(&self, account: AccountId) -> Result<NotOnServer, StoreError> {
        let mut there = self.store.not_on_server(account).await?;
        // What is open goes to another account when this one leaves ([`Self::account_left`]).
        let moves = self.accounts.iter().any(|own| own.id != account);
        for window in self.windows.values() {
            if window.draft.from.account != account {
                continue;
            }
            match window.id {
                Some(id) if moves => there.drafts.retain(|draft| *draft != id),
                Some(id) if window.has_more_than_store() && !there.drafts.contains(&id) => {
                    there.drafts.push(id);
                }
                None if !moves && window.has_more_than_store() => there.changes += 1,
                _ => {}
            }
        }
        Ok(there)
    }

    /// The account was removed; "Undo" may bring it back.
    async fn account_left(&mut self, account: AccountId) {
        self.halt_account(account).await;
        for compose in self.window_ids() {
            if self
                .windows
                .get(&compose)
                .is_none_or(|window| window.draft.from.account != account)
            {
                continue;
            }
            if let Some(other) = self.accounts.first().map(|own| own.id) {
                // Send was pressed for the account that is gone: the user sees the other one first.
                self.stop_send(compose, SendBlocker::NotKept(Problem::no_account()));
                self.set_account(compose, other).await;
                self.has_to_see(compose, SendBlocker::NotKept(Problem::no_account()));
            } else {
                // The account can be back before the window goes, and then it stays.
                self.stop_send(compose, SendBlocker::NotKept(Problem::no_account()));
                self.wants(compose, After::NoAccount);
            }
        }
    }

    // ----- Commands -----

    #[allow(clippy::too_many_lines, reason = "one command after the other")]
    async fn command(&mut self, command: WritingCommand) {
        match command {
            WritingCommand::Open { compose, start } => self.open(compose, start).await,
            WritingCommand::Edited { compose } => {
                if let Some(window) = self.windows.get_mut(&compose) {
                    window.dirty = true;
                    window.went_on = true;
                    self.save_soon(compose);
                }
            }
            WritingCommand::Content {
                compose,
                body,
                signature,
                quote,
            } => self.content(compose, body, signature, quote).await,
            WritingCommand::SetSubject { compose, subject } => {
                let subject = Subject::new(&subject);
                if let Some(window) = self.windows.get_mut(&compose)
                    && window.draft.subject != subject
                {
                    window.guard.type_subject(&mut window.draft, subject);
                    self.touch(compose);
                }
            }
            WritingCommand::SetAccount { compose, account } => {
                if let Some(window) = self.windows.get_mut(&compose)
                    && matches!(window.news, Some((_, SendBlocker::NotKept(_))))
                {
                    // Whoever chooses the account knows which one it is.
                    window.news = None;
                }
                self.set_account(compose, account).await;
            }
            WritingCommand::SetSignature { compose, signature } => {
                self.set_signature(compose, signature);
            }
            WritingCommand::RemoveQuote { compose } => self.remove_quote(compose).await,
            command @ (WritingCommand::SetProtection { .. }
            | WritingCommand::SendReadable { .. }
            | WritingCommand::DontOffer { .. }
            | WritingCommand::KeepQuote { .. }
            | WritingCommand::AlwaysEncrypt { .. }
            | WritingCommand::UseNewKeys { .. }
            | WritingCommand::UnlockForWriting { .. }
            | WritingCommand::TryProtectionAgain { .. }) => {
                self.protection_command(command);
            }
            WritingCommand::AddRecipients {
                compose,
                field,
                text,
            } => self.add_recipients(compose, field, &text),
            WritingCommand::RemoveRecipient {
                compose,
                field,
                index,
            } => {
                if let Some(window) = self.windows.get_mut(&compose)
                    && window.field(field).remove(index).is_some()
                {
                    self.touch(compose);
                }
            }
            WritingCommand::AddGroup {
                compose,
                field,
                group,
            } => self.add_group(compose, field, group),
            WritingCommand::LeaveOut {
                compose,
                field,
                group,
                left_out,
            } => self.leave_out(compose, field, group, &left_out),
            WritingCommand::ReplyToSenderOnly { compose } => self.reply_to_sender_only(compose),
            WritingCommand::Send { compose, anyway } => {
                self.wants(compose, After::Send { anyway });
            }
            WritingCommand::Save { compose } => {
                if let Err(problem) = self.keep(compose).await {
                    tracing::debug!(reason = ?problem.reason, "a mail could not be saved");
                }
                if let Some(id) = self.windows.get(&compose).and_then(|window| window.id)
                    && let Some(parcel) = self.parcels.get_mut(&id)
                {
                    parcel.go_on();
                }
            }
            WritingCommand::Discard { compose } => self.discard(compose),
            WritingCommand::UndoDiscard { draft, compose } => {
                self.undo_discard(draft, compose).await;
            }
            WritingCommand::Close { compose, lose } => self.close(compose, lose),
            WritingCommand::Suggest {
                compose,
                field,
                text,
            } => self.suggest(compose, field, text).await,
            WritingCommand::FindPeople {
                request,
                text,
                there,
            } => self.find_people(request, &text, there).await,
            command => self.file_command(command).await,
        }
    }

    async fn remove_quote(&mut self, compose: ComposeId) {
        if let Some(window) = self.windows.get_mut(&compose)
            && window.draft.quote.take().is_some()
        {
            self.touch(compose);
            self.drop_secret_files(compose).await;
        }
    }

    fn add_recipients(&mut self, compose: ComposeId, field: Field, text: &str) {
        if let Some(window) = self.windows.get_mut(&compose) {
            let added = window.field(field).add_text(text);
            if added.is_cut {
                tracing::info!("a list of recipients was too long to be taken whole");
            }
            if added.added > 0 {
                self.touch(compose);
            }
        }
    }

    fn add_group(&mut self, compose: ComposeId, field: Field, group: RecipientGroup) {
        if let Some(window) = self.windows.get_mut(&compose)
            && !group.people().is_empty()
            && window.field(field).push(group)
        {
            self.touch(compose);
        }
    }

    fn leave_out(
        &mut self,
        compose: ComposeId,
        field: Field,
        group: ContactGroupId,
        left_out: &[EmailAddress],
    ) {
        if let Some(window) = self.windows.get_mut(&compose)
            && window.field(field).leave_out(group, left_out)
        {
            self.touch(compose);
        }
    }

    /// Reads who is in the groups of a mail that is to go: they may have changed while it was written. Whether anything was new.
    async fn read_groups(&mut self, compose: ComposeId) -> bool {
        let Some(window) = self.windows.get_mut(&compose) else {
            return false;
        };
        window.has_groups_read = true;
        let mut is_new = false;
        for field in [Field::To, Field::Cc, Field::Bcc] {
            is_new |= whom::renew(&self.store, window.field(field)).await;
        }
        if is_new {
            self.touch(compose);
        }
        is_new
    }

    /// The commands about files, and what is none of those.
    async fn file_command(&mut self, command: WritingCommand) {
        match command {
            WritingCommand::AttachFiles {
                compose,
                files,
                in_text,
            } => {
                for file in files {
                    self.take_in(compose, PictureFrom::File(file), in_text)
                        .await;
                }
            }
            WritingCommand::AttachPicture { compose, bytes } => {
                self.take_in(compose, PictureFrom::Bytes(bytes), true).await;
            }
            WritingCommand::PictureAsFile {
                compose,
                content_id,
            } => self.picture_as_file(compose, &content_id).await,
            WritingCommand::RemoveFile { compose, file } => self.remove_file(compose, file).await,
            WritingCommand::TryFileAgain { compose, file } => {
                self.try_file_again(compose, file).await;
            }
            WritingCommand::TakeHiddenOut { compose, send } => self.take_hidden_out(compose, send),
            WritingCommand::LeaveHiddenIn { compose, send } => {
                self.leave_hidden_in(compose, send).await;
            }
            WritingCommand::ShowHidden { compose } => self.who_is_hidden(compose),
            command => self.outbox_command(command).await,
        }
    }

    /// The commands about what waits to go out, and what is none of those.
    async fn outbox_command(&mut self, command: WritingCommand) {
        match command {
            WritingCommand::Listen => self.listens().await,
            WritingCommand::QueryOutbox => {
                let outbox = self.outbox();
                self.told_outbox.clone_from(&outbox);
                self.emit(WritingEvent::Outbox(outbox));
            }
            WritingCommand::QueryOutboxText { draft } => self.outbox_text(draft).await,
            WritingCommand::TakeBack { draft, compose } => self.take_back(draft, compose).await,
            WritingCommand::TakeMeetingBack { draft } => self.take_order_back(draft).await,
            WritingCommand::Look { draft } => self.look_again(draft),
            WritingCommand::SendAgain { draft } => self.send_again(draft).await,
            WritingCommand::WasSent { draft } => self.was_sent(draft).await,
            WritingCommand::CopyAgain { draft } => self.copy_again(draft).await,
            WritingCommand::UnlockToSend { draft, words } => self.unlock_to_send(draft, words),
            WritingCommand::SendWithoutFiles { draft, files } => {
                self.send_without_files(draft, &files).await;
            }
            WritingCommand::DeleteUnsent { draft } => self.delete_unsent(draft).await,
            WritingCommand::DiscardDraft { draft } => self.discard_draft(draft).await,
            WritingCommand::DropOtherVersion { draft } => self.drop_other_version(draft),
            command => self.signature_command(command).await,
        }
    }

    async fn signature_command(&mut self, command: WritingCommand) {
        let change = match &command {
            WritingCommand::AddSignature { name } => SignatureChange::Added(name.clone()),
            WritingCommand::RenameSignature { signature, .. } => {
                SignatureChange::Renamed(*signature)
            }
            WritingCommand::ChangeSignature { signature, .. } => {
                SignatureChange::Changed(*signature)
            }
            _ => SignatureChange::Other,
        };
        let result = match command {
            WritingCommand::QuerySignatures => {
                self.signatures_asked = true;
                self.tell_signatures();
                if let Some(problem) = self.listening.no_signatures.clone() {
                    self.emit(WritingEvent::SignaturesFailed {
                        change: SignatureChange::Other,
                        problem,
                    });
                }
                for picture in self.shelf.pictures() {
                    let content_id = picture.content_id;
                    let bytes = picture.bytes;
                    if let Some(Ok(picture)) = blocking(move || Picture::read(bytes)).await {
                        self.emit(WritingEvent::SignaturePicture {
                            content_id,
                            picture,
                            place: None,
                        });
                    }
                }
                return;
            }
            WritingCommand::AddSignature { name } => self.shelf.add(&self.store, &name).await,
            WritingCommand::RenameSignature { signature, name } => {
                self.shelf.rename(&self.store, signature, &name).await
            }
            WritingCommand::ChangeSignature { signature, html } => {
                match self.shelf.change(&self.store, signature, html).await {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(_)) => {
                        self.emit(WritingEvent::SignaturesFailed {
                            change: SignatureChange::Other,
                            problem: stopped_problem(),
                        });
                        return;
                    }
                    Err(error) => Err(error),
                }
            }
            WritingCommand::AttachSignaturePicture { signature, picture } => {
                self.tasks.spawn(async move {
                    let picture = blocking(move || read_picture(picture)).await.flatten();
                    Report::SignaturePicture(signature, picture)
                });
                return;
            }
            WritingCommand::RemoveSignature { signature } => {
                self.shelf.remove(&self.store, signature).await
            }
            WritingCommand::UndoRemoveSignature => self.shelf.undo_remove(&self.store).await,
            WritingCommand::ChooseSignature {
                account,
                replies,
                signature,
            } => {
                self.shelf
                    .choose(&self.store, account, replies, signature)
                    .await
            }
            command => {
                tracing::error!(command = command.kind(), "nobody handles this command");
                return;
            }
        };
        if let Err(error) = result {
            tracing::error!(%error, "a signature could not be written");
            self.emit(WritingEvent::SignaturesFailed {
                change,
                problem: Problem::from_store(&error),
            });
        }
        self.tell_signatures();
    }

    fn tell_signatures(&self) {
        let accounts = self.accounts.iter().map(|own| own.id);
        self.emit(WritingEvent::Signatures(self.shelf.view(accounts)));
    }

    // ----- Opening -----

    fn not_opened(&self, compose: ComposeId, problem: Problem) {
        self.emit(WritingEvent::NotOpened { compose, problem });
    }

    async fn open(&mut self, compose: ComposeId, start: Start) {
        if self.windows.contains_key(&compose) || self.coming.contains_key(&compose) {
            // What the first of the two hears is the answer.
            tracing::error!("a mail was opened under a number that is taken");
            return;
        }
        if self.stop_at.is_some() {
            return self.not_opened(compose, stopped_problem());
        }
        // The same draft twice (a double click) is one window.
        let is_draft = matches!(
            start,
            Start::Message(_) | Start::Draft(_) | Start::OtherVersion(_)
        );
        if is_draft && self.raise_coming(compose, &start, None) {
            return;
        }
        match start {
            Start::New { account } => self.open_new(compose, account, None),
            Start::Filled {
                account,
                to,
                cc,
                bcc,
                subject,
                text,
            } => {
                let list = |people: Vec<Recipient>| people.into_iter().map(Into::into).collect();
                let filled = (
                    [list(to), list(cc), list(bcc)],
                    Subject::new(&subject),
                    Fragment::from_text(&text),
                );
                self.open_new(compose, account, Some(filled));
            }
            Start::Answer { message, kind } => self.open_answer(compose, message, kind).await,
            Start::Message(message) => self.open_message(compose, message).await,
            Start::Draft(draft) => self.open_draft(compose, draft),
            Start::OtherVersion(draft) => self.open_other(compose, draft).await,
        }
    }

    fn open_new(
        &mut self,
        compose: ComposeId,
        account: Option<AccountId>,
        filled: Option<([RecipientList; 3], Subject, Fragment)>,
    ) {
        let own = account
            .and_then(|account| self.own(account))
            .or_else(|| self.accounts.first());
        let Some(own) = own else {
            self.not_opened(compose, Problem::no_account());
            return;
        };
        let signature = self.shelf.default_for(own.id, false);
        let mut draft = Draft::new(own.sender.clone(), signature);
        if let Some(([to, cc, bcc], subject, text)) = filled {
            (draft.to, draft.cc, draft.bcc) = (to, cc, bcc);
            draft.subject = subject;
            draft.written = text;
        }
        self.opened(
            compose,
            Opening {
                draft,
                extra: Extra::default(),
                fresh: Vec::new(),
                row: None,
                is_copy: false,
                is_deleted: false,
                is_secret: false,
            },
        );
    }

    async fn open_answer(
        &mut self,
        compose: ComposeId,
        message: MessageId,
        kind: my_mail_compose::AnswerKind,
    ) {
        if is_from_file(message) {
            return self.open_answer_to_file(compose, message, kind).await;
        }
        let read = match self.store.message_to_read(message).await {
            Ok(Some(read)) => read,
            Ok(None) => return self.not_opened(compose, Problem::not_found()),
            Err(error) => return self.not_opened(compose, Problem::from_store(&error)),
        };
        let account = read.message.account;
        let Some(own) = self.own(account) else {
            return self.not_opened(compose, Problem::no_account());
        };
        let from = own.sender.clone();
        let client = self.clients.mailbox(account, &own.mailbox).ok();
        let aliases = self.aliases(account).await;
        // Settings → Writing: "Replies and forwards" (DESIGN §3.9).
        let signature = self.shelf.default_for(account, true);
        let (store, opens) = (self.store.clone(), self.opens.clone());
        let protects = self.protects.clone();
        let work = self.tasks.spawn(async move {
            let around = open::Around {
                store,
                client,
                opens,
                protects,
            };
            let opening = open::answer(around, read, kind, from, aliases, signature).await;
            Report::Opened(
                compose,
                Box::new(opening.map(|opening| Some(Found::Ready(Box::new(opening))))),
            )
        });
        let coming = Coming {
            what: None,
            there: None,
            work,
        };
        self.coming.insert(compose, coming);
    }

    /// The other addresses of an account.
    async fn aliases(&self, account: AccountId) -> Vec<String> {
        let known = self.store.account_addresses(account).await;
        known.unwrap_or_else(|error| {
            // At worst the user is among the recipients.
            tracing::warn!(%error, "an account's other addresses cannot be read");
            Vec::new()
        })
    }

    /// Opens an answer to a message that is a file. It goes from the account the message was sent to, else from the first.
    async fn open_answer_to_file(
        &mut self,
        compose: ComposeId,
        message: MessageId,
        kind: my_mail_compose::AnswerKind,
    ) {
        let Some(mail) = self.from_files.get(message) else {
            return self.not_opened(compose, Problem::not_found());
        };
        let people = mail.read.to.iter().chain(&mail.read.cc);
        let written_to: HashSet<String> = people.map(|person| person.address.key()).collect();
        let mut found = None;
        for own in &self.accounts {
            let aliases = self.aliases(own.id).await;
            let address = ClaimedAddress::new(own.sender.address.address().as_str()).key();
            let mut addresses = aliases.iter().map(|alias| ClaimedAddress::new(alias).key());
            let is_its = written_to.contains(&address)
                || addresses.any(|address| written_to.contains(&address));
            if is_its || found.is_none() {
                found = Some((own.id, own.sender.clone(), aliases));
            }
            if is_its {
                break;
            }
        }
        let Some((account, from, aliases)) = found else {
            return self.not_opened(compose, Problem::no_account());
        };
        let signature = self.shelf.default_for(account, true);
        let keys = (self.opens.clone(), self.protects.clone());
        let work = self.tasks.spawn(async move {
            let opening = open::answer_file(mail, keys, kind, from, aliases, signature).await;
            Report::Opened(
                compose,
                Box::new(opening.map(|opening| Some(Found::Ready(Box::new(opening))))),
            )
        });
        let coming = Coming {
            what: None,
            there: None,
            work,
        };
        self.coming.insert(compose, coming);
    }

    async fn open_message(&mut self, compose: ComposeId, message: MessageId) {
        let read = match self.store.message_to_read(message).await {
            Ok(Some(read)) => read.message,
            Ok(None) => return self.not_opened(compose, Problem::not_found()),
            Err(error) => return self.not_opened(compose, Problem::from_store(&error)),
        };
        let what = Start::Message(message);
        self.open_from_server(compose, read.account, read.server_id, what)
            .await;
    }

    /// Opens what another device made of a draft, in a window beside it.
    async fn open_other(&mut self, compose: ComposeId, draft: DraftId) {
        let Some((account, server_id)) = self.other_version(draft) else {
            return self.not_opened(compose, Problem::not_found());
        };
        self.open_from_server(compose, account, server_id, Start::OtherVersion(draft))
            .await;
    }

    /// Opens a draft the server has.
    async fn open_from_server(
        &mut self,
        compose: ComposeId,
        account: AccountId,
        server_id: ServerId,
        what: Start,
    ) {
        let here = match self
            .store
            .draft_of_message(account, server_id.clone())
            .await
        {
            Ok(here) => here,
            Err(error) => return self.not_opened(compose, Problem::from_store(&error)),
        };
        // One draft has several ways to it: from the list, as another version, from this computer.
        let there = (account, server_id.clone());
        if self.raise_coming(compose, &what, Some(&there)) {
            return;
        }
        if let Some(draft) = here {
            if self.raise(compose, draft) || self.raise_coming(compose, &Start::Draft(draft), None)
            {
                return;
            }
            if self
                .parcels
                .get(&draft)
                .is_some_and(|parcel| parcel.item.is_some())
            {
                // It waits in the outbox: opening it takes it back.
                return self.take_back(draft, compose).await;
            }
        }
        let Some(own) = self.own(account) else {
            return self.not_opened(compose, Problem::no_account());
        };
        let from = own.sender.clone();
        let client = match self.client(account) {
            Some(Ok(client)) => client,
            Some(Err(error)) => {
                return self.not_opened(compose, Problem::from_provider(&error));
            }
            None => return self.not_opened(compose, Problem::no_account()),
        };
        let known = self.shelf.known();
        let here_is = self.stock();
        let unmade = if here.is_none() && self.way(account) == Way::ServerDraft {
            self.unmade(account)
        } else {
            Vec::new()
        };
        let work = self.tasks.spawn(async move {
            let opening = match client {
                Client::Graph(client) => {
                    open::message(here_is, client, server_id, here, unmade, from, known).await
                }
                client => open::version(here_is, client, server_id, here, from, known).await,
            };
            Report::Opened(compose, Box::new(opening))
        });
        let coming = Coming {
            what: Some(what),
            there: Some(there),
            work,
        };
        self.coming.insert(compose, coming);
    }

    /// Shows the window that is being opened for the same: asked for as `what`, or the server's draft `there`.
    fn raise_coming(
        &self,
        compose: ComposeId,
        what: &Start,
        there: Option<&(AccountId, ServerId)>,
    ) -> bool {
        let same = self.coming.iter().find(|(_, coming)| {
            coming.what.as_ref() == Some(what)
                || there.is_some_and(|there| coming.there.as_ref() == Some(there))
        });
        if let Some((open, _)) = same {
            let open = *open;
            self.emit(WritingEvent::Raise { compose, open });
        }
        same.is_some()
    }

    /// Shows the window that has `draft` already.
    fn raise(&self, compose: ComposeId, draft: DraftId) -> bool {
        let open = self
            .windows
            .iter()
            .find(|(_, window)| window.id == Some(draft));
        if let Some((open, _)) = open {
            self.emit(WritingEvent::Raise {
                compose,
                open: *open,
            });
        }
        open.is_some()
    }

    /// Opens a draft of this computer.
    pub(super) fn open_draft(&mut self, compose: ComposeId, draft: DraftId) {
        if self.raise(compose, draft) {
            return;
        }
        if self
            .parcels
            .get(&draft)
            .is_some_and(|parcel| parcel.item.is_some())
        {
            return self.not_opened(compose, Problem::not_found());
        }
        let there = self.parcels.get(&draft).and_then(|parcel| {
            let copy = parcel.row.server.as_ref()?;
            Some((parcel.row.account, copy.id.clone()))
        });
        let what = Start::Draft(draft);
        if self.raise_coming(compose, &what, there.as_ref()) {
            return;
        }
        let senders: Vec<Sender> = self.accounts.iter().map(|own| own.sender.clone()).collect();
        let (here, known) = (self.stock(), self.shelf.known());
        #[cfg(test)]
        let gate = Arc::clone(&self.config.open_gate);
        let work = self.tasks.spawn(async move {
            #[cfg(test)]
            gate.pass().await;
            let sender = |account| senders.into_iter().find(|one| one.account == account);
            let opening = open::stored(here, draft, sender, known).await;
            let opening =
                opening.map(|opening| opening.map(|opening| Found::Ready(Box::new(opening))));
            Report::Opened(compose, Box::new(opening))
        });
        let coming = Coming {
            what: Some(what),
            there,
            work,
        };
        self.coming.insert(compose, coming);
    }

    /// What was to be opened was found.
    async fn arrived(&mut self, compose: ComposeId, found: Found) {
        let mut opening = match found {
            Found::Ready(opening) => *opening,
            Found::Ours(draft) => return self.open_here(compose, draft).await,
            Found::Newer { old, fetched } => match self.take_newer(compose, &old, *fetched).await {
                Some(opening) => opening,
                None => return,
            },
        };
        if let Some(row) = &opening.row {
            if self.raise(compose, row.id) {
                return;
            }
            // It was read beside this hub, which may have written it since.
            let now = match self.store.draft(row.id).await {
                Ok(Some(now)) => now,
                Ok(None) => return self.not_opened(compose, Problem::not_found()),
                Err(error) => return self.not_opened(compose, Problem::from_store(&error)),
            };
            if !is_as_read(row, &now) {
                return self.open_here(compose, row.id).await;
            }
            // What the server has of it may have changed all the same.
            let row = opening.row.insert(now);
            let way = self.way(row.account);
            let parcel = self
                .parcels
                .entry(row.id)
                .and_modify(|parcel| parcel.renew(row.clone(), way))
                .or_insert_with(|| Parcel::new(row.clone(), way));
            parcel.opened(opening.is_deleted);
            if parcel.item.is_some() {
                // It waits in the outbox: since this began, or the drafts could not be read at the
                // start. Opening it takes it back.
                return self.take_back(row.id, compose).await;
            }
        }
        // Who is in its groups may have changed since it was written.
        let draft = &mut opening.draft;
        for list in [&mut draft.to, &mut draft.cc, &mut draft.bcc] {
            whom::renew(&self.store, list).await;
        }
        self.opened(compose, opening);
    }

    fn stock(&self) -> open::Stock {
        open::Stock {
            store: self.store.clone(),
            protects: self.protects.clone(),
        }
    }

    /// Opens the draft as it is here, and takes it out of the outbox when it waits there.
    async fn open_here(&mut self, compose: ComposeId, draft: DraftId) {
        let parcel = self.parcels.get(&draft);
        if parcel.is_some_and(|parcel| parcel.item.is_some()) {
            self.take_back(draft, compose).await;
        } else {
            self.open_draft(compose, draft);
        }
    }

    /// Puts the server's newer version in the place of `old`, unless the user has that open or changed it
    /// while the server was asked: then that one is shown, and saving it keeps both.
    async fn take_newer(
        &mut self,
        compose: ComposeId,
        old: &DraftRow,
        fetched: Fetched,
    ) -> Option<Opening> {
        if self.raise(compose, old.id) {
            return None;
        }
        if self.raise_coming(compose, &Start::Draft(old.id), None) {
            return None;
        }
        // One that is opened as a copy leaves the old one where it is.
        if !fetched.is_cut() {
            if versions::has_more_here(old) {
                // The server never had that.
                self.open_here(compose, old.id).await;
                return None;
            }
            match self.store.give_way(old).await {
                Ok(true) => {
                    if let Some(mut parcel) = self.parcels.remove(&old.id) {
                        parcel.halt().await;
                    }
                }
                Ok(false) => {
                    self.open_here(compose, old.id).await;
                    return None;
                }
                Err(error) => {
                    self.not_opened(compose, Problem::from_store(&error));
                    return None;
                }
            }
        }
        match open::keep(&self.store, fetched).await {
            Ok(opening) => Some(opening),
            Err(trouble) => {
                self.not_opened(compose, trouble.problem());
                None
            }
        }
    }

    /// A mail is there: shows it.
    fn opened(&mut self, compose: ComposeId, opening: Opening) {
        let Opening {
            draft,
            extra,
            fresh,
            row,
            is_copy,
            is_deleted: _,
            is_secret,
        } = opening;
        if let Some(id) = row.as_ref().map(|row| row.id)
            && self.raise(compose, id)
        {
            return;
        }
        if self.own(draft.from.account).is_none() {
            // It was removed while the mail was looked for. What is stored stays, should it come back.
            return self.not_opened(compose, Problem::no_account());
        }
        let is_long = row
            .as_ref()
            .is_some_and(|row| Fields::read(&row.fields).is_too_long);
        let kept = extra.protection.clone();
        let kept_as = row.as_ref().map_or(Protection::None, |row| row.protection);
        let wanted = match &row {
            Some(row) => row.protection,
            // What was encrypted is never written down readable, not even for the moment until the user says how it goes.
            None if is_secret => Protection::Encrypted,
            // The answer to an encrypted message is encrypted, too.
            None if kept.is_answer && kept.left_out != Some(guard::LeftOut::NoKey) => {
                Protection::Encrypted
            }
            None => Protection::None,
        };
        let mut window = Window {
            created: draft.clone(),
            draft,
            extra,
            last_id: fresh.iter().map(|file| file.id).min().unwrap_or(0),
            fresh,
            id: row.as_ref().map(|row| row.id),
            made_here: false,
            is_copy,
            signature_chosen: false,
            dirty: false,
            unsaved: false,
            touched: false,
            unsaved_since: None,
            save_at: None,
            kept_at: row.as_ref().map(|row| row.changed_at),
            fault: None,
            length: if is_long { Length::Kept } else { Length::Usual },
            is_long,
            loose: Vec::new(),
            after: None,
            is_checked: false,
            has_groups_read: false,
            text_by: None,
            leaving: false,
            went_on: false,
            past: None,
            news: None,
            widths: HashMap::new(),
            mention: None,
            told: None,
            guard: Guard::new(kept, wanted),
            kept_as,
            closed_text: None,
            // Its files may just be exchanged.
            is_closing: row
                .as_ref()
                .is_some_and(|row| self.closed_for.is_at(row.id)),
            not_closed: None,
            held: Vec::new(),
            taking_out: None,
        };
        if let Some(signature) = window.draft.signature.content() {
            let pictures = self.shelf.pictures_in(signature);
            window.add_pictures(pictures);
        }
        window.guard.place_subject(&mut window.draft);
        window.guard.covered_at = None;
        window.created = window.draft.clone();
        let content = content_of(compose, &mut window);
        self.emit(WritingEvent::Opened(Box::new(content)));
        let account = window.draft.from.account;
        for file in &window.draft.attachments {
            let Some(content_id) = &file.content_id else {
                continue;
            };
            if let Some(at) = place_of(&window.fresh, row.as_ref(), file.id.0) {
                self.fetch_picture(compose, account, content_id.clone(), at);
            }
        }
        if let Some(row) = row {
            let way = self.way(row.account);
            self.parcels
                .entry(row.id)
                .and_modify(|parcel| parcel.renew(row.clone(), way))
                .or_insert_with(|| Parcel::new(row, way));
        }
        self.windows.insert(compose, window);
        self.mention(compose);
    }

    fn fetch_picture(
        &mut self,
        compose: ComposeId,
        account: AccountId,
        content_id: String,
        at: PictureAt,
    ) {
        let source = match &at {
            PictureAt::Server(origin) => origin.account,
            PictureAt::Here(_) | PictureAt::Stored(_) | PictureAt::Closed(_) => account,
        };
        let client = self.client(source).and_then(Result::ok);
        let closer = self.closer(account);
        let store = self.store.clone();
        self.tasks.spawn(async move {
            Report::Picture {
                compose,
                content_id,
                picture: open::picture(store, client, closer, at).await,
            }
        });
    }

    // ----- Changes -----

    /// The mail was changed: it is saved soon.
    pub(super) fn touch(&mut self, compose: ComposeId) {
        if let Some(window) = self.windows.get_mut(&compose) {
            window.touched = true;
            window.unsaved = true;
            window.went_on = true;
            window.not_closed = None;
        }
        self.save_soon(compose);
        self.mention(compose);
    }

    fn save_soon(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let now = Instant::now();
        let since = *window.unsaved_since.get_or_insert(now);
        window.save_at =
            Some((now + self.config.save_after).min(since + self.config.save_at_least));
    }

    /// Saves what is due.
    async fn due(&mut self, now: Instant) {
        self.throw_leftovers_away(now).await;
        self.give_back(now);
        if self.read_again_at.take_if(|at| *at <= now).is_some() {
            self.follow_accounts().await;
            if self.is_restored {
                self.follow_queued().await;
            } else {
                self.restore().await;
            }
        }
        for compose in self.window_ids() {
            let Some(window) = self.windows.get_mut(&compose) else {
                continue;
            };
            if window.text_by.take_if(|by| *by <= now).is_some() && window.dirty {
                self.never_came(compose).await;
            }
            let Some(window) = self.windows.get_mut(&compose) else {
                continue;
            };
            if window.save_at.is_none_or(|at| at > now) {
                continue;
            }
            window.save_at = None;
            window.unsaved_since = None;
            // It is tried once more.
            window.not_closed = None;
            if window.dirty {
                self.emit(WritingEvent::ContentWanted { compose });
            }
            let _ = self.keep(compose).await;
        }
    }

    /// The text as the editors have it.
    async fn content(
        &mut self,
        compose: ComposeId,
        body: String,
        signature: Option<String>,
        quote: Option<String>,
    ) {
        if !self.windows.contains_key(&compose) {
            return;
        }
        let texts = Texts {
            body,
            signature,
            quote,
        };
        let read = blocking(move || {
            let read =
                |html: &str| Fragment::from_editor(html, picture_source).map(|read| read.fragment);
            texts.read(read).map_err(|_| texts)
        })
        .await;
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        window.text_by = None;
        match read {
            Some(Ok(read)) => {
                window.takes_text(false);
                self.take_texts(compose, read);
            }
            Some(Err(texts)) => {
                if !self.keep_long(compose, texts).await {
                    return;
                }
            }
            // It stays "to be saved" and is asked for again.
            None => return self.save_soon(compose),
        }
        let _ = self.keep(compose).await;
        self.mention(compose);
    }

    /// A text that is too long to be sent is written down all the same. One that is too long even for that is
    /// said to be while the user can still do something about it. `false` then.
    async fn keep_long(&mut self, compose: ComposeId, texts: Texts) -> bool {
        let read = blocking(move || {
            texts.read(|html: &str| {
                Fragment::from_editor_to_keep(html, picture_source).map(|read| read.fragment)
            })
        })
        .await;
        let Some(window) = self.windows.get_mut(&compose) else {
            return false;
        };
        if let Some(Ok(read)) = read {
            window.takes_text(true);
            self.take_texts(compose, read);
            return true;
        }
        let is_known = window.length == Length::NotKept && self.stop_at.is_none();
        window.length = Length::NotKept;
        // It was given, and giving it again changes nothing.
        window.dirty = false;
        if !is_known {
            tracing::error!("a text is too long to be kept");
            let problem = stopped_problem();
            self.emit(WritingEvent::CannotKeep { compose, problem });
        }
        false
    }

    /// Takes over what the editors have, when it is something else.
    fn take_texts(&mut self, compose: ComposeId, read: ReadTexts) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let ReadTexts {
            written,
            signature,
            quote,
        } = read;
        let was_dirty = std::mem::take(&mut window.dirty);
        let mut changed = false;
        let written = written.with_picture_widths(|source| match source {
            PictureSource::Inline(id) => window.widths.get(id).copied(),
            PictureSource::Remote(_) => None,
        });
        // Without a change of the user's only the form can be different: what another program wrote
        // stays as it is. Words that differ are taken whatever was said of them.
        if (was_dirty && written != window.draft.written)
            || written.text() != window.draft.written.text()
        {
            window.draft.written = written;
            changed = true;
        }
        if let Some(signature) = signature
            && window
                .draft
                .signature
                .content()
                .unwrap_or(&Fragment::default())
                != &signature
        {
            window.draft.signature = if signature.is_empty() {
                DraftSignature::Removed
            } else {
                DraftSignature::Changed(signature)
            };
            changed = true;
        }
        let quote = match quote {
            ReadQuote::AsBefore => window.draft.quote.clone(),
            ReadQuote::TakenOut => None,
            ReadQuote::Changed(quote) => {
                // From now on it is what the editor had that goes out.
                window.extra.missing.sent_quote |= window.extra.missing.quote;
                Some(quote)
            }
        };
        if window.draft.quote != quote {
            window.draft.quote = quote;
            changed = true;
        }
        if changed {
            window.touched = true;
            window.unsaved = true;
            window.went_on = true;
        }
    }

    /// Looks for words that speak of a file.
    fn mention(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let words = check(&window.draft, &self.words)
            .warnings
            .into_iter()
            .find_map(|warning| match warning {
                Warning::NoAttachment(mention) if !mention.is_in_subject => Some(mention.phrase),
                _ => None,
            })
            .filter(|_| window.loose.is_empty());
        if words != window.mention {
            window.mention.clone_from(&words);
            self.emit(WritingEvent::Mention { compose, words });
        }
    }

    async fn set_account(&mut self, compose: ComposeId, account: AccountId) {
        let from = self.own(account).map(|own| own.sender.clone());
        let Some(window) = self.windows.get(&compose) else {
            return;
        };
        let Some(from) = from else {
            return self.not_done(compose, MailTask::SetAccount, Problem::no_account());
        };
        if window.draft.from.account == account {
            return;
        }
        if let Some(id) = window.id {
            self.halt(id).await;
            match self.store.move_draft(id, account, new_key()).await {
                Ok(left) => {
                    if let Some(left) = left {
                        self.take_on(left).await;
                    }
                }
                // Its account was removed for good, and what was stored of it with that.
                Err(StoreError::NotFound { .. }) if self.is_draft_gone(compose, id).await => {}
                Err(error) => {
                    tracing::error!(%error, "a draft could not go to another account");
                    let problem = Problem::from_store(&error);
                    return self.not_done(compose, MailTask::SetAccount, problem);
                }
            }
        }
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let is_answer = kind_of(&window.draft) != DraftKind::New;
        let signature = if window.signature_chosen {
            window.draft.signature.clone()
        } else {
            self.shelf.default_for(account, is_answer)
        };
        let before = window.draft.signature.clone();
        window.draft.set_from(from, signature);
        let changed = window.draft.signature != before;
        if window.id.is_some() || window.touched {
            window.unsaved = true;
        }
        // It was encrypted for the key of the account before. The next writing encrypts all of it for this one's.
        window.closed_text = None;
        if changed {
            self.signature_changed(compose);
        }
        let _ = self.keep(compose).await;
    }

    /// Something in an open mail stays as it was. The interface hears that, and once more how the mail is: it may
    /// show already what was wanted.
    pub(super) fn not_done(&mut self, compose: ComposeId, task: MailTask, problem: Problem) {
        tracing::warn!(?task, reason = ?problem.reason, "something in a mail was not done");
        if let Some(window) = self.windows.get_mut(&compose) {
            window.told = None;
        }
        self.emit(WritingEvent::NotDone {
            compose,
            task,
            problem,
        });
    }

    /// Whether the stored draft is gone; the window has all of it then ([`Self::orphaned`]).
    async fn is_draft_gone(&mut self, compose: ComposeId, draft: DraftId) -> bool {
        self.reload(draft).await;
        self.windows
            .get(&compose)
            .is_some_and(|window| window.id.is_none())
    }

    /// The stored draft `id` is gone while its mail is open: its account was removed for good. The text is in the
    /// window, and the copies of its files are on the disk until the next start: they are written down
    /// anew with it.
    pub(super) fn orphaned(&mut self, row: &DraftRow) {
        let window = self
            .windows
            .values_mut()
            .find(|window| window.id == Some(row.id));
        let Some(window) = window else {
            return;
        };
        tracing::info!("an open mail is written down anew: its draft is gone");
        window.id = None;
        (window.unsaved, window.touched, window.made_here) = (true, true, true);
        for loose in &mut window.loose {
            loose.row = None;
        }
        let mut attachments = std::mem::take(&mut window.draft.attachments);
        for attachment in attachments.iter_mut().filter(|file| file.id.0 > 0) {
            let id = window.next_id();
            let known = row.files.iter().find(|file| file.id == attachment.id.0);
            attachment.id.0 = id;
            window.fresh.push(Fresh {
                id,
                name: attachment.name.clone(),
                media_type: known
                    .map(|file| file.media_type.clone())
                    .unwrap_or_default(),
                size: attachment.size,
                content_id: attachment.content_id.clone(),
                origin: known.and_then(|file| file.origin.clone()),
                bytes: None,
                is_sealed: known.is_some_and(|file| file.sealed_size.is_some()),
                stored: known.and_then(|file| file.stored.clone()),
                sha256: known.and_then(|file| file.sha256),
                hidden: known.and_then(|file| file.hidden),
            });
        }
        window.draft.attachments = attachments;
    }

    /// The new drafts of `account` that the server was asked for and whose messages are not known yet, by their
    /// keys: the list may bring one of them before.
    fn unmade(&self, account: AccountId) -> Vec<(DraftId, my_mail_graph::DraftKey)> {
        self.parcels
            .values()
            .filter(|parcel| {
                let row = &parcel.row;
                row.account == account
                    && row.server.is_none()
                    && !row.dropped
                    && (row.asked || parcel.is_saving())
            })
            .filter_map(|parcel| {
                let key = my_mail_graph::DraftKey::from_stored(&parcel.row.key)?;
                Some((parcel.row.id, key))
            })
            .collect()
    }

    /// Another draft that was opened from the list was the message of `draft`, and gave way to it
    /// ([`Courier::claim`](super::server_draft::Courier)). Its window stays, with a mail nobody has written in.
    pub(super) async fn gave_way(&mut self, draft: DraftId) {
        let Some((account, copy)) = self.parcels.get(&draft).and_then(|parcel| {
            let copy = parcel.row.server.as_ref()?;
            Some((parcel.row.account, copy.id.clone()))
        }) else {
            return;
        };
        let others = self.parcels.values().filter(|parcel| {
            let row = &parcel.row;
            row.id != draft
                && row.account == account
                && row.server.as_ref().is_some_and(|own| own.id == copy)
        });
        for other in others.map(|parcel| parcel.row.id).collect::<Vec<_>>() {
            let untouched = self.windows.iter().find(|(_, window)| {
                window.id == Some(other) && !window.touched && !window.has_more_than_store()
            });
            let untouched = untouched.map(|(compose, _)| *compose);
            self.reload(other).await;
            if let Some(window) = untouched.and_then(|compose| self.windows.get_mut(&compose))
                && window.id.is_none()
            {
                // It is written down when something is written in it.
                (window.unsaved, window.touched) = (false, false);
            }
        }
    }

    fn set_signature(&mut self, compose: ComposeId, signature: Option<SignatureId>) {
        let signature = signature.map_or(DraftSignature::Removed, |id| self.shelf.get(id));
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        window.signature_chosen = true;
        if window.draft.signature == signature {
            return;
        }
        window.draft.signature = signature;
        self.signature_changed(compose);
        self.touch(compose);
    }

    fn signature_changed(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let content = window
            .draft
            .signature
            .content()
            .cloned()
            .unwrap_or_default();
        let pictures = self.shelf.pictures_in(&content);
        window.add_pictures(pictures.clone());
        let account = window.draft.from.account;
        self.emit(WritingEvent::SignatureReplaced {
            compose,
            html: content.for_editor(picture_name),
        });
        for picture in pictures {
            let at = PictureAt::Here(picture.bytes);
            self.fetch_picture(compose, account, picture.content_id, at);
        }
    }

    fn reply_to_sender_only(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let sender_only = read_list(&window.extra.sender_only);
        if sender_only.is_empty() || kind_of(&window.draft) != DraftKind::ReplyAll {
            return;
        }
        window.draft.to = sender_only;
        window.draft.cc = RecipientList::new();
        if let Some(answering) = &mut window.draft.answering {
            answering.kind = my_mail_compose::AnswerKind::Reply;
        }
        if let Some(answers) = &mut window.extra.answers {
            answers.kind = my_mail_compose::AnswerKind::Reply.into();
        }
        self.touch(compose);
    }

    // ----- Files -----

    /// Copies a file or picture into the mail. It has its place in the stored draft before that begins: a
    /// disk that refuses it says so now, and not when my-mail is being closed.
    async fn take_in(&mut self, compose: ComposeId, from: PictureFrom, in_text: bool) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let id = window.next_id();
        let name = match &from {
            PictureFrom::File(path) => {
                SafeFileName::new(&path.file_name().unwrap_or_default().to_string_lossy())
            }
            PictureFrom::Bytes(_) => SafeFileName::new("picture"),
        };
        window.touched = true;
        window.unsaved = true;
        window.went_on = true;
        let row = match self.hold_place(compose, name.clone()).await {
            Err(problem) if matches!(from, PictureFrom::Bytes(_)) => {
                return self.not_done(compose, MailTask::AttachPicture, problem);
            }
            row => row.ok(),
        };
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let go_on = Arc::new(AtomicBool::new(true));
        window.loose.push(Loose {
            id,
            row,
            name,
            size: 0,
            end: (row.is_none()).then_some(FileProgress::Failed(FileFault::DiskFull)),
            from: from.clone(),
            in_text,
            go_on: Arc::clone(&go_on),
        });
        if row.is_some() {
            let store = self.store.clone();
            let copies = self.copies.clone();
            let closer = self.closer_for(compose);
            #[cfg(test)]
            let gate = Arc::clone(&self.config.copy_gate);
            self.tasks.spawn(async move {
                #[cfg(test)]
                gate.pass().await;
                let failed = Err(FileProgress::Failed(FileFault::Unreadable));
                let taken = if let Some(closer) = closer {
                    // It is encrypted before anything of it is on the disk.
                    match blocking(move || read_in(&copies, from, in_text, &go_on)).await {
                        Some(Ok(read)) => closed_file(&closer, read).await,
                        Some(Err(end)) => Err(end),
                        None => failed,
                    }
                } else {
                    blocking(move || copy_in(&store, &copies, from, in_text, &go_on))
                        .await
                        .unwrap_or(failed)
                };
                Report::Copied(compose, id, taken)
            });
        }
        self.mention(compose);
    }

    /// Writes down that a file of this name belongs to the mail and is not there yet.
    async fn hold_place(&mut self, compose: ComposeId, name: SafeFileName) -> Result<i64, Problem> {
        self.keep(compose).await?;
        let draft = self
            .windows
            .get(&compose)
            .and_then(|window| window.id)
            .ok_or_else(Problem::not_found)?;
        let file = NewDraftFile {
            name,
            media_type: String::new(),
            size: 0,
            content_id: None,
            sealed_for: None,
            copy: None,
            server_id: None,
            origin: None,
            hidden: None,
        };
        let row = self
            .store
            .add_draft_file(draft, file)
            .await
            .map_err(|error| {
                tracing::error!(%error, "a file could not be written down");
                Problem::from_store(&error)
            })?
            .ok_or_else(Problem::not_found)?;
        if let Some(parcel) = self.parcels.get_mut(&draft) {
            parcel.copying.insert(row);
        }
        self.reload(draft).await;
        Ok(row)
    }

    /// Gives up a file or picture that is not in the mail yet, with its place in the stored draft. When that
    /// cannot be written down it stays as one that failed: the mail would wait for it for ever, unseen.
    async fn give_up_loose(&mut self, compose: ComposeId, id: i64) -> Result<(), Problem> {
        let Some(window) = self.windows.get(&compose) else {
            return Ok(());
        };
        let draft = window.id;
        let known = window.loose.iter().find(|loose| loose.id == id);
        if let Some(row) = known.and_then(|loose| loose.row) {
            if let Err(error) = self.store.delete_draft_file(row).await {
                tracing::error!(%error, "a file that was taken out is still in its draft");
                self.fail_loose(compose, id);
                return Err(Problem::from_store(&error));
            }
            if let Some(parcel) = draft.and_then(|draft| self.parcels.get_mut(&draft)) {
                parcel.copying.remove(&row);
            }
        }
        if let Some(window) = self.windows.get_mut(&compose) {
            window.loose.retain(|loose| loose.id != id);
        }
        if let Some(draft) = draft {
            self.reload(draft).await;
        }
        Ok(())
    }

    async fn copied(&mut self, compose: ComposeId, id: i64, taken: Result<Taken, FileProgress>) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let Some(place) = window.loose.iter().position(|loose| loose.id == id) else {
            // Taken out meanwhile; the copy goes with it.
            return;
        };
        match taken {
            Err(end) => {
                if matches!(window.loose[place].from, PictureFrom::Bytes(_)) {
                    // When its place cannot be given up it is shown as a file that failed.
                    let _ = self.give_up_loose(compose, id).await;
                    if end == FileProgress::Failed(FileFault::DiskFull) {
                        let problem = Problem {
                            reason: ProblemReason::Storage,
                            details: String::new(),
                        };
                        self.not_done(compose, MailTask::AttachPicture, problem);
                    } else {
                        self.emit(WritingEvent::PictureRefused { compose });
                    }
                } else {
                    window.loose[place].end = Some(end);
                }
            }
            Ok(taken) => {
                window.touched = true;
                window.unsaved = true;
                if self.keep(compose).await.is_err() {
                    self.fail_loose(compose, id);
                } else {
                    self.add_copied(compose, id, taken).await;
                }
            }
        }
        self.mention(compose);
    }

    fn fail_loose(&mut self, compose: ComposeId, id: i64) {
        if let Some(window) = self.windows.get_mut(&compose)
            && let Some(loose) = window.loose.iter_mut().find(|loose| loose.id == id)
        {
            loose.end = Some(FileProgress::Failed(FileFault::DiskFull));
        }
    }

    async fn add_copied(&mut self, compose: ComposeId, loose: i64, taken: Taken) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let is_kept_closed = window.kept_as == Protection::Encrypted;
        if window.is_closing || is_kept_closed != (window.guard.wanted == Protection::Encrypted) {
            // Its draft is about to be kept in the other way, and this goes along then.
            return window.held.push((loose, taken));
        }
        if taken.sealed_from.is_some() != is_kept_closed {
            return self.turn_copy(compose, loose, taken, is_kept_closed);
        }
        let Some(window) = self.windows.get(&compose) else {
            return;
        };
        let (Some(id), Some(known)) = (
            window.id,
            window.loose.iter().find(|known| known.id == loose),
        ) else {
            return;
        };
        let content_id = taken.picture.as_ref().map(|_| new_content_id());
        let name = match (&known.from, &taken.picture) {
            (PictureFrom::Bytes(_), Some(picture)) => {
                let kind = picture.format().media_type();
                let extension = kind.rsplit('/').next().unwrap_or("png");
                SafeFileName::new(&format!("picture.{extension}"))
            }
            _ => known.name.clone(),
        };
        let file = NewDraftFile {
            name,
            media_type: taken.media_type,
            size: taken
                .sealed_from
                .map_or(taken.copy.size(), |from| from.size),
            content_id: content_id.clone(),
            sealed_for: taken.sealed_from.map(|from| from.key),
            copy: Some(taken.copy),
            server_id: None,
            origin: None,
            hidden: taken.hidden,
        };
        let place = known.row;
        let added = match place {
            Some(place) => self.store.replace_draft_file(id, place, file).await,
            None => self.store.add_draft_file(id, file).await,
        };
        match added {
            Ok(Some(_)) => {}
            Ok(None) => return self.fail_loose(compose, loose),
            Err(error) => {
                tracing::error!(%error, "an attached file could not be written down");
                return self.fail_loose(compose, loose);
            }
        }
        if let Some((parcel, place)) = self.parcels.get_mut(&id).zip(place) {
            // It keeps its place, and is there now.
            parcel.copying.remove(&place);
        }
        self.reload(id).await;
        self.attachments_from_store(compose);
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        window.loose.retain(|known| known.id != loose);
        if let Some((content_id, picture)) = content_id.zip(taken.picture) {
            window.widths.insert(content_id.clone(), picture.size().0);
            self.emit(WritingEvent::Picture {
                compose,
                content_id,
                picture,
                place: true,
            });
        }
    }

    /// Takes over which files the stored draft has.
    fn attachments_from_store(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let Some(parcel) = window.id.and_then(|id| self.parcels.get(&id)) else {
            return;
        };
        window.draft.attachments = parcel
            .row
            .files
            .iter()
            .filter(|file| !file.dropped && !parcel.copying.contains(&file.id))
            .map(super::record::attachment)
            .chain(window.fresh.iter().map(Fresh::attachment))
            .collect();
    }

    async fn picture_as_file(&mut self, compose: ComposeId, content_id: &str) {
        if let Err(problem) = self.make_file(compose, content_id).await {
            self.not_done(compose, MailTask::PictureAsFile, problem);
        }
    }

    async fn make_file(&mut self, compose: ComposeId, content_id: &str) -> Result<(), Problem> {
        let Some(window) = self.windows.get_mut(&compose) else {
            return Ok(());
        };
        window.touched = true;
        window.unsaved = true;
        self.keep(compose).await?;
        let id = self
            .windows
            .get(&compose)
            .and_then(|window| window.id)
            .ok_or_else(Problem::not_found)?;
        let parcel = self.parcels.get(&id).ok_or_else(Problem::not_found)?;
        let file = parcel
            .row
            .files
            .iter()
            .find(|file| !file.dropped && file.content_id.as_deref() == Some(content_id))
            .cloned()
            .ok_or_else(Problem::not_found)?;
        let origin = match open::picture_of(&parcel.row, &file) {
            Some(PictureAt::Server(origin)) => Some(origin),
            _ => None,
        };
        let copy = match &file.stored {
            None => None,
            Some(stored) => {
                let (store, stored) = (self.store.clone(), stored.clone());
                let copied = blocking(move || {
                    let mut source = store.open_draft_file(&stored)?;
                    store.copy_for_draft(&mut source, u64::MAX, &|| true)
                })
                .await;
                let copy = copied.ok_or_else(stopped_problem)?.map_err(|error| {
                    tracing::error!(%error, "a picture could not be made a file");
                    match error {
                        CopyError::Store(error) => Problem::from_store(&error),
                        _ => stopped_problem(),
                    }
                })?;
                if !copy.is_what_was_noted(file.sha256) {
                    tracing::error!("a picture changed on the disk, and is not made a file");
                    return Err(stopped_problem());
                }
                Some(copy)
            }
        };
        // The picture stays: undoing in the editor brings it back. Sending leaves it out.
        let as_file = NewDraftFile {
            name: file.name,
            media_type: file.media_type,
            size: file.size,
            content_id: None,
            sealed_for: file.sealed_for,
            copy,
            server_id: None,
            origin,
            hidden: None,
        };
        let added = self.store.add_draft_file(id, as_file).await;
        self.reload(id).await;
        self.attachments_from_store(compose);
        self.mention(compose);
        match added {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(Problem::not_found()),
            Err(error) => Err(Problem::from_store(&error)),
        }
    }

    async fn remove_file(&mut self, compose: ComposeId, file: i64) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        if let Some(loose) = window.loose.iter().find(|loose| loose.id == file) {
            loose.go_on.store(false, Ordering::Relaxed);
            if let Err(problem) = self.give_up_loose(compose, file).await {
                self.not_done(compose, MailTask::RemoveFile, problem);
            }
            return self.mention(compose);
        }
        if file < 0 {
            window.fresh.retain(|fresh| fresh.id != file);
            window.draft.attachments.retain(|one| one.id.0 != file);
            return self.touch(compose);
        }
        let Some(id) = window.id else {
            return;
        };
        if let Err(error) = self.store.drop_draft_file(file).await {
            tracing::error!(%error, "a file could not be taken out of a draft");
            let problem = Problem::from_store(&error);
            return self.not_done(compose, MailTask::RemoveFile, problem);
        }
        window.touched = true;
        self.stop_file(id, file);
        if let Some(parcel) = self.parcels.get_mut(&id) {
            // Without it, the draft may be one that its server takes.
            parcel.may_be_taken_now();
        }
        self.reload(id).await;
        self.attachments_from_store(compose);
        self.mention(compose);
    }

    async fn try_file_again(&mut self, compose: ComposeId, file: i64) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let failed = window
            .loose
            .iter()
            .find(|loose| loose.id == file && loose.end.is_some());
        if let Some(loose) = failed {
            let (from, in_text) = (loose.from.clone(), loose.in_text);
            if let Err(problem) = self.give_up_loose(compose, file).await {
                return self.not_done(compose, MailTask::TryFileAgain, problem);
            }
            return self.take_in(compose, from, in_text).await;
        }
        if let Some(parcel) = window.id.and_then(|id| self.parcels.get_mut(&id)) {
            parcel.faults.remove(&file);
            parcel.go_on();
        }
    }

    // ----- Keeping -----

    /// Writes the mail down when it was changed. An error is in the window's state too, and it is tried
    /// again.
    pub(super) async fn keep(&mut self, compose: ComposeId) -> Result<(), Problem> {
        let kept = self.write_down(compose).await;
        if let Some(window) = self.windows.get_mut(&compose) {
            window.fault = kept.as_ref().err().cloned();
            if kept.is_err() && window.save_at.is_none() {
                window.save_at = Some(Instant::now() + STORE_AGAIN);
            }
        }
        kept
    }

    async fn write_down(&mut self, compose: ComposeId) -> Result<(), Problem> {
        let Some(window) = self.windows.get(&compose) else {
            return Ok(());
        };
        if !window.unsaved {
            if window.id.is_some() {
                self.drop_past(compose);
            }
            return Ok(());
        }
        let draft = window.draft.clone();
        let body = blocking(move || draft.body().html)
            .await
            .ok_or_else(stopped_problem)?;
        let Some(window) = self.windows.get(&compose) else {
            return Ok(());
        };
        // A copy that is still encrypted has to be opened first.
        let has_sealed = window.fresh.iter().any(|file| file.is_sealed);
        let is_plain =
            window.guard.wanted == Protection::None && window.kept_as == Protection::None;
        if !is_plain || has_sealed {
            return self.write_closed(compose, body).await;
        }
        let fields = window.fields().write();
        let failed = |error| {
            tracing::error!(%error, "a mail could not be written down");
            Problem::from_store(&error)
        };
        let mut id = window.id;
        if let Some(known) = id {
            let written = self
                .store
                .write_draft(known, fields.clone(), Some(body.clone()))
                .await
                .map_err(failed)?;
            if written.is_none() {
                // Its account was removed for good.
                self.reload(known).await;
                id = None;
            }
        }
        let Some(window) = self.windows.get_mut(&compose) else {
            return Ok(());
        };
        let id = if let Some(id) = id {
            id
        } else {
            let new = NewDraft {
                account: window.draft.from.account,
                key: new_key(),
                fields,
                body,
                server: None,
            };
            let id = self.store.add_draft(new).await.map_err(failed)?;
            window.made_here = true;
            window.id = Some(id);
            id
        };
        window.kept_at = Some(Timestamp::now());
        while let Some(fresh) = window.fresh.first().cloned() {
            let (store, number) = (self.store.clone(), fresh.id);
            let file = blocking(move || fresh.into_new(&store))
                .await
                .ok_or_else(stopped_problem)?
                .map_err(|error| match error {
                    CopyError::Store(error) => failed(error),
                    _ => stopped_problem(),
                })?;
            let added = self.store.add_draft_file(id, file).await.map_err(failed)?;
            window.fresh.remove(0);
            match added {
                Some(added) => {
                    for file in &mut window.draft.attachments {
                        if file.id.0 == number {
                            file.id.0 = added;
                        }
                    }
                }
                None => return Err(Problem::not_found()),
            }
        }
        window.unsaved = false;
        self.drop_past(compose);
        self.take_on(id).await;
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.written_in = Some(compose);
            parcel.changed();
        }
        Ok(())
    }

    /// The same for a mail that is signed or encrypted, or was. A text that is to be encrypted is so beside the hub, and until that is
    /// done the mail stays unsaved: this only begins it. **It is never written down readable.**
    async fn write_closed(&mut self, compose: ComposeId, body: String) -> Result<(), Problem> {
        let failed = |error| {
            tracing::error!(%error, "a mail could not be written down");
            Problem::from_store(&error)
        };
        let Some(window) = self.windows.get(&compose) else {
            return Ok(());
        };
        if window.is_closing {
            return Ok(());
        }
        if let Some(problem) = &window.not_closed {
            return Err(problem.clone());
        }
        let wanted = window.guard.wanted;
        let is_closed = wanted == Protection::Encrypted;
        let fields = window.fields().write();
        if let Some(id) = window.id {
            // Its account may be gone for good, and it with that.
            let row = self.store.draft(id).await.map_err(failed)?;
            if row.is_none() {
                self.reload(id).await;
                if let Some(window) = self.windows.get_mut(&compose) {
                    (window.id, window.kept_as) = (None, Protection::None);
                    window.closed_text = None;
                }
            }
        }
        let Some(window) = self.windows.get_mut(&compose) else {
            return Ok(());
        };
        let account = window.draft.from.account;
        let id = if let Some(id) = window.id {
            id
        } else {
            let new = NewDraft {
                account,
                key: new_key(),
                fields: fields.clone(),
                body: String::new(),
                server: None,
            };
            // It has its place at once, also when it can't be encrypted.
            let text = if is_closed {
                DraftText::NotYet
            } else {
                DraftText::Readable(String::new())
            };
            let id = self.store.add_protected_draft(new, text, wanted).await;
            let id = id.map_err(failed)?;
            (window.made_here, window.id, window.kept_as) = (true, Some(id), wanted);
            self.take_on(id).await;
            id
        };
        let key = self.closing_key(account).filter(|_| is_closed);
        let files = self.files_to_turn(id, is_closed, key);
        let is_text_for_it = key.is_some()
            && self
                .parcels
                .get(&id)
                .is_some_and(|parcel| parcel.row.sealed_for == key);
        let Some(window) = self.windows.get_mut(&compose) else {
            return Ok(());
        };
        if files.is_empty()
            && window.fresh.is_empty()
            && window.kept_as == wanted
            && is_closed
            && is_text_for_it
            && window.closed_text.as_ref() == Some(&body)
        {
            let written = self.store.write_draft(id, fields, None).await;
            written.map_err(failed)?.ok_or_else(Problem::not_found)?;
            window.unsaved = false;
            window.kept_at = Some(Timestamp::now());
            self.is_written(compose, id).await;
            return Ok(());
        }
        let work = Work {
            account,
            body,
            protection: wanted,
            files,
            fresh: window.fresh.clone(),
        };
        window.is_closing = true;
        let (sources, closer) = (self.sources(account), self.closer(account));
        let store = self.store.clone();
        self.tasks.spawn(async move {
            Report::Closed(
                compose,
                Box::new(closing::make(&store, closer.as_ref(), work, &sources).await),
            )
        });
        Ok(())
    }

    /// The files of a draft that are not kept as they are to be from now on: encrypted for `key`, or not. While it isn't known which key is
    /// used, each is encrypted anew.
    fn files_to_turn(&self, id: DraftId, is_closed: bool, key: Option<OwnKeyId>) -> Vec<DraftFile> {
        let Some(parcel) = self.parcels.get(&id) else {
            return Vec::new();
        };
        let files = parcel.row.files.iter().filter(|file| {
            let is_as_it_is_to_be = file.sealed_size.is_some() == is_closed
                && (!is_closed || key.is_some() && file.sealed_for == key);
            let is_turned = file.stored.is_some() && !is_as_it_is_to_be;
            // The server's copy goes when the draft is encrypted.
            let is_there = file.stored.is_none() && file.server_id.is_some();
            !file.dropped && (is_turned || is_there)
        });
        let files = files.cloned().map(|mut file| {
            if file.stored.is_none()
                && let Some(PictureAt::Server(origin)) = open::picture_of(&parcel.row, &file)
            {
                file.origin = Some(origin);
            }
            file
        });
        files.collect()
    }

    async fn is_written(&mut self, compose: ComposeId, id: DraftId) {
        self.drop_past(compose);
        self.take_on(id).await;
        self.attachments_from_store(compose);
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.written_in = Some(compose);
            parcel.changed();
        }
    }

    /// What was made of a mail to be kept.
    async fn closed(&mut self, compose: ComposeId, made: Result<Made, NotClosed>) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        window.is_closing = false;
        let written = match made {
            Ok(made)
                if made.protection != window.guard.wanted
                    || made.account != window.draft.from.account =>
            {
                // The user decided otherwise meanwhile, and that counts. The key of another account is another one.
                Ok(())
            }
            Ok(made) => self.write_made(compose, made).await,
            Err(error) => {
                tracing::warn!(%error, "a draft could not be made into what is kept");
                if let NotClosed::Keys(error) = &error {
                    window.guard.could_not_keep(error);
                }
                Err(error.problem())
            }
        };
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        if let Err(problem) = written {
            window.not_closed = Some(problem);
        }
        self.go_on_keeping(compose).await;
    }

    /// Nothing is encrypted for this draft any more: what waited for that is kept now.
    pub(super) async fn keep_what_waited(&mut self, draft: DraftId) {
        let mut windows = self.windows.iter_mut();
        let found = windows.find(|(_, window)| window.id == Some(draft));
        if let Some((compose, window)) = found {
            window.is_closing = false;
            let compose = *compose;
            self.go_on_keeping(compose).await;
        }
    }

    async fn go_on_keeping(&mut self, compose: ComposeId) {
        // What was written meanwhile is not in it; a failure is told by this, too.
        let _ = self.keep(compose).await;
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        if !window.is_closing && window.not_closed.is_none() {
            for (loose, taken) in std::mem::take(&mut window.held) {
                self.add_copied(compose, loose, taken).await;
            }
            self.go_on_taking_out(compose);
        } else if window.not_closed.is_some() {
            // The files stay as they are, and it is asked about them again.
            window.taking_out = None;
        }
        self.mention(compose);
    }

    async fn write_made(&mut self, compose: ComposeId, made: Made) -> Result<(), Problem> {
        let failed = |error| {
            tracing::error!(%error, "a mail could not be written down");
            Problem::from_store(&error)
        };
        let Some(id) = self.windows.get(&compose).and_then(|window| window.id) else {
            return Ok(());
        };
        // A save that is under way would put at the server what is encrypted from here on, and nobody would know of it.
        self.halt(id).await;
        let Some(window) = self.windows.get(&compose) else {
            return Ok(());
        };
        let new = DraftWriting {
            fields: window.fields().write(),
            text: made.text,
            sealed_for: made.sealed_for,
            protection: made.protection,
            files: made.files,
            key: new_key(),
        };
        let written = self.store.write_protected(id, new).await.map_err(failed)?;
        let written = written.ok_or_else(Problem::not_found)?;
        if let Some(left) = written.left {
            self.take_on(left).await;
        }
        let Some(window) = self.windows.get_mut(&compose) else {
            return Ok(());
        };
        window.kept_as = made.protection;
        window.guard.not_saved = None;
        window.kept_at = Some(Timestamp::now());
        let mut is_renamed = false;
        for (number, file) in made.fresh {
            // One that was taken out meanwhile is not put in again.
            if !window.fresh.iter().any(|fresh| fresh.id == number) {
                continue;
            }
            let added = self.store.add_draft_file(id, file).await.map_err(failed)?;
            let added = added.ok_or_else(Problem::not_found)?;
            window.fresh.retain(|fresh| fresh.id != number);
            for file in &mut window.guard.kept.secret_files {
                if *file == number {
                    *file = added;
                    // That is noted with the next writing.
                    is_renamed = true;
                }
            }
            for file in &mut window.draft.attachments {
                if file.id.0 == number {
                    file.id.0 = added;
                }
            }
        }
        let draft = window.draft.clone();
        let now = blocking(move || draft.body().html).await;
        if let Some(window) = self.windows.get_mut(&compose) {
            window.unsaved =
                now.as_ref() != Some(&made.body) || !window.fresh.is_empty() || is_renamed;
            window.closed_text = (made.protection == Protection::Encrypted).then_some(made.body);
        }
        self.is_written(compose, id).await;
        Ok(())
    }

    /// What encrypts the files of this mail, when it is to be encrypted.
    fn closer_for(&self, compose: ComposeId) -> Option<Closer> {
        let window = self.windows.get(&compose)?;
        if window.guard.wanted != Protection::Encrypted {
            return None;
        }
        self.closer(window.draft.from.account)
    }

    /// Encrypts or opens a file that was copied before the user decided how the mail goes.
    fn turn_copy(&mut self, compose: ComposeId, loose: i64, taken: Taken, is_closed: bool) {
        let account = self.windows.get(&compose).map(|one| one.draft.from.account);
        let closer = account.and_then(|account| self.closer(account));
        self.tasks.spawn(async move {
            let failed = FileProgress::Failed(FileFault::Unreadable);
            let turned = match closer {
                Some(closer) => closer.turn(taken.copy, taken.sealed_from, is_closed).await,
                None => Err(NotProtected::NoKeyOfOurs.into()),
            };
            let turned = turned.map(|(copy, sealed_from)| Taken {
                copy,
                sealed_from,
                ..taken
            });
            let turned = turned.map_err(|error| {
                tracing::warn!(%error, "an attached file could not be kept as its mail is");
                failed
            });
            Report::Copied(compose, loose, turned)
        });
    }

    /// The files that came out of an encrypted message go with its quote.
    async fn drop_secret_files(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get(&compose) else {
            return;
        };
        if !window.guard.kept.is_secret {
            return;
        }
        let files = window.draft.attachments.iter();
        let files = files.filter(|file| window.guard.kept.secret_files.contains(&file.id.0));
        let files: Vec<_> = files.map(|file| file.id.0).collect();
        for file in files {
            self.remove_file(compose, file).await;
        }
    }

    /// The mail is written down here after all, or not wanted: a copy that was made past the store would be a
    /// draft too many.
    fn drop_past(&mut self, compose: ComposeId) {
        if let Some(window) = self.windows.get_mut(&compose)
            && let Some(past) = window.past.take()
        {
            let subject = window.draft.subject.to_string();
            self.throw_past_away(compose, past, subject);
        }
    }

    pub(super) fn has_leftover(&self, compose: ComposeId) -> bool {
        self.leftovers.iter().any(|one| one.compose == compose)
    }

    fn throw_past_away(&mut self, compose: ComposeId, past: Past, subject: String) {
        self.leftovers.push(Leftover {
            past,
            compose,
            mail: self.mail_of(compose),
            subject,
            tries: 0,
            at: Instant::now(),
        });
    }

    /// Throws away the copies whose time it is. Each becomes a draft of this computer that the user threw away: then it
    /// goes whenever that can be done, and what another device made of it is said, after a restart, too. Only while the
    /// store takes nothing it is known in memory alone.
    async fn throw_leftovers_away(&mut self, now: Instant) {
        let (due, rest) = std::mem::take(&mut self.leftovers)
            .into_iter()
            .partition(|leftover| leftover.at <= now);
        self.leftovers = rest;
        for leftover in due {
            let mail = self.mail_of(leftover.compose).or(leftover.mail);
            // As long as its mail is not written down itself, the note could not say whose copy it was.
            let is_known = mail.is_some() || !self.windows.contains_key(&leftover.compose);
            if is_known {
                match self.hand_over(&leftover, mail, now).await {
                    Ok(()) => continue,
                    Err(problem) => {
                        tracing::warn!(reason = ?problem.reason, "a second copy of a draft could not be written down");
                    }
                }
            }
            // Signed out, or without a connection: that may pass.
            let client = match self.drafts_at(leftover.past.account) {
                Some(Ok(client)) if !self.is_offline() => client,
                _ => {
                    self.put_off_leftover(leftover, now);
                    continue;
                }
            };
            let store = self.store.clone();
            self.tasks.spawn(async move {
                let result = leftover
                    .past
                    .throw_away(&store, &client, mail.is_some())
                    .await;
                Report::PastDropped(Box::new(leftover), result)
            });
        }
    }

    /// Writes a copy down as a draft that was thrown away: all of that, or nothing.
    async fn hand_over(
        &mut self,
        leftover: &Leftover,
        mail: Option<DraftId>,
        now: Instant,
    ) -> Result<(), Problem> {
        let (server, words) = leftover.past.as_kept().ok_or_else(Problem::not_found)?;
        let fields = Fields {
            subject: leftover.subject.clone(),
            is_past: true,
            ..Fields::default()
        };
        let new = NewDraft {
            account: leftover.past.account,
            key: new_key(),
            fields: fields.write(),
            body: String::new(),
            server: Some(server),
        };
        let kept = self.store.add_dropped_draft(new, words, mail).await;
        let (id, touched) = kept.map_err(|error| Problem::from_store(&error))?;
        self.is_hidden(id, touched, now).await;
        Ok(())
    }

    fn put_off_leftover(&mut self, mut leftover: Leftover, now: Instant) {
        let pauses = &self.config.pauses;
        leftover.at = now + pauses[leftover.tries.min(pauses.len() - 1)];
        leftover.tries = leftover.tries.saturating_add(1);
        self.leftovers.push(leftover);
    }

    /// Another device changed or sent a copy that was made past the store. `mail`: what is written here beside it.
    async fn past_changed(&mut self, subject: String, change: PastChange, mail: Mail) {
        let notice = Notice::CopyKept {
            subject,
            was_sent: change.was_sent,
            changed_at: change.changed_at,
        };
        self.tell_of_another(notice, mail).await;
    }

    /// The draft that was written in this window, also once that is closed.
    fn mail_of(&self, compose: ComposeId) -> Option<DraftId> {
        if let Some(window) = self.windows.get(&compose) {
            return window.id;
        }
        let mut parcels = self.parcels.iter();
        let found = parcels.find(|(_, parcel)| parcel.written_in == Some(compose));
        found.map(|(id, _)| *id)
    }

    /// Saves a mail the store does not take with Microsoft, for its window to close.
    fn past_store(&mut self, compose: ComposeId, problem: Problem) {
        let is_known = self.is_standing_known(compose);
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let account = window.draft.from.account;
        // Its files are not saved this way, a recipient that is no address yet cannot be, and a text that is
        // too long would be cut: it would not be whole.
        // What is to be protected is saved nowhere in another way.
        let is_whole = is_known
            && window.guard.wanted == Protection::None
            && window.kept_as == Protection::None
            && window.draft.attachments.is_empty()
            && window.loose.is_empty()
            && window.length == Length::Usual
            && !check(&window.draft, &self.words)
                .blockers
                .iter()
                .any(|blocker| matches!(blocker, Blocker::InvalidRecipient { .. }));
        let client = match self.drafts_at(account) {
            Some(Ok(client)) if is_whole && !self.is_offline() => client,
            _ => {
                self.emit(WritingEvent::CannotKeep { compose, problem });
                return;
            }
        };
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        window.leaving = true;
        window.went_on = false;
        // Another account's server does not have it.
        let before = window.past.clone().filter(|past| past.account == account);
        let (fields, draft) = (window.fields(), window.draft.clone());
        let store = self.store.clone();
        self.tasks.spawn(async move {
            let result = match blocking(move || fields.for_graph(&draft.body().html)).await {
                Some(draft) => {
                    save_past_store(&store, &client, account, before.as_ref(), draft).await
                }
                None => Err(GraphError::InvalidInput("the text cannot be written").into()),
            };
            Report::PastStore(compose, problem, Box::new(result))
        });
    }

    /// The mail is saved past the store, or nowhere.
    async fn past_ended(&mut self, compose: ComposeId, problem: Problem, result: PastEnd) {
        if let Ok((past, _)) = &result {
            self.wrote(past.account, SAVED);
        }
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        window.leaving = false;
        match result {
            Ok((past, change)) => {
                let is_sending = matches!(window.after, Some(After::Send { .. }));
                let is_wanted = window.went_on || !window.unsaved || window.after.is_some();
                let subject = window.draft.subject.to_string();
                let account = past.account;
                let before = window.past.replace(past);
                if let Some(before) = before.filter(|before| before.account != account) {
                    self.throw_past_away(compose, before, subject.clone());
                }
                if let Some(change) = change {
                    self.past_changed(subject, change, Mail::In(compose)).await;
                    let window = self.windows.get(&compose);
                    if is_sending && window.is_none_or(|window| window.after.is_none()) {
                        // Send does not go on, and the window stays for the user to press it again.
                        return;
                    }
                }
                if is_wanted {
                    // What was written meanwhile is not in it, the store took it after all, or another button
                    // was pressed since.
                    return self.wants(compose, After::Close);
                }
                let how = Closed::Kept {
                    draft: None,
                    online: true,
                };
                self.close_window(compose, how);
            }
            Err(error) => {
                tracing::error!(%error, "a mail could be kept nowhere");
                if window.after.is_none() {
                    self.emit(WritingEvent::CannotKeep { compose, problem });
                }
            }
        }
    }

    // ----- Sending and closing -----

    /// Notes what the user wants done with the window. [`Self::go_on`] does it.
    fn wants(&mut self, compose: ComposeId, after: After) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        if window.leaving && after == After::Close {
            // It does.
            return;
        }
        // Closing a mail that is to be sent does not take the sending back: it closes when it is sent.
        if after == After::Close && window.after.is_some() {
            return;
        }
        if matches!(after, After::Send { .. })
            && let Some((told_at, news)) = &window.news
            && self.all_heard_at < *told_at + self.config.time_to_see
        {
            // Send was pressed before the user could know that.
            let blocker = news.clone();
            return self.emit(WritingEvent::Blocked { compose, blocker });
        }
        window.after = Some(after);
        window.is_checked = false;
        window.has_groups_read = false;
        window.not_closed = None;
    }

    /// The user was told something that changes what Send does. It goes on by a press that comes after that.
    fn has_to_see(&mut self, compose: ComposeId, news: SendBlocker) {
        if let Some(window) = self.windows.get_mut(&compose) {
            window.news = Some((Instant::now(), news));
        }
    }

    /// Tells what another device made of a mail. This is the only way by which the user hears that it was sent there: then `mail` does not
    /// go before they press Send once more, whether that waits in its window, was pressed a moment ago, or put it in the outbox.
    pub(super) async fn tell_of_another(&mut self, notice: Notice, mail: Mail) {
        let was_sent = notice.says_it_was_sent();
        self.say(WritingEvent::Notice(notice));
        if !was_sent {
            return;
        }
        let (compose, draft) = match mail {
            Mail::None => return,
            Mail::Draft(draft) => {
                let mut windows = self.windows.iter();
                let open = windows.find(|(_, window)| window.id == Some(draft));
                (open.map(|(compose, _)| *compose), Some(draft))
            }
            Mail::In(compose) => (Some(compose), self.mail_of(compose)),
        };
        if let Some(compose) = compose {
            self.has_to_see(compose, SendBlocker::SentElsewhere);
            self.send_no_more(compose).await;
        }
        if let Some(draft) = draft.filter(|draft| self.is_waiting(*draft)) {
            self.failed(draft, my_mail_compose::FailureReason::SentElsewhere)
                .await;
        }
    }

    /// Send was pressed in this window, and does not go on: the user hears why, and presses it again.
    fn stop_send(&mut self, compose: ComposeId, blocker: SendBlocker) {
        if let Some(window) = self.windows.get_mut(&compose)
            && matches!(window.after, Some(After::Send { .. }))
        {
            window.after = None;
            self.emit(WritingEvent::Blocked { compose, blocker });
        }
    }

    /// Whether the mail is open, and not about to be closed: what is said of it is read.
    pub(super) fn is_open(&self, draft: DraftId) -> bool {
        self.windows.values().any(|window| {
            window.id == Some(draft) && matches!(window.after, None | Some(After::Send { .. }))
        })
    }

    /// The window in which Send was pressed for this draft, while it waits for something.
    pub(super) fn sending_window(&self, draft: DraftId) -> Option<ComposeId> {
        let waiting = self.windows.iter().find(|(_, window)| {
            window.id == Some(draft) && matches!(window.after, Some(After::Send { .. }))
        });
        waiting.map(|(compose, _)| *compose)
    }

    /// The draft was sent from another device, which the user did not know when Send was pressed: the window
    /// stays, and they press it again. When my-mail is ending there is no window to stay, and the outbox says it at
    /// the next start.
    async fn send_no_more(&mut self, compose: ComposeId) {
        if self.stop_at.is_some()
            && let Some((draft, _)) = self.hold_send(compose).await
        {
            self.failed(draft, my_mail_compose::FailureReason::SentElsewhere)
                .await;
        } else {
            self.stop_send(compose, SendBlocker::SentElsewhere);
        }
    }

    /// A window that can go on with what it waits for.
    fn next_ready(&self) -> Option<ComposeId> {
        self.windows
            .iter()
            .find(|(_, window)| window.is_ready())
            .map(|(compose, _)| *compose)
    }

    /// Makes one step of what the window waits for. The hub hears what came meanwhile before the next.
    /// What was put in the outbox by it: its window stays until that was heard ([`Self::hear_once_more`]).
    async fn go_on(&mut self, compose: ComposeId) -> Option<Queued> {
        let patience = self.config.text_patience;
        let window = self.windows.get_mut(&compose)?;
        let after = window.after?;
        if window.dirty {
            window.text_by = Some(Instant::now() + patience);
            self.emit(WritingEvent::ContentWanted { compose });
            return None;
        }
        window.text_by = None;
        if let After::Send { anyway } = after {
            return self.send_on(compose, anyway).await;
        }
        if window.is_closing {
            return None;
        }
        let is_unsaved = window.unsaved && window.length != Length::NotKept;
        if is_unsaved && window.has_more_than_store() && self.keep(compose).await.is_ok() {
            // That took its time: whatever was typed meanwhile is heard before the window goes.
            return None;
        }
        let window = self.windows.get_mut(&compose)?;
        window.after = None;
        match after {
            After::Send { .. } => {}
            After::Close => self.close_now(compose).await,
            After::Discard => self.discard_now(compose).await,
            After::NoAccount => {
                let account = window.draft.from.account;
                if self.own(account).is_some() {
                    return None;
                }
                match self.keep(compose).await {
                    Ok(()) => self.close_window(compose, Closed::NoAccount),
                    // Its text is nowhere else.
                    Err(problem) => self.emit(WritingEvent::CannotKeep { compose, problem }),
                }
            }
        }
        None
    }

    /// The newest text was asked for and the interface does not give it. The window stays with it, unless it is
    /// to be thrown away.
    async fn never_came(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        tracing::error!("the text of a mail was asked for and never came");
        let problem = stopped_problem();
        match window.after.take() {
            None => {}
            Some(After::Discard) => self.discard_now(compose).await,
            Some(After::Send { .. }) => self.emit(WritingEvent::Blocked {
                compose,
                blocker: SendBlocker::NotKept(problem),
            }),
            Some(After::Close | After::NoAccount) => {
                self.emit(WritingEvent::CannotKeep { compose, problem });
            }
        }
    }

    /// One step of sending: what can be refused or asked is so at once, then the files are waited for, then it
    /// is written down, and when nothing came in between it goes to the outbox.
    async fn send_on(&mut self, compose: ComposeId, anyway: bool) -> Option<Queued> {
        let window = self.windows.get(&compose)?;
        if !window.has_groups_read && self.read_groups(compose).await {
            // Whether it can go to them as it is to go is looked at first.
            return None;
        }
        if !self.is_standing_known(compose) {
            // Whether it can go as it is to go is known in a moment.
            return None;
        }
        let blocker = self.blocker(compose);
        if blocker == Some(SendBlocker::Hidden) && self.sends_after_hidden(compose, anyway) {
            if let Some(window) = self.windows.get_mut(&compose) {
                window.after = None;
            }
            return None;
        }
        let refused = if let Some(blocker) = blocker {
            Some(WritingEvent::Blocked { compose, blocker })
        } else {
            self.question(compose)
                .filter(|_| !anyway)
                .map(|question| WritingEvent::Asked { compose, question })
        };
        let window = self.windows.get(&compose)?;
        let refused = refused.or_else(|| {
            // It was removed, and the mail has not gone to another yet.
            let is_gone = self.own(window.draft.from.account).is_none();
            is_gone.then(|| WritingEvent::Blocked {
                compose,
                blocker: SendBlocker::NotKept(Problem::no_account()),
            })
        });
        let window = self.windows.get_mut(&compose)?;
        if let Some(refused) = refused {
            window.after = None;
            self.emit(refused);
            return None;
        }
        if !window.is_checked {
            window.is_checked = true;
            // Whatever was written before: the server's copy is looked at once more, and has what is here.
            window.unsaved = true;
        }
        if window.kept_as != window.guard.wanted {
            // It was decided since. As it is kept, it does not go.
            window.unsaved = true;
        }
        if window.is_copying() {
            return None;
        }
        let queued = if window.unsaved {
            match self.keep(compose).await {
                Ok(()) => return None,
                Err(problem) => Err(problem),
            }
        } else {
            self.queue(compose).await
        };
        match queued {
            Ok(queued) => Some(queued),
            Err(problem) => {
                if let Some(window) = self.windows.get_mut(&compose) {
                    window.after = None;
                }
                self.emit(WritingEvent::Blocked {
                    compose,
                    blocker: SendBlocker::NotKept(problem),
                });
                None
            }
        }
    }

    /// What is asked before it is sent.
    fn question(&self, compose: ComposeId) -> Option<Question> {
        let window = self.windows.get(&compose)?;
        let warnings = check(&window.draft, &self.words).warnings;
        let subject = warnings.contains(&Warning::NoSubject);
        // One that is still being copied is a file, too.
        let files = window.loose.is_empty()
            && warnings
                .iter()
                .any(|warning| matches!(warning, Warning::NoAttachment(_)));
        match (files, subject) {
            (true, true) => Some(Question::Both),
            (true, false) => Some(Question::Files),
            (false, true) => Some(Question::Subject),
            (false, false) => None,
        }
    }

    fn blocker(&self, compose: ComposeId) -> Option<SendBlocker> {
        let window = self.windows.get(&compose)?;
        if window.length != Length::Usual {
            return Some(SendBlocker::TooLong);
        }
        let blocker = check(&window.draft, &self.words)
            .blockers
            .into_iter()
            .next();
        if let Some(blocker) = blocker {
            return Some(match blocker {
                Blocker::NoRecipient => SendBlocker::NoRecipient,
                Blocker::InvalidRecipient { field, index } => {
                    SendBlocker::InvalidRecipient { field, index }
                }
                Blocker::TooManyRecipients { count } => SendBlocker::TooManyRecipients { count },
            });
        }
        let draft = &window.draft;
        if self.ascii_only.contains(&draft.from.account)
            && [&draft.to, &draft.cc, &draft.bcc]
                .iter()
                .any(|list| list.international().is_some())
        {
            return Some(SendBlocker::International);
        }
        // A file that is not in the mail is never left out without a word, and nobody in the Bcc of one is named without one.
        let parcel = window.id.and_then(|id| self.parcels.get(&id));
        let failed = window.loose.iter().find(|loose| loose.end.is_some());
        let failed = failed.map(|loose| loose.id).or_else(|| {
            let files = window.draft.attachments.iter().map(|file| file.id.0);
            files.into_iter().find(|file| {
                let progress = parcel.map(|parcel| parcel.progress(*file));
                matches!(progress, Some(FileProgress::Failed(_)))
            })
        });
        if let Some(file) = failed {
            return Some(SendBlocker::File { file });
        }
        if self.asks_about_hidden(compose) {
            return Some(SendBlocker::Hidden);
        }
        let people = People::of(&window.draft, self.has_secret(compose));
        let stops = window.guard.stops(&people, self.is_readable_there(compose));
        stops.then_some(SendBlocker::Protection)
    }

    /// Puts the mail in the outbox, to go without the pictures that the text no longer shows. **Whatever way led here, it goes as the user
    /// wants it or not at all**: what is in the outbox goes as the draft is kept.
    async fn queue(&mut self, compose: ComposeId) -> Result<Queued, Problem> {
        let Some((id, draft, wanted)) = self
            .windows
            .get(&compose)
            .and_then(|window| Some((window.id?, window.draft.clone(), window.guard.wanted)))
        else {
            return Err(Problem::not_found());
        };
        let unused = blocking(move || {
            let body = draft.body();
            let parts = draft.parts(&body);
            if !parts.missing.is_empty() {
                tracing::warn!("a picture of a mail is missing");
            }
            draft
                .attachments
                .iter()
                .filter(|file| !parts.attachments.iter().any(|part| part.id == file.id))
                .map(|file| file.id.0)
                .collect::<Vec<_>>()
        })
        .await
        .ok_or_else(stopped_problem)?;
        self.reload(id).await;
        let kept_as = self.parcels.get(&id).map(|parcel| parcel.row.protection);
        if kept_as.is_some_and(|kept_as| kept_as != wanted) {
            tracing::error!(
                ?wanted,
                ?kept_as,
                "a mail is not kept as it is to go; it stays"
            );
            return Err(stopped_problem());
        }
        self.put_in_outbox(id, &unused).await?;
        Ok(Queued {
            compose,
            draft: id,
            unused,
        })
    }

    /// Takes the window away; whatever is still copied for it is stopped.
    fn close_window(&mut self, compose: ComposeId, how: Closed) {
        if let Some(window) = self.windows.remove(&compose) {
            let mut parcel = window.id.and_then(|id| self.parcels.get_mut(&id));
            for loose in window.loose {
                loose.go_on.store(false, Ordering::Relaxed);
                // From here on it is one to attach again.
                if let Some((parcel, row)) = parcel.as_mut().zip(loose.row) {
                    parcel.copying.remove(&row);
                }
            }
        }
        self.emit(WritingEvent::Closed { compose, how });
    }

    fn close(&mut self, compose: ComposeId, lose: bool) {
        if let Some(coming) = self.coming.remove(&compose) {
            coming.work.abort();
            self.emit(WritingEvent::Closed {
                compose,
                how: Closed::Nothing,
            });
        } else if lose && self.windows.contains_key(&compose) {
            self.close_window(compose, Closed::Lost);
        } else {
            self.wants(compose, After::Close);
        }
    }

    async fn close_now(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get(&compose) else {
            return;
        };
        if window.length == Length::NotKept {
            let problem = stopped_problem();
            self.emit(WritingEvent::CannotKeep { compose, problem });
            return;
        }
        if !window.touched {
            return self.close_window(compose, Closed::Nothing);
        }
        if window.draft.is_untouched(&window.created) && window.loose.is_empty() {
            // Written and taken back again: nothing is to be kept of it.
            match window.id {
                None => {
                    self.drop_past(compose);
                    return self.close_window(compose, Closed::Nothing);
                }
                Some(id) if window.made_here => {
                    if self.throw_away(id, Instant::now()).await.is_ok() {
                        return self.close_window(compose, Closed::Nothing);
                    }
                }
                Some(_) => {}
            }
        }
        if let Err(problem) = self.keep(compose).await {
            return self.past_store(compose, problem);
        }
        let draft = self.windows.get(&compose).and_then(|window| window.id);
        let online = !self.is_offline()
            && draft
                .and_then(|id| self.parcels.get(&id))
                .is_some_and(|parcel| !parcel.is_held_up());
        self.close_window(compose, Closed::Kept { draft, online });
    }

    fn discard(&mut self, compose: ComposeId) {
        if self.coming.contains_key(&compose) {
            return self.close(compose, false);
        }
        self.wants(compose, After::Discard);
    }

    /// Throws a draft away from the list, or with its window when it has one.
    async fn discard_draft(&mut self, draft: DraftId) {
        let open = self
            .windows
            .iter()
            .find(|(_, window)| window.id == Some(draft));
        if let Some((compose, _)) = open {
            return self.discard(*compose);
        }
        let row = match self.store.draft(draft).await {
            Ok(row) => row.filter(|row| !row.dropped && row.outbox.is_none()),
            Err(error) => {
                let problem = Problem::from_store(&error);
                return self.emit(WritingEvent::DraftNotDiscarded { draft, problem });
            }
        };
        let Some(row) = row else {
            let problem = Problem::not_found();
            return self.emit(WritingEvent::DraftNotDiscarded { draft, problem });
        };
        // One that is just being opened does not open any more.
        let there = row.server.map(|copy| (row.account, copy.id));
        let coming = self.coming.iter().filter(|(_, coming)| {
            matches!(coming.what, Some(Start::Draft(id)) if id == draft)
                || (there.is_some() && coming.there == there)
        });
        for compose in coming.map(|(compose, _)| *compose).collect::<Vec<_>>() {
            self.close(compose, false);
        }
        let until = Instant::now() + self.config.undo_discard;
        let told = match self.throw_away(draft, until).await {
            Ok(()) => WritingEvent::DraftDiscarded { draft },
            Err(problem) => WritingEvent::DraftNotDiscarded { draft, problem },
        };
        self.emit(told);
    }

    async fn discard_now(&mut self, compose: ComposeId) {
        let Some(window) = self.windows.get(&compose) else {
            return;
        };
        if window.id.is_none() && !window.touched {
            return self.close_window(compose, Closed::Nothing);
        }
        // Kept first, so that "Undo" brings all of it back.
        if self.keep(compose).await.is_err() {
            tracing::warn!("a mail that is thrown away was not written down; it cannot come back");
        }
        let Some(id) = self.windows.get(&compose).and_then(|window| window.id) else {
            self.drop_past(compose);
            return self.close_window(compose, Closed::Lost);
        };
        let until = Instant::now() + self.config.undo_discard;
        match self.throw_away(id, until).await {
            Ok(()) => {
                self.drop_past(compose);
                self.close_window(compose, Closed::Discarded(id));
            }
            Err(problem) => self.emit(WritingEvent::CannotKeep { compose, problem }),
        }
    }

    /// Reads whom the user writes to, unless that was a moment ago.
    async fn read_people(&mut self) {
        let is_old = self
            .people
            .as_ref()
            .is_none_or(|(read, _)| read.elapsed() > PEOPLE_AGE);
        if is_old {
            match self.store.known_people(PEOPLE).await {
                Ok(known) => {
                    let people = Known::new(known, Timestamp::now());
                    self.people = Some((Instant::now(), people));
                }
                Err(error) => tracing::warn!(%error, "the people to write to cannot be read"),
            }
        }
    }

    async fn find_people(&mut self, request: u64, text: &str, there: Vec<EmailAddress>) {
        self.read_people().await;
        let order: Vec<AccountId> = self.accounts.iter().map(|own| own.id).collect();
        let mut known = RecipientList::default();
        known.extend(
            there
                .into_iter()
                .map(|address| Recipient::new("", address).into()),
        );
        let people = self.people.as_ref().map(|(_, people)| people);
        let whom = whom::look(&self.store, people, &order, text, &[&known]).await;
        self.emit(WritingEvent::PeopleFound { request, whom });
    }

    async fn suggest(&mut self, compose: ComposeId, field: Field, text: String) {
        self.read_people().await;
        let Some(window) = self.windows.get(&compose) else {
            return;
        };
        let draft = &window.draft;
        let there = [&draft.to, &draft.cc, &draft.bcc];
        let order: Vec<AccountId> = self.accounts.iter().map(|own| own.id).collect();
        let people = self.people.as_ref().map(|(_, people)| people);
        let whom = whom::look(&self.store, people, &order, &text, &there).await;
        self.emit(WritingEvent::Suggestions {
            compose,
            field,
            text,
            whom,
        });
    }

    async fn outbox_text(&mut self, draft: DraftId) {
        match self.text_of(draft).await {
            Ok(text) => self.emit(WritingEvent::OutboxText { draft, text }),
            Err(problem) => self.answer(draft, OutboxTask::Text, Err(problem)),
        }
    }

    async fn text_of(&self, draft: DraftId) -> Result<String, Problem> {
        let stored = self.store.draft_and_text(draft).await;
        let (_, text) = stored
            .map_err(|error| Problem::from_store(&error))?
            .ok_or_else(Problem::not_found)?;
        let body = closing::text(self.protects.as_ref(), text).await;
        let body = body
            .map_err(|error| error.problem())?
            .ok_or_else(Problem::not_found)?;
        blocking(move || {
            let saved = SavedBody::read_own(&body);
            let signature = saved.signature.as_ref();
            my_mail_compose::Body::new(&saved.written.fragment, signature, saved.quote.as_ref())
                .text
        })
        .await
        .ok_or_else(stopped_problem)
    }

    // ----- Reports -----

    async fn report(&mut self, task: Id, report: Report<M>) {
        match report {
            Report::OtherDropped(draft, other, result) => {
                self.other_dropped(draft, other, result).await;
            }
            Report::Opened(compose, opening) => {
                if self.coming.remove(&compose).is_none() {
                    return;
                }
                match *opening {
                    Ok(Some(found)) => self.arrived(compose, found).await,
                    Ok(None) => self.not_opened(compose, Problem::not_found()),
                    Err(Trouble::File(FileFault::Gone)) => {
                        self.not_opened(compose, Problem::not_found());
                    }
                    Err(trouble) => self.not_opened(compose, trouble.problem()),
                }
            }
            Report::Picture {
                compose,
                content_id,
                picture,
            } => {
                if let Some(window) = self.windows.get_mut(&compose)
                    && let Some(picture) = picture
                {
                    window.widths.insert(content_id.clone(), picture.size().0);
                    self.emit(WritingEvent::Picture {
                        compose,
                        content_id,
                        picture,
                        place: false,
                    });
                }
            }
            Report::Copied(compose, id, taken) => self.copied(compose, id, taken).await,
            Report::WithoutHidden(compose, made) => self.hidden_taken_out(compose, made).await,
            Report::Hidden(compose, found) => self.hidden_read(compose, found),
            Report::Closed(compose, made) => self.closed(compose, *made).await,
            Report::ClosingKeys(news, keys) => self.closing_keys(news, keys),
            Report::ClosedAnew(draft, made) => self.closed_anew(draft, *made).await,
            Report::Standing(compose, answer) => self.stands(compose, *answer),
            Report::KeysChanged(what, is_done) => self.keys_were_changed(what, is_done),
            Report::PastStore(compose, problem, result) => {
                self.past_ended(compose, problem, *result).await;
            }
            Report::GivenBack(given) => self.given_back(given, Instant::now()).await,
            Report::PastDropped(leftover, result) => match result {
                Ok(None) => self.wrote(leftover.past.account, DISCARDED),
                Ok(Some(change)) => {
                    let mail = Mail::In(leftover.compose);
                    self.past_changed(leftover.subject, change, mail).await;
                }
                Err(error) => {
                    tracing::warn!(%error, "a second copy of a draft is still in Drafts");
                    self.put_off_leftover(*leftover, Instant::now());
                }
            },
            Report::SignaturePicture(signature, picture) => {
                let Some(picture) = picture else {
                    return self.emit(WritingEvent::SignaturePictureRefused { signature });
                };
                let content_id = new_content_id();
                self.shelf.add_picture(EmbeddedPicture {
                    content_id: content_id.clone(),
                    media_type: picture.format().media_type().to_owned(),
                    bytes: picture.bytes().to_vec(),
                });
                self.emit(WritingEvent::SignaturePicture {
                    content_id,
                    picture,
                    place: Some(signature),
                });
            }
            Report::Ended(draft, end) => {
                let is_discard = matches!(end, End::Discarded(_));
                self.ended(draft, task, end).await;
                if !is_discard && let Some(parcel) = self.parcels.get_mut(&draft) {
                    parcel.is_thrown_away();
                }
            }
            Report::Went(draft, subject, true) => {
                tracing::warn!("a message was changed elsewhere in the moment before it was sent");
                let subject = subject.unwrap_or_default();
                self.emit(WritingEvent::Notice(super::view::Notice::SentChanged {
                    draft,
                    subject,
                }));
            }
            Report::Went(..) => {}
            Report::Damaged(draft, files) => self.damage_found(draft, files),
        }
    }

    // ----- Telling -----

    /// What the user threw away left the mail lists, or is back in them.
    pub(super) fn lists_changed(&self, touched: Touched) {
        if !touched.is_empty() {
            // It ends only with the core.
            let _ = self.mail.send(mail::Input::Touched(touched));
        }
    }

    /// The server has something new in these folders of the account: the mail lists show it at once.
    pub(super) fn wrote(&self, account: AccountId, roles: &'static [FolderRole]) {
        // It ends only with the core.
        let _ = self.mail.send(mail::Input::Wrote { account, roles });
    }

    /// Tells the interface what is different from what it heard last.
    fn tell(&mut self, now: Instant) {
        let states: Vec<_> = self
            .windows
            .iter()
            .filter_map(|(compose, window)| {
                let state = self.state(*compose, window);
                (window.told.as_ref() != Some(&state)).then_some((*compose, state))
            })
            .collect();
        for (compose, state) in states {
            if let Some(window) = self.windows.get_mut(&compose) {
                window.told = Some(state.clone());
            }
            self.emit(WritingEvent::State(Box::new(state)));
        }
        self.tell_notices(now);
        self.tell_orders();
        let outbox = self.outbox();
        if outbox != self.told_outbox {
            self.told_outbox.clone_from(&outbox);
            self.emit(WritingEvent::Outbox(outbox));
        }
        let unsent = self
            .told_outbox
            .iter()
            .filter(|message| message.is_unsent())
            .count();
        let unsent = u32::try_from(unsent).unwrap_or(u32::MAX);
        if unsent != self.told_unsent {
            self.told_unsent = unsent;
            if let Some(notify) = &self.notify {
                let command = notify::NotifyCommand::Unsent { count: unsent };
                let _ = notify.send(notify::Input::Command(command));
            }
        }
    }

    fn state(&self, compose: ComposeId, window: &Window) -> DraftState {
        let draft = &window.draft;
        let parcel = window.id.and_then(|id| self.parcels.get(&id));
        // Each by its place, which it has from the moment it was attached: none moves when it is copied, or when
        // one before it was refused. What has none yet comes last.
        let stored = draft
            .attachments
            .iter()
            .filter(|file| file.content_id.is_none())
            .map(|file| {
                let row = FileRow {
                    id: file.id.0,
                    name: file.name.clone(),
                    size: file.size,
                    progress: parcel
                        .map_or(FileProgress::Ready, |parcel| parcel.progress(file.id.0)),
                    hidden: parcel
                        .and_then(|parcel| parcel.row.files.iter().find(|row| row.id == file.id.0))
                        .and_then(|row| row.hidden),
                };
                (Some(file.id.0).filter(|id| *id > 0), row)
            });
        let loose = window
            .loose
            .iter()
            // A picture from the clipboard is no file while it is read.
            .filter(|loose| !matches!(loose.from, PictureFrom::Bytes(_)))
            .map(|loose| {
                let row = FileRow {
                    id: loose.id,
                    name: loose.name.clone(),
                    size: loose.size,
                    progress: loose.end.clone().unwrap_or(FileProgress::Waiting),
                    hidden: None,
                };
                (loose.row, row)
            });
        let mut files: Vec<_> = stored.chain(loose).collect();
        files.sort_by_key(|(place, _)| place.unwrap_or(i64::MAX));
        let files: Vec<FileRow> = files.into_iter().map(|(_, row)| row).collect();
        let uploading = files
            .iter()
            .filter(|file| {
                matches!(
                    file.progress,
                    FileProgress::Waiting | FileProgress::Uploading { .. }
                )
            })
            .count();
        let held = files.iter();
        let held = held
            .filter(|file| file.progress == FileProgress::Held)
            .count();
        let copying = window.loose.iter().filter(|loose| loose.end.is_none());
        let copying = copying.map(|loose| loose.name.clone()).collect();
        let kind = kind_of(draft);
        DraftState {
            compose,
            draft: window.id,
            kind,
            account: draft.from.account,
            subject: draft.subject.to_string(),
            to: draft.to.clone(),
            cc: draft.cc.clone(),
            bcc: draft.bcc.clone(),
            signature: match mark(&draft.signature) {
                SignatureMark::None | SignatureMark::Removed => ShownSignature::None,
                SignatureMark::Kept(id) => ShownSignature::Kept(SignatureId(id)),
                SignatureMark::Changed => ShownSignature::Changed,
            },
            has_quote: draft.quote.is_some(),
            files,
            copying,
            save: self.save_state(window, parcel, (uploading, held)),
            audience: large_audience(draft).filter(|_| kind == DraftKind::ReplyAll),
            is_ascii_only: self.ascii_only.contains(&draft.from.account),
            protection: window.guard.view(
                &People::of(draft, self.has_secret(compose)),
                self.is_readable_there(compose),
            ),
        }
    }

    fn save_state(
        &self,
        window: &Window,
        parcel: Option<&Parcel<M>>,
        (uploading, held): (usize, usize),
    ) -> SaveState {
        if window.length != Length::Usual {
            return SaveState::TooLong;
        }
        if let Some(problem) = &window.fault {
            return SaveState::Error(problem.clone());
        }
        if window.dirty || window.unsaved {
            return SaveState::Saving;
        }
        let Some((parcel, at)) = parcel.zip(window.kept_at) else {
            return SaveState::Nothing;
        };
        if let Some(problem) = parcel.warning() {
            return SaveState::Warning(problem);
        }
        let is_encrypted = parcel.row.protection == Protection::Encrypted;
        // One that is only signed goes to no server.
        if parcel.row.protection == Protection::Signed
            || (is_encrypted && parcel.needs_text() && parcel.is_only_here())
        {
            return SaveState::Local { at };
        }
        let is_apart = is_encrypted || self.way(parcel.row.account) == Way::Parcel;
        if !parcel.needs_text() {
            let at = parcel.row.saved_at.unwrap_or(at);
            return if is_apart {
                SaveState::SavedThere { at, held }
            } else {
                SaveState::Saved {
                    at,
                    uploading,
                    held,
                }
            };
        }
        if is_apart && !self.is_offline() && !parcel.waits_for_connection() {
            return match parcel.row.saved_at {
                Some(at) => SaveState::SavedThere { at, held },
                None if parcel.is_saving() => SaveState::Saving,
                None => SaveState::Here { at },
            };
        }
        if self.is_offline() || parcel.waits_for_connection() {
            SaveState::Local { at }
        } else {
            SaveState::Saving
        }
    }

    fn next_wake(&self, now: Instant) -> Option<Instant> {
        self.windows
            .values()
            .flat_map(|window| [window.save_at, window.text_by])
            .flatten()
            .chain(self.parcels.values().filter_map(|parcel| parcel.wake(now)))
            .chain(self.leftovers.iter().map(|leftover| leftover.at))
            .chain(self.read_again_at)
            .chain(
                self.giving_back
                    .at()
                    .filter(|_| !self.is_offline() && self.stop_at.is_none()),
            )
            .chain(self.stop_at)
            .chain(self.closed_for.wake())
            .chain(self.sends_until())
            // What was due at `now` was done; what could not be waits for something else.
            .filter(|at| *at > now)
            .min()
    }
}

/// The texts for the editors. What they cannot have of them is noted in the window.
fn content_of(compose: ComposeId, window: &mut Window) -> Content {
    let quote = window.draft.quote.as_ref().map(|quote| {
        let read = quote.to_fragment();
        let html = read.fragment.for_editor(picture_name);
        (html, read.is_cut, quote.is_cut())
    });
    let (quote, is_quote_cut, is_sent_cut) = quote.unwrap_or_default();
    window.extra.missing.text |= window.is_copy;
    window.extra.missing.quote |= is_quote_cut || is_sent_cut;
    window.extra.missing.sent_quote |= is_sent_cut;
    let draft = &window.draft;
    Content {
        compose,
        kind: kind_of(draft),
        body: draft.written.for_editor(picture_name),
        signature: draft
            .signature
            .content()
            .map(|content| content.for_editor(picture_name))
            .unwrap_or_default(),
        quote,
        quote_from: window.extra.quote_from.clone(),
        quote_at: window.extra.quote_at,
        is_copy: window.is_copy,
        missing: window.missing(),
    }
}

fn picture_in(source: &mut impl Read) -> Option<Picture> {
    let mut bytes = Vec::new();
    let limit = MAX_PICTURE_BYTES as u64 + 1;
    source.take(limit).read_to_end(&mut bytes).ok()?;
    Picture::read(bytes).ok()
}

fn read_picture(from: PictureFrom) -> Option<Picture> {
    match from {
        PictureFrom::File(path) => picture_in(&mut regular(&path).ok()?),
        PictureFrom::Bytes(bytes) => Picture::read(bytes).ok(),
    }
}

/// What is in a file that was chosen, and the picture it is.
struct InMemory {
    bytes: Vec<u8>,
    picture: Option<Picture>,
    hidden: Option<HiddenPeople>,
}

/// Reads a file or picture into memory, for a mail that is encrypted. Blocks.
fn read_in(
    copies: &Copies,
    from: PictureFrom,
    in_text: bool,
    go_on: &AtomicBool,
) -> Result<InMemory, FileProgress> {
    let unreadable = || FileProgress::Failed(FileFault::Unreadable);
    match from {
        PictureFrom::Bytes(bytes) => {
            let picture = Picture::read(bytes).map_err(|_| unreadable())?;
            Ok(InMemory {
                bytes: picture.bytes().to_vec(),
                picture: Some(picture),
                hidden: None,
            })
        }
        PictureFrom::File(path) => {
            let mut file = regular(&path).map_err(|_| unreadable())?;
            let picture = in_text.then(|| picture_in(&mut file)).flatten();
            file.rewind().map_err(|_| unreadable())?;
            let mut bytes = Vec::new();
            loop {
                let read = (&mut file).take(1024 * 1024).read_to_end(&mut bytes);
                let read = read.map_err(|_| unreadable())?;
                if !go_on.load(Ordering::Relaxed) {
                    return Err(unreadable());
                }
                if bytes.len() as u64 > LARGEST_CLOSED {
                    return Err(FileProgress::Refused {
                        limit: LARGEST_CLOSED,
                    });
                }
                if read == 0 {
                    break;
                }
            }
            let is_ours = copies.has(&path);
            if is_message(&path) && is_ours {
                let mut without = Vec::with_capacity(bytes.len());
                WithoutBcc::new(bytes.as_slice())
                    .read_to_end(&mut without)
                    .map_err(|_| unreadable())?;
                bytes = without;
            }
            let hidden = if hidden::is_asked_about(&path, is_ours) {
                let found = attached::hidden_in(bytes.as_slice()).map_err(|_| unreadable())?;
                found.as_ref().map(hidden::noted)
            } else {
                None
            };
            Ok(InMemory {
                bytes,
                picture,
                hidden,
            })
        }
    }
}

/// The largest file of an encrypted mail: what is encrypted is held in memory whole.
const LARGEST_CLOSED: u64 = my_mail_seal::MESSAGE as u64;

/// A file that was read, encrypted.
async fn closed_file(closer: &Closer, read: InMemory) -> Result<Taken, FileProgress> {
    let size = read.bytes.len() as u64;
    match closer.close(read.bytes).await {
        Ok((copy, key)) => Ok(Taken {
            copy,
            sealed_from: Some(SealedFrom { size, key }),
            media_type: media_type_of(read.picture.as_ref()),
            picture: read.picture,
            hidden: read.hidden,
        }),
        Err(error) => {
            tracing::warn!(%error, "an attached file could not be encrypted");
            Err(match error {
                NotClosed::Store(_) => FileProgress::Failed(FileFault::DiskFull),
                NotClosed::Keys(NotProtected::TooLarge) => FileProgress::Refused {
                    limit: LARGEST_CLOSED,
                },
                _ => FileProgress::Failed(FileFault::Unreadable),
            })
        }
    }
}

fn media_type_of(picture: Option<&Picture>) -> String {
    let kind = picture.map(|picture| picture.format().media_type().to_owned());
    kind.unwrap_or_default()
}

/// Copies a file or picture beside the database. Blocks.
fn copy_in(
    store: &Store,
    copies: &Copies,
    from: PictureFrom,
    in_text: bool,
    go_on: &AtomicBool,
) -> Result<Taken, FileProgress> {
    let go_on = || go_on.load(Ordering::Relaxed);
    let failed = |error| match error {
        CopyError::TooLarge { limit } => FileProgress::Refused { limit },
        CopyError::Store(error) => {
            tracing::error!(%error, "an attached file could not be copied");
            FileProgress::Failed(FileFault::DiskFull)
        }
        _ => FileProgress::Failed(FileFault::Unreadable),
    };
    let unreadable = |_| FileProgress::Failed(FileFault::Unreadable);
    let (copy, picture, hidden) = match from {
        PictureFrom::Bytes(bytes) => {
            let picture =
                Picture::read(bytes).map_err(|_| FileProgress::Failed(FileFault::Unreadable))?;
            let mut bytes = picture.bytes();
            let copy = store.copy_for_draft(&mut bytes, MAX_ATTACHMENT_BYTES, &go_on);
            (copy.map_err(failed)?, Some(picture), None)
        }
        PictureFrom::File(path) => {
            let mut file = regular(&path).map_err(unreadable)?;
            let picture = in_text.then(|| picture_in(&mut file)).flatten();
            file.rewind().map_err(unreadable)?;
            let is_ours = copies.has(&path);
            let copy = if is_message(&path) && is_ours {
                // Nobody it goes to is told who else was written to.
                let mut file = WithoutBcc::new(file);
                store.copy_for_draft(&mut file, MAX_ATTACHMENT_BYTES, &go_on)
            } else {
                store.copy_for_draft(&mut file, MAX_ATTACHMENT_BYTES, &go_on)
            };
            let copy = copy.map_err(failed)?;
            let hidden = if hidden::is_asked_about(&path, is_ours) {
                // Of the copy: the file may be another one by now.
                hidden::of_copy(store, &copy).ok_or(FileProgress::Failed(FileFault::Unreadable))?
            } else {
                None
            };
            (copy, picture, hidden)
        }
    };
    Ok(Taken {
        copy,
        sealed_from: None,
        media_type: media_type_of(picture.as_ref()),
        picture,
        hidden,
    })
}

/// Where the content of a mail's file is. One with a number below zero is not in the store yet.
fn place_of(fresh: &[Fresh], row: Option<&DraftRow>, file: i64) -> Option<PictureAt> {
    if file < 0 {
        let fresh = fresh.iter().find(|fresh| fresh.id == file)?;
        return match &fresh.bytes {
            Some(bytes) => Some(PictureAt::Here(bytes.clone())),
            None => fresh.origin.clone().map(PictureAt::Server),
        };
    }
    let row = row?;
    let stored = row.files.iter().find(|one| one.id == file)?;
    open::picture_of(row, stored)
}

/// Whether a draft that was read as `read` still has that text and those files: they come and go without a new
/// revision, which stands for the text.
pub(super) fn is_as_read(read: &DraftRow, now: &DraftRow) -> bool {
    let files = |row: &DraftRow| -> Vec<(i64, bool)> {
        let files = row.files.iter();
        files.map(|file| (file.id, file.dropped)).collect()
    };
    now.revision == read.revision && files(now) == files(read)
}
