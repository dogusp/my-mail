//! The reading hub: one task that holds what the pane and the message windows show.
//!
//! **It never waits for the network.** Readings, downloads and answers are tasks of their own that
//! report back; commands only wait for the store.
//!
//! **What is late is dropped.** A reading reports under its message and a number that is new each time
//! it is started; the interface's showing ([`PaneId`]) is checked with each command.
//!
//! **It follows what is stored.** When a sync or an action changed messages, those shown are read again
//! from the store, and a body whose message has news the server's body is asked for again.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use jiff::tz::TimeZone;
use my_mail_compose::MailLink;
use my_mail_graph::{EventId, GraphClient, TimeSpan};
use my_mail_model::{
    AccountId, ClaimedAddress, DraftId, MessageId, MessageProtection, ServerId, Timestamp,
};
use my_mail_provider::Client;
use my_mail_sanitize::{ChosenLink, Link, RemoteContent};
use my_mail_store::{
    AttachmentKind, AttachmentRecord, BlockedSender, ConversationPart, InvitationAnswer, KeptBody,
    MessageToRead, OwnKeyId, PendingAnswer, Store,
};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

use super::answers::{self, Outcome};
use super::calendars::Calendars;
use super::files::{self, Copies, Place, Wanted, is_program, opened};
use super::from_file::{self, FileMail, FromFiles, is_from_file};
use super::load::{self, End, Job, Known, Locks, Reader, Told, files_of};
use super::mailed::{Mailed, NotGiven, Pressed};
use super::meeting::{self, Meeting};
use super::source;
use super::thread;
use super::to_calendar::ToCalendar;
use super::view::{
    AnswerProgress, AttachedFile, Availability, BodyState, FileId, FileKind, FileProblem,
    FileState, MessageSource, PaneId, Problem, ProblemReason, ReadMessage, ReadingCommand,
    ReadingEvent, ReadingTarget, Shown,
};
use super::{Desktop, Input, MAX_AHEAD, Parts, ReadingConfig, log, save_all_failed, sender};
use crate::accounts::ParentWindow;
use crate::accounts::portal::BrowserError;
use crate::accounts::tokens::Mailboxes;
use crate::app::AppEvent;
use crate::event::EventSink;
use crate::export::names;
use crate::mail::clients::Clients;
use crate::mail::{self, Mailbox};
use crate::protection::{
    self, Again, FrameState, Opened, Opens, ProtectionView, SubjectInside, Trying,
};
use crate::writing::{self, OrderState};
use crate::{Event, MarkRead, Settings, StoreError};

/// How soon what is shown is read again after news: news comes in bursts.
pub(super) const SOON: Duration = Duration::from_millis(100);

/// How often old copies of attachments are cleaned up.
const TIDY_EVERY: Duration = Duration::from_hours(6);

/// How old a copy of an opened attachment gets.
const COPY_AGE: Duration = Duration::from_hours(24);

/// The longest pause before an answer is tried again.
const LONGEST_PAUSE: Duration = Duration::from_mins(5);

/// The pause between two questions whether an answer arrived; it grows with each.
const BETWEEN_QUESTIONS: Duration = Duration::from_secs(2);

/// A message of the pane.
pub(super) struct Entry {
    pub(super) read: MessageToRead,
    open: bool,
    /// The user asked for its pictures in this showing.
    pictures_once: bool,
    /// The number of its latest reading.
    pub(super) number: u64,
    reading: Option<AbortHandle>,
    /// Why its latest reading failed.
    failed: Option<Problem>,
    /// The body that is shown.
    pub(super) known: Option<Known>,
    links: Vec<Link>,
    shown_at: Option<Instant>,
    /// It was told to have been seen.
    seen: bool,
    /// What was told of its signatures and its encryption.
    protection: ProtectionView,
    /// What it is about, as it says inside, where that counts. It holds whatever is read of the message later, also when it couldn't be
    /// kept.
    subject: Option<SubjectInside>,
    /// The key the user chose for it.
    trying: Option<Trying>,
    /// The encrypted texts in it that the user wants to see.
    wanted: Vec<String>,
}

impl Entry {
    fn new(read: MessageToRead, open: bool) -> Self {
        Self {
            read,
            open,
            pictures_once: false,
            number: 0,
            reading: None,
            failed: None,
            known: None,
            links: Vec::new(),
            shown_at: None,
            seen: false,
            protection: ProtectionView::default(),
            subject: None,
            trying: None,
            wanted: Vec::new(),
        }
    }

    fn stop(&mut self) {
        if let Some(reading) = self.reading.take() {
            reading.abort();
        }
    }

    /// It is about what stands inside. Whether that is news.
    fn learns(&mut self, inside: SubjectInside) -> bool {
        if self.subject.as_ref() == Some(&inside) {
            return false;
        }
        self.subject = Some(inside);
        self.has_its_subject();
        true
    }

    /// The subject inside in place of the one outside, where it counts.
    fn has_its_subject(&mut self) {
        if let Some(inside) = &self.subject {
            let message = &mut self.read.message;
            message.subject = inside.subject.clone();
            message.hides_subject |= inside.is_hidden;
        }
    }

    fn allows_pictures(&self) -> bool {
        self.pictures_once || (self.read.pictures_allowed && sender::can_be_trusted(&self.read))
    }

    fn view(&self) -> ReadMessage {
        let trusted = sender::can_be_trusted(&self.read);
        ReadMessage {
            message: self.read.message.clone(),
            to: self.read.to.clone(),
            cc: self.read.cc.clone(),
            folder_role: self.read.role,
            open: self.open,
            own: self.read.own.clone(),
            name_claims: self
                .read
                .message
                .from
                .as_ref()
                .and_then(sender::name_claims),
            pictures_allowed: self.read.pictures_allowed && trusted,
            can_always_show_pictures: trusted,
        }
    }
}

/// What is open, in the pane or in a window.
pub(super) struct Showing {
    pane: PaneId,
    /// In a window of its own.
    window: bool,
    target: ReadingTarget,
    /// The messages in view, newest first.
    pub(super) entries: Vec<Entry>,
    /// All the messages it has, newest first.
    parts: Vec<ConversationPart>,
    /// Those in view.
    seen: HashSet<MessageId>,
    /// What was told last.
    told: Option<Shown>,
    /// All of it is gone, and that was told.
    gone: bool,
}

impl Showing {
    fn shown(&self) -> Shown {
        let own = self.entries.first();
        let own = own.map_or(&[][..], |entry| &entry.read.own);
        let (people, more_people) = thread::people(&self.parts, own);
        Shown {
            pane: self.pane,
            messages: self.entries.iter().map(Entry::view).collect(),
            folded: thread::folded(&self.parts, &self.seen),
            total: thread::count(self.parts.iter()),
            unread: thread::unread(&self.parts),
            people,
            more_people,
        }
    }
}

/// What is done with an attachment.
#[derive(Clone)]
enum Purpose {
    Open(ParentWindow),
    Save(Place),
}

/// A download on its way.
struct Download {
    number: u64,
    account: AccountId,
    work: AbortHandle,
    /// Asked for meanwhile, for the same attachment: done after it.
    next: Option<Purpose>,
}

/// An invitation the hub knows of.
pub(super) struct Card {
    pub(super) meeting: Meeting,
    pub(super) availability: Availability,
    /// The user's answers, where they go by mail.
    pub(super) mailed: Option<Mailed>,
    /// What the calendar has to do with it, where my-mail judges it.
    pub(super) calendar: Option<ToCalendar>,
}

/// An answer on its way.
struct Answering {
    pending: PendingAnswer,
    sending: bool,
    next: Instant,
    tries: u32,
    /// Why it is not out yet.
    held_by: Option<ProblemReason>,
}

/// What a task has to say.
pub(super) enum Report {
    Progress(FileId, u64, u64, u64),
    File(FileId, u64, Result<FileState, FileProblem>, Option<PathBuf>),
    Answered(AccountId, ServerId, Outcome),
    Removed(MessageId, Result<(), Problem>),
    Mailed(MessageId, Result<(), NotGiven>),
    /// What a card's own button did is stored for the calendar, or not.
    ToCalendar(MessageId, Result<(), Problem>),
    LinkFailed(PaneId, MessageId, String),
    Ahead(MessageId, End),
    MessageSaved(MessageId, Result<PathBuf, FileProblem>),
    DragOut(u64, Result<Vec<PathBuf>, FileProblem>),
    Source(u64, Result<MessageSource, Problem>),
    Taken(PathBuf, Option<String>, std::io::Result<Box<FileMail>>),
}

pub(super) struct Hub<M, D> {
    config: ReadingConfig,
    pub(super) store: Store,
    clients: Clients<M>,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(super) network: watch::Receiver<Connectivity>,
    settings: watch::Receiver<Settings>,
    desktop: Arc<D>,
    waited_for: watch::Sender<bool>,
    events: EventSink,
    pub(super) accounts: BTreeMap<AccountId, M>,
    /// Everything that was started.
    pub(super) tasks: JoinSet<()>,
    pub(super) told: mpsc::UnboundedSender<(MessageId, u64, Told)>,
    readings: mpsc::UnboundedReceiver<(MessageId, u64, Told)>,
    pub(super) report: mpsc::UnboundedSender<Report>,
    reports: mpsc::UnboundedReceiver<Report>,
    locks: Locks,
    protection: Option<Arc<dyn Opens>>,
    key_news: Option<watch::Receiver<u64>>,
    /// Hears that a list shows something else now.
    lists: Option<mpsc::UnboundedSender<mail::Input>>,
    from_files: FromFiles,
    /// Where the invitations that my-mail judges are looked up and written.
    pub(super) calendars: Option<Calendars<M>>,
    last_number: u64,
    /// The pane's and the windows', each with its own number.
    pub(super) showings: Vec<Showing>,
    refresh_at: Option<Instant>,
    /// When the invitations in view are judged once more.
    pub(super) judge_at: Option<Instant>,
    retry_at: Option<Instant>,
    ahead: VecDeque<MessageId>,
    fetching_ahead: Option<(MessageId, AbortHandle)>,
    copies: Copies,
    opened: HashMap<FileId, (AccountId, PathBuf)>,
    downloads: HashMap<FileId, Download>,
    /// The messages that are dragged, while they are fetched.
    dragged: Option<(u64, AbortHandle)>,
    /// Their files, until they are let go.
    dragging_files: Vec<(AccountId, PathBuf)>,
    /// The files another program was given.
    dragged_files: Vec<(AccountId, PathBuf)>,
    /// The accounts of the messages that are dragged, one for each file.
    dragged_from: Vec<AccountId>,
    /// The source that is waited for.
    source: Option<(u64, AbortHandle)>,
    pub(super) cards: HashMap<MessageId, Card>,
    /// Those that were judged and not told yet.
    pub(super) judged: Vec<MessageId>,
    /// Sends the answers that go by mail.
    pub(super) writer: Option<mpsc::UnboundedSender<writing::Input>>,
    /// How those do.
    pub(super) orders: HashMap<DraftId, OrderState>,
    /// The messages whose answer is being made.
    pub(super) pressing: HashSet<MessageId>,
    /// The interface wants to know whose pictures always load.
    tells_senders: bool,
    /// Who can be allowed again, by [`ClaimedAddress::key`].
    blocked: HashMap<String, BlockedSender>,
    answering: Vec<Answering>,
    /// How answers that are over ended, when that has to be shown.
    pub(super) ended: HashMap<MessageId, AnswerProgress>,
    tidy_at: Instant,
}

impl<M: Mailbox, D: Desktop> Hub<M, D> {
    pub(super) fn new(parts: Parts<M, D>) -> Self {
        let (told, readings) = mpsc::unbounded_channel();
        let (report, reports) = mpsc::unbounded_channel();
        Self {
            copies: Copies::new(parts.config.cache_directory.clone()),
            config: parts.config,
            store: parts.store,
            clients: parts.clients,
            mailboxes: parts.mailboxes,
            network: parts.network,
            settings: parts.settings,
            desktop: Arc::new(parts.desktop),
            waited_for: parts.waited_for,
            events: parts.events,
            accounts: BTreeMap::new(),
            tasks: JoinSet::new(),
            told,
            readings,
            report,
            reports,
            locks: parts.locks,
            protection: parts.protection,
            key_news: parts.key_news,
            lists: None,
            from_files: parts.from_files,
            last_number: 0,
            showings: Vec::new(),
            refresh_at: None,
            judge_at: None,
            calendars: parts.calendars,
            retry_at: None,
            ahead: VecDeque::new(),
            fetching_ahead: None,
            opened: HashMap::new(),
            dragged: None,
            dragging_files: Vec::new(),
            dragged_files: Vec::new(),
            dragged_from: Vec::new(),
            downloads: HashMap::new(),
            source: None,
            cards: HashMap::new(),
            judged: Vec::new(),
            writer: None,
            orders: HashMap::new(),
            pressing: HashSet::new(),
            tells_senders: false,
            blocked: HashMap::new(),
            answering: Vec::new(),
            ended: HashMap::new(),
            tidy_at: Instant::now(),
        }
    }

    /// Runs until it is told to shut down, or nobody can tell it anything any more.
    pub(super) async fn run(mut self, mut inputs: mpsc::UnboundedReceiver<Input>) {
        // Nothing of an earlier run is open here.
        self.copies.clean(Duration::ZERO).await;
        self.follow_accounts().await;
        loop {
            let wake = self.next_wake();
            let waits = self.is_waited_for();
            self.waited_for
                .send_if_modified(|before| std::mem::replace(before, waits) != waits);
            tokio::select! {
                biased;
                input = inputs.recv() => match input {
                    Some(Input::Command(command)) => self.command(command).await,
                    Some(Input::Changed) => self.refresh_soon(),
                    Some(Input::Lists(lists)) => self.lists = Some(lists),
                    Some(Input::Writer(writer)) => self.writer = Some(writer),
                    Some(Input::Order(news)) => self.order_told(news).await,
                    Some(Input::Calendars) => self.calendars_changed(),
                    Some(Input::Shutdown(reply)) => {
                        self.stop().await;
                        let _ = reply.send(());
                        return;
                    }
                    None => {
                        self.stop().await;
                        return;
                    }
                },
                Ok(()) = self.mailboxes.changed() => self.follow_accounts().await,
                Ok(()) = self.network.changed() => self.network_changed(),
                // When a message counts as read follows it.
                Ok(()) = self.settings.changed() => {}
                () = changed(&mut self.key_news) => self.keys_changed(),
                Some((message, number, told)) = self.readings.recv() => {
                    self.told(message, number, told);
                    self.tell_judged().await;
                }
                Some(report) = self.reports.recv() => self.reported(report).await,
                Some(done) = self.tasks.join_next(), if !self.tasks.is_empty() => {
                    if let Err(error) = done && error.is_panic() {
                        tracing::error!("a task of the reading hub failed");
                    }
                }
                () = tokio::time::sleep_until(wake) => self.woken().await,
            }
        }
    }

    pub(super) fn emit(&self, event: ReadingEvent) {
        self.events.emit(Event::Reading(event));
    }

    fn number(&mut self) -> u64 {
        self.last_number += 1;
        self.last_number
    }

    fn client(&self, account: AccountId) -> Result<Client<M>, Problem> {
        let mailbox = self
            .accounts
            .get(&account)
            .ok_or_else(Problem::no_account)?;
        self.clients
            .mailbox(account, mailbox)
            .map_err(|error| Problem::from_provider(&error))
    }

    /// What asks for the meetings of an account.
    fn calendar(&self, account: AccountId) -> Result<GraphClient<M>, Problem> {
        let client = self.client(account)?;
        client.calendar().cloned().ok_or_else(Problem::not_found)
    }

    /// How long a message is in sight before it counts as read; `None` when it never does by itself.
    fn seen_after(&self) -> Option<Duration> {
        match self.settings.borrow().mark_read {
            MarkRead::OnOpen => Some(Duration::ZERO),
            MarkRead::AfterThreeSeconds => Some(self.config.seen_after),
            MarkRead::Never => None,
        }
    }

    /// The first moment there is something to do without being told.
    fn next_wake(&self) -> Instant {
        let after = self.seen_after();
        let seen = self.showings.iter().flat_map(|showing| &showing.entries);
        let seen = seen
            .filter(|entry| entry.waits_to_be_seen())
            .filter_map(|entry| Some(entry.shown_at? + after?));
        let answers = self.answering.iter().filter(|answer| !answer.sending);
        seen.chain(answers.map(|answer| answer.next))
            .chain(self.refresh_at)
            .chain(self.judge_at)
            .chain(self.retry_at)
            .fold(self.tidy_at, Instant::min)
    }

    async fn woken(&mut self) {
        let now = Instant::now();
        if self.refresh_at.is_some_and(|at| at <= now) {
            self.refresh_at = None;
            self.refresh().await;
        }
        if self.judge_at.is_some_and(|at| at <= now) {
            self.judge_at = None;
            self.judge_again();
        }
        if self.retry_at.is_some_and(|at| at <= now) {
            self.retry_at = None;
            self.read_failed_again(Problem::passes);
        }
        self.tell_seen(now);
        self.send_answers(now);
        if self.tidy_at <= now {
            self.tidy_at = now + TIDY_EVERY;
            let copies = self.copies.clone();
            self.tasks
                .spawn(async move { copies.clean(COPY_AGE).await });
        }
    }

    // ----- Accounts and the network -----

    async fn follow_accounts(&mut self) {
        let now: BTreeMap<AccountId, M> =
            self.mailboxes.borrow_and_update().iter().cloned().collect();
        let before = std::mem::replace(&mut self.accounts, now);
        self.clients.keep_only(|id| self.accounts.contains_key(&id));
        let left: Vec<AccountId> = before
            .keys()
            .filter(|id| !self.accounts.contains_key(*id))
            .copied()
            .collect();
        for account in left {
            self.account_left(account).await;
        }
        let came = |id: &AccountId| !before.contains_key(id);
        if self.accounts.keys().any(came) {
            self.load_answers().await;
        }
        let signed_in = self.accounts.iter().any(|(id, mailbox)| {
            before
                .get(id)
                .is_some_and(|before| !before.is_same(mailbox))
        });
        if signed_in {
            self.read_failed_again(|_| true);
            self.hurry_answers();
        }
    }

    /// An account is no longer shown: nothing of it is read, fetched or sent, and no copy of its
    /// attachments stays. (Its answers stay in the store: Undo brings it back.)
    async fn account_left(&mut self, account: AccountId) {
        self.downloads.retain(|_, download| {
            if download.account == account {
                download.work.abort();
            }
            download.account != account
        });
        let mut copies = Vec::new();
        for files in [&mut self.dragging_files, &mut self.dragged_files] {
            files.retain(|(owner, copy)| {
                if *owner == account {
                    copies.push(copy.clone());
                }
                *owner != account
            });
        }
        if self.dragged_from.contains(&account)
            && let Some((_, work)) = self.dragged.take()
        {
            work.abort();
        }
        self.opened.retain(|_, (owner, copy)| {
            if *owner == account {
                copies.push(copy.clone());
            }
            *owner != account
        });
        self.copies.forget(copies).await;
        self.answering
            .retain(|answer| answer.pending.account != account);
        self.stop_ahead();
        let shown = |showing: &Showing| {
            let mut entries = showing.entries.iter();
            entries.any(|entry| entry.read.message.account == account)
        };
        let gone: Vec<PaneId> = self
            .showings
            .iter()
            .filter(|showing| shown(showing))
            .map(|showing| showing.pane)
            .collect();
        for pane in gone {
            self.close(pane);
            self.emit(ReadingEvent::Gone { pane });
        }
    }

    fn network_changed(&mut self) {
        let network = *self.network.borrow_and_update();
        if network == Connectivity::Online {
            self.read_failed_again(Problem::passes);
            self.hurry_answers();
            // What nobody could be asked about can be asked now.
            self.calendars_changed();
        }
    }

    /// Reads the open messages again whose reading failed for such a problem.
    fn read_failed_again(&mut self, for_this: impl Fn(&Problem) -> bool) {
        let mut failed = Vec::new();
        for showing in &self.showings {
            for entry in &showing.entries {
                if entry.open && entry.failed.as_ref().is_some_and(&for_this) {
                    failed.push((showing.pane, entry.read.message.id));
                }
            }
        }
        for (pane, id) in failed {
            self.start_reading(pane, id, false);
        }
    }

    // ----- Commands -----

    async fn command(&mut self, command: ReadingCommand) {
        match command {
            ReadingCommand::Open { pane, target } => {
                self.close_pane();
                self.open(pane, target, false).await;
            }
            ReadingCommand::OpenWindow { pane, target } => self.open(pane, target, true).await,
            ReadingCommand::Close { pane } | ReadingCommand::CloseWindow { pane } => {
                self.close(pane);
                self.fetch_ahead();
            }
            ReadingCommand::TakeFile { path, activation } => self.take_file(path, activation),
            ReadingCommand::ShowMore { pane, position } => self.show_more(pane, position).await,
            ReadingCommand::SetOpen {
                pane,
                message,
                open,
            } => self.set_open(pane, message, open),
            ReadingCommand::TryAgain { pane, message } => {
                self.start_reading(pane, message, false);
            }
            ReadingCommand::FetchAhead { messages } => self.want_ahead(messages),
            ReadingCommand::ShowPictures { pane, message } => self.show_pictures(pane, message),
            ReadingCommand::AlwaysShowPictures { pane, message } => {
                self.always_show_pictures(pane, message).await;
            }
            ReadingCommand::TryKey {
                pane,
                message,
                part,
                key,
            } => self.try_key(pane, message, part, key),
            ReadingCommand::OpenPart {
                pane,
                message,
                part,
            } => self.open_part(pane, message, part),
            ReadingCommand::LookUp { pane, message } => self.look_up(pane, message),
            ReadingCommand::BlockPictures { account, sender } => {
                self.block_pictures(account, sender).await;
            }
            ReadingCommand::QueryAllowedSenders => {
                self.tells_senders = true;
                self.tell_senders().await;
            }
            ReadingCommand::BlockSender { address } => self.block_sender(address).await,
            ReadingCommand::UndoBlockSender { address } => {
                if let Some(blocked) = self.blocked.remove(&address.key())
                    && let Err(error) = self.store.allow_again(blocked).await
                {
                    log(&error, "whose pictures load could not be kept");
                }
                self.pictures_changed(&address).await;
            }
            ReadingCommand::OpenLink {
                pane,
                message,
                url,
                confirmed,
                window,
            } => self.open_link(pane, message, &url, confirmed, window),
            ReadingCommand::OpenAttachment { file, window } => {
                self.start_file(file, Purpose::Open(window)).await;
            }
            ReadingCommand::SaveAttachment { file, to } => {
                self.start_file(file, Purpose::Save(Place::At(to))).await;
            }
            ReadingCommand::SaveAllAttachments { message, folder } => {
                self.save_all(message, folder).await;
            }
            ReadingCommand::SaveMessage { message, to } => self.save_message(message, to).await,
            ReadingCommand::DragOut { request, messages } => self.drag_out(request, messages).await,
            ReadingCommand::EndDragOut { taken } => self.end_drag_out(taken).await,
            ReadingCommand::QuerySource { request, message } => {
                self.query_source(request, message).await;
            }
            ReadingCommand::CloseSource => self.close_source(),
            ReadingCommand::CancelAttachment { file } => self.cancel_file(file),
            command @ (ReadingCommand::AnswerInvitation { .. }
            | ReadingCommand::AnswerReadably { .. }) => {
                if let Some((message, pressed)) = Pressed::of(command) {
                    self.answer(message, pressed).await;
                }
            }
            ReadingCommand::UndoAnswer { message } => self.undo_answer(message).await,
            ReadingCommand::RemoveFromCalendar { message } => {
                self.remove_from_calendar(message).await;
            }
            ReadingCommand::TakeIntoCalendar { message } => self.take_into_calendar(message),
            ReadingCommand::TryCalendarAgain { message } => self.try_calendar_again(message).await,
            ReadingCommand::QueryCalendar {
                request,
                message,
                from,
                until,
            } => self.query_calendar(request, message, from, until).await,
        }
    }

    async fn block_pictures(&mut self, account: AccountId, sender: ClaimedAddress) {
        let blocked = self.store.block_pictures(account, sender.clone());
        if let Err(error) = blocked.await {
            log(&error, "whose pictures load could not be kept");
        }
        self.pictures_changed(&sender).await;
    }

    async fn block_sender(&mut self, address: ClaimedAddress) {
        match self.store.block_everywhere(address.clone()).await {
            Ok(blocked) => {
                self.blocked.insert(address.key(), blocked);
            }
            Err(error) => log(&error, "whose pictures load could not be kept"),
        }
        self.pictures_changed(&address).await;
    }

    /// Opens a protected part that waits to be asked for.
    fn open_part(&mut self, pane: PaneId, message: MessageId, part: String) {
        if let Some(entry) = self.entry(pane, message)
            && entry.protection.asks_for(&part)
            && !entry.wanted.contains(&part)
        {
            entry.wanted.push(part);
            self.start_reading(pane, message, false);
        }
    }

    /// What is on its way comes sooner than if it were asked for again, for the next one or for the message that was just
    /// opened.
    fn want_ahead(&mut self, messages: Vec<MessageId>) {
        let coming = self.fetching_ahead.as_ref().map(|(id, _)| *id);
        let coming = coming.filter(|id| messages.contains(id) || self.is_shown(*id));
        if coming.is_none() {
            self.stop_ahead();
        }
        let messages = messages.into_iter().take(MAX_AHEAD);
        self.ahead = messages.filter(|id| coming != Some(*id)).collect();
        self.fetch_ahead();
    }

    async fn tell_senders(&self) {
        if !self.tells_senders {
            return;
        }
        match self.store.picture_senders().await {
            Ok(senders) => self.emit(ReadingEvent::AllowedSenders(senders)),
            Err(error) => log(&error, "whose pictures load could not be read"),
        }
    }

    // ----- What is open -----

    fn showing(&mut self, pane: PaneId) -> Option<&mut Showing> {
        self.showings.iter_mut().find(|open| open.pane == pane)
    }

    fn is_open(&self, pane: PaneId) -> bool {
        self.showings.iter().any(|open| open.pane == pane)
    }

    fn entry(&mut self, pane: PaneId, message: MessageId) -> Option<&mut Entry> {
        let mut entries = self.showing(pane)?.entries.iter_mut();
        entries.find(|entry| entry.read.message.id == message)
    }

    /// Whether `message` is in view somewhere.
    fn shows(&self, message: MessageId) -> bool {
        let mut entries = self.showings.iter().flat_map(|showing| &showing.entries);
        entries.any(|entry| entry.read.message.id == message)
    }

    /// Ends what the pane shows. The windows stay.
    fn close_pane(&mut self) {
        let pane = self.showings.iter().find(|showing| !showing.window);
        if let Some(pane) = pane.map(|showing| showing.pane) {
            self.close(pane);
        }
    }

    fn close(&mut self, pane: PaneId) {
        let Some(at) = self.showings.iter().position(|open| open.pane == pane) else {
            return;
        };
        for mut entry in self.showings.swap_remove(at).entries {
            entry.stop();
            self.forget(entry.read.message.id);
        }
        if self.showings.is_empty() {
            self.retry_at = None;
            self.refresh_at = None;
            self.judge_at = None;
        }
    }

    /// Drops what is known of a message's invitation, and a message that is a file, unless it is still in view.
    fn forget(&mut self, message: MessageId) {
        if !self.shows(message) {
            self.cards.remove(&message);
            self.ended.remove(&message);
            self.from_files.remove(message);
        }
    }

    async fn open(&mut self, pane: PaneId, target: ReadingTarget, window: bool) {
        self.close(pane);
        let read = async {
            let parts = self.parts(&target).await?;
            let seen = thread::in_view(&parts);
            Ok((self.reads(&parts, &seen).await?, parts, seen))
        };
        let (reads, parts, seen) = read.await.unwrap_or_else(|error: StoreError| {
            log(&error, "what was opened could not be read");
            <_>::default()
        });
        if reads.is_empty() {
            if !window {
                self.stop_ahead();
            }
            self.emit(ReadingEvent::Gone { pane });
            return;
        }
        // What is on its way ahead goes on: the message after this one mostly is wanted still, and the list says what is
        // right after this ([`Self::want_ahead`]).
        let entries: Vec<Entry> = reads
            .into_iter()
            .enumerate()
            .map(|(row, read)| {
                let open = row == 0 || !read.message.read;
                Entry::new(read, open)
            })
            .collect();
        let open: Vec<MessageId> = entries
            .iter()
            .filter(|entry| entry.open)
            .map(|entry| entry.read.message.id)
            .collect();
        self.showings.push(Showing {
            pane,
            window,
            target,
            entries,
            parts,
            seen,
            told: None,
            gone: false,
        });
        self.tell_shown(pane);
        for id in open {
            self.start_reading(pane, id, false);
        }
    }

    /// All the messages of `target` as they are stored now, newest first.
    async fn parts(&self, target: &ReadingTarget) -> Result<Vec<ConversationPart>, StoreError> {
        match target {
            ReadingTarget::Conversation(key) => self.store.conversation_to_read(key.clone()).await,
            ReadingTarget::Message(id) if is_from_file(*id) => {
                let part = self.from_files.get(*id).map(|mail| ConversationPart {
                    id: *id,
                    received_at: mail.read.message.received_at,
                    read: true,
                    kept: true,
                    from: mail.read.message.from.clone(),
                });
                Ok(part.into_iter().collect())
            }
            ReadingTarget::Message(id) => {
                let read = self.store.message_to_read(*id).await?;
                let part = read.map(|read| ConversationPart {
                    id: *id,
                    received_at: read.message.received_at,
                    read: read.message.read,
                    kept: true,
                    from: read.message.from,
                });
                Ok(part.into_iter().collect())
            }
        }
    }

    /// Those of `parts` that are in view, whole; none of an account that is not shown.
    async fn reads(
        &self,
        parts: &[ConversationPart],
        seen: &HashSet<MessageId>,
    ) -> Result<Vec<MessageToRead>, StoreError> {
        let mut reads = Vec::with_capacity(seen.len());
        for part in parts.iter().filter(|part| seen.contains(&part.id)) {
            if let Some(mail) = self.from_files.get(part.id) {
                reads.push(mail.to_read());
                continue;
            }
            if let Some(read) = self.store.message_to_read(part.id).await?
                && self.accounts.contains_key(&read.message.account)
            {
                reads.push(read);
            }
        }
        Ok(reads)
    }

    /// Tells the messages if they are not as they were told.
    fn tell_shown(&mut self, pane: PaneId) {
        let Some(showing) = self.showing(pane) else {
            return;
        };
        let shown = showing.shown();
        if showing.told.as_ref() == Some(&shown) {
            return;
        }
        showing.told = Some(shown.clone());
        self.emit(ReadingEvent::Shown(shown));
    }

    fn set_open(&mut self, pane: PaneId, message: MessageId, open: bool) {
        let Some(entry) = self.entry(pane, message) else {
            return;
        };
        if entry.open == open {
            return;
        }
        entry.open = open;
        // Folded, it is not in sight; unfolded, its time starts again.
        entry.shown_at = (open && entry.known.is_some()).then(Instant::now);
        let read = open && entry.known.is_none() && entry.reading.is_none();
        self.tell_shown(pane);
        if read {
            self.start_reading(pane, message, false);
        }
    }

    async fn show_more(&mut self, pane: PaneId, position: usize) {
        let Some(showing) = self.showing(pane) else {
            return;
        };
        let more = thread::more(&showing.parts, &showing.seen, position);
        showing.seen.extend(more);
        self.bring_up_to_date(pane).await;
    }

    fn refresh_soon(&mut self) {
        if !self.showings.is_empty() && self.refresh_at.is_none() {
            self.refresh_at = Some(Instant::now() + SOON);
        }
    }

    /// Brings everything that is open up to date with the store.
    async fn refresh(&mut self) {
        let panes: Vec<PaneId> = self.showings.iter().map(|showing| showing.pane).collect();
        for pane in panes {
            self.bring_up_to_date(pane).await;
        }
    }

    async fn bring_up_to_date(&mut self, pane: PaneId) {
        let Some(showing) = self.showing(pane) else {
            return;
        };
        let (target, mut seen) = (showing.target.clone(), showing.seen.clone());
        let before: HashSet<MessageId> = showing.parts.iter().map(|part| part.id).collect();
        let read = async {
            let parts = self.parts(&target).await?;
            // What came since it was opened is in view; what was folded stays folded.
            let new = parts.iter().filter(|part| !before.contains(&part.id));
            seen.extend(new.map(|part| part.id));
            Ok((self.reads(&parts, &seen).await?, parts))
        };
        let (reads, parts) = match read.await {
            Ok(read) => read,
            Err(error) => {
                let error: StoreError = error;
                log(&error, "what is open could not be read again");
                self.refresh_at = Some(Instant::now() + self.config.retry_after);
                return;
            }
        };
        if reads.is_empty() {
            self.all_gone(pane);
            return;
        }
        let Some(showing) = self.showing(pane) else {
            return;
        };
        let mut before: HashMap<MessageId, Entry> = std::mem::take(&mut showing.entries)
            .into_iter()
            .map(|entry| (entry.read.message.id, entry))
            .collect();
        let mut again = Vec::new();
        for read in reads {
            let id = read.message.id;
            let entry = if let Some(mut entry) = before.remove(&id) {
                if entry.read.revision != read.revision && entry.open {
                    again.push(id);
                } else if entry.read.revision != read.revision {
                    entry.known = None;
                }
                entry.read = read;
                entry.has_its_subject();
                entry
            } else {
                let open = !read.message.read;
                if open {
                    again.push(id);
                }
                Entry::new(read, open)
            };
            showing.entries.push(entry);
        }
        showing.parts = parts;
        showing.seen = seen;
        showing.gone = false;
        for (id, mut entry) in before {
            entry.stop();
            self.forget(id);
        }
        self.tell_shown(pane);
        for id in again {
            self.start_reading(pane, id, false);
        }
    }

    /// Nothing is left of what is open. It stays with its header, and says what happened.
    fn all_gone(&mut self, pane: PaneId) {
        let Some(showing) = self.showing(pane) else {
            return;
        };
        if std::mem::replace(&mut showing.gone, true) {
            return;
        }
        let mut gone = Vec::new();
        for entry in &mut showing.entries {
            entry.stop();
            entry.failed = None;
            entry.shown_at = None;
            gone.push(entry.read.message.id);
        }
        for message in gone {
            self.emit(ReadingEvent::Body {
                pane,
                message,
                body: BodyState::Gone,
            });
        }
    }

    // ----- Reading -----

    /// Starts reading a message in view, in place of a reading that is under way. With `reuse`
    /// the body that is shown is shown another way; without, it is read again.
    fn start_reading(&mut self, pane: PaneId, message: MessageId, reuse: bool) {
        let number = self.number();
        let Some(entry) = self.entry(pane, message) else {
            return;
        };
        entry.stop();
        entry.number = number;
        entry.failed = None;
        let job = Job {
            message: entry.read.clone(),
            known: entry.known.clone().filter(|_| reuse),
            remote: if entry.allows_pictures() {
                RemoteContent::Allow
            } else {
                RemoteContent::Block
            },
            trying: entry.trying.clone(),
            wanted: entry.wanted.clone(),
        };
        if let Some(mail) = self.from_files.get(message) {
            let told = self.told.clone();
            let reading = self.tasks.spawn(from_file::show(
                mail,
                job,
                self.protection.clone(),
                move |what| {
                    let _ = told.send((message, number, what));
                },
            ));
            if let Some(entry) = self.entry(pane, message) {
                entry.reading = Some(reading);
            }
            return;
        }
        let account = job.message.message.account;
        let mailbox = self.accounts.get(&account).cloned();
        let mailbox = mailbox.ok_or_else(Problem::no_account);
        match self
            .client(account)
            .and_then(|client| Ok((client, mailbox?)))
        {
            Ok((client, mailbox)) => {
                let reader = Reader {
                    store: self.store.clone(),
                    client,
                    mailbox,
                    locks: self.locks.clone(),
                    protection: self.protection.clone(),
                    lists: self.lists.clone(),
                    hub: Some(self.told.clone()),
                    calendars: self.calendars.clone(),
                    number,
                    pictures_patience: self.config.pictures_patience,
                };
                let reading = self.tasks.spawn(async move {
                    reader.read(job).await;
                });
                if let Some(entry) = self.entry(pane, message) {
                    entry.reading = Some(reading);
                }
            }
            Err(problem) => {
                self.told(
                    message,
                    number,
                    Told::Body(BodyState::Error(problem.clone())),
                );
                self.told(message, number, Told::End(End::Failed(problem)));
            }
        }
    }

    /// A reading has something to say.
    fn told(&mut self, message: MessageId, number: u64, told: Told) {
        // The number is of one reading in one showing.
        let found = self.showings.iter_mut().find_map(|showing| {
            let mut entries = showing.entries.iter_mut();
            let entry = entries.find(|e| e.number == number && e.read.message.id == message)?;
            Some((showing.pane, entry))
        });
        let Some((pane, entry)) = found else {
            return;
        };
        match told {
            Told::Protection(protection) => self.is_protected(pane, message, protection),
            Told::Reopen => self.start_reading(pane, message, false),
            Told::Subject(subject) => {
                entry.learns(subject);
                self.tell_shown(pane);
            }
            Told::Body(body) => {
                match &body {
                    BodyState::Html(html) => entry.links.clone_from(&html.message.report().links),
                    BodyState::Text(text) => {
                        entry.links = text.links.iter().map(|link| link.link.clone()).collect();
                    }
                    _ => {}
                }
                // One that stays closed counts as read too.
                if matches!(
                    body,
                    BodyState::Html(_) | BodyState::Text(_) | BodyState::Closed
                ) && entry.open
                    && entry.shown_at.is_none()
                {
                    entry.shown_at = Some(Instant::now());
                }
                self.emit(ReadingEvent::Body {
                    pane,
                    message,
                    body,
                });
            }
            Told::Attachments(attachments) => self.emit(ReadingEvent::Attachments {
                pane,
                message,
                attachments,
            }),
            Told::Loaded(known) => entry.known = Some(known),
            Told::Meeting(meeting, availability) => {
                self.cards.insert(
                    message,
                    Card {
                        meeting,
                        availability,
                        mailed: None,
                        calendar: None,
                    },
                );
                self.tell_card(message);
            }
            Told::ByMail(meeting, key, side) => {
                let account = entry.read.message.account;
                self.judged_by_mail((account, message), meeting, key, *side);
            }
            Told::Several(count) => self.emit(ReadingEvent::SeveralInvitations {
                pane,
                message,
                count,
            }),
            Told::End(end) => {
                entry.reading = None;
                if let End::Failed(problem) = end {
                    entry.failed = Some(problem.clone());
                    self.failed(&problem);
                }
                self.fetch_ahead();
            }
        }
    }

    /// What is said of a message now. A signature that became good, as when its key was compared, covers the subject inside: that is shown
    /// before the signature is called good, and the lists get it.
    fn is_protected(&mut self, pane: PaneId, message: MessageId, protection: ProtectionView) {
        let Some(entry) = self.entry(pane, message) else {
            return;
        };
        let account = entry.read.message.account;
        let opened = entry.known.as_ref().and_then(|known| known.opened.clone());
        let inside = opened.as_ref().and_then(|opened| {
            let inside = opened.subject_beside(&protection)?.clone();
            Some((inside, opened.is_encrypted()))
        });
        let is_new = entry.protection != protection;
        if is_new {
            entry.protection = protection.clone();
        }
        if let Some((inside, is_encrypted)) = inside
            && entry.learns(inside.clone())
        {
            self.tell_shown(pane);
            self.keep_subject((message, account), inside, is_encrypted);
        }
        if is_new {
            self.emit(ReadingEvent::Protection {
                pane,
                message,
                protection: Box::new(protection),
            });
        }
    }

    /// Keeps what an open message is about, as it says inside: a file for as long as it is open, any other in the store.
    fn keep_subject(
        &mut self,
        (message, account): (MessageId, AccountId),
        inside: SubjectInside,
        is_encrypted: bool,
    ) {
        if let Some(mail) = self.from_files.get(message) {
            mail.is_about(inside);
            return;
        }
        let protection = if is_encrypted {
            MessageProtection::Encrypted
        } else {
            MessageProtection::Signed
        };
        let note = load::noted(protection, Some(inside), None);
        let (store, lists) = (self.store.clone(), self.lists.clone());
        self.tasks.spawn(async move {
            load::keep_note(&store, lists.as_ref(), (message, account), note).await;
        });
    }

    /// What a failure means beyond the message it is about.
    fn failed(&mut self, problem: &Problem) {
        if problem.reason == ProblemReason::Offline && self.retry_at.is_none() {
            self.retry_at = Some(Instant::now() + self.config.retry_after);
        }
    }

    // ----- Signed and encrypted messages -----

    /// Something about a key was written: what is said of the open messages may be another thing now, and one that is closed may
    /// open.
    fn keys_changed(&mut self) {
        let mut concerned = Vec::new();
        for showing in &self.showings {
            for entry in &showing.entries {
                let opened = entry.known.as_ref().and_then(|known| known.opened.clone());
                concerned
                    .extend(opened.map(|opened| (entry.read.message.id, entry.number, opened)));
            }
        }
        for (message, number, opened) in concerned {
            self.say_again(message, number, opened, false);
        }
    }

    /// Says anew what is so of a message, with `asks` after asking the authorities of its certificates.
    fn say_again(&mut self, message: MessageId, number: u64, opened: Arc<Opened>, asks: bool) {
        let Some(opens) = self.protection.clone() else {
            return;
        };
        let told = self.told.clone();
        self.tasks.spawn(async move {
            let is_answered = !asks || opens.look_up(&opened).await;
            let told_now = match opens.say_again(&opened).await {
                Again::Said(mut view) => {
                    view.details.is_look_up_failed = !is_answered;
                    Told::Protection(*view)
                }
                Again::Reopen => Told::Reopen,
            };
            // The hub ends its tasks before itself.
            let _ = told.send((message, number, told_now));
        });
    }

    fn look_up(&mut self, pane: PaneId, message: MessageId) {
        let Some(entry) = self.entry(pane, message) else {
            return;
        };
        let opened = entry.known.as_ref().and_then(|known| known.opened.clone());
        let number = entry.number;
        if let Some(opened) = opened {
            self.say_again(message, number, opened, true);
        }
    }

    fn try_key(&mut self, pane: PaneId, message: MessageId, part: String, key: OwnKeyId) {
        let Some(entry) = self.entry(pane, message) else {
            return;
        };
        let Some((choices, tried)) = entry.protection.choices_of(&part) else {
            return;
        };
        if !choices.iter().any(|choice| choice.key == key) {
            return;
        }
        entry.trying = Some(Trying {
            part,
            key,
            choices: choices.to_vec(),
            tried: tried.to_vec(),
        });
        self.start_reading(pane, message, false);
    }

    /// What was opened of a message that is in view.
    fn opened_of(&self, message: MessageId) -> Option<Arc<Opened>> {
        self.showings
            .iter()
            .flat_map(|showing| &showing.entries)
            .filter(|entry| entry.read.message.id == message)
            .find_map(|entry| entry.known.as_ref()?.opened.clone())
    }

    // ----- Fetching ahead -----

    fn stop_ahead(&mut self) {
        self.ahead.clear();
        if let Some((_, work)) = self.fetching_ahead.take() {
            work.abort();
        }
    }

    fn is_shown(&self, id: MessageId) -> bool {
        let mut entries = self.showings.iter().flat_map(|showing| &showing.entries);
        entries.any(|entry| entry.read.message.id == id)
    }

    /// Whether something is read that the user looks at.
    fn is_waited_for(&self) -> bool {
        let mut entries = self.showings.iter().flat_map(|showing| &showing.entries);
        entries.any(|entry| entry.reading.is_some())
    }

    /// Fetches the next message ahead, if nothing the user waits for is on its way.
    fn fetch_ahead(&mut self) {
        if self.fetching_ahead.is_some() || self.is_waited_for() {
            return;
        }
        let Some(id) = self.ahead.pop_front() else {
            return;
        };
        let (store, report) = (self.store.clone(), self.report.clone());
        let accounts = self.accounts.clone();
        let (clients, locks) = (self.clients.clone(), self.locks.clone());
        let calendars = self.calendars.clone();
        let work = self.tasks.spawn(async move {
            let end = async {
                let read = store.message_to_read(id).await.ok().flatten()?;
                if store.without_body(vec![id]).await.ok()?.is_empty() {
                    return Some(End::Done);
                }
                let account = read.message.account;
                let mailbox = accounts.get(&account)?.clone();
                let client = clients.mailbox(account, &mailbox).ok()?;
                let reader = Reader {
                    store,
                    client,
                    mailbox,
                    locks,
                    protection: None,
                    lists: None,
                    hub: None,
                    calendars,
                    number: 0,
                    // Nobody is waiting for the page.
                    pictures_patience: Duration::ZERO,
                };
                Some(reader.read(Job::ahead(read)).await)
            };
            let end = end.await.unwrap_or(End::Gone);
            let _ = report.send(Report::Ahead(id, end));
        });
        self.fetching_ahead = Some((id, work));
    }

    // ----- Pictures and links -----

    fn show_pictures(&mut self, pane: PaneId, message: MessageId) {
        if let Some(entry) = self.entry(pane, message) {
            entry.pictures_once = true;
            self.start_reading(pane, message, true);
        }
    }

    async fn always_show_pictures(&mut self, pane: PaneId, message: MessageId) {
        let Some(entry) = self.entry(pane, message) else {
            return;
        };
        let account = entry.read.message.account;
        let from = entry.read.message.from.as_ref();
        let from = from
            .filter(|_| sender::can_be_trusted(&entry.read))
            .cloned();
        if let Some(from) = from {
            let kept = self.store.allow_pictures(account, from.clone()).await;
            if let Err(error) = kept {
                log(&error, "whose pictures load could not be kept");
            }
            self.pictures_changed(&from.address).await;
        }
        // Whatever could be kept, they are shown now, as asked.
        let shows = |entry: &Entry| entry.read.pictures_allowed && entry.allows_pictures();
        if self.entry(pane, message).is_some_and(|entry| !shows(entry)) {
            self.show_pictures(pane, message);
        }
    }

    /// Whose pictures load changed: the messages of that sender that are open follow.
    async fn pictures_changed(&mut self, sender: &ClaimedAddress) {
        self.tell_senders().await;
        let mut concerned = Vec::new();
        for showing in &self.showings {
            for entry in &showing.entries {
                let message = &entry.read.message;
                let from = message.from.as_ref();
                if from.is_some_and(|from| from.address.key() == sender.key()) {
                    concerned.push((showing.pane, message.id));
                }
            }
        }
        let mut again = Vec::new();
        for (pane, id) in concerned {
            let allowed = match self.store.message_to_read(id).await {
                Ok(Some(read)) => read.pictures_allowed,
                Ok(None) => continue,
                Err(error) => {
                    log(&error, "whose pictures load could not be read");
                    continue;
                }
            };
            let Some(entry) = self.entry(pane, id) else {
                continue;
            };
            let before = entry.allows_pictures();
            let changed = std::mem::replace(&mut entry.read.pictures_allowed, allowed) != allowed;
            if changed && !allowed {
                entry.pictures_once = false;
            }
            if entry.allows_pictures() != before && entry.known.is_some() {
                again.push((pane, id));
            }
            self.tell_shown(pane);
        }
        for (pane, id) in again {
            self.start_reading(pane, id, true);
        }
    }

    fn open_link(
        &mut self,
        pane: PaneId,
        message: MessageId,
        url: &str,
        confirmed: bool,
        window: ParentWindow,
    ) {
        let Some(entry) = self.entry(pane, message) else {
            return;
        };
        let known = ["https:", "http:", "mailto:"].iter().any(|scheme| {
            url.get(..scheme.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
        });
        if !known || url.chars().any(char::is_control) {
            tracing::warn!("a link that is neither to the web nor to an address was refused");
            return;
        }
        // One that came out of a protected part, which nobody may have signed.
        let mut framed = entry
            .protection
            .frames
            .iter()
            .filter_map(|frame| match &frame.state {
                FrameState::Text(text) => Some(text.links.iter().map(|link| link.link.clone())),
                FrameState::Asks | FrameState::Closed(_) => None,
            });
        let framed: Vec<_> = framed.by_ref().flatten().collect();
        let is_own = ChosenLink::find(&entry.links, url).filter(|chosen| chosen.is_known);
        let is_framed = is_own.is_none() && !framed.is_empty();
        let links = if is_framed { &framed } else { &entry.links };
        let Some(chosen) = ChosenLink::find(links, url) else {
            tracing::warn!("a link with an unreadable address was refused");
            return;
        };
        // What opens and what the question shows is the address the sanitiser checked, and never
        // another spelling of it.
        let url = chosen.target;
        // Somebody can have written a link into a message that nobody signed inside, so each says first where it goes.
        let asks_always = entry
            .known
            .as_ref()
            .and_then(|known| known.opened.as_ref())
            .is_some_and(|opened| opened.rules.has_full_links);
        if !confirmed && (is_framed || asks_always || !chosen.is_known || chosen.claims.is_some()) {
            self.emit(ReadingEvent::LinkQuestion {
                pane,
                message,
                url,
                claims: chosen.claims,
            });
            return;
        }
        if MailLink::is_one(&url) {
            // Writing is what my-mail does itself.
            match MailLink::parse(&url) {
                Ok(link) => self.events.emit(Event::App(AppEvent::Write {
                    link: Box::new(link),
                    activation: None,
                })),
                Err(error) => {
                    tracing::warn!(%error, "a link to an address could not be read");
                    self.emit(ReadingEvent::LinkFailed { pane, message, url });
                }
            }
            return;
        }
        let (desktop, report) = (Arc::clone(&self.desktop), self.report.clone());
        self.tasks.spawn(async move {
            match desktop.open_link(url.clone(), window).await {
                // The user was asked which browser, and thought better of it.
                Ok(()) | Err(BrowserError::Refused(1)) => {}
                Err(error) => {
                    tracing::warn!(kind = error.kind(), "a link could not be opened");
                    let _ = report.send(Report::LinkFailed(pane, message, url));
                }
            }
        });
    }

    // ----- Being seen -----

    fn tell_seen(&mut self, now: Instant) {
        let Some(after) = self.seen_after() else {
            return;
        };
        let mut seen = Vec::new();
        for showing in &mut self.showings {
            for entry in &mut showing.entries {
                let long_enough = entry.shown_at.is_some_and(|at| at + after <= now);
                if long_enough && entry.waits_to_be_seen() {
                    entry.seen = true;
                    seen.push((showing.pane, entry.read.message.id));
                }
            }
        }
        for (pane, message) in seen {
            self.emit(ReadingEvent::Seen { pane, message });
        }
    }

    // ----- Attachments -----

    /// The body of a message, shown or not.
    async fn body_of(&self, message: MessageId) -> Option<Arc<KeptBody>> {
        self.known_body(message, Known::shown).await
    }

    /// The same as the server has it, whatever was signed or encrypted in it.
    pub(super) async fn outer_body_of(&self, message: MessageId) -> Option<Arc<KeptBody>> {
        self.known_body(message, |known| &known.body).await
    }

    async fn known_body(
        &self,
        message: MessageId,
        of: fn(&Known) -> &Arc<KeptBody>,
    ) -> Option<Arc<KeptBody>> {
        let known = self
            .showings
            .iter()
            .flat_map(|showing| &showing.entries)
            .filter(|entry| entry.read.message.id == message)
            .find_map(|entry| entry.known.as_ref());
        if let Some(known) = known {
            return Some(Arc::clone(of(known)));
        }
        match self.store.body(message).await {
            Ok(body) => body.map(|(body, _)| Arc::new(body)),
            Err(error) => {
                log(&error, "a kept body could not be read");
                None
            }
        }
    }

    /// The message's account and server id, while it is there and its account is shown.
    async fn place_of(&self, message: MessageId) -> Option<(AccountId, ServerId)> {
        let found = match self.store.message(message).await {
            Ok(found) => found?,
            Err(error) => {
                log(&error, "a message could not be read");
                return None;
            }
        };
        self.accounts
            .contains_key(&found.account)
            .then_some((found.account, found.server_id))
    }

    async fn save_all(&mut self, message: MessageId, folder: PathBuf) {
        let Some(body) = self.body_of(message).await else {
            self.emit(save_all_failed(message));
            return;
        };
        // The pictures shown inside the text are not files the user sees. Which they are is known
        // by who refers to them; one that is not a picture was listed.
        let opened = self.opened_of(message);
        let inside = match self.from_files.get(message) {
            Some(mail) => from_file::inside(&mail, Arc::clone(&body), opened.as_ref()).await,
            None => load::inside(&self.store, message, Arc::clone(&body), opened.as_ref()).await,
        };
        let framed = opened.iter().flat_map(|opened| opened.frame_files());
        let framed: Vec<AttachedFile> = framed.cloned().collect();
        let files = files_of(message, &body, &inside, false).into_iter();
        for file in files.chain(framed) {
            if file.kind != FileKind::CloudLink {
                let place = Place::In(folder.clone(), file.name);
                self.start_file(file.id, Purpose::Save(place)).await;
            }
        }
    }

    async fn start_file(&mut self, file: FileId, purpose: Purpose) {
        if let Some(download) = self.downloads.get_mut(&file) {
            download.next = Some(purpose);
            return;
        }
        if let Err(problem) = self.try_start_file(&file, purpose).await {
            let state = FileState::Failed(problem);
            self.emit(ReadingEvent::File { file, state });
        }
    }

    async fn try_start_file(&mut self, file: &FileId, purpose: Purpose) -> Result<(), FileProblem> {
        let missing = || FileProblem::Fetch(Problem::not_found());
        let body = self.body_of(file.message).await.ok_or_else(missing)?;
        let unsealed = self.opened_of(file.message);
        let unsealed = unsealed.filter(|opened| opened.has(&file.attachment));
        let record = record_of(file, unsealed.as_deref(), &body).ok_or_else(missing)?;
        let from_file = self.from_files.get(file.message);
        let (account, message) = match &from_file {
            Some(mail) => (
                mail.read.message.account,
                mail.read.message.server_id.clone(),
            ),
            None => self.place_of(file.message).await.ok_or_else(missing)?,
        };
        let opens = matches!(purpose, Purpose::Open(_));
        if record.kind == AttachmentKind::Link && !opens {
            return Err(FileProblem::NothingToSave);
        }
        if opens && is_program(&record.file_name) {
            return Err(FileProblem::Program);
        }
        let client = match &from_file {
            Some(_) => None,
            None => Some(self.client(account).map_err(FileProblem::Fetch)?),
        };
        let number = self.number();
        let store = self.store.clone();
        let mut wanted = Wanted {
            kept: None,
            message,
            attachment: Some(record.server_id.clone()),
            size: record.size,
        };
        let (report, copies) = (self.report.clone(), self.copies.clone());
        let (desktop, file_id) = (Arc::clone(&self.desktop), file.clone());
        let known = self.opened.get(file).map(|(_, copy)| copy.clone());
        let web_link = body.web_link.clone();
        let is_link = record.kind == AttachmentKind::Link;
        let name = record.file_name;
        let work = self.tasks.spawn(async move {
            let progress = |received, total| {
                let _ = report.send(Report::Progress(file_id.clone(), number, received, total));
            };
            let mut copy = None;
            let is_inside = unsealed.is_some();
            let from = (unsealed, from_file);
            wanted.kept = content_here(from, &store, file_id.message, record.server_id).await;
            if is_inside && wanted.kept.is_none() {
                // No server has it as a file.
                let _ = report.send(Report::File(file_id.clone(), number, Err(missing()), None));
                return;
            }
            let done = match purpose {
                Purpose::Open(window) if is_link => match web_link {
                    Some(link) => opened(desktop.open_link(link, window).await),
                    None => Err(missing()),
                },
                Purpose::Open(window) => {
                    let had = match known {
                        Some(path) => files::open_copy(path.clone()).await.map(|f| (path, f)),
                        None => None,
                    };
                    let had = match had {
                        Some(had) => Ok(had),
                        None => match copies
                            .fetch(client.as_ref(), &wanted, &name, progress)
                            .await
                        {
                            Ok(path) => files::open_copy(path.clone())
                                .await
                                .map(|file| (path, file))
                                .ok_or_else(missing),
                            Err(problem) => Err(problem),
                        },
                    };
                    match had {
                        Ok((path, handle)) => {
                            let done = opened(desktop.open_file(&path, handle, window).await);
                            copy = Some(path);
                            done
                        }
                        Err(problem) => Err(problem),
                    }
                }
                Purpose::Save(place) => files::save(client.as_ref(), &wanted, place, progress)
                    .await
                    .map(FileState::Saved),
            };
            let _ = report.send(Report::File(file_id.clone(), number, done, copy));
        });
        self.downloads.insert(
            file.clone(),
            Download {
                number,
                account,
                work,
                next: None,
            },
        );
        Ok(())
    }

    fn cancel_file(&mut self, file: FileId) {
        if let Some(download) = self.downloads.remove(&file) {
            download.work.abort();
            let state = FileState::Cancelled;
            self.emit(ReadingEvent::File { file, state });
        }
    }

    // ----- Whole messages -----

    /// Where a message is and what asks for it.
    async fn whole(&self, message: MessageId) -> Result<(Client<M>, ServerId), Problem> {
        let found = self.place_of(message).await;
        let (account, id) = found.ok_or_else(Problem::not_found)?;
        Ok((self.client(account)?, id))
    }

    async fn save_message(&mut self, message: MessageId, to: PathBuf) {
        let from_file = self.from_files.get(message);
        let found = match &from_file {
            Some(mail) => Ok((None, mail.read.message.server_id.clone())),
            None => self
                .whole(message)
                .await
                .map(|(client, id)| (Some(client), id)),
        };
        let (client, id) = match found {
            Ok(found) => found,
            Err(problem) => {
                let result = Err(FileProblem::Fetch(problem));
                self.emit(ReadingEvent::MessageSaved { message, result });
                return;
            }
        };
        let report = self.report.clone();
        self.tasks.spawn(async move {
            let wanted = Wanted {
                message: id,
                attachment: None,
                size: 0,
                kept: from_file.map(|mail| mail.bytes().to_vec()),
            };
            let saved = files::save(client.as_ref(), &wanted, Place::At(to), |_, _| {}).await;
            let _ = report.send(Report::MessageSaved(message, saved));
        });
    }

    async fn drag_out(&mut self, request: u64, messages: Vec<MessageId>) {
        self.end_drag_out(false).await;
        let mut wanted = Vec::with_capacity(messages.len());
        let mut taken = HashSet::new();
        self.dragged_from.clear();
        for message in messages {
            match self.dragged_message(message, &mut taken).await {
                Ok((account, one)) => {
                    self.dragged_from.push(account);
                    wanted.push(one);
                }
                Err(problem) => {
                    let result = Err(FileProblem::Fetch(problem));
                    self.emit(ReadingEvent::DragOut { request, result });
                    return;
                }
            }
        }
        let (report, copies) = (self.report.clone(), self.copies.clone());
        let work = self.tasks.spawn(async move {
            let fetched = copies.fetch_messages(wanted).await;
            let _ = report.send(Report::DragOut(request, fetched));
        });
        self.dragged = Some((request, work));
    }

    /// Where a dragged message is fetched from, and its file's name: one that is not in `taken` yet.
    async fn dragged_message(
        &self,
        message: MessageId,
        taken: &mut HashSet<String>,
    ) -> Result<(AccountId, (Option<Client<M>>, Wanted, String)), Problem> {
        let found = match self.store.message(message).await {
            Ok(found) => found.ok_or_else(Problem::not_found)?,
            Err(error) => {
                log(&error, "a message could not be read");
                return Err(Problem::not_found());
            }
        };
        let client = self.client(found.account)?;
        let stem = names::message(
            found.received_at,
            found.from.as_ref().map(my_mail_model::Mailbox::label),
            found.subject_outside(),
            &TimeZone::system(),
            // The names are as in a folder that is saved; how long the path of this one is matters to nobody.
            0,
        );
        // Of one name there are no more than all of them.
        let most = u32::try_from(taken.len() + 1).unwrap_or(u32::MAX);
        let name = (1..=most)
            .map(|number| names::numbered(&stem, number, ".eml"))
            .find(|name| taken.insert(names::key(name)))
            .unwrap_or_default();
        let wanted = Wanted {
            message: found.server_id,
            attachment: None,
            size: 0,
            kept: None,
        };
        Ok((found.account, (Some(client), wanted, name)))
    }

    async fn end_drag_out(&mut self, taken: bool) {
        if let Some((_, work)) = self.dragged.take() {
            work.abort();
        }
        let files = std::mem::take(&mut self.dragging_files);
        if taken {
            self.dragged_files.extend(files);
        } else {
            let files = files.into_iter().map(|(_, copy)| copy).collect();
            self.copies.forget(files).await;
        }
    }

    async fn query_source(&mut self, request: u64, message: MessageId) {
        // Only the last one asked for is waited for.
        self.close_source();
        if let Some(mail) = self.from_files.get(message) {
            let result = Ok(source::of(mail.bytes()));
            self.emit(ReadingEvent::Source { request, result });
            return;
        }
        let (client, id) = match self.whole(message).await {
            Ok(found) => found,
            Err(problem) => {
                let result = Err(problem);
                self.emit(ReadingEvent::Source { request, result });
                return;
            }
        };
        let report = self.report.clone();
        let work = self.tasks.spawn(async move {
            let read = source::read(&client, &id).await;
            let _ = report.send(Report::Source(request, read));
        });
        self.source = Some((request, work));
    }

    /// Reads a message that is a file. One that is open already is as it was read.
    fn take_file(&mut self, path: PathBuf, activation: Option<String>) {
        if let Some(mail) = self.from_files.at(&path) {
            self.tell_from_file(&mail, activation);
            return;
        }
        let report = self.report.clone();
        self.tasks.spawn(async move {
            let from = path.clone();
            let read = tokio::task::spawn_blocking(move || FileMail::open(&from).map(Box::new));
            let read = read
                .await
                .unwrap_or_else(|_| Err(std::io::Error::other("the reading was stopped")));
            let _ = report.send(Report::Taken(path, activation, read));
        });
    }

    fn tell_from_file(&self, mail: &FileMail, activation: Option<String>) {
        self.emit(ReadingEvent::FromFile {
            message: mail.id(),
            path: mail.path.clone(),
            name: mail.name.clone(),
            activation,
        });
    }

    fn close_source(&mut self) {
        if let Some((_, work)) = self.source.take() {
            work.abort();
        }
    }

    // ----- Reports -----

    async fn reported(&mut self, report: Report) {
        match report {
            Report::Progress(file, number, received, total) => {
                let current = |download: &Download| download.number == number;
                if self.downloads.get(&file).is_some_and(current) {
                    let state = FileState::Downloading { received, total };
                    self.emit(ReadingEvent::File { file, state });
                }
            }
            Report::File(file, number, done, copy) => {
                let current = |download: &Download| download.number == number;
                if !self.downloads.get(&file).is_some_and(current) {
                    // It was stopped a moment before it was done; a copy it made has no owner.
                    self.copies.forget(copy.into_iter().collect()).await;
                    return;
                }
                let Some(download) = self.downloads.remove(&file) else {
                    return;
                };
                if let Some(copy) = copy {
                    self.opened.insert(file.clone(), (download.account, copy));
                }
                let state = done.unwrap_or_else(FileState::Failed);
                self.emit(ReadingEvent::File {
                    file: file.clone(),
                    state,
                });
                if let Some(next) = download.next {
                    self.start_file(file, next).await;
                }
            }
            Report::Answered(account, event, outcome) => {
                self.answered(account, &event, outcome).await;
            }
            Report::Removed(message, result) => match result {
                Ok(()) => {
                    if let Some(card) = self.cards.get_mut(&message) {
                        card.meeting.removed();
                    }
                    self.keep_card(message).await;
                    self.tell_card(message);
                }
                Err(problem) => {
                    self.emit(ReadingEvent::RemoveFromCalendarFailed { message, problem });
                }
            },
            Report::Mailed(message, queued) => self.mailed(message, queued).await,
            Report::ToCalendar(message, stored) => self.stored_for_calendar(message, stored).await,
            Report::LinkFailed(pane, message, url) => {
                if self.is_open(pane) {
                    self.emit(ReadingEvent::LinkFailed { pane, message, url });
                }
            }
            Report::MessageSaved(message, result) => {
                self.emit(ReadingEvent::MessageSaved { message, result });
            }
            Report::DragOut(request, result) => {
                self.dragged_out(request, result).await;
            }
            Report::Source(request, result) => {
                if self
                    .source
                    .take_if(|(asked, _)| *asked == request)
                    .is_some()
                {
                    self.emit(ReadingEvent::Source { request, result });
                }
            }
            Report::Taken(path, activation, read) => match read {
                Ok(mail) => {
                    // Asked for twice, it is read twice and there once.
                    let mail = self.from_files.at(&path).unwrap_or_else(|| {
                        let mail = Arc::from(mail);
                        self.from_files.add(Arc::clone(&mail));
                        mail
                    });
                    self.tell_from_file(&mail, activation);
                }
                Err(error) => {
                    tracing::info!(kind = %error.kind(), "a file is not shown as a message");
                    self.emit(ReadingEvent::NoMessage { path, activation });
                }
            },
            Report::Ahead(id, end) => {
                if self
                    .fetching_ahead
                    .as_ref()
                    .is_some_and(|(at, _)| *at == id)
                {
                    self.fetching_ahead = None;
                }
                // The next one would fail the same way.
                if matches!(end, End::Failed(_)) {
                    self.ahead.clear();
                }
                self.fetch_ahead();
            }
        }
    }

    /// The files of the messages that are dragged are there, or one could not be had.
    async fn dragged_out(&mut self, request: u64, result: Result<Vec<PathBuf>, FileProblem>) {
        let is_waited_for = self
            .dragged
            .take_if(|(waited_for, _)| *waited_for == request);
        if is_waited_for.is_some() {
            let files = result.iter().flatten().cloned();
            self.dragging_files = self.dragged_from.iter().copied().zip(files).collect();
            self.emit(ReadingEvent::DragOut { request, result });
        } else {
            self.copies.forget(result.unwrap_or_default()).await;
        }
    }

    // ----- Invitations -----

    /// The invitation of a message, from what is shown or what is kept.
    async fn card(&mut self, message: MessageId) -> Option<&mut Card> {
        if !self.cards.contains_key(&message) {
            let body = self.body_of(message).await?;
            let meeting = Meeting::read(body.meeting.as_deref()?)?;
            let availability = Availability::Unknown;
            self.cards.insert(
                message,
                Card {
                    meeting,
                    availability,
                    mailed: None,
                    calendar: None,
                },
            );
        }
        self.cards.get_mut(&message)
    }

    async fn keep_card(&self, message: MessageId) {
        let card = self.cards.get(&message);
        if let Some(text) = card.and_then(|card| card.meeting.write())
            && let Err(error) = self.store.keep_meeting(message, text).await
        {
            log(&error, "an invitation could not be kept");
        }
    }

    pub(super) fn tell_card(&self, message: MessageId) {
        let Some(card) = self.cards.get(&message) else {
            return;
        };
        let is_over = card.meeting.is_over(Timestamp::now());
        if let Some(mut invitation) = self.mailed_card(message, card) {
            invitation.can_propose &= !is_over;
            self.emit(ReadingEvent::Invitation {
                message,
                invitation: Box::new(invitation),
            });
            return;
        }
        let event = card.meeting.event.as_deref();
        let on_its_way = self.answering.iter().find(|answer| {
            answer.pending.message == message || Some(answer.pending.event.as_str()) == event
        });
        let progress = match on_its_way {
            Some(answer) if answer.sending || answer.pending.asked_at.is_some() => {
                AnswerProgress::Sending
            }
            Some(answer) => AnswerProgress::Waiting {
                until: answer.pending.due_at,
                delayed: answer.held_by.is_some(),
            },
            None => self
                .ended
                .get(&message)
                .cloned()
                .unwrap_or(AnswerProgress::None),
        };
        let pending = on_its_way.map(|answer| &answer.pending);
        let mut invitation = card
            .meeting
            .card(progress, pending, card.availability.clone());
        invitation.can_propose &= !is_over;
        self.emit(ReadingEvent::Invitation {
            message,
            invitation: Box::new(invitation),
        });
    }

    async fn answer(&mut self, message: MessageId, pressed: Pressed) {
        let Some((account, _)) = self.place_of(message).await else {
            return;
        };
        let Some(card) = self.card(message).await else {
            return;
        };
        if card.mailed.is_some() {
            self.answer_by_mail(message, pressed).await;
            return;
        }
        // The calendar's server tells the organiser, and no mail of ours goes.
        let Pressed {
            answer,
            propose,
            comment,
            agreed: _,
        } = pressed;
        let event = card.meeting.event.as_deref();
        let event = event.and_then(|event| event.parse::<ServerId>().ok());
        let (Some(event), true) = (event, card.meeting.can_answer()) else {
            self.tell_card(message);
            return;
        };
        // An acceptance of a time that is not the meeting's would accept nothing. What cannot be
        // proposed is not left out: the answer alone is not what the user gave.
        let refused = propose.is_some_and(|(start, end)| {
            !card.meeting.takes_proposals() || answer == InvitationAnswer::Accepted || start >= end
        });
        let before = card.meeting.answer();
        let at = |pending: &PendingAnswer| pending.account == account && pending.event == event;
        if self.answering.iter().any(|answer| {
            at(&answer.pending) && (answer.sending || answer.pending.asked_at.is_some())
        }) {
            // One is on the wire: two at a time could arrive in either order.
            self.tell_card(message);
            return;
        }
        if refused {
            let problem = Problem::no_proposals();
            self.ended.insert(message, AnswerProgress::Failed(problem));
            self.tell_card(message);
            return;
        }
        let delay = i64::try_from(self.config.answer_delay.as_millis()).unwrap_or(i64::MAX);
        let due_at =
            Timestamp::from_unix_millis(Timestamp::now().unix_millis().saturating_add(delay));
        let pending = PendingAnswer {
            account,
            event: event.clone(),
            message,
            answer,
            before,
            propose,
            comment,
            due_at,
            asked_at: None,
        };
        self.answering.retain(|answer| !at(&answer.pending));
        self.ended.remove(&message);
        match self.store.put_answer(pending.clone()).await {
            Ok(()) => self.answering.push(Answering {
                pending,
                sending: false,
                next: Instant::now() + self.config.answer_delay,
                tries: 0,
                held_by: None,
            }),
            Err(error) => {
                log(&error, "an answer to an invitation could not be kept");
                let failed = AnswerProgress::Failed(Problem::from_store(&error));
                self.ended.insert(message, failed);
            }
        }
        self.tell_card(message);
    }

    async fn undo_answer(&mut self, message: MessageId) {
        if self.undo_take(message).await {
            return;
        }
        let waiting = |answer: &Answering| {
            answer.pending.message == message
                && !answer.sending
                && answer.pending.asked_at.is_none()
        };
        if let Some(at) = self.answering.iter().position(waiting) {
            let PendingAnswer { account, event, .. } = self.answering[at].pending.clone();
            // Taken back only once the disk knows: else it would go out at the next start.
            match self.store.drop_answer(account, event).await {
                Ok(()) => {
                    self.answering.remove(at);
                }
                Err(error) => log(&error, "an answer could not be taken back"),
            }
        }
        if self.card(message).await.is_some() {
            self.tell_card(message);
        }
    }

    /// The answers that waited when my-mail stopped, or while their account was not shown.
    async fn load_answers(&mut self) {
        let kept = match self.store.pending_answers().await {
            Ok(kept) => kept,
            Err(error) => {
                log(&error, "the answers that wait could not be read");
                return;
            }
        };
        let now = Timestamp::now().unix_millis();
        for pending in kept {
            let known = self.answering.iter().any(|answer| {
                (answer.pending.account, &answer.pending.event) == (pending.account, &pending.event)
            });
            if known || !self.accounts.contains_key(&pending.account) {
                continue;
            }
            // A clock that was set back does not hold it for longer than it was to wait.
            let wait = pending.due_at.unix_millis().saturating_sub(now);
            let wait = Duration::from_millis(u64::try_from(wait).unwrap_or(0));
            let message = pending.message;
            self.answering.push(Answering {
                pending,
                sending: false,
                next: Instant::now() + wait.min(self.config.answer_delay),
                tries: 0,
                held_by: None,
            });
            // The interface hears of it now, to say it if this fails.
            self.card(message).await;
            self.tell_card(message);
        }
    }

    /// What held the answers may be over.
    fn hurry_answers(&mut self) {
        let now = Instant::now();
        for answer in &mut self.answering {
            if answer.held_by.is_some() {
                answer.next = now;
                answer.tries = 0;
            }
        }
    }

    fn send_answers(&mut self, now: Instant) {
        let mut sending = Vec::new();
        for at in 0..self.answering.len() {
            let answer = &self.answering[at];
            if answer.sending || answer.next > now {
                continue;
            }
            let pending = answer.pending.clone();
            let Ok(client) = self.calendar(pending.account) else {
                self.answering[at].next = now + LONGEST_PAUSE;
                continue;
            };
            self.answering[at].sending = true;
            sending.push(pending.message);
            let (store, report) = (self.store.clone(), self.report.clone());
            self.tasks.spawn(async move {
                let (account, event) = (pending.account, pending.event.clone());
                let outcome = answers::send(client, store, pending, BETWEEN_QUESTIONS).await;
                let _ = report.send(Report::Answered(account, event, outcome));
            });
        }
        for message in sending {
            self.tell_card(message);
        }
    }

    async fn answered(&mut self, account: AccountId, event: &ServerId, outcome: Outcome) {
        let of = |answer: &Answering| {
            answer.pending.account == account && answer.pending.event == *event
        };
        let Some(at) = self.answering.iter().position(of) else {
            return;
        };
        let (message, answer, propose) = {
            let pending = &self.answering[at].pending;
            (pending.message, pending.answer, pending.propose)
        };
        if let Outcome::Later(problem) = outcome {
            self.held(at, &problem).await;
            self.tell_card(message);
            return;
        }
        if let Err(error) = self.store.drop_answer(account, event.clone()).await {
            // At the next start it is asked for or sent again; the calendar says it is there.
            log(&error, "an answer that is over could not be forgotten");
        }
        self.answering.remove(at);
        match outcome {
            Outcome::Sent => {
                if let Some(card) = self.card(message).await {
                    card.meeting.answered(answer, propose);
                }
                self.keep_card(message).await;
                self.emit(ReadingEvent::AnswerSent { message, answer });
            }
            Outcome::Unknown => {
                self.ended.insert(message, AnswerProgress::Unknown);
            }
            Outcome::Refused(problem) => {
                self.ended.insert(message, AnswerProgress::Failed(problem));
            }
            Outcome::NoMeeting | Outcome::Later(_) => {
                let gone = AnswerProgress::Failed(Problem::not_found());
                self.ended.insert(message, gone);
                // The card says what became of the meeting.
                let shown = self.showings.iter().filter(|showing| {
                    let mut entries = showing.entries.iter();
                    entries.any(|entry| entry.read.message.id == message)
                });
                let panes: Vec<PaneId> = shown.map(|showing| showing.pane).collect();
                for pane in panes {
                    self.start_reading(pane, message, true);
                }
            }
        }
        // Also when its message is not shown any more: somebody has to be told that it failed.
        self.card(message).await;
        self.tell_card(message);
    }

    /// An answer could not go out now: it waits for the connection, or for a while.
    async fn held(&mut self, at: usize, problem: &Problem) {
        let (account, event) = {
            let pending = &self.answering[at].pending;
            (pending.account, pending.event.clone())
        };
        // Whether it was on the wire is what the store knows.
        let asked_at = match self.store.pending_answers().await {
            Ok(kept) => kept
                .iter()
                .find(|kept| kept.account == account && kept.event == event)
                .and_then(|kept| kept.asked_at),
            Err(error) => {
                log(&error, "the answers that wait could not be read");
                Some(Timestamp::now())
            }
        };
        let answer = &mut self.answering[at];
        answer.pending.asked_at = asked_at;
        answer.sending = false;
        answer.held_by = Some(problem.reason);
        let pause = self.config.retry_after * 2_u32.saturating_pow(answer.tries.min(8));
        answer.next = Instant::now() + pause.min(LONGEST_PAUSE);
        answer.tries = answer.tries.saturating_add(1);
    }

    async fn remove_from_calendar(&mut self, message: MessageId) {
        let Some((account, _)) = self.place_of(message).await else {
            return;
        };
        if self.remove_from_own_calendar(message) {
            return;
        }
        let Some(card) = self.card(message).await else {
            return;
        };
        // Only a cancelled one: taking out one's own would cancel it for everybody.
        let event = card
            .meeting
            .event
            .as_deref()
            .filter(|_| card.meeting.is_cancelled());
        let Some(event) = event.and_then(EventId::from_stored) else {
            self.tell_card(message);
            return;
        };
        let client = self.calendar(account);
        let report = self.report.clone();
        self.tasks.spawn(async move {
            let removed = match client {
                Ok(client) => take_out(&client, &event).await,
                Err(problem) => Err(problem),
            };
            let _ = report.send(Report::Removed(message, removed));
        });
    }

    async fn query_calendar(
        &mut self,
        request: u64,
        message: MessageId,
        from: Timestamp,
        until: Timestamp,
    ) {
        if let Some((calendars, but)) = self.calendars_for(message) {
            let events = self.events.clone();
            self.tasks.spawn(async move {
                let busy = calendars.beside((from, until), but).await;
                // Not known is not free.
                let busy = busy.and_then(|busy| busy.ok_or_else(Problem::not_found));
                events.emit(Event::Reading(ReadingEvent::Calendar { request, busy }));
            });
            return;
        }
        let place = self.place_of(message).await;
        let client = place
            .ok_or_else(Problem::not_found)
            .and_then(|(account, _)| self.calendar(account));
        let span = TimeSpan::new(from, until).ok_or_else(Problem::not_found);
        let card = self.card(message).await;
        let event = card.and_then(|card| card.meeting.event.clone());
        let events = self.events.clone();
        self.tasks.spawn(async move {
            let busy = match (client, span) {
                (Ok(client), Ok(span)) => meeting::calendar(&client, span, event.as_deref()).await,
                (Err(problem), _) | (_, Err(problem)) => Err(problem),
            };
            events.emit(Event::Reading(ReadingEvent::Calendar { request, busy }));
        });
    }

    // ----- The end -----

    /// Sends the answers that wait (the user gave them), and stops everything else. What is left of
    /// a download goes with it.
    async fn stop(&mut self) {
        let panes: Vec<PaneId> = self.showings.iter().map(|showing| showing.pane).collect();
        for pane in panes {
            self.close(pane);
        }
        self.stop_ahead();
        for (_, download) in self.downloads.drain() {
            download.work.abort();
        }
        for answer in &mut self.answering {
            if answer.held_by.is_none() {
                answer.next = Instant::now();
            }
        }
        self.send_answers(Instant::now());
        let last = Instant::now() + self.config.quit_patience;
        // One that goes by mail has to reach the outbox, which keeps it.
        while !self.pressing.is_empty() || self.answering.iter().any(|answer| answer.sending) {
            match tokio::time::timeout_at(last, self.reports.recv()).await {
                Ok(Some(
                    report @ (Report::Answered(..) | Report::Mailed(..) | Report::ToCalendar(..)),
                )) => self.reported(report).await,
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
        self.tasks.shutdown().await;
        // What came encrypted doesn't stay readable on the disk because it was looked at.
        let copies = self.opened.drain();
        let copies = copies.filter(|(file, _)| protection::is_inside(&file.attachment));
        let copies = copies.map(|(_, (_, copy))| copy).collect();
        self.copies.forget(copies).await;
    }
}

/// Waits for news of the keys, for ever where there are none.
async fn changed(news: &mut Option<watch::Receiver<u64>>) {
    if let Some(news) = news
        && news.changed().await.is_ok()
    {
        return;
    }
    std::future::pending::<()>().await;
}

/// What is known of a file: of one that came out of the message, or of one the server gives.
fn record_of(
    file: &FileId,
    unsealed: Option<&Opened>,
    body: &KeptBody,
) -> Option<AttachmentRecord> {
    let Some(opened) = unsealed else {
        let mut records = body.attachments.iter();
        return records
            .find(|record| record.server_id == file.attachment)
            .cloned();
    };
    opened.record(&file.attachment)
}

impl Entry {
    fn waits_to_be_seen(&self) -> bool {
        self.open && self.shown_at.is_some() && !self.seen && !self.read.message.read
    }
}

/// Takes a cancelled meeting out of the calendar, as the calendar has it now.
async fn take_out<M: Mailbox>(client: &GraphClient<M>, event: &EventId) -> Result<(), Problem> {
    let event = client.event(event).await;
    let Some(event) = event.map_err(|error| Problem::from_graph(&error))? else {
        return Ok(());
    };
    if !event.is_cancelled {
        // It takes place again: the card is of an older time.
        return Err(Problem::not_found());
    }
    let removed = client.remove_event(&event).await;
    removed.map_err(|error| Problem::from_graph(&error))
}

/// The content of an attachment that is on this computer: in what was opened of a protected message, in the file that the message is, or
/// kept ahead, so that it opens without a connection.
async fn content_here(
    (opened, from_file): (Option<Arc<Opened>>, Option<Arc<FileMail>>),
    store: &Store,
    message: MessageId,
    part: ServerId,
) -> Option<Vec<u8>> {
    if let Some(opened) = opened {
        return load::inside_file(&opened, &part).await;
    }
    if let Some(mail) = from_file {
        let read = tokio::task::spawn_blocking(move || mail.file(&part)).await;
        return read.ok().flatten();
    }
    match store.part(message, part).await {
        Ok(kept) => kept,
        Err(error) => {
            log(&error, "a kept attachment could not be read");
            None
        }
    }
}
