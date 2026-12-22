//! The core's command loop: one task that takes commands in order. Each command changes the
//! core's state at once, in order, and its slow part (I/O, later) runs as its own task, so a long
//! download never holds up the next command (ARCHITECTURE §5).

use std::future::Future;
use std::pin::Pin;

use tokio::sync::{mpsc, oneshot};
use tokio::task::{JoinError, JoinSet};

use crate::accounts::AccountSummary;
use crate::accounts::manager::Input;
use crate::command::Message;
use crate::event::EventSink;
use crate::mail;
use crate::settings::Keeper;
use crate::status::StatusCell;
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
}

/// The core's real behaviour.
#[derive(Default)]
pub(crate) struct MailCore {
    status: StatusCell,
    accounts: Option<AccountsLink>,
    settings: Keeper,
}

impl std::fmt::Debug for MailCore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailCore")
            .field("status", &self.status.get())
            .field("settings", &self.settings)
            .field("accounts", &self.accounts.is_some())
            .finish()
    }
}

impl MailCore {
    /// A core that manages accounts through the manager behind `accounts`.
    pub(crate) fn with_accounts(status: StatusCell, accounts: AccountsLink) -> Self {
        status.init_accounts(accounts.initial.len());
        Self {
            status,
            accounts: Some(accounts),
            settings: Keeper::default(),
        }
    }

    /// The same, with these settings.
    pub(crate) fn with_settings(mut self, settings: Keeper) -> Self {
        self.settings = settings;
        self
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
        self.accounts
            .as_mut()
            .and_then(|accounts| accounts.run.take())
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
            Command::Mail(command) => {
                match self.accounts.as_ref().and_then(|link| link.mail.as_ref()) {
                    Some(hub) => {
                        if hub.send(mail::Input::Command(command)).is_err() {
                            tracing::error!("the mail hub has stopped; the command is dropped");
                        }
                    }
                    None => mail::answer_without_mail(&command, events),
                }
            }
            command => match &self.accounts {
                Some(accounts) => {
                    if accounts.inputs.send(Input::Command(command)).is_err() {
                        tracing::error!("the account manager has stopped; the command is dropped");
                    }
                }
                None => {
                    tracing::debug!("the core manages no accounts here; the command is ignored");
                }
            },
        }
        None
    }

    fn shutdown(&mut self) -> Option<Work> {
        let settings = self.settings.stop();
        let Some(accounts) = &self.accounts else {
            return settings;
        };
        let (mail, inputs) = (accounts.mail.clone(), accounts.inputs.clone());
        let accounts = async move {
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
            // Side by side: neither waits for the other's disk.
            match settings {
                Some(settings) => {
                    tokio::join!(settings, accounts);
                }
                None => accounts.await,
            }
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
        tx.send(Message::Command(Command::CancelSignIn)).unwrap();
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
        };
        let mut core = MailCore::with_accounts(StatusCell::default(), link);
        let (event_tx, _event_rx) = mpsc::unbounded_channel();
        // Forwarding to a stopped manager is logged, not a failure.
        assert!(
            core.handle(Command::CancelSignIn, &EventSink::new(event_tx))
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

    #[test]
    fn a_core_without_mail_answers_what_waits_for_an_answer() {
        let (tx, rx) = mpsc::unbounded_channel();
        let events = EventSink::new(tx);
        let mut core = MailCore::default();
        let list = ListId(4);
        let conversation = ConversationKey {
            folder: FolderId::from_raw(1).unwrap(),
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
                folder: conversation.folder,
                favourite: true,
            },
            MailCommand::SetCollapsed {
                row: PaneRow::Folder(conversation.folder),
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
