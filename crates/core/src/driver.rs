//! The core's command loop: one task that takes commands in order. Each command changes the
//! core's state at once, in order, and its slow part (I/O, later) runs as its own task, so a long
//! download never holds up the next command (ARCHITECTURE §5).

use std::future::Future;
use std::pin::Pin;

use tokio::sync::mpsc;
use tokio::task::{JoinError, JoinSet};

use crate::command::Message;
use crate::event::EventSink;
use crate::{Command, Event, Phase, Status};

/// The slow part of a command: it runs concurrently with the loop and with other work.
pub(crate) type Work = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;

/// What the command loop does with each step of the core's life. The real implementation is
/// [`MailCore`]; tests use others to exercise slow and failing work.
pub(crate) trait Handler: Send + 'static {
    /// The loop has started; the core is ready for commands.
    fn started(&mut self, events: &EventSink);

    /// Handles one command: changes the state and answers what it can at once, and returns the
    /// slow part, if any, to run on its own.
    fn handle(&mut self, command: Command, events: &EventSink) -> Option<Work>;

    /// Every accepted command was handled and its work finished; the core is about to stop.
    fn stopping(&mut self, events: &EventSink);
}

/// The core's real behaviour.
#[derive(Debug, Default)]
pub(crate) struct MailCore {
    status: Status,
}

impl MailCore {
    fn set_phase(&mut self, phase: Phase, events: &EventSink) {
        self.status.phase = phase;
        events.emit(Event::Status(self.status));
    }
}

impl Handler for MailCore {
    fn started(&mut self, events: &EventSink) {
        self.set_phase(Phase::Ready, events);
    }

    fn handle(&mut self, command: Command, events: &EventSink) -> Option<Work> {
        match command {
            Command::QueryStatus => {
                events.emit(Event::Status(self.status));
                None
            }
        }
    }

    fn stopping(&mut self, events: &EventSink) {
        self.set_phase(Phase::Stopping, events);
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
    use crate::{CoreError, Events};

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
        assert_eq!(core.status, Status::default());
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
