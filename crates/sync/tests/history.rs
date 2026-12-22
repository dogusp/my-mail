//! Whatever happens in a mailbox, in whatever order the engine sees it, stopped and started at
//! any moment: the store ends up holding exactly what the mailbox holds.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::fake::{Mentions, Trouble, error};
use common::{Bench, messages_if_there};
use my_mail_model::{CategoryName, Classification, FlagChange, MailAction};
use my_mail_store::{Chosen, StoreError};
use proptest::prelude::*;
use proptest::test_runner::Config;

/// Something that happens. The numbers pick among what there is at that moment.
#[derive(Debug, Clone)]
enum Event {
    Arrive(u8),
    Read(u8, bool),
    Flag(u8, bool),
    Rename(u8),
    Move(u8, u8),
    Delete(u8),
    AddFolder(u8),
    RenameFolder(u8),
    MoveFolder(u8, u8),
    HideFolder(u8, bool),
    RemoveFolder(u8),
    ExpireMessages(u8),
    ExpireFolders,
    /// The user does something here to one or two messages.
    Act(u8, u8, u8),
    Undo,
    NewFolder(u8),
    /// The next request that changes something is done and its answer lost, refused, or the whole
    /// batch is turned away.
    Trouble(u8),
    /// The engine is told to check everything, and not waited for.
    Refresh,
    /// The engine gets this many milliseconds.
    Run(u8),
    /// The engine stops, and a new one starts.
    Restart,
}

fn event() -> impl Strategy<Value = Event> {
    let n = any::<u8>;
    prop_oneof![
        8 => n().prop_map(Event::Arrive),
        3 => (n(), any::<bool>()).prop_map(|(m, on)| Event::Read(m, on)),
        2 => (n(), any::<bool>()).prop_map(|(m, on)| Event::Flag(m, on)),
        1 => n().prop_map(Event::Rename),
        6 => (n(), n()).prop_map(|(m, f)| Event::Move(m, f)),
        3 => n().prop_map(Event::Delete),
        2 => n().prop_map(Event::AddFolder),
        1 => n().prop_map(Event::RenameFolder),
        1 => (n(), n()).prop_map(|(f, to)| Event::MoveFolder(f, to)),
        1 => (n(), any::<bool>()).prop_map(|(f, on)| Event::HideFolder(f, on)),
        1 => n().prop_map(Event::RemoveFolder),
        1 => n().prop_map(Event::ExpireMessages),
        1 => Just(Event::ExpireFolders),
        9 => (n(), n(), n()).prop_map(|(what, m, other)| Event::Act(what, m, other)),
        2 => Just(Event::Undo),
        1 => n().prop_map(Event::NewFolder),
        2 => n().prop_map(Event::Trouble),
        4 => Just(Event::Refresh),
        5 => (0_u8..12).prop_map(Event::Run),
        1 => Just(Event::Restart),
    ]
}

fn pick(from: &[String], n: u8) -> Option<&String> {
    from.get(usize::from(n) % from.len().max(1))
}

/// The engine works while the user acts, so a folder deleted in the mailbox may leave the store between
/// two looks at it. One the mailbox still has must not.
fn assert_deleted(bench: &Bench, server: &str) {
    let there = bench.fake.mailbox().folders.contains_key(server);
    assert!(!there, "{server} left the store, but not the mailbox");
}

/// The user does something to messages shown here.
async fn act(bench: &Bench, what: u8, numbers: [u8; 2]) {
    let mut ids = Vec::new();
    let folders = bench.folders().await;
    for (server, folder) in &folders {
        match messages_if_there(&bench.store, folder.id).await {
            Some(found) => ids.extend(found.iter().map(|one| one.id)),
            None => assert_deleted(bench, server),
        }
    }
    ids.sort();
    if ids.is_empty() {
        return;
    }
    let chosen = numbers.map(|n| ids[usize::from(n) % ids.len()]);
    let places: Vec<_> = folders.values().map(|folder| folder.id).collect();
    let category = |name| CategoryName::new(name).unwrap();
    let action = match what % 12 {
        0 | 1 => MailAction::Read(what % 24 < 12),
        2 => MailAction::Flag(FlagChange::Set),
        3 => MailAction::Flag(FlagChange::Clear),
        4 => MailAction::Categories {
            add: vec![category("Red")],
            remove: vec![category("Blue")],
        },
        5 => MailAction::Focus(Classification::Other),
        6 => MailAction::Archive,
        7 => MailAction::Delete,
        8 => MailAction::Junk,
        9 => MailAction::NotJunk,
        _ => MailAction::MoveTo(places[usize::from(what) % places.len()]),
    };
    // Deleting for good is asked about, and here the answer is always no.
    let acted = bench
        .store
        .act(Chosen::Messages(chosen.to_vec()), action)
        .await;
    if let Err(StoreError::FolderNotFound { id }) = acted {
        let gone = folders.iter().find(|(_, folder)| folder.id == id).unwrap();
        return assert_deleted(bench, gone.0);
    }
    acted.unwrap();
    bench.changed();
}

/// What happens on this computer, or to the requests. Answers `false` for an event of the mailbox.
async fn happen_here(bench: &mut Bench, event: &Event) -> bool {
    match *event {
        Event::Refresh => bench.engine().refresh(),
        Event::Run(millis) => tokio::time::sleep(Duration::from_millis(millis.into())).await,
        Event::Restart => {
            bench.stop().await;
            bench.start();
        }
        Event::Act(what, m, other) => act(bench, what, [m, other]).await,
        Event::Undo => {
            bench.store.undo(None).await.unwrap();
            bench.changed();
        }
        Event::NewFolder(n) => {
            let name = format!("Made {}", n % 3);
            // The same name again is refused; an account without a folder list has no place for one.
            let _ = bench
                .store
                .create_folder(bench.account, None, name, None)
                .await;
            bench.changed();
        }
        Event::Trouble(kind) => {
            let mut mailbox = bench.fake.mailbox();
            match kind % 4 {
                0 => mailbox.write_fails("", 1, Trouble::DoneButFailed),
                1 => mailbox.write_fails("", 1, Trouble::Refused(403, "ErrorAccessDenied")),
                2 => mailbox.fail("$batch", 1, error(503, "ErrorServerBusy")),
                _ => mailbox.fail("$batch", 3, error(504, "ErrorTimeout")),
            }
        }
        _ => return false,
    }
    true
}

async fn happen(bench: &mut Bench, event: Event, serial: &mut u32) {
    if happen_here(bench, &event).await {
        return;
    }
    *serial += 1;
    let mut mailbox = bench.fake.mailbox();
    let messages: Vec<String> = mailbox.messages.keys().cloned().collect();
    let folders: Vec<String> = mailbox.folders.keys().cloned().collect();
    // The folders a user can do something to.
    let own: Vec<String> = folders
        .iter()
        .filter(|id| id.starts_with("own"))
        .cloned()
        .collect();
    match event {
        Event::Arrive(f) => {
            let folder = pick(&folders, f).unwrap();
            mailbox.add_message(&format!("m{serial}"), folder, *serial);
        }
        Event::Read(m, on) => {
            if let Some(id) = pick(&messages, m) {
                mailbox.read(id, on);
            }
        }
        Event::Flag(m, on) => {
            if let Some(id) = pick(&messages, m) {
                mailbox.flag(id, on);
            }
        }
        Event::Rename(m) => {
            if let Some(id) = pick(&messages, m) {
                mailbox.rename(id, &format!("Changed {serial}"));
            }
        }
        Event::Move(m, f) => {
            if let (Some(id), Some(folder)) = (pick(&messages, m), pick(&folders, f)) {
                mailbox.move_message(id, folder);
            }
        }
        Event::Delete(m) => {
            if let Some(id) = pick(&messages, m) {
                mailbox.delete(id);
            }
        }
        Event::AddFolder(f) => {
            let parent = pick(&folders, f).unwrap();
            mailbox.add_folder(&format!("own{serial}"), parent);
        }
        Event::RenameFolder(f) => {
            if let Some(id) = pick(&own, f) {
                mailbox.change_folder(id, |folder| folder.name = format!("Name {serial}"));
            }
        }
        Event::MoveFolder(f, to) => {
            if let (Some(id), Some(to)) = (pick(&own, f), pick(&folders, to))
                && !mailbox.is_under(to, id)
            {
                mailbox.change_folder(id, |folder| to.clone_into(&mut folder.parent));
            }
        }
        Event::HideFolder(f, on) => {
            if let Some(id) = pick(&own, f) {
                mailbox.change_folder(id, |folder| folder.hidden = on);
            }
        }
        Event::RemoveFolder(f) => {
            if let Some(id) = pick(&own, f) {
                mailbox.remove_folder(id);
            }
        }
        Event::ExpireMessages(f) => {
            let folder = pick(&folders, f).unwrap();
            mailbox.expire(Some(folder));
        }
        Event::ExpireFolders => mailbox.expire(None),
        // Done above.
        Event::Refresh
        | Event::Run(_)
        | Event::Restart
        | Event::Act(..)
        | Event::Undo
        | Event::NewFolder(_)
        | Event::Trouble(_) => {}
    }
}

/// Each case is a whole mailbox and several engines, so there are fewer than elsewhere, unless
/// `PROPTEST_CASES` asks for more.
fn config() -> Config {
    let asked = std::env::var_os("PROPTEST_CASES").is_some();
    let default = Config::default();
    Config {
        cases: if asked { default.cases } else { 32 },
        max_shrink_iters: 200,
        ..default
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn the_store_ends_up_like_the_mailbox(
        before in proptest::collection::vec(event(), 0..25),
        after in proptest::collection::vec(event(), 0..60),
        page in 1_usize..6,
        partial: bool,
        bare_arrivals: bool,
        repeats: bool,
    ) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut bench = Bench::new().await;
                {
                    let mut mailbox = bench.fake.mailbox();
                    mailbox.page = page;
                    mailbox.partial = partial;
                    mailbox.bare_arrivals = bare_arrivals;
                    mailbox.mentions = if repeats {
                        Mentions::EachTime
                    } else {
                        Mentions::Once
                    };
                }
                let mut serial = 0;
                let is_change = |event: &Event| {
                    !matches!(event, Event::Refresh | Event::Run(_) | Event::Restart)
                };
                for event in before.into_iter().filter(is_change) {
                    happen(&mut bench, event, &mut serial).await;
                }
                bench.start();
                for event in after {
                    happen(&mut bench, event, &mut serial).await;
                }
                // One last look at everything, by an engine with nothing left to do before.
                bench.stop().await;
                bench.fake.mailbox().heal();
                bench.start();
                bench.up_to_date().await;
                bench.sent().await;
                bench.refresh().await;
                // What was moved from here is asked for when no page speaks of it.
                bench.refresh().await;
                bench.refresh().await;
                bench.assert_same().await;
                assert_eq!(bench.fake.mailbox().destroyed, [""; 0]);
                bench.stop().await;
            });
    }
}
