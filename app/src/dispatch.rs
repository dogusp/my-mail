//! Carries the core's events to the objects of the interface.
//!
//! One thread (the "pump") reads the core's [`Events`] and hands each event to the
//! [`Dispatcher`], which passes it to every attached sink. A sink is usually a bridge `QObject`
//! that re-queues the event onto Qt's thread (`qt_thread().queue`); it reports
//! [`Delivery::Gone`] once its object was destroyed, and is then forgotten.

use std::io;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use my_mail_core::contacts::ContactsEvent;
use my_mail_core::{Event, Events, QuitReason, RulesEvent};

/// Whether a sink could take an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// The sink took the event.
    Delivered,
    /// The sink's receiver no longer exists; detach it.
    Gone,
}

/// Receives events on the pump's thread. It must not block: it only hands the event on.
pub(crate) type Sink = Box<dyn FnMut(&Event) -> Delivery + Send>;

/// What the core says once and nobody can ask for: an answer to something that began by itself. The core runs before the interface is there,
/// so it waits here for the object that tells the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Once {
    /// The removal of an account could not be finished.
    Accounts,
    /// A change of a contact stopped.
    Contacts,
    /// A rule is gone, or may not be changed.
    Rules,
}

impl Once {
    fn of(event: &Event) -> Option<Self> {
        match event {
            Event::AccountsProblem(_) => Some(Self::Accounts),
            Event::Contacts(ContactsEvent::Ended(_)) => Some(Self::Contacts),
            Event::Rules(RulesEvent::Gone | RulesEvent::Forbidden { .. }) => Some(Self::Rules),
            _ => None,
        }
    }
}

/// Fans the core's events out to the interface's objects.
#[derive(Default)]
pub(crate) struct Dispatcher {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    sinks: Vec<Sink>,
    /// A quit request that arrived while nobody was attached (a signal during start-up). It is
    /// handed to the first sink that attaches, so that early `SIGTERM` still closes the app.
    pending_quit: Option<QuitReason>,
    /// What was said once before its object was there, each thing once.
    early: Vec<Event>,
    /// Whose object is there.
    present: Vec<Once>,
}

impl Inner {
    fn attach(&mut self, mut sink: Sink) {
        if let Some(reason) = self.pending_quit.take()
            && sink(&Event::QuitRequested(reason)) == Delivery::Gone
        {
            self.pending_quit = Some(reason);
            return;
        }
        self.sinks.push(sink);
    }
}

impl Dispatcher {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A sink that panicked cannot leave `Inner` half-updated in a way that matters here.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Attaches `sink`. If a quit request is waiting, the sink receives it at once.
    pub(crate) fn attach(&self, sink: Sink) {
        self.lock().attach(sink);
    }

    /// The same for the object that tells the user of `once`: it receives what came of that before it was there, in its order.
    pub(crate) fn attach_for(&self, once: Once, mut sink: Sink) {
        let mut inner = self.lock();
        let is_of_it = |event: &Event| Once::of(event) == Some(once);
        while let Some(first) = inner.early.iter().position(is_of_it) {
            if sink(&inner.early[first]) == Delivery::Gone {
                return;
            }
            inner.early.remove(first);
        }
        inner.present.push(once);
        inner.attach(sink);
    }

    /// Hands `event` to every attached sink, in the order they attached, and forgets the sinks
    /// that are gone.
    pub(crate) fn dispatch(&self, event: &Event) {
        let mut inner = self.lock();
        inner
            .sinks
            .retain_mut(|sink| sink(event) == Delivery::Delivered);
        if let Event::QuitRequested(reason) = event
            && inner.sinks.is_empty()
        {
            inner.pending_quit = Some(*reason);
        }
        if let Some(once) = Once::of(event)
            && !inner.present.contains(&once)
            && !inner.early.contains(event)
        {
            inner.early.push(event.clone());
        }
    }

    /// How many sinks are attached.
    #[cfg(test)]
    pub(crate) fn sink_count(&self) -> usize {
        self.lock().sinks.len()
    }
}

/// Starts the pump: a thread that dispatches every event until the core's stream ends (after
/// the core has shut down). Join the returned handle after shutting the core down.
pub(crate) fn spawn_pump(
    mut events: Events,
    dispatcher: Arc<Dispatcher>,
) -> io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("my-mail-events".to_owned())
        .spawn(move || {
            while let Some(event) = events.blocking_recv() {
                dispatcher.dispatch(&event);
            }
            tracing::debug!("event stream ended");
        })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use my_mail_core::{
        AccountAction, AccountId, AccountKind, AccountSummary, AccountsProblem, Command, Core,
        CoreConfig, Phase, Status,
    };

    use super::*;

    fn recording() -> (Sink, mpsc::Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        let sink: Sink = Box::new(move |event| match tx.send(event.clone()) {
            Ok(()) => Delivery::Delivered,
            Err(_) => Delivery::Gone,
        });
        (sink, rx)
    }

    fn status(phase: Phase) -> Event {
        Event::Status(Status { phase, accounts: 0 })
    }

    #[test]
    fn every_sink_gets_every_event_in_order() {
        let dispatcher = Dispatcher::default();
        let (first, first_rx) = recording();
        let (second, second_rx) = recording();
        dispatcher.attach(first);
        dispatcher.attach(second);

        dispatcher.dispatch(&status(Phase::Ready));
        dispatcher.dispatch(&status(Phase::Stopping));

        for rx in [first_rx, second_rx] {
            assert_eq!(rx.try_recv(), Ok(status(Phase::Ready)));
            assert_eq!(rx.try_recv(), Ok(status(Phase::Stopping)));
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    fn a_gone_sink_is_detached_and_the_others_still_receive() {
        let dispatcher = Dispatcher::default();
        let (gone, gone_rx) = recording();
        let (alive, alive_rx) = recording();
        dispatcher.attach(gone);
        dispatcher.attach(alive);
        drop(gone_rx);

        dispatcher.dispatch(&status(Phase::Ready));
        assert_eq!(dispatcher.sink_count(), 1);
        assert_eq!(alive_rx.try_recv(), Ok(status(Phase::Ready)));
    }

    #[test]
    fn events_without_sinks_are_dropped_except_a_quit_request() {
        let dispatcher = Dispatcher::default();
        dispatcher.dispatch(&status(Phase::Ready));
        dispatcher.dispatch(&Event::QuitRequested(QuitReason::Terminate));

        let (sink, rx) = recording();
        dispatcher.attach(sink);
        assert_eq!(
            rx.try_recv(),
            Ok(Event::QuitRequested(QuitReason::Terminate))
        );
        assert!(
            rx.try_recv().is_err(),
            "the status before attaching is not replayed"
        );

        // Handed over once, not again to the next sink.
        let (later, later_rx) = recording();
        dispatcher.attach(later);
        assert!(later_rx.try_recv().is_err());
    }

    #[test]
    fn what_is_said_once_waits_for_the_object_that_tells_it() {
        let gone = || Event::Rules(RulesEvent::Gone);
        let forbidden = Event::Rules(RulesEvent::Forbidden {
            account: AccountId::random(),
        });
        let failed = Event::AccountsProblem(AccountsProblem {
            action: AccountAction::Remove,
            account: AccountSummary {
                id: AccountId::random(),
                display_name: "Sam Lee".into(),
                address: "sam.lee@example.org".into(),
                initials: "SL".into(),
                kind: AccountKind::Personal,
                server: None,
                own_registration: false,
                needs_sign_in: false,
            },
            details: "the keyring is locked".into(),
        });
        let dispatcher = Dispatcher::default();
        let (other, other_rx) = recording();
        dispatcher.attach(other);
        for event in [&gone(), &failed, &gone(), &forbidden, &status(Phase::Ready)] {
            dispatcher.dispatch(event);
        }
        // Whoever was there heard it, and what isn't for this one goes on waiting.
        assert_eq!(other_rx.try_iter().count(), 5);
        let (lost, lost_rx) = recording();
        drop(lost_rx);
        dispatcher.attach_for(Once::Rules, lost);
        assert_eq!(dispatcher.sink_count(), 1, "a gone sink is not attached");
        let (rules, rules_rx) = recording();
        dispatcher.attach_for(Once::Rules, rules);
        assert_eq!(rules_rx.try_iter().collect::<Vec<_>>(), [gone(), forbidden]);
        let (accounts, accounts_rx) = recording();
        dispatcher.attach_for(Once::Accounts, accounts);
        assert_eq!(accounts_rx.try_iter().collect::<Vec<_>>(), [failed]);

        // From now on it comes as everything does, and is kept for nobody.
        dispatcher.dispatch(&gone());
        assert_eq!(rules_rx.try_iter().collect::<Vec<_>>(), [gone()]);
        let (later, later_rx) = recording();
        dispatcher.attach_for(Once::Rules, later);
        assert_eq!(later_rx.try_iter().count(), 0);
        let (contacts, contacts_rx) = recording();
        dispatcher.attach_for(Once::Contacts, contacts);
        assert_eq!(contacts_rx.try_iter().count(), 0);
    }

    #[test]
    fn the_latest_pending_quit_reason_wins() {
        let dispatcher = Dispatcher::default();
        dispatcher.dispatch(&Event::QuitRequested(QuitReason::Interrupt));
        dispatcher.dispatch(&Event::QuitRequested(QuitReason::Terminate));
        let (sink, rx) = recording();
        dispatcher.attach(sink);
        assert_eq!(
            rx.try_recv(),
            Ok(Event::QuitRequested(QuitReason::Terminate))
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_quit_request_whose_only_sink_is_gone_waits_for_the_next() {
        let dispatcher = Dispatcher::default();
        let (gone, gone_rx) = recording();
        dispatcher.attach(gone);
        drop(gone_rx);
        dispatcher.dispatch(&Event::QuitRequested(QuitReason::Interrupt));
        assert_eq!(dispatcher.sink_count(), 0);

        let (gone_again, gone_again_rx) = recording();
        drop(gone_again_rx);
        dispatcher.attach(gone_again);
        assert_eq!(dispatcher.sink_count(), 0, "a gone sink is not attached");

        let (sink, rx) = recording();
        dispatcher.attach(sink);
        assert_eq!(
            rx.try_recv(),
            Ok(Event::QuitRequested(QuitReason::Interrupt))
        );
        assert_eq!(dispatcher.sink_count(), 1);
    }

    #[test]
    fn a_quit_request_delivered_to_a_sink_is_not_kept() {
        let dispatcher = Dispatcher::default();
        let (sink, rx) = recording();
        dispatcher.attach(sink);
        dispatcher.dispatch(&Event::QuitRequested(QuitReason::Terminate));
        assert_eq!(
            rx.try_recv(),
            Ok(Event::QuitRequested(QuitReason::Terminate))
        );

        let (later, later_rx) = recording();
        dispatcher.attach(later);
        assert!(later_rx.try_recv().is_err());
    }

    #[test]
    fn the_pump_carries_a_real_cores_events_and_ends_with_it() {
        let (core, events) = Core::start(CoreConfig::default()).unwrap();
        let dispatcher = Arc::new(Dispatcher::default());
        let (sink, rx) = recording();
        dispatcher.attach(sink);
        let pump = spawn_pump(events, Arc::clone(&dispatcher)).unwrap();

        core.commands().send(Command::QueryStatus).unwrap();
        core.shutdown().unwrap();
        pump.join().unwrap();

        let received: Vec<Event> = rx.try_iter().collect();
        assert_eq!(
            received,
            vec![
                status(Phase::Ready),
                status(Phase::Ready),
                status(Phase::Stopping)
            ]
        );
    }

    #[test]
    fn the_pump_names_its_thread() {
        let (core, events) = Core::start(CoreConfig::default()).unwrap();
        let pump = spawn_pump(events, Arc::new(Dispatcher::default())).unwrap();
        assert_eq!(pump.thread().name(), Some("my-mail-events"));
        core.shutdown().unwrap();
        pump.join().unwrap();
    }

    #[test]
    fn a_sink_attached_from_another_thread_receives_later_events() {
        let (core, events) = Core::start(CoreConfig::default()).unwrap();
        let dispatcher = Arc::new(Dispatcher::default());
        let pump = spawn_pump(events, Arc::clone(&dispatcher)).unwrap();

        let (sink, rx) = recording();
        let attacher = {
            let dispatcher = Arc::clone(&dispatcher);
            thread::spawn(move || dispatcher.attach(sink))
        };
        attacher.join().unwrap();
        core.commands().send(Command::QueryStatus).unwrap();

        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(status(Phase::Ready))
        );
        core.shutdown().unwrap();
        pump.join().unwrap();
        assert_eq!(rx.try_iter().last(), Some(status(Phase::Stopping)));
    }

    #[test]
    fn a_status_does_not_clear_a_pending_quit_request() {
        let dispatcher = Dispatcher::default();
        dispatcher.dispatch(&Event::QuitRequested(QuitReason::Terminate));
        dispatcher.dispatch(&status(Phase::Stopping));
        let (sink, rx) = recording();
        dispatcher.attach(sink);
        assert_eq!(
            rx.try_recv(),
            Ok(Event::QuitRequested(QuitReason::Terminate))
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_quit_request_is_not_kept_while_a_sink_took_it() {
        // One of two sinks is gone; the other took the request, so nothing waits.
        let dispatcher = Dispatcher::default();
        let (gone, gone_rx) = recording();
        let (alive, alive_rx) = recording();
        dispatcher.attach(gone);
        dispatcher.attach(alive);
        drop(gone_rx);
        dispatcher.dispatch(&Event::QuitRequested(QuitReason::Interrupt));
        assert_eq!(
            alive_rx.try_recv(),
            Ok(Event::QuitRequested(QuitReason::Interrupt))
        );
        let (later, later_rx) = recording();
        dispatcher.attach(later);
        assert!(later_rx.try_recv().is_err());
    }

    #[test]
    fn a_sink_that_panicked_does_not_break_the_dispatcher() {
        // A panic inside a sink poisons the lock; the dispatcher must keep working after it.
        let dispatcher = Dispatcher::default();
        let mut calls = 0;
        let (tx, rx) = mpsc::channel();
        dispatcher.attach(Box::new(move |event: &Event| {
            calls += 1;
            assert!(calls != 1, "the first event makes this sink panic");
            tx.send(event.clone()).unwrap();
            Delivery::Delivered
        }));

        let first = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            dispatcher.dispatch(&status(Phase::Ready));
        }));
        assert!(first.is_err(), "the sink panicked");
        assert!(dispatcher.inner.is_poisoned());

        // Still usable: the sink is still attached and new sinks attach.
        assert_eq!(dispatcher.sink_count(), 1);
        let (other, other_rx) = recording();
        dispatcher.attach(other);
        dispatcher.dispatch(&status(Phase::Stopping));
        assert_eq!(rx.try_recv(), Ok(status(Phase::Stopping)));
        assert_eq!(other_rx.try_recv(), Ok(status(Phase::Stopping)));
        assert_eq!(dispatcher.sink_count(), 2);
    }

    #[test]
    fn the_pump_ends_at_once_for_a_core_that_already_stopped() {
        let (core, events) = Core::start(CoreConfig::default()).unwrap();
        core.shutdown().unwrap();
        let dispatcher = Arc::new(Dispatcher::default());
        let (sink, rx) = recording();
        dispatcher.attach(sink);
        spawn_pump(events, dispatcher).unwrap().join().unwrap();
        // The events the core sent before the pump started are still delivered.
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            vec![status(Phase::Ready), status(Phase::Stopping)]
        );
    }

    mod properties {
        use proptest::prelude::*;

        use super::*;

        fn event() -> impl Strategy<Value = Event> {
            prop_oneof![
                proptest::sample::select(vec![Phase::Starting, Phase::Ready, Phase::Stopping])
                    .prop_map(status),
                Just(Event::QuitRequested(QuitReason::Terminate)),
                Just(Event::QuitRequested(QuitReason::Interrupt)),
            ]
        }

        /// A sink that takes `capacity` events and is gone from then on (`None`: never).
        fn limited(capacity: Option<usize>) -> (Sink, mpsc::Receiver<Event>) {
            let (tx, rx) = mpsc::channel();
            let mut taken = 0;
            let sink: Sink = Box::new(move |event| {
                if capacity.is_some_and(|capacity| taken >= capacity) {
                    return Delivery::Gone;
                }
                taken += 1;
                tx.send(event.clone()).unwrap();
                Delivery::Delivered
            });
            (sink, rx)
        }

        proptest! {
            /// Every sink receives every event, in order, until it is gone; it is never called
            /// again after that, and the sinks still attached are exactly the ones not gone.
            #[test]
            fn each_sink_gets_a_prefix_of_the_events(
                capacities in proptest::collection::vec(proptest::option::of(0_usize..6), 1..5),
                events in proptest::collection::vec(event(), 0..12),
            ) {
                let dispatcher = Dispatcher::default();
                let receivers: Vec<_> = capacities
                    .iter()
                    .map(|&capacity| {
                        let (sink, rx) = limited(capacity);
                        dispatcher.attach(sink);
                        rx
                    })
                    .collect();
                for event in &events {
                    dispatcher.dispatch(event);
                }

                let mut alive = 0;
                for (capacity, rx) in capacities.iter().zip(&receivers) {
                    let got: Vec<Event> = rx.try_iter().collect();
                    let expected = capacity.map_or(events.len(), |c| c.min(events.len()));
                    prop_assert_eq!(&got[..], &events[..expected]);
                    // A sink is detached on the first event it refuses.
                    if capacity.is_none_or(|c| c >= events.len()) {
                        alive += 1;
                    }
                }
                prop_assert_eq!(dispatcher.sink_count(), alive);
            }

            /// With nobody attached, the last quit request is the one handed to the next sink,
            /// and only to that one.
            #[test]
            fn the_last_unheard_quit_request_waits(events in proptest::collection::vec(event(), 0..12)) {
                let dispatcher = Dispatcher::default();
                for event in &events {
                    dispatcher.dispatch(event);
                }
                let last_quit = events
                    .iter()
                    .rev()
                    .find(|event| matches!(event, Event::QuitRequested(_)))
                    .cloned();
                let (sink, rx) = recording();
                dispatcher.attach(sink);
                prop_assert_eq!(rx.try_iter().collect::<Vec<_>>(), last_quit.into_iter().collect::<Vec<_>>());
                let (second, second_rx) = recording();
                dispatcher.attach(second);
                prop_assert!(second_rx.try_recv().is_err());
            }
        }
    }
}
