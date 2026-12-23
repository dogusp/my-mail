//! One my-mail at a time, over whole cores on a private bus: a second start hands over to the running
//! one, a start after it is a new one.

// A test that cannot go on fails; helpers outside `#[test]` functions panic for the same reason.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command as Process, Stdio};
use std::time::{Duration, Instant};

use my_mail_core::{
    AppCommand, AppConfig, AppEvent, Bus, Command, Core, CoreConfig, CoreError, Event, Events,
};

/// A bus of its own, stopped when dropped.
struct PrivateBus {
    daemon: Child,
    bus: Bus,
}

impl PrivateBus {
    fn start() -> Self {
        // `--session` listens on an address of its own, and activates nothing that is asked here.
        let mut daemon = Process::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon runs (package dbus-daemon)");
        let mut line = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let bus = Bus::Address(line.trim().to_owned());
        Self { daemon, bus }
    }
}

impl Drop for PrivateBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

fn start(
    bus: &PrivateBus,
    state: &std::path::Path,
    link: Option<&str>,
    token: Option<&str>,
) -> Result<(Core, Events), CoreError> {
    let application = AppConfig::default()
        .with_instance(bus.bus.clone())
        .with_state_directory(state)
        .started_with(link.map(str::to_owned), token.map(str::to_owned));
    Core::start(CoreConfig {
        application,
        ..CoreConfig::default()
    })
}

fn next(events: &mut Events) -> AppEvent {
    let until = Instant::now() + Duration::from_secs(20);
    while Instant::now() < until {
        match events.try_recv() {
            Some(Event::App(event)) => return event,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    }
    panic!("no event of the application in time");
}

#[test]
fn a_second_start_hands_over_and_a_later_one_is_new() {
    let bus = PrivateBus::start();
    let state = tempfile::tempdir().unwrap();
    let (core, mut events) = start(&bus, state.path(), None, None).unwrap();
    core.commands()
        .send(Command::App(AppCommand::Ready))
        .unwrap();
    assert!(matches!(next(&mut events), AppEvent::Started(_)));

    let second = start(&bus, state.path(), None, Some("token 1"));
    assert!(matches!(second, Err(CoreError::HandedOver)));
    let activation = Some("token 1".to_owned());
    assert_eq!(next(&mut events), AppEvent::Raise { activation });

    let link = "mailto:a@example.com";
    let second = start(&bus, state.path(), Some(link), Some("not\na token"));
    assert!(matches!(second, Err(CoreError::HandedOver)));
    // This core has no accounts, so the link waits.
    match next(&mut events) {
        AppEvent::LinkWaits { to } => assert_eq!(to[0].address().as_str(), "a@example.com"),
        other => panic!("{other:?}"),
    }
    core.shutdown().unwrap();

    let (core, mut events) = start(&bus, state.path(), None, None).unwrap();
    core.commands()
        .send(Command::App(AppCommand::Ready))
        .unwrap();
    match next(&mut events) {
        AppEvent::Started(started) => assert_eq!(started.stopped, None, "it ended by itself"),
        other => panic!("{other:?}"),
    }
    core.shutdown().unwrap();
}

#[test]
fn an_owner_of_the_name_that_does_not_serve_is_an_error() {
    let bus = PrivateBus::start();
    let state = tempfile::tempdir().unwrap();
    let Bus::Address(address) = &bus.bus else {
        panic!("a private bus has an address");
    };
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let _owner = runtime.block_on(async {
        zbus::connection::Builder::address(address.as_str())
            .name("io.github.dogusp.my-mail")
            .build()
            .await
            .unwrap()
    });
    let second = start(&bus, state.path(), None, None);
    assert!(matches!(second, Err(CoreError::NotAnswering)));
}

#[test]
fn without_a_bus_every_start_is_its_own() {
    let state = tempfile::tempdir().unwrap();
    let nowhere = Bus::Address("unix:path=/nonexistent/bus".to_owned());
    let application = AppConfig::default()
        .with_instance(nowhere)
        .with_state_directory(state.path());
    let config = CoreConfig {
        application,
        ..CoreConfig::default()
    };
    let (core, _events) = Core::start(config).unwrap();
    core.shutdown().unwrap();
}
