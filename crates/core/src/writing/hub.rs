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

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek as _};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use my_mail_compose::{
    AttachmentWords, Blocker, Draft, DraftSignature, EmbeddedPicture, Field, Fragment,
    PictureSource, Quote, Recipient, RecipientList, SavedBody, Sender, SignatureId, Warning, check,
    large_audience, new_content_id,
};
use my_mail_graph::{GraphClient, GraphError, MAX_ATTACHMENT_BYTES};
use my_mail_model::{
    AccountId, DraftId, FolderRole, MessageId, SafeFileName, ServerId, Subject, Timestamp,
};
use my_mail_pictures::{MAX_PICTURE_BYTES, Picture};
use my_mail_provider::{Client, ProviderError};
use my_mail_store::{
    Copied, CopyError, DraftRow, NewDraft, NewDraftFile, NotOnServer, Store, StoreError, Touched,
    Withheld,
};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, Id, JoinSet};
use tokio::time::Instant;

use super::courier::Way;
use super::open::{self, Extra, Fetched, Found, Fresh, Opening, PictureAt};
use super::parcels::Parcel;
use super::people::People;
use super::record::{
    Fields, SignatureMark, importance_number, kind_of, mark, picture_name, picture_source,
    read_list, sender, written,
};
use super::server_draft::{
    End, Other, Past, PastChange, Thrown, Trouble, new_key, save_past_store,
};
use super::signatures::Shelf;
use super::view::{
    Closed, ComposeId, Content, DraftKind, DraftState, FileFault, FileProgress, FileRow, MailTask,
    Missing, Notice, OutboxMessage, OutboxTask, PictureFrom, Question, SaveState, SendBlocker,
    ShownSignature, SignatureChange, Start, WritingCommand, WritingEvent,
};
use super::{Input, Parts, WritingConfig};
use crate::accounts::manager;
use crate::accounts::tokens::Mailboxes;
use crate::event::EventSink;
use crate::mail::clients::Clients;
use crate::mail::{self, Mailbox};
use crate::notify;
use crate::reading::Problem;
use crate::{Event, ProblemReason, Settings};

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
    created: Draft,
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
}

impl Window {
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
            sender_only: self.extra.sender_only.clone(),
            signature: mark(&self.draft.signature),
            importance: importance_number(self.draft.importance),
            answers: self.extra.answers.clone(),
            quote_from: self.extra.quote_from.clone(),
            quote_at: self.extra.quote_at.map(Timestamp::unix_millis),
            is_too_long: self.is_long,
            is_past: false,
            missing: self.missing(),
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

    fn is_copying(&self) -> bool {
        self.loose.iter().any(|loose| loose.end.is_none())
    }

    /// Whether the next step of what it waits for can be made.
    fn is_ready(&self) -> bool {
        let Some(after) = self.after else {
            return false;
        };
        if self.leaving {
            // What comes of that is known first.
            return false;
        }
        if self.dirty && self.text_by.is_some() {
            return false;
        }
        match after {
            After::Send { .. } => !(self.is_checked && self.is_copying()),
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
                sha256: None,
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
    media_type: String,
    picture: Option<Picture>,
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
    PastStore(ComposeId, Problem, Box<PastEnd>),
    SignaturePicture(SignatureId, Option<Picture>),
    /// The version another device made of a draft was to be deleted.
    OtherDropped(DraftId, Other, Result<Thrown, GraphError>),
    /// A copy that was saved past the store and is not needed any more, with the subject of its mail.
    PastDropped(Box<Leftover>, Result<Option<PastChange>, Trouble>),
    /// One of the parcels'.
    Ended(DraftId, End<M>),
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
    settings: watch::Receiver<Settings>,
    notify: Option<mpsc::UnboundedSender<notify::Input>>,
    mail: mpsc::UnboundedSender<mail::Input>,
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
    people: Option<(Instant, People)>,
    words: AttachmentWords,
    told_outbox: Vec<OutboxMessage>,
    told_unsent: u32,
    /// What was stored when my-mail started is read.
    pub(super) is_restored: bool,
    /// When the store is read again, after it could not be: without the accounts and the drafts nothing
    /// that waits would ever go on.
    read_again_at: Option<Instant>,
    /// When stopping ends, once it began.
    pub(super) stop_at: Option<Instant>,
    /// When nothing was waiting to be heard, the last time: what is heard now was said after that.
    all_heard_at: Instant,
    /// The accounts whose outgoing server refused what they sign in with: it is not shown there again.
    pub(super) refused_outlets: BTreeSet<AccountId>,
    /// The orders that are noted beside the database as ones that count no more.
    pub(super) withheld: Withheld,
    /// The copies made past the store that are a draft too many and could not be thrown away yet.
    leftovers: Vec<Leftover>,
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
            | WritingCommand::AddRecipients { compose, .. }
            | WritingCommand::RemoveRecipient { compose, .. }
            | WritingCommand::ReplyToSenderOnly { compose }
            | WritingCommand::AttachFiles { compose, .. }
            | WritingCommand::AttachPicture { compose, .. }
            | WritingCommand::PictureAsFile { compose, .. }
            | WritingCommand::RemoveFile { compose, .. }
            | WritingCommand::TryFileAgain { compose, .. }
            | WritingCommand::Discard { compose }
            | WritingCommand::Close {
                compose,
                lose: true,
            } => *compose == self.compose,
            // Nobody was told yet that it is in the outbox: they are about the draft it was.
            WritingCommand::DiscardDraft { draft }
            | WritingCommand::DropOtherVersion { draft }
            | WritingCommand::TakeBack { draft, .. }
            | WritingCommand::Look { draft }
            | WritingCommand::SendAgain { draft }
            | WritingCommand::WasSent { draft }
            | WritingCommand::CopyAgain { draft }
            | WritingCommand::SendWithoutFiles { draft, .. }
            | WritingCommand::DeleteUnsent { draft } => *draft == self.draft,
            WritingCommand::Open { .. }
            | WritingCommand::Send { .. }
            | WritingCommand::Save { .. }
            | WritingCommand::Close { lose: false, .. }
            | WritingCommand::UndoDiscard { .. }
            | WritingCommand::Suggest { .. }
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

fn stopped_problem() -> Problem {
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
            is_restored: false,
            read_again_at: None,
            stop_at: None,
            all_heard_at: Instant::now(),
            refused_outlets: BTreeSet::new(),
            withheld: Withheld::default(),
            leftovers: Vec::new(),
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
        self.events.emit(Event::Writing(event));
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
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        match Shelf::load(&self.store).await {
            Ok(loaded) => self.shelf = loaded,
            Err(error) => {
                tracing::error!(%error, "the signatures cannot be read");
                self.emit(WritingEvent::SignaturesFailed {
                    change: SignatureChange::Other,
                    problem: Problem::from_store(&error),
                });
            }
        }
        self.follow_accounts().await;
        self.tidy().await;
        self.restore().await;
        let mut stopped: Vec<oneshot::Sender<()>> = Vec::new();
        let (mut accounts_change, mut network_changes, mut inputs_come) = (true, true, true);
        loop {
            // One reading of the clock for a round: what is due at it is done, the rest wakes the next.
            let now = Instant::now();
            self.due(now).await;
            self.advance_all(now).await;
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
                Some(ended) = self.tasks.join_next_with_id(), if !self.tasks.is_empty() => {
                    match ended {
                        Ok((id, report)) => self.report(id, report).await,
                        Err(error) => self.lost(error.id()).await,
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
                Input::Command(_) | Input::NotOnServer { .. } => self.hear(input, stopped).await,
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
        if let Err(error) = self
            .store
            .tidy_drafts(Timestamp::from_unix_millis(week_ago))
            .await
        {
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
        if self.blocker(compose).is_some()
            || (!anyway && self.question(compose).is_some())
            || self.keep(compose).await.is_err()
        {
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
        self.people = None;
        if let Err(error) = self.shelf.reload_choices(&self.store).await {
            tracing::error!(%error, "the signatures' choices cannot be read");
        }
        if self.signatures_asked {
            self.tell_signatures();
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
                    window.draft.subject = subject;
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
            WritingCommand::RemoveQuote { compose } => {
                if let Some(window) = self.windows.get_mut(&compose)
                    && window.draft.quote.take().is_some()
                {
                    self.touch(compose);
                }
            }
            WritingCommand::AddRecipients {
                compose,
                field,
                text,
            } => {
                if let Some(window) = self.windows.get_mut(&compose) {
                    let added = window.field(field).add_text(&text);
                    if added.is_cut {
                        tracing::info!("a list of recipients was too long to be taken whole");
                    }
                    if added.added > 0 {
                        self.touch(compose);
                    }
                }
            }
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
            command => self.file_command(command).await,
        }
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
            command => self.outbox_command(command).await,
        }
    }

    /// The commands about what waits to go out, and what is none of those.
    async fn outbox_command(&mut self, command: WritingCommand) {
        match command {
            WritingCommand::QueryOutbox => {
                let outbox = self.outbox();
                self.told_outbox.clone_from(&outbox);
                self.emit(WritingEvent::Outbox(outbox));
            }
            WritingCommand::QueryOutboxText { draft } => self.outbox_text(draft).await,
            WritingCommand::TakeBack { draft, compose } => self.take_back(draft, compose).await,
            WritingCommand::Look { draft } => self.look_again(draft),
            WritingCommand::SendAgain { draft } => self.send_again(draft).await,
            WritingCommand::WasSent { draft } => self.was_sent(draft).await,
            WritingCommand::CopyAgain { draft } => self.copy_again(draft).await,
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
            },
        );
    }

    async fn open_answer(
        &mut self,
        compose: ComposeId,
        message: MessageId,
        kind: my_mail_compose::AnswerKind,
    ) {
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
        let aliases = match self.store.account_addresses(account).await {
            Ok(aliases) => aliases,
            Err(error) => {
                // At worst the user is among the recipients.
                tracing::warn!(%error, "an account's other addresses cannot be read");
                Vec::new()
            }
        };
        let client = self.clients.mailbox(account, &own.mailbox).ok();
        // Settings → Writing: "Replies and forwards" (DESIGN §3.9).
        let signature = self.shelf.default_for(account, true);
        let store = self.store.clone();
        let work = self.tasks.spawn(async move {
            let opening = open::answer(store, client, read, kind, from, aliases, signature).await;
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
        let client = match self.drafts_at(account) {
            Some(Ok(client)) => client,
            Some(Err(error)) => return self.not_opened(compose, Problem::from_graph(&error)),
            None => return self.not_opened(compose, Problem::no_account()),
        };
        let (store, known) = (self.store.clone(), self.shelf.known());
        let unmade = if here.is_none() {
            self.unmade(account)
        } else {
            Vec::new()
        };
        let work = self.tasks.spawn(async move {
            let opening = open::message(store, client, server_id, here, unmade, from, known).await;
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
        let (store, known) = (self.store.clone(), self.shelf.known());
        #[cfg(test)]
        let gate = Arc::clone(&self.config.open_gate);
        let work = self.tasks.spawn(async move {
            #[cfg(test)]
            gate.pass().await;
            let sender = |account| senders.into_iter().find(|one| one.account == account);
            let opening = open::stored(store, draft, sender, known).await;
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
        self.opened(compose, opening);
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
            text_by: None,
            leaving: false,
            went_on: false,
            past: None,
            news: None,
            widths: HashMap::new(),
            mention: None,
            told: None,
        };
        if let Some(signature) = window.draft.signature.content() {
            let pictures = self.shelf.pictures_in(signature);
            window.add_pictures(pictures);
        }
        window.created = window.draft.clone();
        let content = content_of(compose, &mut window);
        self.emit(WritingEvent::Opened(Box::new(content)));
        let account = window.draft.from.account;
        for file in &window.draft.attachments {
            let Some(content_id) = &file.content_id else {
                continue;
            };
            let at = if file.id.0 < 0 {
                window
                    .fresh
                    .iter()
                    .find(|fresh| fresh.id == file.id.0)
                    .and_then(|fresh| match &fresh.bytes {
                        Some(bytes) => Some(PictureAt::Here(bytes.clone())),
                        None => fresh.origin.clone().map(PictureAt::Server),
                    })
            } else {
                row.as_ref().and_then(|row| {
                    let stored = row.files.iter().find(|one| one.id == file.id.0)?;
                    open::picture_of(row, stored)
                })
            };
            if let Some(at) = at {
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
            PictureAt::Here(_) | PictureAt::Stored(_) => account,
        };
        let client = self.client(source).and_then(Result::ok);
        let store = self.store.clone();
        self.tasks.spawn(async move {
            Report::Picture {
                compose,
                content_id,
                picture: open::picture(store, client, at).await,
            }
        });
    }

    // ----- Changes -----

    /// The mail was changed: it is saved soon.
    fn touch(&mut self, compose: ComposeId) {
        if let Some(window) = self.windows.get_mut(&compose) {
            window.touched = true;
            window.unsaved = true;
            window.went_on = true;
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
        if self.read_again_at.take_if(|at| *at <= now).is_some() {
            self.follow_accounts().await;
            if !self.is_restored {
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
        if changed {
            self.signature_changed(compose);
        }
        let _ = self.keep(compose).await;
    }

    /// Something in an open mail stays as it was. The interface hears that, and once more how the mail is: it may
    /// show already what was wanted.
    fn not_done(&mut self, compose: ComposeId, task: MailTask, problem: Problem) {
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
                stored: known.and_then(|file| file.stored.clone()),
                sha256: known.and_then(|file| file.sha256),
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
            #[cfg(test)]
            let gate = Arc::clone(&self.config.copy_gate);
            self.tasks.spawn(async move {
                #[cfg(test)]
                gate.pass().await;
                let taken = blocking(move || copy_in(&store, from, in_text, &go_on)).await;
                let failed = FileProgress::Failed(FileFault::Unreadable);
                Report::Copied(compose, id, taken.unwrap_or(Err(failed)))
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
            copy: None,
            server_id: None,
            origin: None,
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
            size: taken.copy.size(),
            content_id: content_id.clone(),
            copy: Some(taken.copy),
            server_id: None,
            origin: None,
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
            copy,
            server_id: None,
            origin,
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

    fn throw_past_away(&mut self, compose: ComposeId, past: Past, subject: String) {
        self.leftovers.push(Leftover {
            past,
            compose,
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
            let mail = self.mail_of(leftover.compose);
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
                let result = leftover.past.throw_away(&store, &client).await;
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
        let Some(window) = self.windows.get_mut(&compose) else {
            return;
        };
        let account = window.draft.from.account;
        // Its files are not saved this way, a recipient that is no address yet cannot be, and a text that is
        // too long would be cut: it would not be whole.
        let is_whole = window.draft.attachments.is_empty()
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
        self.events
            .emit(Event::Writing(WritingEvent::Notice(notice)));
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
        let refused = if let Some(blocker) = self.blocker(compose) {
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
        // It would stay in the outbox for ever, which says that it goes by itself.
        let from = self.own(window.draft.from.account);
        if from.is_some_and(|own| !own.mailbox.at().can_send()) {
            return Some(SendBlocker::NoWay);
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
        // A file that is not in the mail is never left out without a word.
        let parcel = window.id.and_then(|id| self.parcels.get(&id));
        let failed = window.loose.iter().find(|loose| loose.end.is_some());
        let failed = failed.map(|loose| loose.id).or_else(|| {
            let files = window.draft.attachments.iter().map(|file| file.id.0);
            files.into_iter().find(|file| {
                let progress = parcel.map(|parcel| parcel.progress(*file));
                matches!(progress, Some(FileProgress::Failed(_)))
            })
        });
        failed.map(|file| SendBlocker::File { file })
    }

    /// Puts the mail in the outbox, to go without the pictures that the text no longer shows.
    async fn queue(&mut self, compose: ComposeId) -> Result<Queued, Problem> {
        let Some((id, draft)) = self
            .windows
            .get(&compose)
            .and_then(|window| Some((window.id?, window.draft.clone())))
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

    async fn suggest(&mut self, compose: ComposeId, field: Field, text: String) {
        let is_old = self
            .people
            .as_ref()
            .is_none_or(|(read, _)| read.elapsed() > PEOPLE_AGE);
        if is_old {
            match self.store.known_people(PEOPLE).await {
                Ok(known) => {
                    let people = People::new(known, Timestamp::now());
                    self.people = Some((Instant::now(), people));
                }
                Err(error) => tracing::warn!(%error, "the people to write to cannot be read"),
            }
        }
        let Some(window) = self.windows.get(&compose) else {
            return;
        };
        let draft = &window.draft;
        let people = self.people.as_ref().map(|(_, people)| {
            let known = [&draft.to, &draft.cc, &draft.bcc];
            people.find(&text, &known)
        });
        let people = people.unwrap_or_default();
        self.emit(WritingEvent::Suggestions {
            compose,
            field,
            text,
            people,
        });
    }

    async fn outbox_text(&mut self, draft: DraftId) {
        match self.text_of(draft).await {
            Ok(text) => self.emit(WritingEvent::OutboxText { draft, text }),
            Err(problem) => self.answer(draft, OutboxTask::Text, Err(problem)),
        }
    }

    async fn text_of(&self, draft: DraftId) -> Result<String, Problem> {
        let stored = self.store.whole_draft(draft).await;
        let (_, body) = stored
            .map_err(|error| Problem::from_store(&error))?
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
            Report::PastStore(compose, problem, result) => {
                self.past_ended(compose, problem, *result).await;
            }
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
            save: self.save_state(window, parcel, uploading),
            audience: large_audience(draft).filter(|_| kind == DraftKind::ReplyAll),
        }
    }

    fn save_state(
        &self,
        window: &Window,
        parcel: Option<&Parcel<M>>,
        uploading: usize,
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
        if !parcel.needs_text() {
            return SaveState::Saved {
                at: parcel.row.saved_at.unwrap_or(at),
                uploading,
            };
        }
        if self.way(parcel.row.account) == Way::Parcel {
            // Nothing is saved there yet, and nobody is told that it will be.
            let cannot = ProviderError::Unsupported("saving drafts at this account's server");
            SaveState::Warning(Problem::from_provider(&cannot))
        } else if self.is_offline() || parcel.waits_for_connection() {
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
            .chain(self.stop_at)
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

/// Opens a file the user chose. Only a regular one: anything else may never end.
fn regular(path: &PathBuf) -> std::io::Result<std::fs::File> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    std::fs::File::open(path)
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

/// Copies a file or picture beside the database. Blocks.
fn copy_in(
    store: &Store,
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
    let (copy, picture) = match from {
        PictureFrom::Bytes(bytes) => {
            let picture =
                Picture::read(bytes).map_err(|_| FileProgress::Failed(FileFault::Unreadable))?;
            let mut bytes = picture.bytes();
            let copy = store.copy_for_draft(&mut bytes, MAX_ATTACHMENT_BYTES, &go_on);
            (copy.map_err(failed)?, Some(picture))
        }
        PictureFrom::File(path) => {
            let mut file = regular(&path).map_err(unreadable)?;
            let picture = in_text.then(|| picture_in(&mut file)).flatten();
            file.rewind().map_err(unreadable)?;
            let copy = store.copy_for_draft(&mut file, MAX_ATTACHMENT_BYTES, &go_on);
            (copy.map_err(failed)?, picture)
        }
    };
    Ok(Taken {
        copy,
        media_type: picture
            .as_ref()
            .map(|picture| picture.format().media_type().to_owned())
            .unwrap_or_default(),
        picture,
    })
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
