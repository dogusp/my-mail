//! Imports that run, against a server that does everything wrong.

use my_mail_provider::ErrorKind;
use my_mail_store::{ImportId, ImportResult};

use super::super::losses::ImportLossKind;
use super::super::wait::ImportReason;
use super::server::{FolderIds, MailIds, Plan, Server};
use super::*;

impl Bench {
    /// With a connection, and a clock on which a minute is 60 ms.
    async fn online() -> Self {
        Self::on(
            Shelf::default(),
            |_| Some(100 * GIB),
            Connectivity::Online,
            Clock::faster(1000),
        )
        .await
    }

    fn server(&self) -> Server {
        self.takers.server.clone()
    }

    async fn own(&self, import: ImportId) -> my_mail_store::Import {
        let imports = self.store.imports().await.unwrap();
        imports.into_iter().find(|own| own.id == import).unwrap()
    }

    /// Waits until an import is as `is` says.
    async fn until(
        &self,
        import: ImportId,
        is: impl Fn(&my_mail_store::Import) -> bool,
    ) -> my_mail_store::Import {
        let wait = async {
            loop {
                let own = self.own(import).await;
                if is(&own) {
                    return own;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        match tokio::time::timeout(PATIENCE, wait).await {
            Ok(own) => own,
            Err(late) => panic!("{late}: {:?}", self.own(import).await),
        }
    }

    async fn ends(&self, import: ImportId, state: ImportState) -> ImportResult {
        self.until(import, |own| own.state == state).await.result
    }

    async fn waits(&self, import: ImportId, reason: ImportReason) -> my_mail_store::Import {
        let is = |own: &my_mail_store::Import| own.reason.as_deref() == Some(reason.code());
        self.until(import, is).await
    }

    async fn losses(&self, import: ImportId) -> Vec<(String, Option<i64>)> {
        let losses = self.store.import_losses(import, 0, 100).await.unwrap();
        let losses = losses.into_iter();
        losses
            .map(|loss| (loss.loss.what, loss.loss.item))
            .collect()
    }

    /// A folder of the user's that is empty.
    async fn own_folder(&self, name: &str) -> my_mail_model::FolderId {
        let id = self.server().state().add_folder(name);
        named_folder(
            &self.store,
            self.accounts[0],
            &id,
            name,
            FolderRole::Regular,
        )
        .await
    }

    /// An import into a folder of the user's that is empty.
    async fn queued_into(&mut self, name: &str, text: &str) -> ImportId {
        let folder = self.own_folder(name).await;
        self.queued_to(folder, "into.mbox", text).await
    }

    async fn queued_to(
        &mut self,
        folder: my_mail_model::FolderId,
        file: &str,
        text: &str,
    ) -> ImportId {
        let path = self.file(file, text);
        self.send(ImportCommand::Take {
            paths: vec![path],
            into: Some(folder),
        });
        self.what().await;
        self.send(ImportCommand::Continue);
        self.target(|target| target.account.is_some()).await;
        self.start();
        self.closed().await;
        self.store.imports().await.unwrap().last().unwrap().id
    }

    /// my-mail is ended from outside, in the middle of something.
    async fn kill(&mut self) {
        self.hub.abort();
        let _ = (&mut self.hub).await;
        let (inputs, events, hub) = start_hub(
            &self.store,
            &self.takers,
            &self.shelf,
            &self.mailboxes,
            &self.network,
            self.clock,
            |_| Some(100 * GIB),
        );
        (self.inputs, self.events, self.hub) = (inputs, events, hub);
    }
}

fn there(there: u64) -> ImportResult {
    ImportResult {
        there,
        ..ImportResult::default()
    }
}

/// So many are there, and of them so many were only found.
fn found(there: u64, unnamed: u64) -> ImportResult {
    ImportResult {
        there,
        unnamed,
        ..ImportResult::default()
    }
}

fn numbers(count: usize) -> Vec<String> {
    (0..count).map(|own| format!("{own}@example.com")).collect()
}

fn names(losses: &[(String, Option<i64>)]) -> Vec<&str> {
    losses.iter().map(|(what, _)| what.as_str()).collect()
}

#[tokio::test]
async fn everything_comes_in_once() {
    let mut bench = Bench::online().await;
    let import = bench.queued("a.mbox", &mails(5)).await;
    assert_eq!(bench.ends(import, ImportState::Done).await, there(5));
    let server = bench.server();
    let all = server.state().all();
    assert_eq!(all, [("Imported from a".to_owned(), numbers(5))]);
    let date = server.state().folders[0].mails[0].date;
    assert_eq!(date.unix_millis(), 1_393_841_520_000);
    assert_eq!(bench.losses(import).await, []);
    // What was prepared is gone.
    let directory = prepare::directory(&bench.store);
    let left = std::fs::read_dir(directory).unwrap().count();
    assert_eq!(left, 0);
    // The same file again is a whole copy, beside the first.
    let again = bench.queued("a.mbox", &mails(5)).await;
    assert_eq!(bench.ends(again, ImportState::Done).await, there(5));
    let all = server.state().all();
    assert_eq!(all[1], ("Imported from a 2".to_owned(), numbers(5)));
    bench.stop().await;
}

/// Ends my-mail at each step at the server, before it is done and after it, and lets it go on.
async fn killed_everywhere(
    set_up: impl Fn(&Server),
    text: &str,
    end: ImportState,
) -> (Vec<(String, Vec<String>)>, u32) {
    let mut step = 1;
    let mut whole = None;
    loop {
        let mut bench = Bench::online().await;
        let server = bench.server();
        set_up(&server);
        let removes = end == ImportState::Removed;
        if !removes {
            server.end_at(Some(step));
        }
        let import = bench.queued("a.mbox", text).await;
        if removes {
            bench.ends(import, ImportState::Done).await;
            server.end_at(Some(step));
            bench.send(ImportCommand::Remove(import));
        }
        let was_killed = tokio::select! {
            () = server.ended.notified() => true,
            _ = bench.ends(import, end) => false,
        };
        if was_killed {
            server.end_at(None);
            bench.kill().await;
        }
        let mut result = bench.ends(import, end).await;
        // Whose answer was cut off was only found afterwards.
        let unnamed = std::mem::take(&mut result.unnamed);
        assert!(
            unnamed == 0 || was_killed && unnamed <= 3,
            "ended at {step}"
        );
        let all = server.state().all();
        let losses = bench.losses(import).await;
        bench.stop().await;
        // What was about to go out may have gone: it is told as not certain, and never sent again.
        let unsure = std::mem::take(&mut result.unsure);
        let told = u64::try_from(losses.len()).unwrap();
        assert!(names(&losses).iter().all(|own| *own == "not_shown"));
        assert_eq!(told, unsure, "ended at {step}");
        assert!(unsure == 0 || was_killed && unsure <= 3, "ended at {step}");
        result.there += unsure;
        let own = (all, result);
        let whole = whole.get_or_insert_with(|| own.clone());
        assert_eq!(own.1, whole.1, "ended at {step}");
        if unsure == 0 {
            assert_eq!(own.0, whole.0, "ended at {step}");
        } else {
            // Exactly those are missing, and none is there twice.
            let lists = |all: &[(String, Vec<String>)]| -> Vec<(String, String)> {
                let mails = all.iter().flat_map(|(folder, mails)| {
                    mails.iter().map(|mail| (folder.clone(), mail.clone()))
                });
                mails.collect()
            };
            let mut left = lists(&whole.0);
            for mail in lists(&own.0) {
                let at = left.iter().position(|own| *own == mail);
                left.remove(at.unwrap_or_else(|| panic!("{mail:?} too many, ended at {step}")));
            }
            assert_eq!(left.len() as u64, unsure, "ended at {step}");
        }
        if !was_killed {
            return (whole.0.clone(), step);
        }
        step += 1;
    }
}

#[tokio::test]
async fn an_import_that_is_cut_off_anywhere_goes_on() {
    let (all, steps) = killed_everywhere(|_| {}, &mails(3), ImportState::Done).await;
    assert_eq!(all, [("Imported from a".to_owned(), numbers(3))]);
    // Facts, find, make, facts, three messages, look, count; each before and after.
    assert_eq!(steps, 2 * 9 + 1);
}

#[tokio::test]
async fn labels_that_are_folders_come_in_once_wherever_it_is_cut_off() {
    let set_up = |server: &Server| {
        let mut state = server.state();
        state.labels_are_folders = true;
        state.facts.search_lags = true;
        state.lag = 2;
    };
    let text = takeout(&["Inbox,Work", "Work/New,Inbox", "Inbox"]);
    let (all, steps) = killed_everywhere(set_up, &text, ImportState::Done).await;
    let numbers: usize = all.iter().map(|(_, mails)| mails.len()).sum();
    assert_eq!(numbers, 3);
    let mut folders: Vec<_> = all.iter().map(|(name, _)| name.as_str()).collect();
    folders.dedup();
    assert_eq!(folders.len(), all.len(), "{all:?}");
    assert!(folders.contains(&"Imported from a/Work"), "{all:?}");
    assert!(steps > 20, "{steps}");
}

#[tokio::test]
async fn it_is_taken_out_again_wherever_that_is_cut_off() {
    let (all, steps) = killed_everywhere(|_| {}, &mails(3), ImportState::Removed).await;
    assert_eq!(all, []);
    // Facts, remove, and the folder.
    assert_eq!(steps, 2 * 3 + 1);
}

#[tokio::test]
async fn a_lost_answer_brings_nothing_twice() {
    for (lags, lag) in [(false, 0), (true, 0), (true, 2)] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        {
            let mut state = server.state();
            state.facts.search_lags = lags;
            state.lag = lag;
            state.plans = [Plan::LoseAnswer, Plan::TakeSilently, Plan::LoseAnswer].into();
        }
        let import = bench.queued("a.mbox", &mails(4)).await;
        let result = bench.ends(import, ImportState::Done).await;
        // Only one was named by the server.
        assert_eq!(result, found(4, 3));
        assert_eq!(server.state().all()[0].1, numbers(4));
        assert_eq!(server.state().puts, 4);
        assert_eq!(bench.losses(import).await, []);
        bench.stop().await;
    }
}

#[tokio::test]
async fn one_that_is_there_twice_is_told() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().plans = [Plan::LoseAnswerTwice].into();
    let import = bench.queued("a.mbox", &mails(2)).await;
    assert_eq!(bench.ends(import, ImportState::Done).await, found(2, 1));
    assert_eq!(names(&bench.losses(import).await), ["twice"]);
    bench.stop().await;
}

/// It does not rest first, as one does that ended without a reason.
#[tokio::test]
async fn another_sign_in_is_used_at_once() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().is_held = true;
    let import = bench.queued("a.mbox", &mails(4)).await;
    server.reached.notified().await;
    let accounts = bench.accounts.map(|own| (own, Tokens::default()));
    bench.mailboxes.send_replace(accounts.into());
    // The hub has heard it when it answers.
    bench.send(ImportCommand::Query);
    bench.rows(|rows| rows.len() == 1).await;
    server.state().is_held = false;
    assert_eq!(bench.ends(import, ImportState::Done).await, there(4));
    bench.stop().await;
}

#[tokio::test]
async fn a_message_that_is_never_shown_is_not_certain_and_not_sent_again() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().always = Plan::LoseMessage;
    let import = bench.queued("a.mbox", &mails(1)).await;
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!((result.there, result.failed, result.unsure), (0, 0, 1));
    assert_eq!(server.state().puts, 1);
    assert_eq!(names(&bench.losses(import).await), ["not_shown"]);
    bench.send(ImportCommand::Query);
    let is_done = |rows: &[ImportRow]| rows.first().is_some_and(|own| own.ended.is_some());
    let expected = ImportUnsure {
        not_shown: 1,
        ..ImportUnsure::default()
    };
    let row = bench.rows(is_done).await.remove(0);
    assert_eq!(row.unsure, expected);
    assert_eq!(
        row.folder_id, None,
        "my-mail does not know the new folder yet"
    );
    bench.stop().await;
}

/// "Open the folder": the one the user chose at once, and a new one as soon as my-mail's list has it, also where the way in knows it by
/// another id.
#[tokio::test]
async fn the_folder_it_goes_into_is_known() {
    for has_other_id in [false, true] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        let old = bench.own_folder("Old").await;
        let into_old = bench.queued_to(old, "a.mbox", &mails(1)).await;
        bench.ends(into_old, ImportState::Done).await;
        let into_new = bench.queued("b.mbox", &mails(1)).await;
        bench.ends(into_new, ImportState::Done).await;
        let (id, name) = {
            let state = server.state();
            let new = state.folders.last().unwrap();
            (new.id.clone(), new.name.clone())
        };
        let folder_of = |rows: &[ImportRow], import| {
            let row = rows.iter().find(|row| row.import == import);
            row.map(|row| (row.ended.is_some(), row.folder_id))
        };
        bench.send(ImportCommand::Query);
        let are_done = |rows: &[ImportRow]| {
            folder_of(rows, into_old).is_some_and(|own| own.0)
                && folder_of(rows, into_new).is_some_and(|own| own.0)
        };
        let rows = bench.rows(are_done).await;
        assert_eq!(folder_of(&rows, into_old), Some((true, Some(old))));
        assert_eq!(folder_of(&rows, into_new), Some((true, None)));
        let id = if has_other_id {
            "another".to_owned()
        } else {
            id
        };
        let account = bench.accounts[0];
        let new = named_folder(&bench.store, account, &id, &name, FolderRole::Regular).await;
        bench.send(ImportCommand::Query);
        let is_known =
            |rows: &[ImportRow]| folder_of(rows, into_new).is_some_and(|own| own.1.is_some());
        let rows = bench.rows(is_known).await;
        assert_eq!(folder_of(&rows, into_new), Some((true, Some(new))));
        bench.stop().await;
    }
}

/// It takes all of them, or none, and answers to none: the import waits, and none is sent a second time.
#[tokio::test]
async fn a_server_that_answers_to_nothing_is_not_filled() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().always = Plan::LoseMessage;
    let import = bench.queued("a.mbox", &mails(30)).await;
    let own = bench.waits(import, ImportReason::Refusing).await;
    assert_eq!(own.state, ImportState::Waiting);
    server.state().always = Plan::Take;
    bench.send(ImportCommand::GoOn(import));
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!(result.there + result.unsure, 30);
    assert!(result.unsure >= 20);
    assert_eq!(server.state().puts, 30);
    bench.stop().await;
}

/// The server is still taking a message in when the import is paused, or my-mail ends: it is not seen at once, and never sent again.
#[tokio::test]
async fn what_arrives_after_a_pause_or_a_restart_is_in_once() {
    for (hidden, is_there) in [(1, true), (3, true), (99, false)] {
        for (pauses, crash) in [(true, false), (false, true), (false, false)] {
            let case = format!("{hidden}, {pauses}, {crash}");
            let mut bench = Bench::online().await;
            let server = bench.server();
            {
                let mut state = server.state();
                state.facts.senders = 1;
                state.plans = [Plan::TakeLate(hidden)].into();
                state.fail("find", ErrorKind::SignInAgain);
            }
            let import = bench.queued("a.mbox", &mails(3)).await;
            bench.waits(import, ImportReason::SignIn).await;
            if pauses {
                bench.send(ImportCommand::Pause(import));
                let is_paused = |own: &my_mail_store::Import| own.state == ImportState::Paused;
                bench.until(import, is_paused).await;
            } else if crash {
                bench.kill().await;
            } else {
                bench.restart().await;
            }
            bench.send(ImportCommand::GoOn(import));
            let result = bench.ends(import, ImportState::Done).await;
            let expected = (2 + u64::from(is_there), u64::from(!is_there), 0);
            let numbers = (result.there, result.unsure, result.failed);
            assert_eq!(numbers, expected, "{case}");
            assert_eq!(server.state().puts, 3, "{case}");
            assert_eq!(server.state().all()[0].1.len(), 3, "{case}");
            let told: &[&str] = if is_there { &[] } else { &["not_shown"] };
            assert_eq!(names(&bench.losses(import).await), told, "{case}");
            bench.stop().await;
        }
    }
}

#[tokio::test]
async fn what_the_server_does_not_take_is_named() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().facts.senders = 1;
    server.state().plans = [Plan::TooLarge, Plan::Refuse, Plan::Take].into();
    let import = bench.queued("a.mbox", &mails(3)).await;
    let result = bench.ends(import, ImportState::Done).await;
    // A refusal is heard twice: the second was taken the second time.
    assert_eq!((result.there, result.failed), (2, 1));
    assert_eq!(names(&bench.losses(import).await), ["too_large"]);
    bench.stop().await;
}

#[tokio::test]
async fn a_server_that_refuses_everything_is_not_believed() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().always = Plan::Refuse;
    let import = bench.queued("a.mbox", &mails(30)).await;
    let own = bench.waits(import, ImportReason::Refusing).await;
    assert_eq!(own.state, ImportState::Waiting);
    server.state().always = Plan::Take;
    bench.send(ImportCommand::GoOn(import));
    assert_eq!(bench.ends(import, ImportState::Done).await, there(30));
    assert_eq!(bench.losses(import).await, []);
    bench.stop().await;
}

#[tokio::test]
async fn a_folder_that_was_there_gets_only_what_it_lacks() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    let first = bench.queued("a.mbox", &mails(2)).await;
    bench.ends(first, ImportState::Done).await;
    let (id, name) = {
        let state = server.state();
        (state.folders[0].id.clone(), state.folders[0].name.clone())
    };
    let folder = named_folder(
        &bench.store,
        bench.accounts[0],
        &id,
        &name,
        FolderRole::Regular,
    )
    .await;
    let path = bench.file("b.mbox", mails(4));
    bench.send(ImportCommand::Take {
        paths: vec![path],
        into: Some(folder),
    });
    bench.what().await;
    bench.send(ImportCommand::Continue);
    bench.target(|target| target.account.is_some()).await;
    bench.start();
    bench.closed().await;
    let second = bench.store.imports().await.unwrap().last().unwrap().id;
    let result = bench.ends(second, ImportState::Done).await;
    assert_eq!((result.there, result.already), (2, 2));
    assert_eq!(server.state().all(), [(name.clone(), numbers(4))]);
    // Taking it out leaves the folder and what was there before.
    bench.send(ImportCommand::Remove(second));
    let result = bench.ends(second, ImportState::Removed).await;
    assert_eq!(result.removed, 2);
    assert_eq!(server.state().all(), [(name, numbers(2))]);
    bench.stop().await;
}

#[tokio::test]
async fn a_chosen_folder_is_found_by_its_names_where_ids_differ() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().has_own_ids = true;
    let folder = named_folder(
        &bench.store,
        bench.accounts[0],
        "other",
        "Old",
        FolderRole::Regular,
    )
    .await;
    let path = bench.file("b.mbox", mails(1));
    bench.send(ImportCommand::Take {
        paths: vec![path],
        into: Some(folder),
    });
    bench.what().await;
    bench.send(ImportCommand::Continue);
    bench.target(|target| target.account.is_some()).await;
    bench.start();
    bench.closed().await;
    let import = bench.store.imports().await.unwrap()[0].id;
    // It is not there.
    bench.waits(import, ImportReason::FolderGone).await;
    server.state().add_folder("Old");
    bench.send(ImportCommand::GoOn(import));
    assert_eq!(bench.ends(import, ImportState::Done).await, there(1));
    assert_eq!(server.state().all(), [("Old".to_owned(), numbers(1))]);
    bench.stop().await;
}

#[tokio::test]
async fn names_that_are_not_taken_get_others() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().add_folder("Imported from a");
    server.state().bad_names = vec!["Imported from a 2"];
    let import = bench.queued("a.mbox", &mails(1)).await;
    bench.ends(import, ImportState::Done).await;
    let all = server.state().all();
    assert_eq!(all[0], ("Folder".to_owned(), numbers(1)), "{all:?}");
    assert_eq!(all.len(), 2);
    bench.stop().await;
}

#[tokio::test]
async fn two_folders_whose_names_are_not_taken_stay_two() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().bad_names = vec!["Work", "Home"];
    let import = bench.queued("a.mbox", &takeout(&["Work", "Home"])).await;
    assert_eq!(bench.ends(import, ImportState::Done).await, there(2));
    let all = server.state().all();
    let counts: Vec<_> = all
        .iter()
        .map(|(name, mails)| (name.as_str(), mails.len()))
        .collect();
    let expected = [
        ("Imported from a", 0),
        ("Imported from a/Folder", 1),
        ("Imported from a/Folder 2", 1),
    ];
    assert_eq!(counts, expected);
    bench.stop().await;
}

/// Two with one number and something else in each: finding the one says nothing about the other.
#[tokio::test]
async fn a_message_is_not_taken_for_its_namesake() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().facts.senders = 1;
    server.state().plans = [Plan::Take, Plan::LoseMessage].into();
    let mail = mails(1);
    let text = format!("{mail}{}", mail.replace("text 0", "another text"));
    let import = bench.queued("a.mbox", &text).await;
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!((result.there, result.unsure), (1, 1));
    assert_eq!(server.state().folders[0].mails.len(), 1);
    assert_eq!(names(&bench.losses(import).await), ["not_shown"]);
    bench.stop().await;
}

#[tokio::test]
async fn each_reason_goes_on_in_its_way() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().plans = [Plan::Fail(ErrorKind::SignInAgain)].into();
    server.state().facts.senders = 1;
    let import = bench.queued("a.mbox", &mails(3)).await;
    bench.waits(import, ImportReason::SignIn).await;
    // It holds nobody up.
    let other = bench.queued("b.mbox", &mails(1)).await;
    bench.ends(other, ImportState::Done).await;
    assert_eq!(bench.own(import).await.state, ImportState::Waiting);
    // Signed in again, and then the connection goes, for good as far as the server says.
    let gone = way::Fault {
        kind: ErrorKind::Offline,
        after: Some(Duration::from_hours(1000)),
    };
    server.state().faults.insert("facts", [gone].into());
    let accounts = bench.accounts.map(|own| (own, Tokens::default()));
    bench.mailboxes.send_replace(accounts.into());
    bench.waits(import, ImportReason::Offline).await;
    bench.network.send_replace(Connectivity::Offline);
    // The mailbox fills up, which only the user can say anything about.
    server.state().plans = [Plan::Fail(ErrorKind::QuotaExceeded)].into();
    bench.network.send_replace(Connectivity::Online);
    bench.waits(import, ImportReason::ServerFull).await;
    // Being busy passes by itself.
    server.state().plans = [Plan::Fail(ErrorKind::Throttled), Plan::Take].into();
    bench.send(ImportCommand::GoOn(import));
    assert_eq!(bench.ends(import, ImportState::Done).await, there(3));
    bench.stop().await;
}

#[tokio::test]
async fn only_so_much_goes_in_each_day() {
    let mut bench = Bench::on(
        Shelf::default(),
        |_| Some(100 * GIB),
        Connectivity::Online,
        Clock::faster(20_000),
    )
    .await;
    let server = bench.server();
    // Two of them.
    server.state().facts.a_day = Some(200);
    let import = bench.queued("a.mbox", &mails(3)).await;
    let own = bench.waits(import, ImportReason::Daily).await;
    assert!(own.retry_at.is_some());
    assert!(server.state().puts < 3);
    // A day is four seconds here.
    assert_eq!(bench.ends(import, ImportState::Done).await, there(3));
    bench.stop().await;
}

#[tokio::test]
async fn the_user_can_pause_and_stop_it() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().is_held = true;
    let import = bench.queued("a.mbox", &mails(20)).await;
    server.reached.notified().await;
    bench.send(ImportCommand::Pause(import));
    bench
        .until(import, |own| own.state == ImportState::Paused)
        .await;
    server.state().is_held = false;
    // Another one comes to its end meanwhile, so nothing of this one goes on.
    let other = bench.queued("b.mbox", &mails(1)).await;
    bench.ends(other, ImportState::Done).await;
    let sent = server.state().puts;
    assert!(sent < 20, "{sent}");
    server.state().is_held = true;
    bench.send(ImportCommand::GoOn(import));
    server.reached.notified().await;
    bench
        .until(import, |own| own.state == ImportState::Running)
        .await;
    bench.send(ImportCommand::Stop(import));
    bench
        .until(import, |own| own.state == ImportState::Stopping)
        .await;
    server.state().is_held = false;
    let result = bench.ends(import, ImportState::Stopped).await;
    let here = server.state().folders[0].mails.len() as u64;
    assert_eq!(result.there, here);
    assert!(here < 20);
    // It was stopped with an answer missing: that is settled first.
    bench.send(ImportCommand::Remove(import));
    assert_eq!(bench.ends(import, ImportState::Removed).await.removed, here);
    assert_eq!(server.state().all().len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn one_that_is_stopped_settles_what_is_in_doubt() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    {
        let mut state = server.state();
        state.facts.senders = 1;
        state.plans = [Plan::LoseAnswer, Plan::Fail(ErrorKind::QuotaExceeded)].into();
    }
    let import = bench.queued("a.mbox", &mails(3)).await;
    bench.waits(import, ImportReason::ServerFull).await;
    bench.send(ImportCommand::Stop(import));
    let result = bench.ends(import, ImportState::Stopped).await;
    assert_eq!(result, found(1, 1));
    bench.stop().await;
}

/// An import that waits as the mailbox is full, with one message whose answer never came.
async fn with_one_unanswered() -> (Bench, ImportId) {
    let mut bench = Bench::online().await;
    let server = bench.server();
    {
        let mut state = server.state();
        state.facts.senders = 1;
        state.plans = [Plan::LoseAnswer].into();
        state.always = Plan::Fail(ErrorKind::QuotaExceeded);
    }
    let import = bench.queued("a.mbox", &mails(3)).await;
    (bench, import)
}

/// So many of the next searches fail: more than an import makes.
fn cannot_look(server: &Server, kind: ErrorKind) {
    let mut state = server.state();
    for _ in 0..50 {
        state.fail("find", kind);
    }
}

/// Whoever stopped it is asked for nothing any more: it ends, and says that it doesn't know.
#[tokio::test]
async fn one_that_is_stopped_does_not_wait_for_what_only_the_user_can_give() {
    for kind in [
        ErrorKind::SignInAgain,
        ErrorKind::PermissionMissing,
        ErrorKind::BlockedByAdmin,
    ] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        {
            let mut state = server.state();
            state.facts.senders = 1;
            state.plans = [Plan::LoseAnswer].into();
            state.always = Plan::Fail(ErrorKind::QuotaExceeded);
        }
        // Whether it looks before the mailbox is full or not until it is stopped: it can't.
        cannot_look(&server, kind);
        let import = bench.queued("a.mbox", &mails(3)).await;
        bench.until(import, |own| own.reason.is_some()).await;
        bench.send(ImportCommand::Stop(import));
        let result = bench.ends(import, ImportState::Stopped).await;
        assert_eq!(
            (result.there, result.failed, result.unsure),
            (0, 0, 1),
            "{kind:?}"
        );
        assert_eq!(names(&bench.losses(import).await), ["not_looked"]);
        assert_eq!(bench.own(import).await.reason, None);
        bench.stop().await;
    }
}

/// Nor is there a way to the account at all.
#[tokio::test]
async fn one_that_is_stopped_ends_without_a_way_to_its_account() {
    let (bench, import) = with_one_unanswered().await;
    cannot_look(&bench.server(), ErrorKind::ServiceUnavailable);
    bench.until(import, |own| own.reason.is_some()).await;
    *bench.takers.closed.lock().unwrap() = Some(ErrorKind::SignInAgain);
    bench.send(ImportCommand::Stop(import));
    let result = bench.ends(import, ImportState::Stopped).await;
    assert_eq!((result.there, result.failed, result.unsure), (0, 0, 1));
    assert_eq!(names(&bench.losses(import).await), ["not_looked"]);
    bench.stop().await;
}

/// A server that is only busy says how it stands sooner or later, and the number is right.
#[tokio::test]
async fn one_that_is_stopped_waits_for_a_busy_server() {
    let (bench, import) = with_one_unanswered().await;
    bench.waits(import, ImportReason::ServerFull).await;
    {
        let server = bench.server();
        let mut state = server.state();
        state.fail("find", ErrorKind::ServiceUnavailable);
        state.fail("find", ErrorKind::Throttled);
    }
    bench.send(ImportCommand::Stop(import));
    let result = bench.ends(import, ImportState::Stopped).await;
    assert_eq!(result, found(1, 1));
    bench.stop().await;
}

/// An earlier my-mail left it at that, or the sign-in ended while it was stopping: it does not stand there for ever.
#[tokio::test]
async fn one_that_stands_at_stopping_goes_on_by_itself() {
    for reason in [
        ImportReason::SignIn,
        ImportReason::Permission,
        ImportReason::Blocked,
    ] {
        let (mut bench, import) = with_one_unanswered().await;
        bench.waits(import, ImportReason::ServerFull).await;
        bench.hub.abort();
        let wait = my_mail_store::ImportWait {
            reason: reason.code().to_owned(),
            retry_at: None,
        };
        let now = bench.clock.now();
        let stopping = ImportState::Stopping;
        let set = bench
            .store
            .set_import_state(import, stopping, Some(wait), now);
        assert!(set.await.unwrap());
        bench.kill().await;
        let result = bench.ends(import, ImportState::Stopped).await;
        assert_eq!(result, found(1, 1), "{reason:?}");
        bench.stop().await;
    }
}

#[tokio::test]
async fn what_the_server_forgot_is_told() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    // Before it looks back.
    server.state().fail("look", ErrorKind::SignInAgain);
    let import = bench.queued("a.mbox", &mails(6)).await;
    let own = bench.waits(import, ImportReason::SignIn).await;
    assert_eq!(own.state, ImportState::Checking);
    {
        let mut state = server.state();
        let mails = &mut state.folders[0].mails;
        mails.sort_by(|one, other| one.number.cmp(&other.number));
        // The first is gone, the second has another date and a new id, the third is there twice and has a new id, and the fourth is
        // another one now.
        mails.remove(0);
        mails[0].date = Timestamp::from_unix_millis(7);
        mails[0].id = "new1".to_owned();
        mails[1].id = "new2".to_owned();
        let mut twin = mails[1].clone();
        twin.id = "new3".to_owned();
        mails.push(twin);
        mails[2].id = "new4".to_owned();
        mails[2].sha256 = [9; 32];
        mails[3].flagged = true;
        state.miscounts = 1;
    }
    bench.send(ImportCommand::GoOn(import));
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!((result.there, result.failed, result.unsure), (4, 2, 0));
    let mut losses = bench.losses(import).await;
    losses.sort();
    assert_eq!(
        names(&losses),
        ["flag", "other_date", "twice", "vanished", "vanished"]
    );
    bench.stop().await;
}

#[tokio::test]
async fn a_folder_with_fewer_than_came_in_is_named() {
    for (miscounts, expected) in [(1, Vec::new()), (2, vec!["fewer"])] {
        let mut bench = Bench::online().await;
        bench.server().state().miscounts = miscounts;
        let import = bench.queued("a.mbox", &mails(2)).await;
        assert_eq!(bench.ends(import, ImportState::Done).await, there(2));
        assert_eq!(names(&bench.losses(import).await), expected);
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_search_that_is_behind_is_waited_for() {
    // It sees them the second time, or never.
    for (lag, expected) in [(1, (2, 0)), (99, (0, 2))] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        {
            let mut state = server.state();
            state.facts.search_lags = true;
            state.lag = lag;
            state.always = Plan::TakeSilently;
        }
        let import = bench.queued("a.mbox", &mails(2)).await;
        let result = bench.ends(import, ImportState::Done).await;
        assert_eq!((result.there, result.unsure), expected);
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_folder_that_is_gone_is_made_anew_when_the_user_says_so() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().facts.senders = 1;
    server.state().plans = [Plan::Take, Plan::Fail(ErrorKind::QuotaExceeded)].into();
    let import = bench.queued("a.mbox", &mails(3)).await;
    bench.waits(import, ImportReason::ServerFull).await;
    server.state().folders.clear();
    bench.send(ImportCommand::GoOn(import));
    bench.waits(import, ImportReason::FolderGone).await;
    bench.send(ImportCommand::NewFolder(import));
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!((result.there, result.failed), (2, 1));
    let all = server.state().all();
    // What the user threw away with the folder does not come back, and nobody says that it is there.
    assert_eq!((all.len(), all[0].1.len()), (1, 2), "{all:?}");
    assert_eq!(names(&bench.losses(import).await), ["vanished"]);
    bench.stop().await;
}

/// Whenever the folder goes at the end, before a message was looked at or after it.
#[tokio::test]
async fn what_went_with_its_folder_is_not_there() {
    for (step, plan) in [
        ("look", Plan::Take),
        ("find", Plan::TakeSilently),
        ("count", Plan::Take),
    ] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        server.state().always = plan;
        server.state().fail(step, ErrorKind::SignInAgain);
        let import = bench.queued("a.mbox", &mails(3)).await;
        let own = bench.waits(import, ImportReason::SignIn).await;
        assert_eq!(own.state, ImportState::Checking, "{step}");
        server.state().folders.clear();
        bench.send(ImportCommand::GoOn(import));
        let result = bench.ends(import, ImportState::Done).await;
        assert_eq!((result.there, result.failed), (0, 3), "{step}");
        assert_eq!(names(&bench.losses(import).await), ["vanished"; 3]);
        bench.stop().await;
    }
}

/// One that waits and is stopped ends at once only when there is nothing to look at, or no way to.
#[tokio::test]
async fn what_came_in_is_looked_at_before_a_stopped_import_ends() {
    for (first, is_offline, ends_at_once) in [
        (Plan::Take, false, false),
        (Plan::Take, true, true),
        (Plan::TooLarge, false, true),
    ] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        server.state().facts.senders = 1;
        server.state().plans = [first, Plan::Fail(ErrorKind::QuotaExceeded)].into();
        let import = bench.queued("a.mbox", &mails(2)).await;
        bench.waits(import, ImportReason::ServerFull).await;
        bench.hub.abort();
        let _ = (&mut bench.hub).await;
        let now = bench.clock.now();
        let stopping = ImportState::Stopping;
        let set = bench.store.set_import_state(import, stopping, None, now);
        assert!(set.await.unwrap());
        let ended = check::end_stopping(&bench.store, import, is_offline, now);
        assert_eq!(ended.await.unwrap(), ends_at_once, "{first:?} {is_offline}");
        let state = bench.own(import).await.state;
        assert_eq!(state == ImportState::Stopped, ends_at_once);
        bench.store.close().await.unwrap();
    }
}

/// The new folder has the name of the old one, and by it the id: what is in it says nothing about what was in the other.
#[tokio::test]
async fn a_new_folder_does_not_stand_for_the_old_one() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    {
        let mut state = server.state();
        state.folder_ids = FolderIds::Names;
        state.facts.senders = 1;
        state.plans = [Plan::Take, Plan::Fail(ErrorKind::QuotaExceeded)].into();
    }
    let import = bench.queued("a.mbox", &mails(3)).await;
    bench.waits(import, ImportReason::ServerFull).await;
    // It was looked at, and all was well.
    let database = rusqlite::Connection::open(bench.store.path()).unwrap();
    let seen = "UPDATE import_items SET is_seen = 1 WHERE state = 'there'";
    assert_eq!(database.execute(seen, []).unwrap(), 1);
    drop(database);
    let id = server.state().folders[0].id.clone();
    server.state().folders.clear();
    bench.send(ImportCommand::GoOn(import));
    bench.waits(import, ImportReason::FolderGone).await;
    bench.send(ImportCommand::NewFolder(import));
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!(server.state().folders[0].id, id);
    assert_eq!((result.there, result.failed), (2, 1));
    assert_eq!(names(&bench.losses(import).await), ["vanished"]);
    bench.stop().await;
}

#[tokio::test]
async fn an_import_that_is_stopped_says_what_went_with_its_folder() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().facts.senders = 1;
    server.state().plans = [Plan::Take, Plan::Fail(ErrorKind::QuotaExceeded)].into();
    let import = bench.queued("a.mbox", &mails(3)).await;
    bench.waits(import, ImportReason::ServerFull).await;
    server.state().folders.clear();
    bench.send(ImportCommand::GoOn(import));
    bench.waits(import, ImportReason::FolderGone).await;
    bench.send(ImportCommand::Stop(import));
    let result = bench.ends(import, ImportState::Stopped).await;
    assert_eq!((result.there, result.failed), (0, 1));
    assert_eq!(names(&bench.losses(import).await), ["vanished"]);
    bench.stop().await;
}

/// It is looked for again, at a server that knows at once and at one that is behind.
#[tokio::test]
async fn a_message_that_appears_late_is_in_once() {
    for (lags, hidden) in [(false, 1), (false, 3), (true, 2), (true, 5)] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        {
            let mut state = server.state();
            state.facts.search_lags = lags;
            state.plans = [Plan::TakeLate(hidden)].into();
        }
        let import = bench.queued("a.mbox", &mails(3)).await;
        assert_eq!(bench.ends(import, ImportState::Done).await, found(3, 1));
        assert_eq!(server.state().puts, 3);
        assert_eq!(server.state().all()[0].1.len(), 3, "{hidden}");
        assert_eq!(bench.losses(import).await, [], "{hidden}");
        assert_eq!(server.state().bins, []);
        bench.stop().await;
    }
}

/// What the user does with a message while the import still looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meanwhile {
    /// Copies it, and stars the copy.
    Copies,
    /// Stars the one that was put there.
    Stars,
    /// Labels the one that was put there.
    Labels,
    /// Moves the one the server named to another folder.
    Moves,
}

/// Nothing is taken out after any send that did not come through, whatever the user did; and it is told only when nobody can say.
#[tokio::test]
async fn what_the_user_did_meanwhile_is_never_undone() {
    use Meanwhile::{Copies, Labels, Moves, Stars};
    let full = Plan::Fail(ErrorKind::QuotaExceeded);
    for first in [Plan::Refuse, full, Plan::TakeLate(1)] {
        for meanwhile in [Copies, Stars, Labels, Moves] {
            let case = format!("{first:?}, {meanwhile:?}");
            let mut bench = Bench::online().await;
            let server = bench.server();
            {
                let mut state = server.state();
                state.facts.senders = 1;
                state.plans = [first].into();
                state.mail_ids = MailIds::Lasting;
                state.fail("look", ErrorKind::SignInAgain);
            }
            let import = bench.queued("a.mbox", &mails(1)).await;
            if first == full {
                bench.waits(import, ImportReason::ServerFull).await;
                bench.send(ImportCommand::GoOn(import));
            }
            let own = bench.waits(import, ImportReason::SignIn).await;
            assert_eq!(own.state, ImportState::Checking, "{case}");
            let is_late = matches!(first, Plan::TakeLate(_));
            let before = {
                let mut state = server.state();
                let elsewhere = state.add_folder("Elsewhere");
                let mails = &mut state.folders[0].mails;
                assert_eq!(mails.len(), 1, "{case}");
                let ours = mails.last_mut().unwrap();
                match meanwhile {
                    Copies => {
                        let mut copy = ours.clone();
                        copy.id = "copy".to_owned();
                        copy.flagged = true;
                        mails.push(copy);
                    }
                    Stars => ours.flagged = true,
                    Labels => ours.labels.push("Kept".to_owned()),
                    Moves => {
                        let ours = mails.pop().unwrap();
                        let folder = state.folders.iter_mut().find(|own| own.id == elsewhere);
                        folder.unwrap().mails.push(ours);
                    }
                }
                state.all()
            };
            bench.send(ImportCommand::GoOn(import));
            let result = bench.ends(import, ImportState::Done).await;
            assert_eq!(server.state().all(), before, "{case}");
            assert_eq!(server.state().bins, [], "{case}");
            let losses = bench.losses(import).await;
            // One the user moved away is not in its folder any more.
            let is_there = meanwhile != Moves;
            let expected = (u64::from(is_there), u64::from(!is_there));
            assert_eq!((result.there, result.failed), expected, "{case}");
            let is_twice = is_late && meanwhile == Copies;
            let told = names(&losses).contains(&"twice");
            assert_eq!(told, is_twice, "{case}: {losses:?}");
            bench.stop().await;
        }
    }
}

/// A full mailbox and other things of the account's cost a message none of its tries.
#[tokio::test]
async fn a_full_mailbox_is_no_try() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    let full = Plan::Fail(ErrorKind::QuotaExceeded);
    server.state().plans = [full, full, Plan::Refuse].into();
    let import = bench.queued("a.mbox", &mails(1)).await;
    for puts in 1..=2 {
        let is_full = |own: &my_mail_store::Import| own.state == ImportState::Waiting;
        bench.until(import, is_full).await;
        assert_eq!(server.state().puts, puts);
        bench.send(ImportCommand::GoOn(import));
        let goes_on = async {
            while server.state().puts == puts {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::time::timeout(PATIENCE, goes_on).await.unwrap();
    }
    assert_eq!(bench.ends(import, ImportState::Done).await, there(1));
    assert_eq!(server.state().puts, 4);
    bench.stop().await;
}

/// It was looked for three times in vain, and only the look at the end sees it.
#[tokio::test]
async fn what_arrived_late_is_not_told_as_not_certain() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().plans = [Plan::TakeLate(3)].into();
    let import = bench.queued("a.mbox", &mails(1)).await;
    assert_eq!(bench.ends(import, ImportState::Done).await, found(1, 1));
    assert_eq!(server.state().puts, 1);
    assert_eq!(bench.losses(import).await, []);
    bench.stop().await;
}

/// The same with a search that is behind: it is asked again, and only when it never shows the message nobody knows.
#[tokio::test]
async fn a_search_that_is_behind_is_asked_again_for_what_is_missing() {
    // Three looks after it was sent, and one at the end that is in vain.
    for (hidden, expected, told) in [(4, (1, 0), vec![]), (99, (0, 1), vec!["not_shown"])] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        {
            let mut state = server.state();
            state.facts.search_lags = true;
            state.plans = [Plan::TakeLate(hidden)].into();
            state.always = Plan::LoseMessage;
        }
        let import = bench.queued("a.mbox", &mails(1)).await;
        let result = bench.ends(import, ImportState::Done).await;
        assert_eq!((result.there, result.unsure), expected, "{hidden}");
        assert_eq!(result.failed, 0);
        assert_eq!(server.state().puts, 1);
        assert_eq!(names(&bench.losses(import).await), told, "{hidden}");
        bench.stop().await;
    }
}

/// The server took it, did not show it, and shows it before the end.
#[tokio::test]
async fn what_was_hidden_for_a_while_is_not_told_as_missing() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().fail("count", ErrorKind::SignInAgain);
    let import = bench.queued("a.mbox", &mails(2)).await;
    bench.waits(import, ImportReason::SignIn).await;
    let mail = server.state().folders[0].mails.remove(0);
    server.state().fail("count", ErrorKind::SignInAgain);
    let database = rusqlite::Connection::open(bench.store.path()).unwrap();
    let unseen = "UPDATE import_items SET is_seen = 0";
    assert_eq!(database.execute(unseen, []).unwrap(), 2);
    drop(database);
    bench.send(ImportCommand::GoOn(import));
    let missing = async {
        while bench.losses(import).await.is_empty() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::time::timeout(PATIENCE, missing).await.unwrap();
    assert_eq!(names(&bench.losses(import).await), ["vanished"]);
    bench.waits(import, ImportReason::SignIn).await;
    server.state().folders[0].mails.push(mail);
    bench.send(ImportCommand::GoOn(import));
    assert_eq!(bench.ends(import, ImportState::Done).await, there(2));
    assert_eq!(bench.losses(import).await, []);
    bench.stop().await;
}

/// An import with one message that is in, and one the server never answered to, which waits at the look at the end.
async fn with_one_in_doubt() -> (Bench, ImportId) {
    let mut bench = Bench::online().await;
    let server = bench.server();
    {
        let mut state = server.state();
        state.facts.senders = 1;
        state.plans = [Plan::Take].into();
        state.always = Plan::LoseMessage;
        state.fail("look", ErrorKind::SignInAgain);
    }
    let import = bench.queued("a.mbox", &mails(2)).await;
    let own = bench.waits(import, ImportReason::SignIn).await;
    assert_eq!(own.state, ImportState::Checking);
    assert_eq!(names(&bench.losses(import).await), ["not_shown"]);
    // As one that went with its folder each time, and whose last send was not answered: it is told as missing.
    let database = rusqlite::Connection::open(bench.store.path()).unwrap();
    let missing = "UPDATE import_items SET state = 'failed' WHERE state = 'unsure'";
    assert_eq!(database.execute(missing, []).unwrap(), 1);
    let told = "UPDATE import_losses SET what = 'no_answer'";
    assert_eq!(database.execute(told, []).unwrap(), 1);
    drop(database);
    (bench, import)
}

/// The user stops it, and the last look fails: nobody knows whether it is missing. When the look can be had, it is.
#[tokio::test]
async fn what_could_not_be_looked_for_is_not_told_as_missing() {
    for (works, numbers, losses) in [
        (false, (1, 0, 1), "not_looked"),
        (true, (1, 1, 0), "no_answer"),
    ] {
        let (bench, import) = with_one_in_doubt().await;
        if !works {
            bench.server().state().fail("look", ErrorKind::SignInAgain);
        }
        bench.send(ImportCommand::Stop(import));
        let result = bench.ends(import, ImportState::Stopped).await;
        assert_eq!((result.there, result.failed, result.unsure), numbers);
        assert_eq!(names(&bench.losses(import).await), [losses]);
        bench.stop().await;
    }
}

/// Without a connection it ends at once, and says that it doesn't know.
#[tokio::test]
async fn one_that_is_stopped_offline_does_not_say_what_is_missing() {
    for is_offline in [true, false] {
        let (mut bench, import) = with_one_in_doubt().await;
        bench.hub.abort();
        let _ = (&mut bench.hub).await;
        // Only what is in doubt is left to be looked for.
        let database = rusqlite::Connection::open(bench.store.path()).unwrap();
        let gone = "UPDATE import_items SET state = 'already' WHERE state = 'there'";
        assert_eq!(database.execute(gone, []).unwrap(), 1);
        drop(database);
        let now = bench.clock.now();
        let set = bench
            .store
            .set_import_state(import, ImportState::Stopping, None, now);
        assert!(set.await.unwrap());
        let ended = check::end_stopping(&bench.store, import, is_offline, now).await;
        assert_eq!(ended.unwrap(), is_offline);
        let told = if is_offline {
            "not_looked"
        } else {
            "no_answer"
        };
        assert_eq!(names(&bench.losses(import).await), [told]);
        let result = bench.own(import).await.result;
        assert_eq!(result.unsure, u64::from(is_offline));
        bench.store.close().await.unwrap();
    }
}

#[tokio::test]
async fn one_too_many_does_not_hide_one_that_is_missing() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().plans = [Plan::LoseAnswerTwice].into();
    server.state().miscounts = 2;
    let import = bench.queued_into("Old", &mails(3)).await;
    assert_eq!(bench.ends(import, ImportState::Done).await, found(3, 1));
    assert_eq!(server.state().all()[0].1.len(), 4);
    assert_eq!(names(&bench.losses(import).await), ["twice", "fewer"]);
    bench.stop().await;
}

/// The import is taken out again: of several that are the same nobody can say which came with it, and one can be the user's.
#[tokio::test]
async fn one_of_several_is_not_taken_out_on_a_guess() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    // The server never named one of them.
    server.state().plans = [Plan::LoseAnswerTwice].into();
    let import = bench.queued("a.mbox", &mails(1)).await;
    bench.ends(import, ImportState::Done).await;
    assert_eq!(server.state().folders[0].mails.len(), 2);
    bench.send(ImportCommand::Remove(import));
    let result = bench.ends(import, ImportState::Removed).await;
    assert_eq!(result.removed, 0);
    assert_eq!(server.state().folders[0].mails.len(), 2);
    bench.stop().await;
}

/// Two imports of the same mail into the same folder: the second one runs while the first one waits, with a message of which nobody knows
/// whether it arrived. Nothing is in twice, and neither takes the other one's for its own.
#[tokio::test]
async fn two_imports_into_one_folder_do_not_get_into_each_others_way() {
    for plan in [Plan::LoseMessage, Plan::LoseAnswer] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        {
            let mut state = server.state();
            state.facts.senders = 1;
            let full = Plan::Fail(ErrorKind::QuotaExceeded);
            state.plans = [Plan::Take, plan, full].into();
        }
        let folder = bench.own_folder("Old").await;
        let first = bench.queued_to(folder, "first.mbox", &mails(4)).await;
        bench.waits(first, ImportReason::ServerFull).await;
        let second = bench.queued_to(folder, "second.mbox", &mails(4)).await;
        let result = bench.ends(second, ImportState::Done).await;
        assert_eq!(result.there + result.already, 4);
        bench.send(ImportCommand::GoOn(first));
        let result = bench.ends(first, ImportState::Done).await;
        // The one that is there is the other import's: whether its own arrived is not certain.
        let unsure = u64::from(plan == Plan::LoseMessage);
        assert_eq!(result.unsure, unsure, "{plan:?}");
        assert_eq!(result.there + result.already, 4 - unsure, "{plan:?}");
        assert_eq!(server.state().all()[0].1, numbers(4), "{plan:?}");
        assert_eq!(bench.losses(first).await.len() as u64, unsure);
        assert_eq!(bench.losses(second).await, []);
        // Each takes out what the server named to it.
        bench.send(ImportCommand::Remove(first));
        let gone = bench.ends(first, ImportState::Removed).await.removed;
        assert_eq!(gone, result.there - result.unnamed);
        assert_eq!(result.unnamed, u64::from(plan == Plan::LoseAnswer));
        let left = server.state().folders[0].mails.len() as u64;
        assert_eq!(left, 4 - gone);
        let of_second = bench.own(second).await.result.there;
        assert_eq!(of_second + result.unnamed, left);
        bench.stop().await;
    }
}

/// Only a folder that was made for the import goes with it, though the other one is empty then too.
#[tokio::test]
async fn a_folder_of_the_users_stays_when_all_is_taken_out() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    let import = bench.queued_into("Old", &mails(2)).await;
    bench.ends(import, ImportState::Done).await;
    bench.send(ImportCommand::Remove(import));
    let result = bench.ends(import, ImportState::Removed).await;
    assert_eq!(result.removed, 2);
    assert_eq!(server.state().all(), [("Old".to_owned(), vec![])]);
    bench.stop().await;
}

/// More were chosen than anybody knows an outcome of.
#[tokio::test]
async fn numbers_that_do_not_add_up_are_told() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().fail("count", ErrorKind::SignInAgain);
    let import = bench.queued("a.mbox", &mails(2)).await;
    bench.waits(import, ImportReason::SignIn).await;
    let database = rusqlite::Connection::open(bench.store.path()).unwrap();
    let changed = database.execute("UPDATE imports SET chosen = 7", []);
    assert_eq!(changed.unwrap(), 1);
    drop(database);
    bench.send(ImportCommand::GoOn(import));
    assert_eq!(bench.ends(import, ImportState::Done).await, there(2));
    let losses = bench.store.import_losses(import, 0, 100).await.unwrap();
    let losses: Vec<_> = losses.into_iter().map(|own| own.loss).collect();
    let [loss] = &losses[..] else {
        panic!("{losses:?}");
    };
    assert_eq!((loss.what.as_str(), loss.count), ("not_counted", Some(5)));
    bench.stop().await;
}

/// The messages a my-mail that was ended had prepared are private.
#[tokio::test]
async fn what_was_prepared_before_a_crash_is_removed_at_the_start() {
    let mut bench = Bench::new().await;
    let directory = prepare::directory(&bench.store);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("left"), "a message").unwrap();
    bench.restart().await;
    // The rows are shown before, as it can take long.
    let is_gone = async {
        while directory.exists() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    };
    tokio::time::timeout(PATIENCE, is_gone).await.unwrap();
    bench.stop().await;
}

#[tokio::test]
async fn a_file_that_changed_can_be_looked_through_again() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().facts.senders = 1;
    server.state().plans = [Plan::Take, Plan::Fail(ErrorKind::QuotaExceeded)].into();
    let import = bench.queued("a.mbox", &mails(3)).await;
    bench.waits(import, ImportReason::ServerFull).await;
    let (id, name) = {
        let state = server.state();
        (state.folders[0].id.clone(), state.folders[0].name.clone())
    };
    // The sync has found the folder by now.
    named_folder(
        &bench.store,
        bench.accounts[0],
        &id,
        &name,
        FolderRole::Regular,
    )
    .await;
    bench.file("a.mbox", mails(4));
    bench.send(ImportCommand::GoOn(import));
    bench.waits(import, ImportReason::FileChanged).await;
    bench.send(ImportCommand::LookAgain(import));
    bench.what().await;
    bench.send(ImportCommand::Continue);
    let target = bench.target(|target| target.account.is_some()).await;
    assert_eq!(target.account, Some(bench.accounts[0]));
    // The old one waits until the new one begins.
    assert_eq!(bench.own(import).await.state, ImportState::Waiting);
    bench.start();
    bench.closed().await;
    let again = bench.store.imports().await.unwrap().last().unwrap().id;
    let result = bench.ends(again, ImportState::Done).await;
    assert_eq!((result.there, result.already), (3, 1));
    assert_eq!(bench.ends(import, ImportState::Stopped).await, there(1));
    assert_eq!(server.state().all(), [(name, numbers(4))]);
    bench.stop().await;
}

#[tokio::test]
async fn an_account_that_goes_stops_it_and_undo_brings_it_back() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().is_held = true;
    let import = bench.queued("a.mbox", &mails(4)).await;
    server.reached.notified().await;
    let [account, other] = bench.accounts;
    let store = bench.store.clone();
    store.set_removal_pending(account, true).await.unwrap();
    let all: Mailboxes<Tokens> = bench.mailboxes.borrow().clone();
    let one = all.iter().filter(|(own, _)| *own == other);
    let one: Mailboxes<Tokens> = one.cloned().collect();
    bench.mailboxes.send_replace(one);
    // Another one goes in, so the first does not run any more.
    let second = bench.file("b.mbox", mails(1));
    bench.take(&second);
    bench.what().await;
    bench.send(ImportCommand::Continue);
    bench.target(|target| target.account == Some(other)).await;
    bench.start();
    bench.closed().await;
    server.state().is_held = false;
    let second = store.imports().await.unwrap().last().unwrap().id;
    bench.ends(second, ImportState::Done).await;
    assert_eq!(server.state().puts, 1);
    store.set_removal_pending(account, false).await.unwrap();
    bench.mailboxes.send_replace(all);
    // Those that were about to go out may have gone.
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!(result.there + result.unsure, 4);
    assert_eq!(
        server.state().puts,
        1 + usize::try_from(result.there).unwrap()
    );
    assert_eq!(bench.losses(import).await.len() as u64, result.unsure);
    bench.stop().await;
}

#[tokio::test]
async fn taking_out_uses_the_bin_where_nothing_can_be_deleted() {
    for has_bin in [true, false] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        server.state().facts.can_delete = false;
        if has_bin {
            let account = bench.accounts[0];
            named_folder(
                &bench.store,
                account,
                "bin",
                "Bin",
                FolderRole::DeletedItems,
            )
            .await;
        }
        let import = bench.queued("a.mbox", &mails(3)).await;
        bench.ends(import, ImportState::Done).await;
        // The user has moved one of them.
        {
            let mut state = server.state();
            state.add_folder("Elsewhere");
            let moved = state.folders[0].mails.pop().unwrap();
            state.folders[1].mails.push(moved);
        }
        bench.send(ImportCommand::Remove(import));
        let result = bench.ends(import, ImportState::Removed).await;
        // Those that are not ours for certain any more, or that the server would not give up, are told apart from what was moved.
        let expected = if has_bin { (2, 1, 0) } else { (0, 3, 3) };
        assert_eq!((result.removed, result.there, result.unnamed), expected);
        let folders = server.state().folders.clone();
        let left: Vec<_> = folders.iter().map(|own| own.mails.len()).collect();
        assert_eq!(left, if has_bin { vec![1] } else { vec![2, 1] });
        let bin = has_bin.then(|| "bin".to_owned());
        let bins = server.state().bins.clone();
        assert_eq!(bins[0], bin);
        // It is tried again and again before they stay.
        assert_eq!(bins.len(), if has_bin { 1 } else { 11 });
        bench.stop().await;
    }
}

#[tokio::test]
async fn labels_come_along_where_they_are_no_folders() {
    let mut bench = Bench::online().await;
    let text = takeout(&["Inbox,Work", "Inbox"]);
    let import = bench.queued("a.mbox", &text).await;
    assert_eq!(bench.ends(import, ImportState::Done).await, there(2));
    assert_eq!(bench.losses(import).await, []);
    let folders = bench.server().state().folders.clone();
    let mut labels: Vec<_> = folders
        .iter()
        .flat_map(|folder| folder.mails.iter().map(|mail| mail.labels.clone()))
        .collect();
    labels.sort();
    assert_eq!(labels.iter().flatten().count(), 1, "{labels:?}");
    bench.stop().await;
}

#[tokio::test]
async fn labels_that_find_no_place_are_named() {
    let mut bench = Bench::online().await;
    bench.server().state().facts.keeps_labels = false;
    let import = bench.queued("a.mbox", &takeout(&["Inbox,Work"])).await;
    bench.ends(import, ImportState::Done).await;
    assert_eq!(
        names(&bench.losses(import).await),
        [ImportLossKind::Labels.code()]
    );
    // At Gmail one that does not take the name.
    let server = bench.server();
    server.state().facts.keeps_labels = true;
    server.state().labels_are_folders = true;
    server.state().bad_names = vec!["Imported from b/Work"];
    server.state().facts.senders = 1;
    server.state().plans = [Plan::Take, Plan::Fail(ErrorKind::QuotaExceeded)].into();
    let text = takeout(&["Inbox,Work", "Inbox,Work"]);
    let import = bench.queued("b.mbox", &text).await;
    // The second run knows that it was refused.
    bench.waits(import, ImportReason::ServerFull).await;
    bench.send(ImportCommand::GoOn(import));
    bench.ends(import, ImportState::Done).await;
    let folders = bench.store.import_folders(import).await.unwrap();
    let labels = folders.iter().filter(|own| run::is_label(own)).count();
    assert_eq!(labels, 1);
    let losses = bench.losses(import).await;
    assert!(
        names(&losses).iter().all(|what| *what == "labels"),
        "{losses:?}"
    );
    bench.stop().await;
}

/// The page reads the rows when a run begins; what the run makes of them later has to be said.
#[tokio::test]
async fn an_open_page_is_told_how_a_run_goes_on() {
    let clock = Clock::faster(100);
    let mut bench = Bench::on(
        Shelf::default(),
        |_| Some(100 * GIB),
        Connectivity::Online,
        clock,
    )
    .await;
    let server = bench.server();
    server.state().is_held = true;
    // It counts wrong once, and is asked again after a minute: 600 ms here.
    server.state().miscounts = 1;
    bench.queued("a.mbox", &mails(2)).await;
    bench.send(ImportCommand::Query);
    let stands = |state: ImportState| {
        move |rows: &[ImportRow]| rows.first().is_some_and(|row| row.state == state)
    };
    bench.rows(stands(ImportState::Running)).await;
    server.state().is_held = false;
    bench.rows(stands(ImportState::Checking)).await;
    bench.rows(stands(ImportState::Done)).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_screen_reader_hears_of_each_quarter() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().facts.senders = 1;
    server.state().is_held = true;
    let import = bench.queued("a.mbox", &mails(4)).await;
    bench.send(ImportCommand::Query);
    bench.rows(|rows| rows.len() == 1).await;
    server.state().is_held = false;
    let mut quarters = Vec::new();
    while quarters.len() < 4 {
        if let ImportEvent::Quarter {
            import: own,
            quarter,
        } = bench.event().await
        {
            assert_eq!(own, import);
            quarters.push(quarter);
        }
    }
    assert_eq!(quarters, [1, 2, 3, 4]);
    let rows = bench.rows(|rows| rows[0].state == ImportState::Done).await;
    assert_eq!((rows[0].result.there, rows[0].left), (4, None));
    bench.stop().await;
}

static ROOM: AtomicU64 = AtomicU64::new(0);

#[tokio::test]
async fn it_waits_for_room_on_this_computer() {
    ROOM.store(100 * GIB, Ordering::Relaxed);
    let mut bench = Bench::on(
        Shelf::default(),
        |_| Some(ROOM.load(Ordering::Relaxed)),
        Connectivity::Online,
        Clock::faster(1000),
    )
    .await;
    let server = bench.server();
    server.state().facts.senders = 1;
    server.state().is_held = true;
    let import = bench.queued("a.mbox", &mails(20)).await;
    server.reached.notified().await;
    ROOM.store(1, Ordering::Relaxed);
    server.state().is_held = false;
    let own = bench.waits(import, ImportReason::Disk).await;
    assert!(own.retry_at.is_some());
    ROOM.store(100 * GIB, Ordering::Relaxed);
    assert_eq!(bench.ends(import, ImportState::Done).await, there(20));
    bench.stop().await;
}

#[tokio::test]
async fn what_is_too_large_or_has_no_number_is_seen_to_before_it_is_sent() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().facts.largest = Some(300);
    let mut text = mails(1);
    text.push_str("From a@example.com Mon Mar  3 10:12:00 2014\nSubject: large\n\n");
    text.push_str(&"0123456789\n".repeat(50));
    text.push_str("\nFrom a@example.com Mon Mar  3 10:12:00 2014\nSubject: bare\n\ntext\n\n");
    let import = bench.queued("a.mbox", &text).await;
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!((result.there, result.failed), (2, 1));
    assert_eq!(server.state().puts, 2);
    let numbers = server.state().all().remove(0).1;
    assert!(numbers.iter().any(|own| own.ends_with("@import.invalid")));
    assert_eq!(names(&bench.losses(import).await), ["too_large"]);
    bench.stop().await;
}

#[tokio::test]
async fn the_sync_hears_where_something_came_in() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path().join("data")).await.unwrap();
    let account = add_account(&store, 1).await;
    let takers = Accounts::default();
    takers.can.lock().unwrap().insert(account, Can::Yes(FACTS));
    let server = takers.server.clone();
    let mailboxes = watch::Sender::new(vec![(account, Tokens::default())]);
    let network = watch::Sender::new(Connectivity::Online);
    let ((tx, rx), (mail, mut told)) = (mpsc::unbounded_channel(), mpsc::unbounded_channel());
    let opened = open(Parts {
        store: store.clone(),
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        mail: Some(mail),
        takers: takers.clone(),
        homes: Arc::new(NoHomes),
        files: Shelf::default(),
        free_space: |_| Some(100 * GIB),
        pace: Pace::default(),
        clock: Clock::faster(1000),
        events: EventSink::new(tx),
    });
    let mut bench = Bench {
        store,
        accounts: [account; 2],
        takers,
        shelf: Shelf::default(),
        mailboxes,
        network,
        clock: Clock::faster(1000),
        inputs: opened.inputs,
        events: Events::new(rx),
        hub: tokio::spawn(opened.run),
        files: tempfile::tempdir().unwrap(),
        _data: data,
    };
    let import = bench.queued("a.mbox", &mails(2)).await;
    bench.ends(import, ImportState::Done).await;
    let folder = server.state().folders[0].id.clone();
    let mut all = Vec::new();
    while !all.contains(&folder) {
        match told.recv().await.unwrap() {
            crate::mail::Input::Imported {
                account: own,
                folders,
            } => {
                assert_eq!(own, account);
                all.extend(folders.iter().map(|own| own.as_str().to_owned()));
            }
            _ => panic!("nothing else is told"),
        }
    }
    bench.stop().await;
}

// ----- Whose message is taken out? -----

/// What the first message looks like at the server once it came in.
async fn as_put() -> super::server::Mail {
    let mut bench = Bench::online().await;
    let folder = bench.own_folder("Old").await;
    let import = bench.queued_to(folder, "a.mbox", &mails(1)).await;
    bench.ends(import, ImportState::Done).await;
    let mail = bench.server().state().folders[0].mails[0].clone();
    bench.stop().await;
    mail
}

/// The user's own copy of it: every byte is the same.
fn users(mail: &super::server::Mail) -> super::server::Mail {
    let mut own = mail.clone();
    own.id = "users".to_owned();
    own.flagged = true;
    own
}

fn ids(server: &Server) -> Vec<String> {
    let state = server.state();
    state.folders[0]
        .mails
        .iter()
        .map(|mail| mail.id.clone())
        .collect()
}

async fn take_out(bench: &mut Bench, import: ImportId) -> u64 {
    bench.send(ImportCommand::Remove(import));
    bench.ends(import, ImportState::Removed).await.removed
}

/// The user's own copy was in the folder before the import, with the date of the day it was copied there.
#[tokio::test]
async fn a_message_from_before_the_import_stays() {
    let mail = as_put().await;
    let mut bench = Bench::online().await;
    let server = bench.server();
    let folder = bench.own_folder("Old").await;
    let mut own = users(&mail);
    own.date = Timestamp::from_unix_millis(1_600_000_000_000);
    server.state().folders[0].mails.push(own);
    server.state().plans = [Plan::LoseMessage].into();
    let import = bench.queued_to(folder, "a.mbox", &mails(1)).await;
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!(result, found(1, 1));
    assert_eq!(take_out(&mut bench, import).await, 0);
    assert_eq!(ids(&server), ["users"]);
    bench.stop().await;
}

/// The user puts it there while the import waits.
#[tokio::test]
async fn a_message_put_there_meanwhile_stays() {
    let mail = as_put().await;
    let mut bench = Bench::online().await;
    let server = bench.server();
    let folder = bench.own_folder("Old").await;
    server.state().plans = [Plan::Fail(ErrorKind::QuotaExceeded), Plan::LoseMessage].into();
    let import = bench.queued_to(folder, "a.mbox", &mails(1)).await;
    bench.waits(import, ImportReason::ServerFull).await;
    server.state().folders[0].mails.push(users(&mail));
    bench.send(ImportCommand::GoOn(import));
    assert_eq!(bench.ends(import, ImportState::Done).await, found(1, 1));
    assert_eq!(take_out(&mut bench, import).await, 0);
    assert_eq!(ids(&server), ["users"]);
    bench.stop().await;
}

/// The server named ours the second time; the user moved it away and has a copy of their own in the folder.
#[tokio::test]
async fn the_users_copy_does_not_take_the_place_of_ours() {
    let mail = as_put().await;
    let mut bench = Bench::online().await;
    let server = bench.server();
    {
        let mut state = server.state();
        state.mail_ids = MailIds::Lasting;
        state.plans = [Plan::Refuse].into();
        state.fail("look", ErrorKind::SignInAgain);
    }
    let import = bench.queued("a.mbox", &mails(1)).await;
    bench.waits(import, ImportReason::SignIn).await;
    server.state().folders[0].mails = vec![users(&mail)];
    bench.send(ImportCommand::GoOn(import));
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!((result.there, result.failed), (0, 1));
    assert_eq!(names(&bench.losses(import).await), ["vanished"]);
    assert_eq!(take_out(&mut bench, import).await, 0);
    assert_eq!(ids(&server), ["users"]);
    bench.stop().await;
}

/// The second import looked through the folder before the first one ran; the server then numbered it anew.
#[tokio::test]
async fn what_another_import_brought_stays_after_new_numbers() {
    for renumbers in [false, true] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        server.state().facts.senders = 1;
        server.state().plans = [Plan::Fail(ErrorKind::QuotaExceeded)].into();
        let folder = bench.own_folder("Old").await;
        let second = bench.queued_to(folder, "second.mbox", &mails(1)).await;
        bench.waits(second, ImportReason::ServerFull).await;
        let first = bench.queued_to(folder, "first.mbox", &mails(1)).await;
        let of_first = bench.ends(first, ImportState::Done).await;
        assert_eq!(of_first.there, 1);
        if renumbers {
            server.state().folders[0].mails[0].id = "anew".to_owned();
        }
        server.state().plans = [Plan::LoseMessage].into();
        bench.send(ImportCommand::GoOn(second));
        bench.ends(second, ImportState::Done).await;
        assert_eq!(take_out(&mut bench, second).await, 0);
        assert_eq!(ids(&server).len(), 1, "{renumbers}");
        bench.stop().await;
    }
}

/// Both imports have a message on its way whose answer never came, and my-mail is started anew in between.
#[tokio::test]
async fn two_imports_in_doubt_across_a_restart() {
    for (a, b) in [
        (Plan::LoseAnswer, Plan::LoseMessage),
        (Plan::LoseAnswer, Plan::LoseAnswer),
        (Plan::LoseMessage, Plan::LoseAnswer),
        (Plan::LoseMessage, Plan::LoseMessage),
    ] {
        for (leaver_is_first, crash) in [(true, false), (false, false), (true, true), (false, true)]
        {
            let mut bench = Bench::online().await;
            let server = bench.server();
            server.state().facts.senders = 1;
            let folder = bench.own_folder("Old").await;
            // The second has looked through the folder already.
            server.state().plans = [Plan::Fail(ErrorKind::QuotaExceeded)].into();
            let second = bench.queued_to(folder, "second.mbox", &mails(1)).await;
            bench.waits(second, ImportReason::ServerFull).await;
            // The first waits with a message on its way.
            server.state().plans = [a].into();
            server.state().fail("find", ErrorKind::SignInAgain);
            let first = bench.queued_to(folder, "first.mbox", &mails(1)).await;
            bench.waits(first, ImportReason::SignIn).await;
            if crash {
                bench.kill().await;
            } else {
                bench.restart().await;
            }
            server.state().plans = [b].into();
            bench.send(ImportCommand::GoOn(second));
            bench.ends(second, ImportState::Done).await;
            if crash {
                bench.kill().await;
            } else {
                bench.restart().await;
            }
            bench.send(ImportCommand::GoOn(first));
            bench.ends(first, ImportState::Done).await;
            let (leaver, stayer) = if leaver_is_first {
                (first, second)
            } else {
                (second, first)
            };
            take_out(&mut bench, leaver).await;
            let stays = bench.own(stayer).await.result.there;
            assert!(
                ids(&server).len() as u64 >= stays,
                "{a:?} {b:?} {leaver_is_first}"
            );
            bench.stop().await;
        }
    }
}

/// The server never says which message is the one it was given: all of it stays, and the page knows that before it asks.
#[tokio::test]
async fn what_the_server_never_named_stays() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().facts.names_messages = false;
    server.state().always = Plan::TakeSilently;
    let import = bench.queued("a.mbox", &mails(3)).await;
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!((result.there, result.unnamed), (3, 3));
    bench.send(ImportCommand::Query);
    let is_done = |rows: &[ImportRow]| rows.first().is_some_and(|own| own.ended.is_some());
    assert!(!bench.rows(is_done).await[0].can_remove);
    let puts = server.state().all();
    assert_eq!(take_out(&mut bench, import).await, 0);
    assert_eq!(server.state().all(), puts);
    let result = bench.own(import).await.result;
    assert_eq!((result.there, result.unnamed), (3, 3));
    bench.stop().await;
}

/// Some were named and some only found: each number is known before anything is taken out, and is right afterwards.
#[tokio::test]
async fn what_stays_is_counted_beforehand() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().plans = [Plan::Take, Plan::LoseAnswer, Plan::TakeSilently].into();
    let import = bench.queued("a.mbox", &mails(4)).await;
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!((result.there, result.unnamed), (4, 2));
    bench.send(ImportCommand::Query);
    let is_done = |rows: &[ImportRow]| rows.first().is_some_and(|own| own.ended.is_some());
    assert!(bench.rows(is_done).await[0].can_remove);
    assert_eq!(take_out(&mut bench, import).await, 2);
    let result = bench.own(import).await.result;
    assert_eq!((result.there, result.unnamed), (2, 2));
    assert_eq!(ids(&server).len(), 2);
    bench.stop().await;
}

/// What the user did something with since it came in is theirs: it stays and is counted apart. A mark it came with is none of theirs.
#[tokio::test]
async fn what_the_user_did_something_with_stays() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    let mut text = mails(5);
    text.insert_str(text.find("\n\ntext").unwrap() + 1, "X-Status: AF\n");
    let import = bench.queued("a.mbox", &text).await;
    bench.ends(import, ImportState::Done).await;
    {
        let mails = &mut server.state().folders[0].mails;
        assert!(mails.iter().any(|mail| mail.flagged && mail.answered));
        let mut others = mails.iter_mut().filter(|mail| !mail.flagged);
        others.next().unwrap().flagged = true;
        others.next().unwrap().answered = true;
        others.next().unwrap().labels.push("Travel".to_owned());
    }
    assert_eq!(take_out(&mut bench, import).await, 2);
    let result = bench.own(import).await.result;
    assert_eq!((result.there, result.unnamed, result.changed), (3, 0, 3));
    assert_eq!(ids(&server).len(), 3);
    bench.stop().await;
}

/// The server gave all of them new ids before anybody looked at them: what is found then is not what it named.
#[tokio::test]
async fn new_ids_are_not_those_the_server_named() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().fail("look", ErrorKind::SignInAgain);
    let import = bench.queued("a.mbox", &mails(2)).await;
    bench.waits(import, ImportReason::SignIn).await;
    for (number, mail) in server.state().folders[0].mails.iter_mut().enumerate() {
        mail.id = format!("anew{number}");
    }
    bench.send(ImportCommand::GoOn(import));
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!((result.there, result.unnamed), (2, 2));
    assert_eq!(take_out(&mut bench, import).await, 0);
    assert_eq!(ids(&server).len(), 2);
    bench.stop().await;
}

/// my-mail ended while it asked for the folder, and one of that name is there afterwards. The user can have made it: it stays, empty.
#[tokio::test]
async fn a_folder_that_was_only_found_stays() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    server.state().fail("make_folder", ErrorKind::SignInAgain);
    let import = bench.queued("a.mbox", &mails(2)).await;
    let own = bench.waits(import, ImportReason::SignIn).await;
    let name = own.new_name.unwrap();
    server.state().add_folder(name.as_str());
    bench.send(ImportCommand::GoOn(import));
    assert_eq!(bench.ends(import, ImportState::Done).await, there(2));
    assert_eq!(take_out(&mut bench, import).await, 2);
    assert_eq!(server.state().all(), [(name.as_str().to_owned(), vec![])]);
    bench.stop().await;
}

/// One never had an answer, and its folder is gone. The new one has the name of the old one and by it the id, and the user's own copy is in
/// it: that says nothing about what was in the old one.
#[tokio::test]
async fn a_doubt_from_a_folder_that_is_gone_is_not_looked_for_in_the_new_one() {
    let mail = as_put().await;
    let mut bench = Bench::online().await;
    let server = bench.server();
    {
        let mut state = server.state();
        state.folder_ids = FolderIds::Names;
        state.facts.senders = 1;
        let full = Plan::Fail(ErrorKind::QuotaExceeded);
        state.plans = [Plan::LoseMessage, full].into();
    }
    let import = bench.queued("a.mbox", &mails(2)).await;
    bench.waits(import, ImportReason::ServerFull).await;
    // As after its last try.
    let given_up = my_mail_store::ImportOutcome::Failed("no_answer".to_owned());
    let settled = bench.store.settle_import_item(import, 1, given_up);
    assert!(settled.await.unwrap());
    server.state().folders.clear();
    bench.send(ImportCommand::GoOn(import));
    bench.waits(import, ImportReason::FolderGone).await;
    server.state().fail("look", ErrorKind::SignInAgain);
    bench.send(ImportCommand::NewFolder(import));
    bench.waits(import, ImportReason::SignIn).await;
    server.state().folders[0].mails.push(users(&mail));
    bench.send(ImportCommand::GoOn(import));
    let result = bench.ends(import, ImportState::Done).await;
    assert_eq!((result.there, result.failed), (1, 1));
    assert_eq!(names(&bench.losses(import).await), ["no_answer"]);
    bench.stop().await;
}

/// my-mail is cut off while it takes them out, and the folder is numbered anew before it goes on: they are still there, and that is told.
#[tokio::test]
async fn what_stays_after_new_numbers_is_not_told_as_gone() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    let import = bench.queued("a.mbox", &mails(2)).await;
    assert_eq!(bench.ends(import, ImportState::Done).await, there(2));
    // The facts, and then before it removes the first.
    server.end_at(Some(3));
    bench.send(ImportCommand::Remove(import));
    server.ended.notified().await;
    server.end_at(None);
    server.state().mail_ids = MailIds::Renumbered;
    for (number, mail) in server.state().folders[0].mails.iter_mut().enumerate() {
        mail.id = format!("anew{number}");
    }
    bench.kill().await;
    let result = bench.ends(import, ImportState::Removed).await;
    assert_eq!((result.there, result.removed, result.unnamed), (2, 0, 2));
    assert_eq!(ids(&server).len(), 2);
    bench.stop().await;
}

/// The file has the same message twice, and the answer to the first never comes: the second is not certain either, and nothing goes out for
/// it. When the first is found after all, both are in.
#[tokio::test]
async fn one_like_a_message_in_doubt_is_not_sent() {
    for (stops, late) in [(false, 99), (true, 99), (false, 0), (true, 0)] {
        let mut bench = Bench::online().await;
        let server = bench.server();
        {
            let mut state = server.state();
            state.facts.senders = 1;
            state.plans = [Plan::TakeLate(late)].into();
        }
        let twice = mails(1).repeat(2);
        let import = bench.queued("a.mbox", &twice).await;
        if stops {
            bench.restart().await;
        }
        let result = bench.ends(import, ImportState::Done).await;
        let losses = bench.losses(import).await;
        assert_eq!(server.state().puts, 1, "{stops} {late}: {losses:?}");
        let known = (result.there, result.already, result.unsure);
        let expected = if late == 0 { (1, 1, 0) } else { (0, 0, 2) };
        assert_eq!(known, expected, "{stops}: {losses:?}");
        assert_eq!(losses.len() as u64, result.unsure);
        bench.stop().await;
    }
}

/// The first of two that are the same went with its folder: the second still comes into the new one, though that has the same id.
#[tokio::test]
async fn a_twin_comes_into_the_new_folder() {
    let mut bench = Bench::online().await;
    let server = bench.server();
    {
        let mut state = server.state();
        state.folder_ids = FolderIds::Names;
        state.facts.senders = 1;
        state.plans = [Plan::Take, Plan::Fail(ErrorKind::QuotaExceeded)].into();
    }
    let text = mails(2) + &mails(1);
    let import = bench.queued("a.mbox", &text).await;
    bench.waits(import, ImportReason::ServerFull).await;
    server.state().folders.clear();
    bench.send(ImportCommand::GoOn(import));
    bench.waits(import, ImportReason::FolderGone).await;
    bench.send(ImportCommand::NewFolder(import));
    let result = bench.ends(import, ImportState::Done).await;
    let losses = bench.losses(import).await;
    let all = server.state().all();
    bench.stop().await;
    assert_eq!(all[0].1, numbers(2), "{result:?} {losses:?}");
}
