//! The settings through a running core: changed by commands, told by events, kept between runs.

#![allow(clippy::unwrap_used, clippy::panic)]

use std::path::Path;

use my_mail_core::{Command, Core, CoreConfig, Density, Event, Events, SettingChange, Settings};

fn start(directory: Option<&Path>) -> (Core, Events) {
    let config = CoreConfig {
        settings: directory.map(Path::to_path_buf),
        ..CoreConfig::default()
    };
    let (core, mut events) = Core::start(config).unwrap();
    assert!(matches!(events.blocking_recv(), Some(Event::Status(_))));
    (core, events)
}

fn next(events: &mut Events) -> Settings {
    match events.blocking_recv() {
        Some(Event::Settings(settings)) => settings,
        other => panic!("expected the settings, got {other:?}"),
    }
}

#[test]
fn a_change_holds_at_once_and_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let directory = dir.path().join("my-mail");
    let (core, mut events) = start(Some(&directory));
    assert_eq!(core.settings(), Settings::default());
    let change = |change| {
        core.commands()
            .send(Command::ChangeSetting(change))
            .unwrap();
    };
    change(SettingChange::Density(Density::Compact));
    // The same again is not told again, and neither is nonsense.
    change(SettingChange::Density(Density::Compact));
    change(SettingChange::ListPaneWidth(Some(0)));
    change(SettingChange::ListPaneWidth(Some(420)));
    assert_eq!(next(&mut events).density, Density::Compact);
    let last = next(&mut events);
    assert_eq!(
        (last.density, last.list_pane_width),
        (Density::Compact, Some(420))
    );
    core.commands().send(Command::QuerySettings).unwrap();
    assert_eq!(next(&mut events), last);
    // Right after a change: the core writes it before it stops.
    core.shutdown().unwrap();

    let (core, _events) = start(Some(&directory));
    assert_eq!(core.settings(), last);
    core.shutdown().unwrap();
}

#[test]
fn without_a_directory_they_last_as_long_as_the_core() {
    let (core, mut events) = start(None);
    let change = Command::ChangeSetting(SettingChange::Previews(false));
    core.commands().send(change).unwrap();
    assert!(!next(&mut events).previews);
    core.shutdown().unwrap();
}

#[test]
fn a_place_that_cannot_be_written_stops_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let taken = dir.path().join("taken");
    std::fs::write(&taken, "").unwrap();
    let (core, mut events) = start(Some(&taken));
    let change = Command::ChangeSetting(SettingChange::Previews(false));
    core.commands().send(change).unwrap();
    assert!(!next(&mut events).previews);
    core.shutdown().unwrap();
    assert_eq!(std::fs::read(&taken).unwrap(), b"");
}
