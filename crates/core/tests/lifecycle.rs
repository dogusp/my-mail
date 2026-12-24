//! The core's public contract: start, commands in, events out, shutdown.

// A test that cannot go on fails; helpers outside `#[test]` functions panic for the same reason.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::thread;
use std::time::Duration;

use my_mail_core::{
    AccentColour, AccentTokens, Appearance, AppearanceSource, Command, Core, CoreConfig, CoreError,
    Event, Events, MAX_WORKER_THREADS, Phase, Status, ThemePreference,
};

fn start() -> (Core, Events) {
    Core::start(CoreConfig::default()).expect("the core starts")
}

fn ready() -> Event {
    Event::Status(Status {
        phase: Phase::Ready,
        accounts: 0,
    })
}

fn stopping() -> Event {
    Event::Status(Status {
        phase: Phase::Stopping,
        accounts: 0,
    })
}

/// Reads the stream to its end.
fn drain(events: &mut Events) -> Vec<Event> {
    std::iter::from_fn(|| events.blocking_recv()).collect()
}

#[test]
fn starts_ready_and_stops_cleanly() {
    let (core, mut events) = start();
    assert_eq!(events.blocking_recv(), Some(ready()));
    core.shutdown().expect("clean shutdown");
    assert_eq!(drain(&mut events), vec![stopping()]);
    assert!(events.is_finished());
}

#[test]
fn a_fresh_core_has_no_accounts() {
    let (core, mut events) = start();
    let Some(Event::Status(status)) = events.blocking_recv() else {
        panic!("the first event is the status");
    };
    assert!(!status.has_accounts());
    core.shutdown().unwrap();
}

#[test]
fn query_status_is_answered_with_the_current_status() {
    let (core, mut events) = start();
    core.commands().send(Command::QueryStatus).unwrap();
    assert_eq!(events.blocking_recv(), Some(ready()));
    assert_eq!(events.blocking_recv(), Some(ready()));
    core.shutdown().unwrap();
}

#[test]
fn every_command_accepted_before_shutdown_is_answered_in_order() {
    const PENDING: usize = 10_000;
    let (core, mut events) = start();
    let commands = core.commands();
    for _ in 0..PENDING {
        commands.send(Command::QueryStatus).unwrap();
    }
    core.shutdown().unwrap();

    let received = drain(&mut events);
    // The start status, one answer per command, then the stopping status, and nothing else.
    assert_eq!(received.len(), PENDING + 2);
    assert!(received[..=PENDING].iter().all(|event| *event == ready()));
    assert_eq!(received.last(), Some(&stopping()));
}

#[test]
fn commands_from_many_threads_are_all_answered() {
    const THREADS: usize = 8;
    const PER_THREAD: usize = 500;
    let (core, mut events) = start();

    let senders: Vec<_> = (0..THREADS)
        .map(|_| {
            let commands = core.commands();
            thread::spawn(move || {
                for _ in 0..PER_THREAD {
                    commands.send(Command::QueryStatus).unwrap();
                }
            })
        })
        .collect();
    for sender in senders {
        sender.join().unwrap();
    }
    core.shutdown().unwrap();

    let answers = drain(&mut events)
        .into_iter()
        .filter(|event| *event == ready())
        .count();
    assert_eq!(answers, THREADS * PER_THREAD + 1);
}

#[test]
fn a_command_racing_the_shutdown_is_either_answered_or_refused() {
    // Bounded, so that a slow machine never has more queued than the shutdown timeout allows.
    const MAX_SENDS: usize = 20_000;
    let (core, mut events) = start();
    let commands = core.commands();
    let start_line = std::sync::Arc::new(std::sync::Barrier::new(2));
    let racer_start = std::sync::Arc::clone(&start_line);
    let racer = thread::spawn(move || {
        racer_start.wait();
        let mut accepted = 0_usize;
        for _ in 0..MAX_SENDS {
            match commands.send(Command::QueryStatus) {
                Ok(()) => accepted += 1,
                Err(CoreError::Stopped) => break,
                Err(other) => panic!("unexpected error {other:?}"),
            }
        }
        accepted
    });
    // Both start together: the sends race the shutdown.
    start_line.wait();
    core.shutdown().unwrap();
    let accepted = racer.join().unwrap();
    assert!(accepted <= MAX_SENDS);

    let answers = drain(&mut events)
        .into_iter()
        .filter(|event| *event == ready())
        .count();
    // The start status plus exactly one answer for every accepted command: none is lost.
    assert_eq!(answers, accepted + 1);
}

#[test]
fn sending_after_shutdown_fails_with_stopped() {
    let (core, _events) = start();
    let commands = core.commands();
    assert!(commands.is_open());
    core.shutdown().unwrap();
    assert!(!commands.is_open());
    let error = commands.send(Command::QueryStatus).unwrap_err();
    assert!(matches!(error, CoreError::Stopped));
    assert_eq!(error.to_string(), "the core has stopped");
}

#[test]
fn dropping_the_core_shuts_it_down() {
    let (core, mut events) = start();
    let commands = core.commands();
    commands.send(Command::QueryStatus).unwrap();
    drop(core);
    assert_eq!(drain(&mut events), vec![ready(), ready(), stopping()]);
    assert!(matches!(
        commands.send(Command::QueryStatus),
        Err(CoreError::Stopped)
    ));
}

#[test]
fn the_core_keeps_running_when_nobody_reads_events() {
    let (core, events) = start();
    drop(events);
    for _ in 0..100 {
        core.commands().send(Command::QueryStatus).unwrap();
    }
    core.shutdown()
        .expect("an unread event stream is not an error");
}

#[test]
fn try_recv_does_not_block_and_tells_the_end_apart() {
    let (core, mut events) = start();
    // Wait for the start status without blocking forever.
    let first = loop {
        if let Some(event) = events.try_recv() {
            break event;
        }
        assert!(!events.is_finished());
        thread::yield_now();
    };
    assert_eq!(first, ready());
    assert_eq!(events.try_recv(), None);
    assert!(!events.is_finished());

    core.shutdown().unwrap();
    assert_eq!(events.try_recv(), Some(stopping()));
    assert_eq!(events.try_recv(), None);
    assert!(events.is_finished());
}

#[test]
fn events_can_be_read_from_async_code() {
    let (core, mut events) = start();
    let reader = thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let mut received = Vec::new();
            while let Some(event) = events.recv().await {
                received.push(event);
            }
            received
        })
    });
    core.commands().send(Command::QueryStatus).unwrap();
    core.shutdown().unwrap();
    assert_eq!(reader.join().unwrap(), vec![ready(), ready(), stopping()]);
}

#[test]
fn several_cores_run_side_by_side() {
    let (first, mut first_events) = start();
    let (second, mut second_events) = start();
    first.commands().send(Command::QueryStatus).unwrap();
    first.shutdown().unwrap();
    second.commands().send(Command::QueryStatus).unwrap();
    second.shutdown().unwrap();
    assert_eq!(drain(&mut first_events), vec![ready(), ready(), stopping()]);
    assert_eq!(
        drain(&mut second_events),
        vec![ready(), ready(), stopping()]
    );
}

#[test]
fn zero_worker_threads_is_rejected() {
    let config = CoreConfig {
        worker_threads: 0,
        ..CoreConfig::default()
    };
    let error = Core::start(config).unwrap_err();
    assert!(matches!(error, CoreError::InvalidConfig(_)));
    assert!(error.to_string().contains("worker_threads"));
}

#[test]
fn a_zero_shutdown_timeout_is_rejected() {
    let config = CoreConfig {
        shutdown_timeout: Duration::ZERO,
        ..CoreConfig::default()
    };
    let error = Core::start(config).unwrap_err();
    assert!(matches!(error, CoreError::InvalidConfig(_)));
    assert!(error.to_string().contains("shutdown_timeout"));
}

#[test]
fn one_worker_thread_is_enough() {
    let config = CoreConfig {
        worker_threads: 1,
        ..CoreConfig::default()
    };
    let (core, mut events) = Core::start(config).unwrap();
    core.commands().send(Command::QueryStatus).unwrap();
    core.shutdown().unwrap();
    assert_eq!(drain(&mut events), vec![ready(), ready(), stopping()]);
}

#[test]
fn the_most_worker_threads_are_accepted_and_one_more_is_rejected() {
    let most = CoreConfig {
        worker_threads: MAX_WORKER_THREADS,
        ..CoreConfig::default()
    };
    let (core, mut events) = Core::start(most).unwrap();
    core.shutdown().unwrap();
    assert_eq!(drain(&mut events), vec![ready(), stopping()]);

    for worker_threads in [MAX_WORKER_THREADS + 1, 10_000, usize::MAX] {
        let config = CoreConfig {
            worker_threads,
            ..CoreConfig::default()
        };
        let error = Core::start(config).unwrap_err();
        assert!(matches!(error, CoreError::InvalidConfig(_)), "{error:?}");
        assert_eq!(
            error.to_string(),
            "invalid core configuration: worker_threads must be at most 64"
        );
    }
}

#[test]
fn a_zero_quit_grace_is_rejected() {
    let config = CoreConfig {
        quit_grace: Duration::ZERO,
        ..CoreConfig::default()
    };
    let error = Core::start(config).unwrap_err();
    assert_eq!(
        error.to_string(),
        "invalid core configuration: quit_grace must be longer than zero"
    );
}

#[test]
fn without_an_appearance_source_the_theme_choice_decides_alone() {
    for (theme, dark) in [
        (ThemePreference::System, false),
        (ThemePreference::Light, false),
        (ThemePreference::Dark, true),
    ] {
        let config = CoreConfig {
            theme: Some(theme),
            ..CoreConfig::default()
        };
        let (core, mut events) = Core::start(config).unwrap();
        let appearance = core.appearance();
        assert_eq!(
            appearance.current(),
            Appearance {
                dark,
                accent: AccentTokens::of(AccentColour::Blue.base(), dark),
                ..Appearance::default()
            },
            "{theme}"
        );
        core.shutdown().unwrap();
        assert_eq!(
            appearance.current().dark,
            dark,
            "readable after the shutdown too"
        );
        // No appearance event: nothing changed after the start.
        assert_eq!(drain(&mut events), vec![ready(), stopping()], "{theme}");
    }
}

#[test]
fn shutting_down_inside_an_async_runtime_is_refused_but_still_stops() {
    let (core, mut events) = start();
    let commands = core.commands();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let result = runtime.block_on(async move { core.shutdown() });
    assert!(matches!(result, Err(CoreError::InAsyncContext)));

    // Stopped in the background: the stream ends and commands are refused.
    let received = drain(&mut events);
    assert_eq!(received.first(), Some(&ready()));
    assert!(matches!(
        commands.send(Command::QueryStatus),
        Err(CoreError::Stopped)
    ));
}

#[test]
fn dropping_inside_an_async_runtime_does_not_panic() {
    let (core, mut events) = start();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async move { drop(core) });
    let received = drain(&mut events);
    assert_eq!(received.first(), Some(&ready()));
}

#[test]
fn version_and_repository_come_from_the_workspace() {
    assert_eq!(my_mail_core::VERSION, env!("CARGO_PKG_VERSION"));
    assert_ne!(my_mail_core::VERSION, "");
    assert_eq!(
        my_mail_core::REPOSITORY,
        "https://github.com/dogusp/my-mail"
    );
    assert_eq!(my_mail_core::APP_NAME, "my-mail");
}

#[test]
fn the_default_configuration() {
    let config = CoreConfig::default();
    assert_eq!(config.worker_threads, 2);
    assert_eq!(config.shutdown_timeout, Duration::from_secs(5));
    assert_eq!(config.quit_grace, Duration::from_secs(10));
    assert_eq!(config.theme, None);
    assert_eq!(config.appearance, AppearanceSource::None);
    assert_eq!(config.appearance_wait, Duration::from_millis(300));
    assert!(
        !config.handle_signals,
        "only the application takes over the signals"
    );
}

#[test]
fn with_two_invalid_fields_the_first_is_reported() {
    let config = CoreConfig {
        worker_threads: 0,
        shutdown_timeout: Duration::ZERO,
        ..CoreConfig::default()
    };
    let error = Core::start(config).unwrap_err();
    assert_eq!(
        error.to_string(),
        "invalid core configuration: worker_threads must be at least 1"
    );
}

#[test]
fn the_longest_shutdown_timeout_is_accepted() {
    let config = CoreConfig {
        shutdown_timeout: Duration::MAX,
        ..CoreConfig::default()
    };
    let (core, mut events) = Core::start(config).unwrap();
    core.commands().send(Command::QueryStatus).unwrap();
    core.shutdown().expect("no overflow on a far deadline");
    assert_eq!(drain(&mut events), vec![ready(), ready(), stopping()]);
}

#[test]
fn the_shortest_shutdown_timeout_still_stops_an_idle_core() {
    let config = CoreConfig {
        shutdown_timeout: Duration::from_nanos(1),
        ..CoreConfig::default()
    };
    let (core, mut events) = Core::start(config).unwrap();
    assert_eq!(events.blocking_recv(), Some(ready()));
    // Either the idle loop made it in a nanosecond or it was abandoned; nothing else.
    match core.shutdown() {
        Ok(()) | Err(CoreError::ShutdownTimedOut(_)) => {}
        Err(other) => panic!("unexpected {other:?}"),
    }
    // Either way the stream ends.
    let rest = drain(&mut events);
    assert!(rest.is_empty() || rest == vec![stopping()], "{rest:?}");
    assert!(events.is_finished());
}

#[test]
fn the_stream_is_not_finished_until_the_stopping_status_was_read() {
    let (core, mut events) = start();
    assert_eq!(events.blocking_recv(), Some(ready()));
    core.shutdown().unwrap();
    assert!(
        !events.is_finished(),
        "the stopping status is still waiting"
    );
    assert_eq!(events.blocking_recv(), Some(stopping()));
    assert!(events.is_finished());
}

#[test]
fn a_core_without_signal_handling_never_asks_to_quit() {
    let (core, mut events) = start();
    for _ in 0..10 {
        core.commands().send(Command::QueryStatus).unwrap();
    }
    core.shutdown().unwrap();
    assert!(
        drain(&mut events)
            .iter()
            .all(|event| matches!(event, Event::Status(_)))
    );
}

mod properties {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        /// Whatever the thread count, the number of senders and the number of commands, the
        /// stream is: the start status, one answer per command, the stopping status, the end.
        #[test]
        fn the_event_stream_has_one_answer_per_command(
            worker_threads in 1_usize..=4,
            senders in 1_usize..=4,
            commands in 0_usize..200,
        ) {
            let config = CoreConfig { worker_threads, ..CoreConfig::default() };
            let (core, mut events) = Core::start(config).unwrap();
            let clones: Vec<_> = (0..senders).map(|_| core.commands()).collect();
            for index in 0..commands {
                clones[index % senders].send(Command::QueryStatus).unwrap();
            }
            core.shutdown().unwrap();

            let mut expected = vec![ready(); commands + 1];
            expected.push(stopping());
            prop_assert_eq!(drain(&mut events), expected);
            prop_assert!(events.is_finished());
            for sender in clones {
                prop_assert!(!sender.is_open());
            }
        }
    }
}

/// A zero `appearance_wait` does not wait at all, even for a bus that answers slowly.
#[test]
fn a_zero_appearance_wait_does_not_wait() {
    let began = std::time::Instant::now();
    let (core, _events) = Core::start(CoreConfig {
        // A socket nobody listens on: connecting fails, but `start` would not even wait for it.
        appearance: AppearanceSource::Address("unix:path=/nonexistent/my-mail-bus".to_owned()),
        appearance_wait: Duration::ZERO,
        ..CoreConfig::default()
    })
    .expect("the core starts");
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    assert_eq!(
        core.appearance().current(),
        my_mail_core::Appearance::default()
    );
    core.shutdown().unwrap();
}

/// The look the application tells is there for the first frame, and a change of it is an event.
#[test]
fn a_look_the_application_tells_is_waited_for_once() {
    let (teller, facts) = my_mail_core::system_facts();
    let (mut core, mut events) = Core::start(CoreConfig {
        appearance: AppearanceSource::Application(facts),
        appearance_wait: Duration::from_secs(20),
        ..CoreConfig::default()
    })
    .expect("the core starts");
    let look = |color_scheme| my_mail_core::SystemAppearance {
        color_scheme,
        ..my_mail_core::SystemAppearance::default()
    };
    teller.look(look(my_mail_core::ColorScheme::PreferDark));
    core.wait_for_look();
    assert!(core.appearance().current().dark);
    // Nothing to wait for any more.
    core.wait_for_look();
    teller.look(look(my_mail_core::ColorScheme::PreferLight));
    let changed = loop {
        if let Event::Appearance(appearance) = events.blocking_recv().expect("the core runs") {
            break appearance;
        }
    };
    assert!(!changed.dark, "the first one was no event");
    core.shutdown().unwrap();
}

/// An application that tells nothing keeps nobody waiting longer than was said.
#[test]
fn a_look_that_is_never_told_is_the_default() {
    let (_teller, facts) = my_mail_core::system_facts();
    let (mut core, _events) = Core::start(CoreConfig {
        appearance: AppearanceSource::Application(facts),
        appearance_wait: Duration::from_millis(10),
        ..CoreConfig::default()
    })
    .expect("the core starts");
    core.wait_for_look();
    assert_eq!(core.appearance().current(), Appearance::default());
    core.shutdown().unwrap();
}
