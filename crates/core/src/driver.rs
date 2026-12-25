//! The core's command loop: one task that takes commands in order. Each command changes the
//! core's state at once, in order, and its slow part (I/O, later) runs as its own task, so a long
//! download never holds up the next command (ARCHITECTURE §5).

use std::future::Future;
use std::pin::Pin;

use my_mail_model::AccountId;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{JoinError, JoinSet};

use crate::accounts::manager::Input;
use crate::accounts::{AccountSummary, Bus};
use crate::agenda;
use crate::app;
use crate::calendar;
use crate::chooser;
use crate::command::Message;
use crate::contacts;
use crate::event::EventSink;
use crate::export;
use crate::import;
use crate::keys;
use crate::mail;
use crate::notify;
use crate::reading;
use crate::replies;
use crate::rules;
use crate::search;
use crate::settings::Keeper;
use crate::status::StatusCell;
use crate::storage;
use crate::writing;
use crate::{Command, Event, Phase};

/// The slow part of a command: it runs concurrently with the loop and with other work.
pub(crate) type Work = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// What the command loop does with each step of the core's life. The real implementation is
/// [`MailCore`]; tests use others to exercise slow and failing work.
pub(crate) trait Handler: Send + 'static {
    /// The loop has started; the core is ready for commands.
    fn started(&mut self, events: &EventSink);

    /// What runs beside the loop for the core's whole life (the account manager), started right
    /// after [`Handler::started`].
    fn background(&mut self) -> Option<Work> {
        None
    }

    /// Handles one command: changes the state and answers what it can at once, and returns the
    /// slow part, if any, to run on its own.
    fn handle(&mut self, command: Command, events: &EventSink) -> Option<Work>;

    /// Every accepted command was handled; the core is shutting down. The returned work (ending
    /// what runs in the background) is waited for with the commands' work.
    fn shutdown(&mut self) -> Option<Work> {
        None
    }

    /// Every accepted command was handled and its work finished; the core is about to stop.
    fn stopping(&mut self, events: &EventSink);
}

/// The accounts' side of the core, when it manages accounts.
pub(crate) struct AccountsLink {
    /// Where account commands go.
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The accounts at start, announced after the first status.
    pub(crate) initial: Vec<AccountSummary>,
    /// The account manager, until it is started.
    pub(crate) run: Option<Work>,
    /// Where mail commands go, when mail is read.
    pub(crate) mail: Option<mpsc::UnboundedSender<mail::Input>>,
    /// Where reading commands go, when mail is read.
    pub(crate) reading: Option<mpsc::UnboundedSender<reading::Input>>,
    /// Where writing commands go, when mail is read.
    pub(crate) writing: Option<mpsc::UnboundedSender<writing::Input>>,
    /// Where the agenda's and the notifications' commands go, when mail is read.
    pub(crate) daily: Option<Daily>,
    /// Where search commands go, when mail is read.
    pub(crate) search: Option<mpsc::UnboundedSender<search::Input>>,
    /// Where commands about keys go, when mail is read.
    pub(crate) keys: Option<mpsc::UnboundedSender<keys::Input>>,
}

/// The hubs of the agenda, of the calendar, of the contacts, of the notifications, of what is kept here, of automatic replies, of rules,
/// of what comes in from files and of what is saved as files.
#[derive(Debug, Clone)]
pub(crate) struct Daily {
    pub(crate) agenda: mpsc::UnboundedSender<agenda::Input>,
    pub(crate) calendar: mpsc::UnboundedSender<calendar::Input>,
    pub(crate) contacts: mpsc::UnboundedSender<contacts::Input>,
    pub(crate) notify: mpsc::UnboundedSender<notify::Input>,
    pub(crate) storage: mpsc::UnboundedSender<storage::Input>,
    pub(crate) replies: mpsc::UnboundedSender<replies::Input>,
    pub(crate) rules: mpsc::UnboundedSender<rules::Input>,
    pub(crate) import: mpsc::UnboundedSender<import::Input>,
    pub(crate) export: mpsc::UnboundedSender<export::Input>,
}

impl Daily {
    fn agenda(&self, command: agenda::AgendaCommand) {
        if let agenda::AgendaCommand::Show { shown } = &command {
            // Mail that comes into the list under it is not seen.
            let _ = self.notify.send(notify::Input::AgendaShown(*shown));
        }
        if self.agenda.send(agenda::Input::Command(command)).is_err() {
            tracing::error!("the agenda has stopped; the command is dropped");
        }
    }

    fn notify(&self, command: notify::NotifyCommand) {
        if self.notify.send(notify::Input::Command(command)).is_err() {
            tracing::error!("the notifications have stopped; the command is dropped");
        }
    }

    /// Stops all; one that is gone has stopped.
    async fn stop(self) {
        let (reply, agenda) = oneshot::channel();
        let _ = self.agenda.send(agenda::Input::Shutdown(reply));
        let (reply, calendar) = oneshot::channel();
        let _ = self.calendar.send(calendar::Input::Shutdown(reply));
        let (reply, contacts) = oneshot::channel();
        let _ = self.contacts.send(contacts::Input::Shutdown(reply));
        let (reply, notify) = oneshot::channel();
        let _ = self.notify.send(notify::Input::Shutdown(reply));
        let (reply, storage) = oneshot::channel();
        let _ = self.storage.send(storage::Input::Shutdown(reply));
        let (reply, replies) = oneshot::channel();
        let _ = self.replies.send(replies::Input::Shutdown(reply));
        let (reply, rules) = oneshot::channel();
        let _ = self.rules.send(rules::Input::Shutdown(reply));
        let (reply, import) = oneshot::channel();
        let _ = self.import.send(import::Input::Shutdown(reply));
        let (reply, export) = oneshot::channel();
        let _ = self.export.send(export::Input::Shutdown(reply));
        let _ = tokio::join!(
            agenda, calendar, contacts, notify, storage, replies, rules, import, export
        );
    }
}

/// The core's real behaviour.
#[derive(Default)]
pub(crate) struct MailCore {
    status: StatusCell,
    accounts: Option<AccountsLink>,
    settings: Keeper,
    /// Where commands about the application go, and its hub until it is started.
    app: Option<(mpsc::UnboundedSender<app::Input>, Option<Work>)>,
    /// Where the file chooser is asked for.
    portal: Bus,
    /// True once the core stops: nobody waits for a file chooser then.
    stopping: watch::Sender<bool>,
}

impl std::fmt::Debug for MailCore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailCore")
            .field("status", &self.status.get())
            .field("settings", &self.settings)
            .field("accounts", &self.accounts.is_some())
            .finish_non_exhaustive()
    }
}

impl MailCore {
    /// A core that manages accounts through the manager behind `accounts`.
    pub(crate) fn with_accounts(status: StatusCell, accounts: AccountsLink) -> Self {
        status.init_accounts(accounts.initial.len());
        status.set_kinds(&accounts.initial);
        Self {
            status,
            accounts: Some(accounts),
            settings: Keeper::default(),
            app: None,
            portal: Bus::default(),
            stopping: watch::Sender::default(),
        }
    }

    /// A core without accounts that shares its status.
    pub(crate) fn with_status(status: StatusCell) -> Self {
        Self {
            status,
            ..Self::default()
        }
    }

    /// The same, with the portals on this bus.
    pub(crate) fn with_portal(mut self, portal: Bus) -> Self {
        self.portal = portal;
        self
    }

    fn import(&self, command: import::ImportCommand, events: &EventSink) {
        let hub = self.daily().map(|daily| &daily.import);
        route(hub, command, import::Input::Command, |command| {
            import::answer_without_mail(command, events);
        });
    }

    fn export(&self, command: export::ExportCommand, events: &EventSink) {
        let hub = self.daily().map(|daily| &daily.export);
        route(hub, command, export::Input::Command, |command| {
            export::answer_without_mail(command, events);
        });
    }

    fn daily(&self) -> Option<&Daily> {
        self.accounts.as_ref()?.daily.as_ref()
    }

    fn writing(&self) -> Option<&mpsc::UnboundedSender<writing::Input>> {
        self.accounts.as_ref()?.writing.as_ref()
    }

    /// Asks the writing hub first, which knows the mails that are open, and gives the manager what it
    /// says. The manager does not wait for it meanwhile, and asks the store itself if the hub is gone.
    fn describe_removal(&self, account: AccountId) -> Option<Work> {
        let accounts = self.accounts.as_ref()?.inputs.clone();
        let (reply, answer) = oneshot::channel();
        let _ = self
            .writing()?
            .send(writing::Input::NotOnServer { account, reply });
        Some(Box::pin(async move {
            let input = match answer.await {
                Ok(result) => Input::NotOnServer { account, result },
                Err(_) => Input::Command(Command::DescribeRemoval { account }),
            };
            if accounts.send(input).is_err() {
                tracing::error!("the account manager has stopped; the question is dropped");
            }
        }))
    }

    /// The same, with the application's hub.
    pub(crate) fn with_app(mut self, inputs: mpsc::UnboundedSender<app::Input>, hub: Work) -> Self {
        self.app = Some((inputs, Some(hub)));
        self
    }

    /// The same, with these settings.
    pub(crate) fn with_settings(mut self, settings: Keeper) -> Self {
        self.settings = settings;
        self
    }

    /// Opens the desktop's file chooser.
    fn choose_file(
        &self,
        request: u64,
        choice: crate::FileChoice,
        window: crate::ParentWindow,
        events: &EventSink,
    ) -> Work {
        let (bus, events) = (self.portal.clone(), events.clone());
        let mut stopping = self.stopping.subscribe();
        Box::pin(async move {
            tokio::select! {
                chosen = chooser::choose(&bus, &choice, &window) => {
                    events.emit(Event::FileChosen { request, chosen });
                }
                // An open chooser does not keep the application from quitting.
                _ = stopping.wait_for(|stopping| *stopping) => {}
            }
        })
    }

    /// The commands of what goes on beside the reading and writing of mail. Every other one is none of these.
    fn handle_daily(&self, command: Command, events: &EventSink) {
        match command {
            Command::Storage(command) => {
                let hub = self.daily().map(|daily| &daily.storage);
                route(hub, command, storage::Input::Command, |command| {
                    storage::answer_without_mail(*command, events);
                });
            }
            Command::Replies(command) => {
                let hub = self.daily().map(|daily| &daily.replies);
                route(hub, command, replies::Input::Command, |command| {
                    replies::answer_without_mail(command, events);
                });
            }
            Command::Rules(command) => {
                let hub = self.daily().map(|daily| &daily.rules);
                route(hub, command, rules::Input::Command, |command| {
                    rules::answer_without_mail(command, events);
                });
            }
            Command::Import(command) => self.import(command, events),
            Command::Export(command) => self.export(command, events),
            // Without mail there is nothing to be told of.
            Command::Notify(command) => {
                if let Some(daily) = self.daily() {
                    daily.notify(command);
                }
            }
            _ => {}
        }
    }
}

/// Gives `command` to its hub, as `input` wraps it; without one, `alone` answers it.
fn route<C, I>(
    hub: Option<&mpsc::UnboundedSender<I>>,
    command: C,
    input: fn(C) -> I,
    alone: impl FnOnce(&C),
) {
    match hub {
        Some(hub) => {
            if hub.send(input(command)).is_err() {
                let hub = std::any::type_name::<I>();
                tracing::error!(hub, "a hub has stopped; the command is dropped");
            }
        }
        None => alone(&command),
    }
}

impl Handler for MailCore {
    fn started(&mut self, events: &EventSink) {
        self.status.set_phase(Phase::Ready, events);
        if let Some(accounts) = &mut self.accounts {
            events.emit(Event::Accounts(std::mem::take(&mut accounts.initial)));
        }
    }

    fn background(&mut self) -> Option<Work> {
        let accounts = self.accounts.as_mut();
        let accounts = accounts.and_then(|accounts| accounts.run.take());
        let app = self.app.as_mut().and_then(|(_, hub)| hub.take());
        match (accounts, app) {
            (Some(accounts), Some(app)) => Some(Box::pin(async move {
                // A task of its own: should it ever fail, the mail goes on.
                let app = tokio::spawn(app);
                accounts.await;
                let _ = app.await;
            })),
            (one, other) => one.or(other),
        }
    }

    fn handle(&mut self, command: Command, events: &EventSink) -> Option<Work> {
        match command {
            Command::QueryStatus => events.emit(Event::Status(self.status.get())),
            Command::QueryAccounts if self.accounts.is_none() => {
                events.emit(Event::Accounts(Vec::new()));
            }
            Command::QuerySettings => events.emit(Event::Settings(self.settings.current())),
            Command::ChangeSetting(change) => {
                if let Some(settings) = self.settings.change(change) {
                    events.emit(Event::Settings(settings));
                }
            }
            Command::ChooseFile {
                request,
                choice,
                window,
            } => {
                return Some(self.choose_file(request, choice, window, events));
            }
            Command::Mail(command) => {
                let hub = self.accounts.as_ref().and_then(|link| link.mail.as_ref());
                route(hub, command, mail::Input::Command, |command| {
                    mail::answer_without_mail(command, events);
                });
            }
            Command::Reading(command) => {
                let hub = self.accounts.as_ref();
                let hub = hub.and_then(|link| link.reading.as_ref());
                route(hub, command, reading::Input::Command, |command| {
                    reading::answer_without_mail(command, events);
                });
            }
            Command::Writing(command) => {
                let hub = self.accounts.as_ref();
                let hub = hub.and_then(|link| link.writing.as_ref());
                route(hub, command, writing::Input::Command, |command| {
                    writing::answer_without_mail(command, events);
                });
            }
            Command::Agenda(command) => match self.daily() {
                Some(daily) => daily.agenda(command),
                None => agenda::answer_without_mail(&command, events),
            },
            Command::Calendar(command) => {
                let hub = self.daily().map(|daily| &daily.calendar);
                route(hub, command, calendar::Input::Command, |command| {
                    calendar::answer_without_mail(command, events);
                });
            }
            Command::Contacts(command) => {
                let hub = self.daily().map(|daily| &daily.contacts);
                route(hub, command, contacts::Input::Command, |command| {
                    contacts::answer_without_mail(command, events);
                });
            }
            Command::App(command) => {
                let hub = self.app.as_ref().map(|(hub, _)| hub);
                route(hub, command, app::Input::Command, |_| {
                    tracing::debug!("the core has no application here; the command is ignored");
                });
            }
            Command::Search(command) => {
                let hub = self.accounts.as_ref().and_then(|link| link.search.as_ref());
                route(hub, command, search::Input::Command, |command| {
                    search::answer_without_mail(command, events);
                });
            }
            Command::Keys(task, command) => {
                let hub = self.accounts.as_ref().and_then(|link| link.keys.as_ref());
                let alone = |(_, command): &(_, _)| keys::answer_without_mail(command, events);
                let input = |(task, command)| keys::Input::Command(task, command);
                route(hub, (task, command), input, alone);
            }
            Command::DescribeRemoval { account } if self.writing().is_some() => {
                return self.describe_removal(account);
            }
            command @ (Command::Storage(_)
            | Command::Replies(_)
            | Command::Rules(_)
            | Command::Import(_)
            | Command::Export(_)
            | Command::Notify(_)) => self.handle_daily(command, events),
            command => {
                let hub = self.accounts.as_ref().map(|link| &link.inputs);
                route(hub, command, Input::Command, |_| {
                    tracing::debug!("the core manages no accounts here; the command is ignored");
                });
            }
        }
        None
    }

    fn shutdown(&mut self) -> Option<Work> {
        self.stopping.send_replace(true);
        let app = self.app.take().map(|(hub, _)| hub);
        if let Some(hub) = &app {
            let _ = hub.send(app::Input::Closing);
        }
        let app = async move {
            if let Some(hub) = app {
                let (reply, done) = oneshot::channel();
                if hub.send(app::Input::Shutdown(reply)).is_ok() {
                    let _ = done.await;
                }
            }
        };
        let settings = self.settings.stop();
        let settings = async move {
            if let Some(settings) = settings {
                settings.await;
            }
        };
        let Some(accounts) = &self.accounts else {
            return Some(Box::pin(async move {
                tokio::join!(settings, app);
            }));
        };
        let (mail, inputs) = (accounts.mail.clone(), accounts.inputs.clone());
        let (reading, daily) = (accounts.reading.clone(), accounts.daily.clone());
        let search = accounts.search.clone();
        let keys = accounts.keys.clone();
        let writing = accounts.writing.clone();
        let accounts = async move {
            // What the user wrote is told first and has the time of the others too: it is kept at once, and
            // what is on its way out gets a moment more.
            let written = writing.and_then(|writing| {
                let (reply, done) = oneshot::channel();
                writing
                    .send(writing::Input::Shutdown(reply))
                    .is_ok()
                    .then_some(done)
            });
            // The agenda and the notifications, what is read and answered, then the sync engines, then the manager, which closes the
            // database they all use.
            if let Some(daily) = daily {
                daily.stop().await;
            }
            // Nothing is searched or indexed any more.
            if let Some(search) = search {
                let (reply, done) = oneshot::channel();
                if search.send(search::Input::Shutdown(reply)).is_ok() {
                    let _ = done.await;
                }
            }
            if let Some(reading) = reading {
                let (reply, done) = oneshot::channel();
                if reading.send(reading::Input::Shutdown(reply)).is_ok() {
                    let _ = done.await;
                }
            }
            if let Some(written) = written {
                let _ = written.await;
            }
            // After everybody who may need a key.
            if let Some(keys) = keys {
                let (reply, done) = oneshot::channel();
                if keys.send(keys::Input::Shutdown(reply)).is_ok() {
                    let _ = done.await;
                }
            }
            // The sync engines first: the manager closes the database they write to. An error
            // anywhere here means that part is gone already; either way it has stopped.
            if let Some(mail) = mail {
                let (reply, done) = oneshot::channel();
                if mail.send(mail::Input::Shutdown(reply)).is_ok() {
                    let _ = done.await;
                }
            }
            let (reply, done) = oneshot::channel();
            if inputs.send(Input::Shutdown(reply)).is_ok() {
                let _ = done.await;
            }
        };
        Some(Box::pin(async move {
            // Side by side: neither waits for the other's disk. The note of a clean end comes last: the
            // next start waits for it before it opens the database.
            tokio::join!(settings, accounts);
            app.await;
        }))
    }

    fn stopping(&mut self, events: &EventSink) {
        self.status.set_phase(Phase::Stopping, events);
    }
}

/// The loop's channels and running work. Fields drop in this order, also when the loop panics:
/// first the command channel (so `send` fails with `Stopped`), then the work (aborted), and the
/// event sink last. Whoever sees the event stream end can rely on the commands being refused.
struct Channels {
    commands: mpsc::UnboundedReceiver<Message>,
    work: JoinSet<()>,
    events: EventSink,
}

impl Channels {
    fn handle<H: Handler>(&mut self, handler: &mut H, command: Command) {
        if let Some(work) = handler.handle(command, &self.events) {
            self.work.spawn(work);
        }
    }
}

/// A piece of work that panicked is contained: the core and the other work go on.
fn finished(result: Result<(), JoinError>) {
    if let Err(error) = result
        && error.is_panic()
    {
        tracing::error!("a command's work failed; the core goes on");
    }
}

/// Tells the handler it has started, then runs the command loop ([`run_started`]).
#[cfg(test)]
pub(crate) async fn run<H: Handler>(
    mut handler: H,
    commands: mpsc::UnboundedReceiver<Message>,
    events: EventSink,
) {
    handler.started(&events);
    run_started(handler, commands, events).await;
}

/// Runs the command loop of a handler that has been told it started, until a shutdown is
/// requested; then handles every command that was accepted before the channel closed and waits
/// for all of their work.
pub(crate) async fn run_started<H: Handler>(
    mut handler: H,
    commands: mpsc::UnboundedReceiver<Message>,
    events: EventSink,
) {
    let mut channels = Channels {
        commands,
        work: JoinSet::new(),
        events,
    };

    loop {
        tokio::select! {
            // Commands first: finished work can wait a moment.
            biased;
            message = channels.commands.recv() => match message {
                Some(Message::Command(command)) => channels.handle(&mut handler, command),
                Some(Message::Shutdown) | None => break,
            },
            Some(result) = channels.work.join_next(), if !channels.work.is_empty() => {
                finished(result);
            }
        }
    }

    // From here on `send` fails with `Stopped`; whatever was accepted before is still handled.
    channels.commands.close();
    while let Ok(message) = channels.commands.try_recv() {
        if let Message::Command(command) = message {
            channels.handle(&mut handler, command);
        }
    }
    if let Some(work) = handler.shutdown() {
        channels.work.spawn(work);
    }
    while let Some(result) = channels.work.join_next().await {
        finished(result);
    }

    handler.stopping(&channels.events);
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use my_mail_store::NotOnServer;

    use super::*;
    use crate::command::CommandSender;
    use crate::{
        ConversationAnswer, ConversationKey, CoreError, Events, FolderId, ListClosed, ListId,
        ListScope, ListView, MailCommand, MailEvent, PaneRow, Status, WindowAnswer, WindowProblem,
        WindowStart,
    };

    /// What a handler was asked to do, in order.
    #[derive(Clone, Default)]
    struct Journal(Arc<Mutex<Vec<&'static str>>>);

    impl Journal {
        fn push(&self, entry: &'static str) {
            self.0.lock().unwrap().push(entry);
        }

        fn entries(&self) -> Vec<&'static str> {
            self.0.lock().unwrap().clone()
        }
    }

    struct Recording(Journal);

    impl Handler for Recording {
        fn started(&mut self, _events: &EventSink) {
            self.0.push("started");
        }

        fn handle(&mut self, command: Command, _events: &EventSink) -> Option<Work> {
            match command {
                Command::QueryStatus => self.0.push("query"),
                _ => self.0.push("other"),
            }
            None
        }

        fn stopping(&mut self, _events: &EventSink) {
            self.0.push("stopping");
        }
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    /// Runs the loop over `messages` (already queued) with a recording handler and returns the
    /// journal and, unless `close` is set, a sender that outlived the loop. With `close`, every
    /// sender is dropped before the loop starts.
    fn run_recording(
        messages: Vec<Message>,
        close: bool,
    ) -> (Vec<&'static str>, Option<CommandSender>) {
        let (tx, rx) = mpsc::unbounded_channel();
        for message in messages {
            tx.send(message).unwrap();
        }
        let kept = (!close).then(|| CommandSender::new(tx.clone()));
        drop(tx);
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let journal = Journal::default();
        block_on(run(
            Recording(journal.clone()),
            rx,
            EventSink::new(event_tx),
        ));
        (journal.entries(), kept)
    }

    fn query() -> Message {
        Message::Command(Command::QueryStatus)
    }

    /// The hub that knows what is open is asked first; one that is gone keeps nobody waiting.
    #[test]
    fn the_question_before_a_removal_goes_through_the_writing_hub() {
        block_on(async {
            let (events, _heard) = mpsc::unbounded_channel();
            let events = EventSink::new(events);
            let (inputs, mut manager) = mpsc::unbounded_channel();
            let (writing, mut hub) = mpsc::unbounded_channel();
            let mut core = MailCore {
                accounts: Some(AccountsLink {
                    inputs,
                    initial: Vec::new(),
                    run: None,
                    mail: None,
                    reading: None,
                    writing: Some(writing),
                    daily: None,
                    search: None,
                    keys: None,
                }),
                ..MailCore::default()
            };
            let account = AccountId::random();
            let question = || Command::DescribeRemoval { account };
            let work = core.handle(question(), &events).expect("it waits");
            let work = tokio::spawn(work);
            let Some(writing::Input::NotOnServer { reply, .. }) = hub.recv().await else {
                panic!("the hub was not asked");
            };
            assert!(manager.try_recv().is_err(), "nobody answers for it");
            let lacks = NotOnServer {
                changes: 3,
                ..NotOnServer::default()
            };
            reply.send(Ok(lacks.clone())).unwrap();
            work.await.unwrap();
            assert!(matches!(
                manager.recv().await,
                Some(Input::NotOnServer { result: Ok(there), .. }) if there == lacks
            ));

            drop(hub);
            core.handle(question(), &events).expect("it goes on").await;
            assert!(matches!(
                manager.recv().await,
                Some(Input::Command(Command::DescribeRemoval { .. }))
            ));
            core.accounts.as_mut().unwrap().writing = None;
            assert!(core.handle(question(), &events).is_none());
            assert!(manager.recv().await.is_some(), "without mail, at once");
        });
    }

    #[test]
    fn the_loop_starts_handles_in_order_and_stops_at_the_shutdown() {
        let (journal, _) = run_recording(vec![query(), query(), query(), Message::Shutdown], false);
        assert_eq!(journal, ["started", "query", "query", "query", "stopping"]);
    }

    #[test]
    fn commands_queued_behind_the_shutdown_are_still_handled() {
        // A second shutdown request in the queue is skipped, not mistaken for a command.
        let (journal, _) = run_recording(
            vec![
                query(),
                Message::Shutdown,
                query(),
                Message::Shutdown,
                query(),
            ],
            false,
        );
        assert_eq!(journal, ["started", "query", "query", "query", "stopping"]);
    }

    #[test]
    fn the_loop_ends_when_every_sender_is_gone() {
        let (journal, _) = run_recording(vec![query()], true);
        assert_eq!(journal, ["started", "query", "stopping"]);
    }

    #[test]
    fn a_shutdown_with_nothing_queued_still_starts_and_stops() {
        let (journal, _) = run_recording(vec![Message::Shutdown], false);
        assert_eq!(journal, ["started", "stopping"]);
    }

    #[test]
    fn after_the_loop_the_channel_refuses_commands() {
        let (_, sender) = run_recording(vec![Message::Shutdown], false);
        let sender = sender.expect("a sender was kept");
        assert!(!sender.is_open());
        assert!(matches!(
            sender.send(Command::QueryStatus),
            Err(CoreError::Stopped)
        ));
        assert!(!sender.request_shutdown());
    }

    #[test]
    fn the_real_handler_reports_ready_answers_and_stopping() {
        let (tx, rx) = mpsc::unbounded_channel();
        tx.send(query()).unwrap();
        tx.send(Message::Shutdown).unwrap();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        block_on(run(MailCore::default(), rx, EventSink::new(event_tx)));

        let mut events = Events::new(event_rx);
        let status = |phase| Event::Status(Status { phase, accounts: 0 });
        assert_eq!(events.try_recv(), Some(status(Phase::Ready)));
        assert_eq!(events.try_recv(), Some(status(Phase::Ready)));
        assert_eq!(events.try_recv(), Some(status(Phase::Stopping)));
        assert_eq!(events.try_recv(), None);
        assert!(events.is_finished(), "the loop dropped its event sender");
    }

    #[test]
    fn the_real_handler_carries_on_when_nobody_listens() {
        let (tx, rx) = mpsc::unbounded_channel();
        tx.send(query()).unwrap();
        tx.send(Message::Shutdown).unwrap();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        drop(event_rx);
        // Every emit fails; the loop still runs to its end.
        block_on(run(MailCore::default(), rx, EventSink::new(event_tx)));
    }

    #[test]
    fn mail_core_starts_with_no_accounts() {
        let core = MailCore::default();
        assert_eq!(core.status.get(), Status::default());
        assert!(format!("{core:?}").contains("accounts: false"));
    }

    #[test]
    fn without_accounts_the_list_is_empty_and_account_commands_are_ignored() {
        let (tx, rx) = mpsc::unbounded_channel();
        tx.send(Message::Command(Command::QueryAccounts)).unwrap();
        tx.send(Message::Command(Command::CancelSignIn {
            attempt: crate::SignInAttempt::default(),
        }))
        .unwrap();
        tx.send(Message::Shutdown).unwrap();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        block_on(run(MailCore::default(), rx, EventSink::new(event_tx)));
        let mut events = Events::new(event_rx);
        let status = |phase| Event::Status(Status { phase, accounts: 0 });
        assert_eq!(events.try_recv(), Some(status(Phase::Ready)));
        assert_eq!(events.try_recv(), Some(Event::Accounts(Vec::new())));
        assert_eq!(events.try_recv(), Some(status(Phase::Stopping)));
        assert_eq!(events.try_recv(), None);
    }

    #[test]
    fn with_accounts_the_core_forwards_commands_and_waits_for_the_manager() {
        let (inputs, mut received) = mpsc::unbounded_channel();
        let link = AccountsLink {
            inputs,
            initial: Vec::new(),
            run: Some(Box::pin(async {})),
            mail: None,
            reading: None,
            writing: None,
            daily: None,
            search: None,
            keys: None,
        };
        let mut core = MailCore::with_accounts(StatusCell::default(), link);
        assert!(core.background().is_some());
        assert!(core.background().is_none(), "the manager starts once");
        let (tx, rx) = mpsc::unbounded_channel();
        tx.send(Message::Command(Command::QueryAccounts)).unwrap();
        tx.send(Message::Command(Command::QueryStatus)).unwrap();
        tx.send(Message::Shutdown).unwrap();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let manager = std::thread::spawn(move || {
            let mut forwarded = Vec::new();
            while let Some(input) = received.blocking_recv() {
                match input {
                    Input::Command(command) => forwarded.push(command),
                    Input::Shutdown(reply) => {
                        reply.send(()).unwrap();
                        break;
                    }
                    other => panic!("{other:?}"),
                }
            }
            forwarded
        });
        block_on(run(core, rx, EventSink::new(event_tx)));
        assert_eq!(manager.join().unwrap(), [Command::QueryAccounts]);
        let mut events = Events::new(event_rx);
        let status = |phase| Event::Status(Status { phase, accounts: 0 });
        assert_eq!(events.try_recv(), Some(status(Phase::Ready)));
        assert_eq!(events.try_recv(), Some(Event::Accounts(Vec::new())));
        assert_eq!(events.try_recv(), Some(status(Phase::Ready)));
        assert_eq!(events.try_recv(), Some(status(Phase::Stopping)));
    }

    #[test]
    fn a_stopped_manager_does_not_hold_up_the_shutdown() {
        let (inputs, received) = mpsc::unbounded_channel();
        drop(received);
        let link = AccountsLink {
            inputs,
            initial: Vec::new(),
            run: None,
            mail: None,
            reading: None,
            writing: None,
            daily: None,
            search: None,
            keys: None,
        };
        let mut core = MailCore::with_accounts(StatusCell::default(), link);
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        // Forwarding to a stopped manager is logged, not a failure.
        assert!(
            core.handle(
                Command::CancelSignIn {
                    attempt: crate::SignInAttempt::default()
                },
                &EventSink::new(event_tx)
            )
            .is_none()
        );
        block_on(core.shutdown().unwrap());
    }

    #[test]
    fn mail_commands_go_to_the_hub_which_stops_before_the_manager() {
        let (inputs, mut manager) = mpsc::unbounded_channel();
        let (mail, mut hub) = mpsc::unbounded_channel();
        let link = AccountsLink {
            inputs,
            initial: Vec::new(),
            run: None,
            mail: Some(mail),
            reading: None,
            writing: None,
            daily: None,
            search: None,
            keys: None,
        };
        let mut core = MailCore::with_accounts(StatusCell::default(), link);
        let (event_tx, _events) = mpsc::unbounded_channel();
        let events = EventSink::new(event_tx);
        assert!(
            core.handle(Command::Mail(MailCommand::Refresh), &events)
                .is_none()
        );
        let stop = core.shutdown().unwrap();
        block_on(async {
            let stopping = tokio::spawn(stop);
            assert!(matches!(
                hub.recv().await,
                Some(mail::Input::Command(MailCommand::Refresh))
            ));
            let Some(mail::Input::Shutdown(reply)) = hub.recv().await else {
                panic!("the hub is told to stop");
            };
            tokio::task::yield_now().await;
            assert!(manager.is_empty(), "the manager waits for the hub");
            reply.send(()).unwrap();
            let Some(Input::Shutdown(reply)) = manager.recv().await else {
                panic!("the manager is told to stop");
            };
            reply.send(()).unwrap();
            stopping.await.unwrap();
            // A hub that is gone does not hold anything up.
            drop(hub);
            drop(manager);
            assert!(
                core.handle(Command::Mail(MailCommand::Refresh), &events)
                    .is_none()
            );
            core.shutdown().unwrap().await;
        });
    }

    /// A hub gets this command, and is told to stop after it.
    macro_rules! its_command_and_then_the_end {
        ($hub:ident, $of:ident, $command:pat) => {
            assert!(matches!(
                $hub.recv().await,
                Some($of::Input::Command($command))
            ));
            let Some($of::Input::Shutdown(reply)) = $hub.recv().await else {
                panic!("it is told to stop");
            };
            reply.send(()).unwrap();
        };
    }

    #[test]
    fn the_agenda_and_the_notifications_get_their_commands_and_stop_first() {
        use crate::calendar::CalendarCommand;
        use crate::contacts::ContactsCommand;
        use crate::{AgendaCommand, NotifyCommand, RepliesCommand, RulesCommand, StorageCommand};
        // The hub hears that it is to stop, and answers.
        macro_rules! is_told_to_stop {
            ($hub:ident, $shutdown:path) => {
                let Some($shutdown(reply)) = $hub.recv().await else {
                    panic!("{} is told to stop", stringify!($hub));
                };
                reply.send(()).unwrap();
            };
        }
        let (inputs, mut manager) = mpsc::unbounded_channel();
        let (agenda, mut agenda_hub) = mpsc::unbounded_channel();
        let (calendar, mut calendar_hub) = mpsc::unbounded_channel();
        let (contacts, mut contacts_hub) = mpsc::unbounded_channel();
        let (notify, mut notify_hub) = mpsc::unbounded_channel();
        let (storage, mut storage_hub) = mpsc::unbounded_channel();
        let (replies, mut replies_hub) = mpsc::unbounded_channel();
        let (rules, mut rules_hub) = mpsc::unbounded_channel();
        let (import, mut import_hub) = mpsc::unbounded_channel();
        let (export, mut export_hub) = mpsc::unbounded_channel();
        let link = AccountsLink {
            inputs,
            initial: Vec::new(),
            run: None,
            mail: None,
            reading: None,
            writing: None,
            daily: Some(Daily {
                agenda,
                calendar,
                contacts,
                notify,
                storage,
                replies,
                rules,
                import,
                export,
            }),
            search: None,
            keys: None,
        };
        let mut core = MailCore::with_accounts(StatusCell::default(), link);
        let (event_tx, _events) = mpsc::unbounded_channel();
        let events = EventSink::new(event_tx);
        let show = AgendaCommand::Show { shown: true };
        let active = NotifyCommand::WindowActive { active: true };
        for command in [
            Command::Agenda(show.clone()),
            Command::Notify(active.clone()),
            Command::Calendar(CalendarCommand::Refresh),
            Command::Contacts(ContactsCommand::Hide),
            Command::Storage(StorageCommand::FreeUp),
            Command::Replies(RepliesCommand::Close),
            Command::Rules(RulesCommand::Close),
            Command::Import(import::ImportCommand::Close),
            Command::Export(export::ExportCommand::Close),
        ] {
            assert!(core.handle(command, &events).is_none());
        }
        let stop = core.shutdown().unwrap();
        block_on(async {
            let stopping = tokio::spawn(stop);
            assert!(matches!(
                agenda_hub.recv().await,
                Some(agenda::Input::Command(command)) if command == show
            ));
            // The notifications know what is on the screen.
            assert!(matches!(
                notify_hub.recv().await,
                Some(notify::Input::AgendaShown(true))
            ));
            assert!(matches!(
                notify_hub.recv().await,
                Some(notify::Input::Command(command)) if command == active
            ));
            is_told_to_stop!(agenda_hub, agenda::Input::Shutdown);
            its_command_and_then_the_end!(calendar_hub, calendar, CalendarCommand::Refresh);
            its_command_and_then_the_end!(contacts_hub, contacts, ContactsCommand::Hide);
            its_command_and_then_the_end!(storage_hub, storage, StorageCommand::FreeUp);
            its_command_and_then_the_end!(replies_hub, replies, RepliesCommand::Close);
            its_command_and_then_the_end!(rules_hub, rules, RulesCommand::Close);
            its_command_and_then_the_end!(import_hub, import, import::ImportCommand::Close);
            its_command_and_then_the_end!(export_hub, export, export::ExportCommand::Close);
            // The other one is gone: that holds nothing up.
            assert!(manager.is_empty());
            drop(notify_hub);
            is_told_to_stop!(manager, Input::Shutdown);
            stopping.await.unwrap();
        });
        drop(agenda_hub);
        for command in [Command::Agenda(show), Command::Notify(active)] {
            assert!(
                core.handle(command, &events).is_none(),
                "logged, not a failure"
            );
        }
    }

    #[test]
    fn without_mail_the_agenda_and_the_notifications_need_no_hub() {
        let (event_tx, _events) = mpsc::unbounded_channel();
        let events = EventSink::new(event_tx);
        let mut alone = MailCore::default();
        for command in [
            Command::Agenda(crate::AgendaCommand::Show { shown: true }),
            Command::Notify(crate::NotifyCommand::WindowActive { active: true }),
        ] {
            assert!(alone.handle(command, &events).is_none());
        }
    }

    #[test]
    fn a_core_without_mail_answers_what_waits_for_an_answer() {
        let (tx, rx) = mpsc::unbounded_channel();
        let events = EventSink::new(tx);
        let mut core = MailCore::default();
        let list = ListId(4);
        let folder = FolderId::from_raw(1).unwrap();
        let conversation = ConversationKey {
            place: folder.into(),
            conversation: "talk".parse().unwrap(),
        };
        for command in [
            MailCommand::Query,
            MailCommand::Refresh,
            MailCommand::CloseList { list },
            MailCommand::OpenList {
                list,
                view: ListView::new(ListScope::AllInboxes),
            },
            MailCommand::RequestWindow {
                list,
                request: 9,
                start: WindowStart::Offset(0),
                limit: 10,
            },
            MailCommand::RequestConversation {
                list,
                request: 10,
                conversation: conversation.clone(),
                start: WindowStart::Offset(0),
                limit: 10,
            },
            MailCommand::SetFavourite {
                folder,
                favourite: true,
            },
            MailCommand::SetCollapsed {
                row: PaneRow::Folder(folder),
                collapsed: true,
            },
        ] {
            assert!(core.handle(Command::Mail(command), &events).is_none());
        }
        let mut events = Events::new(rx);
        assert_eq!(
            events.try_recv(),
            Some(Event::Mail(MailEvent::ListClosed {
                list,
                reason: ListClosed::FolderGone
            }))
        );
        assert_eq!(
            events.try_recv(),
            Some(Event::Mail(MailEvent::Window(WindowAnswer {
                list,
                request: 9,
                result: Err(WindowProblem::ListClosed)
            })))
        );
        assert_eq!(
            events.try_recv(),
            Some(Event::Mail(MailEvent::Conversation(ConversationAnswer {
                list,
                request: 10,
                conversation,
                result: Err(WindowProblem::ListClosed)
            })))
        );
        assert_eq!(events.try_recv(), None);
    }

    /// Each command's work waits for a gate, then records that it finished.
    struct Gated {
        journal: Journal,
        gates: Vec<tokio::sync::oneshot::Receiver<()>>,
    }

    impl Handler for Gated {
        fn started(&mut self, _events: &EventSink) {}

        fn handle(&mut self, _command: Command, _events: &EventSink) -> Option<Work> {
            self.journal.push("accepted");
            let gate = self.gates.remove(0);
            let journal = self.journal.clone();
            Some(Box::pin(async move {
                let _ = gate.await;
                journal.push("finished");
            }))
        }

        fn stopping(&mut self, _events: &EventSink) {
            self.journal.push("stopping");
        }
    }

    #[test]
    fn work_runs_concurrently_and_shutdown_waits_for_all_of_it() {
        let journal = Journal::default();
        let (open_first, first) = tokio::sync::oneshot::channel();
        let (open_second, second) = tokio::sync::oneshot::channel();
        let (tx, rx) = mpsc::unbounded_channel();
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        let handler = Gated {
            journal: journal.clone(),
            gates: vec![first, second],
        };
        let entries = block_on(async move {
            let driver = tokio::spawn(run(handler, rx, EventSink::new(event_tx)));
            tx.send(query()).unwrap();
            tx.send(query()).unwrap();
            tx.send(Message::Shutdown).unwrap();
            // Both commands were taken although the first one's work has not finished.
            while journal.entries().len() < 2 {
                tokio::task::yield_now().await;
            }
            assert_eq!(journal.entries(), ["accepted", "accepted"]);
            // The second piece of work finishes first: they do not wait for each other.
            open_second.send(()).unwrap();
            while journal.entries().len() < 3 {
                tokio::task::yield_now().await;
            }
            assert!(
                !driver.is_finished(),
                "the loop waits for the first piece of work"
            );
            open_first.send(()).unwrap();
            driver.await.unwrap();
            journal.entries()
        });
        assert_eq!(
            entries,
            ["accepted", "accepted", "finished", "finished", "stopping"]
        );
    }

    /// The work of every command panics.
    struct FailingWork;

    impl Handler for FailingWork {
        fn started(&mut self, events: &EventSink) {
            events.emit(Event::Status(Status::default()));
        }

        #[allow(clippy::panic)]
        fn handle(&mut self, _command: Command, _events: &EventSink) -> Option<Work> {
            Some(Box::pin(async { panic!("work failure on purpose") }))
        }

        fn stopping(&mut self, events: &EventSink) {
            events.emit(Event::Status(Status {
                phase: Phase::Stopping,
                accounts: 0,
            }));
        }
    }

    #[test]
    fn work_that_panics_is_contained_and_the_core_goes_on() {
        let (tx, rx) = mpsc::unbounded_channel();
        tx.send(query()).unwrap();
        tx.send(query()).unwrap();
        tx.send(Message::Shutdown).unwrap();
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        block_on(run(FailingWork, rx, EventSink::new(event_tx)));
        let mut events = Events::new(event_rx);
        assert_eq!(events.try_recv(), Some(Event::Status(Status::default())));
        assert!(
            matches!(events.try_recv(), Some(Event::Status(status)) if status.phase == Phase::Stopping),
            "the loop reached its normal end"
        );
    }
}
