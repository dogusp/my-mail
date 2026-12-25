use my_mail_model::{FolderRole, ListScope, MailAction, Place};

use super::*;
use crate::actions::{act, mark_all_read, queue, transaction};
use crate::messages::{MessageChange, MessagePage};
use crate::testing::{add_account, add_folders, database, path, remote_folder, remote_message};
use crate::{Chosen, Work};

const NOW: Timestamp = Timestamp::from_unix_millis(1_000_000);

struct Bench {
    connection: Connection,
    account: AccountId,
    inbox: FolderId,
    work: FolderId,
}

fn id(text: &str) -> ServerId {
    text.parse().unwrap()
}

fn within(folder: &str) -> Whereabouts {
    Whereabouts::Folder(id(folder))
}

fn upsert(server_id: &str, folder: &str) -> MailboxChange {
    MailboxChange::Upsert {
        message: Box::new(remote_message(server_id, 1)),
        internet_id: InternetId::new("m@example.com"),
        place: within(folder),
    }
}

fn missing(server_id: &str, at: i64) -> MailboxChange {
    MailboxChange::Missing {
        server_id: id(server_id),
        retry_at: Timestamp::from_unix_millis(at),
    }
}

fn next(link: &str) -> DeltaCursor {
    DeltaCursor::Next(link.parse().unwrap())
}

fn done(link: &str) -> DeltaCursor {
    DeltaCursor::Done(link.parse().unwrap())
}

fn there(server_id: &str, folder: &str) -> queue::Answer {
    queue::Answer::There(Box::new(remote_message(server_id, 1)), within(folder))
}

impl Bench {
    fn new() -> Self {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let folders = [("in", FolderRole::Inbox), ("work", FolderRole::Regular)];
        let folders = folders.map(|(id, role)| remote_folder(id, role));
        let ids = add_folders(&mut connection, account, folders.into());
        Self {
            connection,
            account,
            inbox: ids[0],
            work: ids[1],
        }
    }

    fn page(&mut self, changes: Vec<MailboxChange>, cursor: DeltaCursor) -> MailboxApplied {
        let page = MailboxPage { changes, cursor };
        apply(&mut self.connection, path(), self.account, page, NOW).unwrap()
    }

    fn db<T>(&mut self, work: impl FnOnce(Db<'_>) -> Result<T, StoreError>) -> T {
        transaction(&mut self.connection, path(), work).unwrap()
    }

    fn count(&mut self, table: &str) -> u32 {
        let sql = format!("SELECT count(*) FROM {table}");
        self.db(|db| db.count(&sql, []))
    }

    fn number(&mut self, server_id: &str) -> Option<MessageId> {
        let account = self.account.to_string();
        self.db(|db| overlay::find(db, &account, server_id))
            .and_then(MessageId::from_raw)
    }

    fn shown_in(&mut self, server_id: &str) -> Option<FolderId> {
        let number = self.number(server_id)?.raw();
        self.db(|db| overlay::shown(db, number))
            .and_then(|state| state.folder)
            .and_then(FolderId::from_raw)
    }

    fn is_read(&mut self, server_id: &str) -> bool {
        let number = self.number(server_id).unwrap().raw();
        self.db(|db| overlay::shown(db, number)).unwrap().read
    }

    fn work(&mut self) -> Option<Work> {
        let account = self.account.to_string();
        self.db(|db| queue::next(db, &account, NOW))
    }

    fn learn(&mut self, server_id: &str, answer: &queue::Answer) {
        let account = self.account;
        let touched = &mut crate::Touched::default();
        self.db(|db| queue::learn(db, account, &id(server_id), answer, NOW, touched));
    }

    fn due(&mut self, at: i64, limit: usize) -> Vec<(String, u32)> {
        let account = self.account;
        self.db(|db| due(db, account, Timestamp::from_unix_millis(at), limit))
            .into_iter()
            .map(|one| (one.server_id.as_str().to_owned(), one.tries))
            .collect()
    }

    fn state(&self) -> SyncState {
        let key = self.account.to_string();
        sync::read(&self.connection, path(), Scope::Mailbox, &key)
            .unwrap()
            .unwrap()
            .state
    }

    fn restart(&mut self) {
        let account = self.account;
        self.db(|db| restart(db, account));
    }
}

#[test]
fn one_cursor_leads_through_all_folders() {
    let mut bench = Bench::new();
    let first = bench.page(vec![upsert("a", "in"), upsert("b", "work")], next("1"));
    assert_eq!(first.added.len(), 2);
    assert_eq!(first.folders, [bench.inbox, bench.work]);
    assert!(first.in_full_pass && !first.completed_full_pass && !first.asks);
    assert_eq!(bench.state().cursor, Some(next("1")));
    let last = bench.page(vec![upsert("c", "in")], done("2"));
    assert!(last.completed_full_pass && !last.asks, "all were named");
    assert!(bench.state().is_complete());
    // Every folder stands where the mailbox does.
    for folder in [bench.inbox, bench.work] {
        let state = messages::sync_state(&bench.connection, path(), folder).unwrap();
        assert_eq!(state, bench.state());
    }
    // A message that is moved is the same one.
    let number = bench.number("a").unwrap();
    let moved = bench.page(vec![upsert("a", "work")], done("3"));
    assert_eq!(moved.changed, [number]);
    assert_eq!(moved.folders, [bench.inbox, bench.work]);
    assert!(!moved.in_full_pass);
    assert_eq!(bench.shown_in("a"), Some(bench.work));
    assert_eq!(
        bench.count("messages WHERE internet_id = 'm@example.com'"),
        3
    );
    // Gone is gone, wherever it was.
    let gone = bench.page(vec![MailboxChange::Remove(id("a"))], done("4"));
    assert_eq!(gone.removed, [number]);
    assert_eq!(gone.folders, [bench.work]);
    assert_eq!(bench.number("a"), None);
}

#[test]
fn places_lead_to_the_folder_with_their_role() {
    let mut bench = Bench::new();
    let at = |server_id: &str, places: &[Place]| MailboxChange::Upsert {
        message: Box::new(remote_message(server_id, 1)),
        internet_id: None,
        place: Whereabouts::Places(places.iter().copied().collect()),
    };
    let page = bench.page(
        vec![
            at("a", &[Place::Sent, Place::Inbox]),
            at("b", &[Place::Bin]),
        ],
        done("1"),
    );
    assert_eq!(page.added.len(), 1);
    assert_eq!(bench.shown_in("a"), Some(bench.inbox));
    // There is no such folder here yet.
    assert_eq!(bench.due(NOW.unix_millis(), 9), [("b".to_owned(), 1)]);
}

#[test]
fn a_pass_from_the_start_deletes_nothing_and_has_the_rest_asked_for() {
    let mut bench = Bench::new();
    let all = ["gone", "moved", "odd", "seen"];
    let page = all.map(|one| upsert(one, "in"));
    bench.page(page.into(), done("1"));
    bench.restart();
    let state = bench.state();
    assert!(state.full_pass && state.cursor.is_none() && state.synced_at.is_some());
    let page = bench.page(vec![MailboxChange::Seen(id("seen"))], next("2"));
    assert!(page.in_full_pass && !page.asks);
    // The program ended here, and goes on from the cursor.
    let page = bench.page(
        vec![
            MailboxChange::Doubt(id("odd")),
            MailboxChange::Seen(id("nobody")),
            MailboxChange::Doubt(id("nobody")),
        ],
        done("3"),
    );
    assert!(page.completed_full_pass && page.asks);
    assert_eq!(page.skipped, 2);
    assert_eq!(page.removed, []);
    for one in all {
        assert_eq!(bench.shown_in(one), Some(bench.inbox), "{one}");
    }
    let Some(Work::Check(mut ids)) = bench.work() else {
        panic!("they are asked for");
    };
    ids.sort();
    assert_eq!(ids, ["gone", "moved", "odd"].map(id));
    bench.learn("gone", &queue::Answer::Gone);
    bench.learn("moved", &there("moved", "work"));
    bench.learn("odd", &there("odd", "in"));
    assert_eq!(bench.number("gone"), None);
    assert_eq!(bench.shown_in("moved"), Some(bench.work));
    assert_eq!(bench.work(), None);
    // The answers settle it: nothing is in doubt, and nothing waits for a page of a folder.
    assert_eq!(bench.count("message_shadows"), 0);
    assert_eq!(bench.count("message_arrivals"), 0);
    assert!(!bench.page(vec![], done("4")).asks);
}

/// The pass begins with its first page. What is deleted between an answer and that page is in no list, and no history tells of it.
#[test]
fn what_was_answered_before_a_pass_named_it_is_in_doubt_after_it() {
    let mut bench = Bench::new();
    bench.page(vec![upsert("a", "in"), upsert("b", "in")], done("1"));
    let chosen = Chosen::Messages(vec![bench.number("b").unwrap()]);
    bench.db(|db| act(db, &chosen, &MailAction::Read(false), NOW));
    bench.restart();
    bench.learn("a", &there("a", "in"));
    let Some(Work::Messages(work)) = bench.work() else {
        panic!("it is sent");
    };
    let report: Vec<_> = work
        .into_iter()
        .map(|one| {
            let sent = one.sends.iter().map(|_| queue::Sent::Done).collect();
            (one, sent)
        })
        .collect();
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut crate::Touched::default()));
    assert!(bench.page(vec![], done("2")).asks);
    let Some(Work::Check(mut ids)) = bench.work() else {
        panic!("they are asked for");
    };
    ids.sort();
    assert_eq!(ids, ["a", "b"].map(id));
    for one in ["a", "b"] {
        bench.learn(one, &queue::Answer::Gone);
        assert_eq!(bench.number(one), None);
    }
}

#[test]
fn what_a_pass_named_is_not_in_doubt_after_an_answer() {
    let mut bench = Bench::new();
    bench.page(vec![upsert("a", "in")], done("1"));
    bench.restart();
    bench.page(vec![MailboxChange::Doubt(id("a"))], next("2"));
    bench.learn("a", &there("a", "work"));
    let end = bench.page(vec![], done("3"));
    assert!(end.completed_full_pass && !end.asks);
    assert_eq!(bench.shown_in("a"), Some(bench.work));
}

#[test]
fn what_the_user_did_waits_for_the_answer_and_is_sent_then() {
    let mut bench = Bench::new();
    bench.page(vec![upsert("a", "in")], done("1"));
    let number = bench.number("a").unwrap();
    let (chosen, action) = (
        Chosen::Messages(vec![number]),
        MailAction::MoveTo(bench.work),
    );
    bench.db(|db| act(db, &chosen, &action, NOW));
    bench.restart();
    bench.page(vec![], done("2"));
    assert_eq!(bench.work(), Some(Work::Ask(vec![id("a")])));
    bench.learn("a", &there("a", "in"));
    assert!(matches!(bench.work(), Some(Work::Messages(_))));
    assert_eq!(bench.shown_in("a"), Some(bench.work));
    // Destroyed meanwhile: there is nothing left to do.
    let page = bench.page(vec![MailboxChange::Remove(id("a"))], done("3"));
    assert_eq!(page.removed, [number]);
    assert_eq!(page.folders, [bench.work]);
    assert_eq!(bench.work(), None);
}

#[test]
fn part_of_a_message_is_written_over_what_the_server_said_before() {
    let mut bench = Bench::new();
    bench.page(vec![upsert("a", "in")], done("1"));
    let update = |server_id: &str, read: bool, folder: Option<&str>| MailboxChange::Update {
        server_id: id(server_id),
        patch: Box::new(MessagePatch {
            read: Some(read),
            ..MessagePatch::default()
        }),
        place: folder.map(within),
    };
    for read in [true, false] {
        let changes = vec![update("a", read, None), update("b", read, None)];
        let page = bench.page(changes, done("2"));
        assert_eq!((page.changed.len(), page.skipped), (1, 1));
        assert_eq!(bench.is_read("a"), read);
        assert_eq!(bench.shown_in("a"), Some(bench.inbox));
    }
    bench.page(vec![update("a", false, Some("work"))], done("3"));
    assert_eq!(bench.shown_in("a"), Some(bench.work));
    // Nobody knows where it is: that is asked, and the user's change stays.
    let number = bench.number("a").unwrap();
    let chosen = Chosen::Messages(vec![number]);
    bench.db(|db| act(db, &chosen, &MailAction::Read(true), NOW));
    bench.db(|db| overlay::left_its_folder(db, number.raw()));
    let page = bench.page(vec![update("a", false, None)], done("4"));
    assert!(page.changed.is_empty() && page.asks);
    assert_eq!(bench.work(), Some(Work::Ask(vec![id("a")])));
    assert!(bench.is_read("a"));
}

#[test]
fn what_could_not_be_had_is_asked_for_again() {
    let mut bench = Bench::new();
    bench.page(vec![missing("a", 5), missing("b", 3)], done("1"));
    assert_eq!(bench.due(2, 9), []);
    let both = [("b".to_owned(), 1), ("a".to_owned(), 1)];
    assert_eq!(bench.due(5, 9), both);
    assert_eq!(bench.due(5, 1), both[..1]);
    bench.page(vec![missing("b", 6)], done("2"));
    let both = [("a".to_owned(), 1), ("b".to_owned(), 2)];
    assert_eq!(bench.due(6, 9), both);
    // One that comes in a folder nobody knows yet waits for the folder list.
    let page = bench.page(
        vec![
            upsert("a", "in"),
            MailboxChange::Remove(id("b")),
            upsert("c", "new"),
        ],
        done("3"),
    );
    assert_eq!(page.added.len(), 1);
    assert_eq!(bench.due(NOW.unix_millis(), 9), [("c".to_owned(), 1)]);
    // One that is stored was named by the pass, though it could not be had.
    bench.restart();
    let page = bench.page(vec![missing("a", 5)], done("4"));
    assert!(page.completed_full_pass && !page.asks);
}

/// The server named it and failed to give it; what it says later is only what changed since.
#[test]
fn part_of_a_message_does_not_make_up_for_what_could_not_be_had() {
    let mut bench = Bench::new();
    bench.page(vec![upsert("a", "in")], done("1"));
    bench.page(vec![missing("a", 5)], done("2"));
    let part = MailboxChange::Update {
        server_id: id("a"),
        patch: Box::new(MessagePatch {
            read: Some(false),
            ..MessagePatch::default()
        }),
        place: Some(within("work")),
    };
    bench.page(vec![part], done("3"));
    assert_eq!(bench.shown_in("a"), Some(bench.work));
    assert_eq!(bench.due(5, 9), [("a".to_owned(), 1)]);
    bench.page(vec![upsert("a", "work")], done("4"));
    assert_eq!(bench.due(5, 9), []);
}

#[test]
fn what_the_user_deleted_for_good_is_not_missed() {
    let mut bench = Bench::new();
    bench.page(vec![upsert("a", "in")], done("1"));
    let chosen = Chosen::Messages(vec![bench.number("a").unwrap()]);
    let asked = bench.db(|db| act(db, &chosen, &MailAction::DeleteForever, NOW));
    bench.db(|db| crate::actions::delete_forever(db, &asked.ask.unwrap()));
    let page = bench.page(vec![upsert("a", "in"), missing("a", 5)], done("2"));
    assert_eq!(page.added, []);
    assert_eq!(bench.number("a"), None);
    assert_eq!(bench.due(5, 9), []);
    assert!(matches!(bench.work(), Some(Work::Deletions(_))));
    // The server says that it is gone: nobody has to delete it any more.
    bench.page(vec![MailboxChange::Remove(id("a"))], done("3"));
    assert_eq!(bench.work(), None);
}

/// At Gmail over IMAP it goes into the bin first, and out of it then. That it left its folder says no more than that my-mail began.
#[test]
fn a_deletion_that_was_begun_is_not_ended_by_a_page() {
    let mut bench = Bench::new();
    bench.page(vec![upsert("a", "in")], done("1"));
    let chosen = Chosen::Messages(vec![bench.number("a").unwrap()]);
    let asked = bench.db(|db| act(db, &chosen, &MailAction::DeleteForever, NOW));
    bench.db(|db| crate::actions::delete_forever(db, &asked.ask.unwrap()));
    let account = bench.account;
    let begun = |bench: &mut Bench| {
        let begun = bench.db(|db| crate::actions::begun::begun(db, account, vec![id("a")]));
        begun.get(&id("a")).cloned()
    };
    assert_eq!(begun(&mut bench), None);
    let note = |server_id: &str| (id(server_id), "into the bin".to_owned());
    // One that is not here: then nothing is noted of the other either.
    let notes = [note("a"), note("b")];
    assert!(!bench.db(|db| crate::actions::begun::begin(db, account, &notes)));
    assert_eq!(begun(&mut bench), None);
    assert!(bench.db(|db| crate::actions::begun::begin(db, account, &notes[..1])));
    assert_eq!(begun(&mut bench).as_deref(), Some("into the bin"));

    bench.page(vec![MailboxChange::Remove(id("a"))], done("2"));
    let Some(Work::Deletions(work)) = bench.work() else {
        panic!("it is taken for done");
    };
    assert_eq!(work[0].server_id, id("a"));
    let facts = work[0].facts.as_ref().unwrap();
    assert_eq!(facts.internet_id.as_str(), "m@example.com");
    assert_eq!(begun(&mut bench).as_deref(), Some("into the bin"));
    // Who carried it out says when it is over, and the note goes with it.
    let touched = &mut crate::Touched::default();
    let gone = queue::DeletionResult::Gone;
    bench.db(|db| queue::deleted(db, account, &id("a"), &gone, NOW, touched));
    assert_eq!(bench.work(), None);
    assert_eq!(begun(&mut bench), None);
    assert_eq!(bench.count("message_deletions"), 0);
}

/// The history told of it before, and does not again.
#[test]
fn an_answer_with_an_unknown_folder_is_asked_for_again() {
    let mut bench = Bench::new();
    bench.page(vec![upsert("a", "in")], done("1"));
    bench.page(vec![MailboxChange::Doubt(id("a"))], done("2"));
    bench.learn("a", &there("a", "new"));
    assert_eq!(bench.due(NOW.unix_millis(), 9), [("a".to_owned(), 1)]);
    let account = bench.account;
    add_folders(
        &mut bench.connection,
        account,
        vec![remote_folder("new", FolderRole::Regular)],
    );
    bench.page(vec![upsert("a", "new")], done("3"));
    assert!(
        bench
            .shown_in("a")
            .is_some_and(|folder| folder != bench.inbox)
    );
    assert_eq!(bench.count("mailbox_missing"), 0);
}

#[test]
fn marking_all_as_read_holds_until_the_mailbox_was_read() {
    let mut bench = Bench::new();
    let upsert = |server_id: &str, folder: &str| MailboxChange::Upsert {
        message: Box::new(RemoteMessage {
            read: false,
            ..remote_message(server_id, 1)
        }),
        internet_id: None,
        place: within(folder),
    };
    bench.page(vec![upsert("a", "in")], next("1"));
    assert!(!bench.is_read("a"));
    bench
        .connection
        .execute("UPDATE folders SET unread_count = 5", [])
        .unwrap();
    bench.db(|db| mark_all_read(db, ListScope::AllInboxes, NOW));
    bench.page(vec![upsert("b", "in")], done("2"));
    assert_eq!(bench.count("read_marks"), 0);
    bench.page(vec![upsert("c", "in")], done("3"));
    assert_eq!(
        ["a", "b", "c"].map(|one| bench.is_read(one)),
        [true, true, false]
    );
}

/// An account that is followed another way from now on starts from nothing, and no old cursor is left to be taken for a new one.
/// A page of the mailbox is an answer: the server has time for something, so a change it has none for waits by itself.
#[test]
fn a_page_shows_that_the_server_is_there() {
    for is_heard in [false, true] {
        let mut bench = Bench::new();
        bench.page(vec![upsert("a", "in")], done("1"));
        let number = bench.number("a").unwrap();
        let chosen = Chosen::Messages(vec![number]);
        bench.db(|db| act(db, &chosen, &MailAction::Read(false), NOW));
        assert!(bench.work().is_some());
        if is_heard {
            bench.page(Vec::new(), done("2"));
        }
        assert!(bench.work().is_some());
        assert_eq!(bench.work().is_none(), is_heard);
    }
}

/// What could not be had was noted while the clock was set ahead.
#[test]
fn a_time_too_far_ahead_does_not_keep_a_missing_one_back() {
    let mut bench = Bench::new();
    let day = 24 * 3_600_000;
    bench.page(vec![missing("a", day), missing("b", 365 * day)], done("1"));
    let names = |due: Vec<(String, u32)>| due.into_iter().map(|one| one.0).collect::<Vec<_>>();
    assert_eq!(names(bench.due(0, 9)), ["b"]);
    assert_eq!(names(bench.due(day, 9)), ["a", "b"]);
}

#[test]
fn an_account_has_one_kind_of_cursor() {
    let mut bench = Bench::new();
    let inbox = bench.inbox;
    let page = || MessagePage {
        changes: vec![
            MessageChange::Upsert(remote_message("a", 1)),
            MessageChange::Missing {
                server_id: id("b"),
                retry_at: NOW,
            },
        ],
        cursor: done("folder"),
    };
    messages::apply(&mut bench.connection, path(), inbox, page(), NOW).unwrap();
    for starts_over in [false, true] {
        if starts_over {
            bench.restart();
        } else {
            assert!(bench.page(vec![], next("1")).in_full_pass);
        }
        assert_eq!(bench.count("message_sync"), 0);
        assert_eq!(bench.count("missing_messages"), 0);
        bench.page(vec![missing("c", 1)], next("2"));
        assert!(bench.number("a").is_some());
        if starts_over {
            messages::restart_sync(&mut bench.connection, path(), inbox).unwrap();
        } else {
            messages::apply(&mut bench.connection, path(), inbox, page(), NOW).unwrap();
        }
        assert_eq!(bench.count("mailbox_sync"), 0);
        assert_eq!(bench.count("mailbox_missing"), 0);
        assert_eq!(bench.count("message_sync"), 1);
    }
}

#[tokio::test]
async fn the_store_follows_a_mailbox() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let nobody = AccountId::random();
    let page = |changes| MailboxPage {
        changes,
        cursor: done("1"),
    };
    let refused = store.apply_mailbox_page(nobody, page(vec![])).await;
    let not_restarted = store.restart_mailbox_sync(nobody).await;
    for error in [refused.unwrap_err(), not_restarted.unwrap_err()] {
        assert!(matches!(error, StoreError::NotFound { id } if id == nobody));
    }
    let account = store
        .call(|connection, _| {
            let account = add_account(connection, 1).id;
            let folder = remote_folder("in", FolderRole::Inbox);
            add_folders(connection, account, vec![folder]);
            Ok(account)
        })
        .await
        .unwrap();
    let state = store.mailbox_sync_state(account).await.unwrap();
    assert_eq!(state, SyncState::default());
    let changes = vec![upsert("a", "in"), missing("b", 1)];
    let applied = store
        .apply_mailbox_page(account, page(changes))
        .await
        .unwrap();
    assert_eq!(applied.added.len(), 1);
    let known = store
        .known_in_mailbox(account, vec![id("a"), id("b")])
        .await
        .unwrap();
    assert_eq!(known, [id("a")]);
    let due = store.missing_in_mailbox(account, NOW, 5).await.unwrap();
    assert_eq!(due.len(), 1);
    store.restart_mailbox_sync(account).await.unwrap();
    assert!(store.mailbox_sync_state(account).await.unwrap().full_pass);
    // A damaged row is an error and no panic.
    store
        .call(|connection, _| {
            connection
                .execute_batch(
                    "PRAGMA ignore_check_constraints = ON; UPDATE mailbox_missing SET server_id = ''; \
                     PRAGMA ignore_check_constraints = OFF;",
                )
                .unwrap();
            Ok(())
        })
        .await
        .unwrap();
    let error = store.missing_in_mailbox(account, NOW, 5).await.unwrap_err();
    assert!(matches!(
        error,
        StoreError::InvalidRow {
            table: "mailbox_missing",
            ..
        }
    ));
}
