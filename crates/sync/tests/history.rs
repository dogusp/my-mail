//! Whatever happens in a mailbox, in whatever order the engine sees it, stopped and started at
//! any moment: the store ends up holding exactly what the mailbox holds.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::Bench;
use common::fake::Mentions;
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
        4 => Just(Event::Refresh),
        5 => (0_u8..12).prop_map(Event::Run),
        1 => Just(Event::Restart),
    ]
}

fn pick(from: &[String], n: u8) -> Option<&String> {
    from.get(usize::from(n) % from.len().max(1))
}

async fn happen(bench: &mut Bench, event: Event, serial: &mut u32) {
    match event {
        Event::Refresh => return bench.engine().refresh(),
        Event::Run(millis) => {
            return tokio::time::sleep(Duration::from_millis(millis.into())).await;
        }
        Event::Restart => {
            bench.stop().await;
            bench.start();
            return;
        }
        _ => {}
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
        Event::Refresh | Event::Run(_) | Event::Restart => {}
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
                bench.start();
                bench.up_to_date().await;
                bench.refresh().await;
                bench.assert_same().await;
                bench.stop().await;
            });
    }
}
