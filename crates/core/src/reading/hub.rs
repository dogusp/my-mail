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

use my_mail_compose::MailLink;
use my_mail_graph::{EventId, GraphClient, TimeSpan};
use my_mail_model::{AccountId, ClaimedAddress, MessageId, ServerId, Timestamp};
use my_mail_provider::Client;
use my_mail_sanitize::{ChosenLink, Link, RemoteContent};
use my_mail_store::{
    AttachmentKind, BlockedSender, ConversationPart, InvitationAnswer, KeptBody, MessageToRead,
    PendingAnswer, Store,
};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

use super::answers::{self, Outcome};
use super::files::{self, Copies, Place, Wanted, is_program};
use super::load::{self, End, Job, Known, Locks, Reader, Told, files_of};
use super::meeting::{self, Meeting};
use super::source;
use super::thread;
use super::view::{
    AnswerProgress, Availability, BodyState, FileId, FileKind, FileProblem, FileState,
    MessageSource, PaneId, Problem, ProblemReason, ReadMessage, ReadingCommand, ReadingEvent,
    ReadingTarget, Shown,
};
use super::{Desktop, Input, MAX_AHEAD, Parts, ReadingConfig, log, save_all_failed, sender};
use crate::accounts::ParentWindow;
use crate::accounts::portal::BrowserError;
use crate::accounts::tokens::Mailboxes;
use crate::app::AppEvent;
use crate::event::EventSink;
use crate::mail::Mailbox;
use crate::mail::clients::Clients;
use crate::{Event, MarkRead, Settings, StoreError};

/// How soon what is shown is read again after news: news comes in bursts.
const SOON: Duration = Duration::from_millis(100);

/// How often old copies of attachments are cleaned up.
const TIDY_EVERY: Duration = Duration::from_hours(6);

/// How old a copy of an opened attachment gets.
const COPY_AGE: Duration = Duration::from_hours(24);

/// The longest pause before an answer is tried again.
const LONGEST_PAUSE: Duration = Duration::from_mins(5);

/// The pause between two questions whether an answer arrived; it grows with each.
const BETWEEN_QUESTIONS: Duration = Duration::from_secs(2);

/// A message of the pane.
struct Entry {
    read: MessageToRead,
    open: bool,
    /// The user asked for its pictures in this showing.
    pictures_once: bool,
    /// The number of its latest reading.
    number: u64,
    reading: Option<AbortHandle>,
    /// Why its latest reading failed.
    failed: Option<Problem>,
    /// The body that is shown.
    known: Option<Known>,
    links: Vec<Link>,
    shown_at: Option<Instant>,
    /// It was told to have been seen.
    seen: bool,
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
        }
    }

    fn stop(&mut self) {
        if let Some(reading) = self.reading.take() {
            reading.abort();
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
struct Showing {
    pane: PaneId,
    /// In a window of its own.
    window: bool,
    target: ReadingTarget,
    /// The messages in view, newest first.
    entries: Vec<Entry>,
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
struct Card {
    meeting: Meeting,
    availability: Availability,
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
enum Report {
    Progress(FileId, u64, u64, u64),
    File(FileId, u64, Result<FileState, FileProblem>, Option<PathBuf>),
    Answered(AccountId, ServerId, Outcome),
    Removed(MessageId, Result<(), Problem>),
    LinkFailed(PaneId, MessageId, String),
    Ahead(MessageId, End),
    MessageSaved(MessageId, Result<PathBuf, FileProblem>),
    Source(u64, Result<MessageSource, Problem>),
}

pub(super) struct Hub<M, D> {
    config: ReadingConfig,
    store: Store,
    clients: Clients<M>,
    mailboxes: watch::Receiver<Mailboxes<M>>,
    network: watch::Receiver<Connectivity>,
    settings: watch::Receiver<Settings>,
    desktop: Arc<D>,
    waited_for: watch::Sender<bool>,
    events: EventSink,
    accounts: BTreeMap<AccountId, M>,
    /// Everything that was started.
    tasks: JoinSet<()>,
    told: mpsc::UnboundedSender<(MessageId, u64, Told)>,
    readings: mpsc::UnboundedReceiver<(MessageId, u64, Told)>,
    report: mpsc::UnboundedSender<Report>,
    reports: mpsc::UnboundedReceiver<Report>,
    locks: Locks,
    last_number: u64,
    /// The pane's and the windows', each with its own number.
    showings: Vec<Showing>,
    refresh_at: Option<Instant>,
    retry_at: Option<Instant>,
    ahead: VecDeque<MessageId>,
    fetching_ahead: Option<(MessageId, AbortHandle)>,
    copies: Copies,
    opened: HashMap<FileId, (AccountId, PathBuf)>,
    downloads: HashMap<FileId, Download>,
    /// The source that is waited for.
    source: Option<(u64, AbortHandle)>,
    cards: HashMap<MessageId, Card>,
    /// The interface wants to know whose pictures always load.
    tells_senders: bool,
    /// Who can be allowed again, by [`ClaimedAddress::key`].
    blocked: HashMap<String, BlockedSender>,
    answering: Vec<Answering>,
    /// How answers that are over ended, when that has to be shown.
    ended: HashMap<MessageId, AnswerProgress>,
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
            last_number: 0,
            showings: Vec::new(),
            refresh_at: None,
            retry_at: None,
            ahead: VecDeque::new(),
            fetching_ahead: None,
            opened: HashMap::new(),
            downloads: HashMap::new(),
            source: None,
            cards: HashMap::new(),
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
                Some((message, number, told)) = self.readings.recv() => {
                    self.told(message, number, told);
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

    fn emit(&self, event: ReadingEvent) {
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
            .chain(self.retry_at)
            .fold(self.tidy_at, Instant::min)
    }

    async fn woken(&mut self) {
        let now = Instant::now();
        if self.refresh_at.is_some_and(|at| at <= now) {
            self.refresh_at = None;
            self.refresh().await;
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
            ReadingCommand::BlockPictures { account, sender } => {
                let blocked = self.store.block_pictures(account, sender.clone());
                if let Err(error) = blocked.await {
                    log(&error, "whose pictures load could not be kept");
                }
                self.pictures_changed(&sender).await;
            }
            ReadingCommand::QueryAllowedSenders => {
                self.tells_senders = true;
                self.tell_senders().await;
            }
            ReadingCommand::BlockSender { address } => {
                match self.store.block_everywhere(address.clone()).await {
                    Ok(blocked) => {
                        self.blocked.insert(address.key(), blocked);
                    }
                    Err(error) => log(&error, "whose pictures load could not be kept"),
                }
                self.pictures_changed(&address).await;
            }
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
            ReadingCommand::QuerySource { request, message } => {
                self.query_source(request, message).await;
            }
            ReadingCommand::CloseSource => self.close_source(),
            ReadingCommand::CancelAttachment { file } => self.cancel_file(file),
            ReadingCommand::AnswerInvitation {
                message,
                answer,
                propose,
                comment,
            } => self.answer(message, answer, propose, comment).await,
            ReadingCommand::UndoAnswer { message } => self.undo_answer(message).await,
            ReadingCommand::RemoveFromCalendar { message } => {
                self.remove_from_calendar(message).await;
            }
            ReadingCommand::QueryCalendar {
                request,
                message,
                from,
                until,
            } => self.query_calendar(request, message, from, until).await,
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
        }
    }

    /// Drops what is known of a message's invitation, unless it is still in view.
    fn forget(&mut self, message: MessageId) {
        if !self.shows(message) {
            self.cards.remove(&message);
            self.ended.remove(&message);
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
        // What is fetched ahead makes way, but for the message that is opened now.
        let opened = |id: MessageId| reads.iter().any(|read| read.message.id == id);
        if self
            .fetching_ahead
            .as_ref()
            .is_some_and(|(id, _)| !opened(*id))
        {
            self.stop_ahead();
        }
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
        };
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
                    hub: Some(self.told.clone()),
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
            Told::Body(body) => {
                match &body {
                    BodyState::Html(html) => entry.links.clone_from(&html.message.report().links),
                    BodyState::Text(text) => {
                        entry.links = text.links.iter().map(|link| link.link.clone()).collect();
                    }
                    _ => {}
                }
                if matches!(body, BodyState::Html(_) | BodyState::Text(_))
                    && entry.open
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
                    },
                );
                self.tell_card(message);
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

    /// What a failure means beyond the message it is about.
    fn failed(&mut self, problem: &Problem) {
        if problem.reason == ProblemReason::Offline && self.retry_at.is_none() {
            self.retry_at = Some(Instant::now() + self.config.retry_after);
        }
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
                    hub: None,
                    number: 0,
                    // Nobody is waiting for the page.
                    pictures_patience: Duration::ZERO,
                };
                let job = Job {
                    message: read,
                    known: None,
                    remote: RemoteContent::Block,
                };
                Some(reader.read(job).await)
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
        let Some(chosen) = ChosenLink::find(&entry.links, url) else {
            tracing::warn!("a link with an unreadable address was refused");
            return;
        };
        // What opens and what the question shows is the address the sanitiser checked, and never
        // another spelling of it.
        let url = chosen.target;
        if !confirmed && (!chosen.is_known || chosen.claims.is_some()) {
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
        let known = self
            .showings
            .iter()
            .flat_map(|showing| &showing.entries)
            .filter(|entry| entry.read.message.id == message)
            .find_map(|entry| entry.known.as_ref());
        if let Some(known) = known {
            return Some(Arc::clone(&known.body));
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
        let inside = load::inside(&self.store, message, Arc::clone(&body)).await;
        for file in files_of(message, &body, &inside) {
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
        let record = body
            .attachments
            .iter()
            .find(|record| record.server_id == file.attachment)
            .cloned()
            .ok_or_else(missing)?;
        let (account, message) = self.place_of(file.message).await.ok_or_else(missing)?;
        let opens = matches!(purpose, Purpose::Open(_));
        if record.kind == AttachmentKind::Link && !opens {
            return Err(FileProblem::NothingToSave);
        }
        if opens && is_program(&record.file_name) {
            return Err(FileProblem::Program);
        }
        let client = self.client(account).map_err(FileProblem::Fetch)?;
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
            // Kept ahead, it opens without a connection.
            match store.part(file_id.message, record.server_id).await {
                Ok(kept) => wanted.kept = kept,
                Err(error) => log(&error, "a kept attachment could not be read"),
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
                        None => match copies.fetch(&client, &wanted, &name, progress).await {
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
                Purpose::Save(place) => files::save(&client, &wanted, place, progress)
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
        let (client, id) = match self.whole(message).await {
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
                kept: None,
            };
            let saved = files::save(&client, &wanted, Place::At(to), |_, _| {}).await;
            let _ = report.send(Report::MessageSaved(message, saved));
        });
    }

    async fn query_source(&mut self, request: u64, message: MessageId) {
        // Only the last one asked for is waited for.
        self.close_source();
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
            Report::LinkFailed(pane, message, url) => {
                if self.is_open(pane) {
                    self.emit(ReadingEvent::LinkFailed { pane, message, url });
                }
            }
            Report::MessageSaved(message, result) => {
                self.emit(ReadingEvent::MessageSaved { message, result });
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

    fn tell_card(&self, message: MessageId) {
        let Some(card) = self.cards.get(&message) else {
            return;
        };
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
        let invitation = card
            .meeting
            .card(progress, pending, card.availability.clone());
        self.emit(ReadingEvent::Invitation {
            message,
            invitation: Box::new(invitation),
        });
    }

    async fn answer(
        &mut self,
        message: MessageId,
        answer: InvitationAnswer,
        propose: Option<(Timestamp, Timestamp)>,
        comment: String,
    ) {
        let Some((account, _)) = self.place_of(message).await else {
            return;
        };
        let Some(card) = self.card(message).await else {
            return;
        };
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
        while self.answering.iter().any(|answer| answer.sending) {
            match tokio::time::timeout_at(last, self.reports.recv()).await {
                Ok(Some(report @ Report::Answered(..))) => self.reported(report).await,
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break,
            }
        }
        self.tasks.shutdown().await;
    }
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

fn opened(result: Result<(), BrowserError>) -> Result<FileState, FileProblem> {
    match result {
        Ok(()) => Ok(FileState::Opened),
        // The user closed the question which application to use.
        Err(BrowserError::Refused(1)) => Ok(FileState::Cancelled),
        Err(error) => {
            tracing::warn!(kind = error.kind(), "an attachment could not be opened");
            Err(FileProblem::NoApplication)
        }
    }
}
