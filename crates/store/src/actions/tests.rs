//! Tests of the user's side and of the rules a random history does not name: selections, folders,
//! categories, senders, snoozing, deleting for good, undo and failures.

use my_mail_model::{Day, DeltaCursor, FlagChange, ListFilter, RemoteFolder, Whereabouts};

use super::pace::Turn;
use super::*;
use crate::folders::{self, FolderChange, FolderPage};
use crate::messages::{self, MessageChange, MessagePage};
use crate::testing::{
    add_account, add_folders, add_messages, database, in_conversation, path, remote_folder,
    remote_message,
};

struct Bench {
    connection: Connection,
    account: AccountId,
    inbox: FolderId,
    trash: FolderId,
    junk: FolderId,
    work: FolderId,
}

const NOW: Timestamp = Timestamp::from_unix_millis(1_700_000_000_000);

fn later(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(NOW.unix_millis() + millis)
}

fn placed(id: &str, role: FolderRole, parent: &str) -> RemoteFolder {
    RemoteFolder {
        parent: Some(parent.parse().unwrap()),
        ..remote_folder(id, role)
    }
}

impl Bench {
    /// Inbox with `a1` to `a3` (one conversation, `a3` the newest and unread) and `b` (unread).
    fn new() -> Self {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let folders = add_folders(
            &mut connection,
            account,
            vec![
                placed("inbox", FolderRole::Inbox, "top"),
                placed("trash", FolderRole::DeletedItems, "top"),
                placed("junk", FolderRole::JunkEmail, "top"),
                placed("work", FolderRole::Regular, "top"),
            ],
        );
        let mut a3 = in_conversation(remote_message("a3", 30), "talk");
        a3.read = false;
        let mut b = remote_message("b", 40);
        b.read = false;
        add_messages(
            &mut connection,
            folders[0],
            vec![
                in_conversation(remote_message("a1", 10), "talk"),
                in_conversation(remote_message("a2", 20), "talk"),
                a3,
                b,
            ],
        );
        for folder in &folders[1..] {
            add_messages(&mut connection, *folder, Vec::new());
        }
        Self {
            connection,
            account,
            inbox: folders[0],
            trash: folders[1],
            junk: folders[2],
            work: folders[3],
        }
    }

    fn db<T>(&mut self, work: impl FnOnce(Db<'_>) -> Result<T, StoreError>) -> T {
        transaction(&mut self.connection, path(), work).unwrap()
    }

    fn id(&mut self, server_id: &str) -> MessageId {
        self.find(server_id).unwrap()
    }

    fn find(&mut self, server_id: &str) -> Option<MessageId> {
        self.db(|db| {
            db.first(
                "SELECT id FROM messages WHERE server_id = ?1",
                [server_id],
                |row| row.get(0),
            )
        })
        .and_then(MessageId::from_raw)
    }

    fn chosen(&mut self, server_ids: &[&str]) -> Chosen {
        Chosen::Messages(server_ids.iter().map(|id| self.id(id)).collect())
    }

    fn act(&mut self, server_ids: &[&str], action: &MailAction) -> Acted {
        let chosen = self.chosen(server_ids);
        self.db(|db| act(db, &chosen, action, NOW))
    }

    fn message(&mut self, server_id: &str) -> my_mail_model::MessageSummary {
        let id = self.id(server_id);
        messages::summary(&self.connection, path(), id)
            .unwrap()
            .unwrap()
    }

    fn undo(&mut self) -> Option<Undone> {
        self.db(|db| undo(db, None))
    }

    fn work(&mut self, now: Timestamp) -> Option<Work> {
        let account = self.account.to_string();
        self.db(|db| queue::next(db, &account, now))
    }

    fn send_all(&mut self, outcome: &Sent) -> usize {
        let Some(Work::Messages(work)) = self.work(NOW) else {
            return 0;
        };
        let report: Vec<_> = work
            .into_iter()
            .map(|work| {
                let outcomes = vec![outcome.clone(); work.sends.len()];
                (work, outcomes)
            })
            .collect();
        self.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
        report.len()
    }

    fn folders(&mut self) -> Vec<my_mail_model::Folder> {
        folders::list(&self.connection, path(), self.account).unwrap()
    }

    fn folder(&mut self, name: &str) -> my_mail_model::Folder {
        self.folders()
            .into_iter()
            .find(|folder| folder.name.as_str() == name)
            .unwrap()
    }

    fn folder_page(&mut self, changes: Vec<FolderChange>) -> folders::FoldersApplied {
        let page = FolderPage {
            changes,
            cursor: DeltaCursor::Done("f".parse().unwrap()),
        };
        folders::apply(&mut self.connection, path(), self.account, page, NOW).unwrap()
    }

    fn folder_sent(&mut self, folder: FolderId, result: FolderResult) -> Touched {
        self.db(|db| {
            let mut touched = Touched::default();
            organise::folder_done(db, folder, result, NOW, &mut touched)?;
            Ok(touched)
        })
    }

    fn create(&mut self, name: &str, then_move: Option<&Chosen>) -> (FolderId, Acted) {
        let account = self.account;
        self.db(|db| create_folder(db, account, None, name, then_move, NOW))
            .unwrap()
    }

    /// What waits of this account, of `other`, and in all.
    fn waiting(&mut self, other: AccountId) -> (u32, u32, u32) {
        let (one, two) = (self.account.to_string(), other.to_string());
        (
            self.db(|db| steps::waiting_of(db, &one)),
            self.db(|db| steps::waiting_of(db, &two)),
            self.db(steps::waiting),
        )
    }

    fn failures(&mut self) -> Vec<StepFailure> {
        self.db(steps::failures)
    }

    fn category(&mut self, name: &str, colour: u8) -> Result<Acted, CategoryProblem> {
        let account = self.account;
        let colour = CategoryColour::preset(colour).unwrap();
        self.db(|db| create_category(db, account, name, colour, None, NOW))
    }

    fn categories(&mut self) -> Vec<(String, Option<u8>, u32)> {
        let account = self.account.to_string();
        self.db(|db| organise::categories(db, &account))
            .into_iter()
            .map(|one| {
                (
                    one.name.as_str().to_owned(),
                    one.colour.number(),
                    one.messages,
                )
            })
            .collect()
    }
}

fn view(scope: ListScope) -> ListView {
    ListView::new(scope)
}

// ----- Selections -----

#[test]
fn a_row_of_conversations_stands_for_what_it_counts() {
    let mut bench = Bench::new();
    let (head, b) = (bench.id("a3"), bench.id("b"));
    let list = view(ListScope::Folder(bench.inbox));
    let rows = |rows: Vec<MessageId>, view: ListView, up_to| Chosen::Rows {
        view,
        rows,
        messages: Vec::new(),
        up_to,
    };
    let facts = bench.db(|db| describe(db, &rows(vec![head], list, None)));
    assert_eq!((facts.messages, facts.unread), (3, 1));
    assert_eq!(facts.folder, Some(bench.inbox));
    assert_eq!(facts.account, Some(bench.account));
    assert_eq!(facts.up_to, Some(b), "the newest there is");
    // Under a filter, what the filter hides is not picked.
    let unread = ListView {
        filter: ListFilter::Unread,
        ..list
    };
    let facts = bench.db(|db| describe(db, &rows(vec![head], unread, None)));
    assert_eq!(facts.messages, 1);
    assert_eq!(facts.subject.unwrap().as_str(), "Subject a3");
    // A list of messages has rows of one message.
    let single = ListView {
        grouping: Grouping::Messages,
        ..list
    };
    let facts = bench.db(|db| describe(db, &rows(vec![head], single, None)));
    assert_eq!(facts.messages, 1);
    // What came in after the choice is not in it.
    let inbox = bench.inbox;
    add_messages(
        &mut bench.connection,
        inbox,
        vec![in_conversation(remote_message("late", 50), "talk")],
    );
    let facts = bench.db(|db| describe(db, &rows(vec![head], list, Some(b))));
    assert_eq!(facts.messages, 3);
    // A row that left the list's folder is not in the list.
    bench.act(&["a3"], &MailAction::Archive);
    let facts = bench.db(|db| describe(db, &rows(vec![head], list, None)));
    assert_eq!(
        facts,
        ChosenFacts {
            up_to: facts.up_to,
            ..ChosenFacts::default()
        }
    );
}

#[test]
fn everything_but_some_is_chosen_without_naming_it() {
    let mut bench = Bench::new();
    let (head, first, b) = (bench.id("a3"), bench.id("a1"), bench.id("b"));
    let inbox = bench.inbox;
    add_messages(
        &mut bench.connection,
        inbox,
        vec![remote_message("late", 50)],
    );
    let list = view(ListScope::Folder(inbox));
    let all_but = |rows: Vec<MessageId>, messages: Vec<MessageId>| Chosen::AllBut {
        view: list,
        rows,
        messages,
        up_to: Some(b),
    };
    let facts = bench.db(|db| describe(db, &all_but(vec![], vec![])));
    assert_eq!(facts.messages, 4, "without the late one");
    let facts = bench.db(|db| describe(db, &all_but(vec![head], vec![])));
    assert_eq!(facts.messages, 1);
    let facts = bench.db(|db| describe(db, &all_but(vec![], vec![first])));
    assert_eq!(facts.messages, 3);
    let acted = bench.db(|db| {
        act(
            db,
            &all_but(vec![head], vec![]),
            &MailAction::Read(true),
            NOW,
        )
    });
    assert_eq!(acted.done.unwrap().messages, 1);
    assert!(bench.message("b").read && !bench.message("a3").read);
}

#[test]
fn messages_are_named_when_they_are_few() {
    let mut bench = Bench::new();
    let chosen = bench.chosen(&["b", "a1"]);
    let mut ids = vec![bench.message("b").id, bench.message("a1").id];
    ids.sort_unstable();
    assert_eq!(bench.db(|db| name(db, &chosen, 2)), Some(ids));
    assert_eq!(bench.db(|db| name(db, &chosen, 1)), None);
    let nothing = Chosen::Messages(Vec::new());
    assert_eq!(bench.db(|db| name(db, &nothing, 1)), Some(Vec::new()));
}

#[test]
fn facts_name_flags_categories_and_snoozes() {
    let mut bench = Bench::new();
    let day = Day::new(2027, 1, 4).unwrap();
    let dates = FlagDates {
        start: day,
        due: day,
    };
    bench.act(&["b"], &MailAction::Flag(FlagChange::Until(dates)));
    let name = CategoryName::new("Travel").unwrap();
    bench.act(
        &["b", "a1"],
        &MailAction::Categories {
            add: vec![name.clone()],
            remove: vec![],
        },
    );
    bench.act(&["b"], &MailAction::Snooze(later(1000)));
    bench.act(&["a2"], &MailAction::Focus(Classification::Other));
    let chosen = bench.chosen(&["b"]);
    let facts = bench.db(|db| describe(db, &chosen));
    assert_eq!(facts.flag_dates, Some(dates));
    assert_eq!(facts.snoozed_until, Some(later(1000)));
    let chosen = bench.chosen(&["b", "a1", "a2"]);
    let facts = bench.db(|db| describe(db, &chosen));
    assert_eq!(facts.categories, vec![(name, 2)]);
    assert_eq!((facts.flagged, facts.snoozed), (1, 1));
    assert_eq!((facts.focused, facts.other), (2, 1));
    assert_eq!((facts.folder, facts.subject), (None, None));
}

// ----- Actions, undo, the queue -----

#[test]
fn what_is_taken_back_before_it_was_sent_is_never_sent() {
    let mut bench = Bench::new();
    let acted = bench.act(&["b"], &MailAction::Read(true));
    assert!(acted.done.unwrap().undo);
    assert_eq!(bench.db(steps::waiting), 1);
    let undone = bench.undo().unwrap();
    assert_eq!((undone.kind, undone.messages), (ActionKind::Read(true), 1));
    assert_eq!(undone.back_in, None);
    assert!(!bench.message("b").read);
    assert_eq!(bench.work(NOW), None);
    assert_eq!(bench.db(steps::waiting), 0);
    assert_eq!(bench.undo(), None);
    // What changes nothing is no step.
    assert_eq!(
        bench.act(&["b"], &MailAction::Read(false)),
        Acted::default()
    );
}

#[test]
fn what_is_taken_back_after_it_was_sent_is_sent_back() {
    let mut bench = Bench::new();
    bench.act(&["b", "a1"], &MailAction::Delete);
    assert_eq!(bench.message("b").folder, bench.trash);
    assert_eq!(bench.send_all(&Sent::Done), 2);
    assert_eq!(bench.db(steps::waiting), 0);
    let undone = bench.undo().unwrap();
    assert_eq!(undone.messages, 2);
    assert_eq!(undone.back_in.unwrap().as_str(), "inbox");
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    assert!(work.iter().all(|one| matches!(
        &one.sends[..],
        [Send::Move { folder, .. }] if *folder == bench.inbox
    )));
}

#[test]
fn undo_leaves_what_was_changed_since() {
    let mut bench = Bench::new();
    let first = bench.act(&["b", "a1"], &MailAction::Archive).done.unwrap();
    let work = bench.work;
    bench.act(&["b"], &MailAction::MoveTo(work));
    let undone = bench.db(|db| undo(db, Some(first.step))).unwrap();
    assert_eq!(undone.messages, 1);
    assert_eq!(bench.message("b").folder, work);
    assert_eq!(bench.message("a1").folder, bench.inbox);
    assert_eq!(bench.db(|db| undo(db, Some(first.step))), None, "only once");
}

#[test]
fn the_history_has_twenty_steps_and_ends_with_the_run() {
    let mut bench = Bench::new();
    for number in 0..=HISTORY {
        bench.act(&["b"], &MailAction::Read(number % 2 == 0));
    }
    let mut undone = 0;
    while bench.undo().is_some() {
        undone += 1;
    }
    assert_eq!(undone, HISTORY);
    bench.act(&["b"], &MailAction::Flag(FlagChange::Set));
    bench.db(steps::new_run);
    assert_eq!(bench.db(steps::newest), None);
    assert_eq!(bench.undo(), None);
    assert_eq!(bench.send_all(&Sent::Done), 1, "but it is still sent");
}

#[test]
fn a_flag_with_days_is_taken_away_before_one_without() {
    let mut bench = Bench::new();
    let day = Day::new(2027, 1, 4).unwrap();
    let dates = FlagDates {
        start: day,
        due: day.plus(2),
    };
    bench.act(&["b"], &MailAction::Flag(FlagChange::Until(dates)));
    assert_eq!(bench.message("b").flag_dates, Some(dates));
    bench.send_all(&Sent::Done);
    // Flagging what is flagged leaves the days.
    assert_eq!(
        bench.act(&["b"], &MailAction::Flag(FlagChange::Set)).done,
        None
    );
    bench.act(&["b"], &MailAction::Flag(FlagChange::Clear));
    bench.act(&["b"], &MailAction::Flag(FlagChange::Set));
    assert_eq!(bench.message("b").flag_dates, None);
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    assert!(matches!(
        work[0].sends[..],
        [Send::Flag {
            dates: None,
            clear_first: true,
            ..
        }]
    ));
}

#[test]
fn categories_are_sent_over_a_fresh_list() {
    let mut bench = Bench::new();
    let name = |name| CategoryName::new(name).unwrap();
    bench.act(
        &["b"],
        &MailAction::Categories {
            add: vec![name("Travel"), name("Home")],
            remove: vec![name("home")],
        },
    );
    let Some(Work::Ask(ids)) = bench.work(NOW) else {
        panic!("the message has to be asked for first");
    };
    let mut elsewhere = remote_message("b", 40);
    elsewhere.categories = vec![name("Finance")];
    let (account, id) = (bench.account, ids[0].clone());
    let answer = Answer::There(
        Box::new(elsewhere),
        Whereabouts::Folder("inbox".parse().unwrap()),
    );
    bench.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    assert_eq!(
        work[0].sends,
        [Send::Categories {
            add: vec![name("Travel")],
            remove: Vec::new(),
            all: vec![name("Finance"), name("Travel")]
        }]
    );
    assert_eq!(
        bench.message("b").categories,
        [name("Finance"), name("Travel")]
    );
}

#[test]
fn a_refused_change_goes_back_and_is_told_once() {
    let mut bench = Bench::new();
    bench.act(&["b", "a1"], &MailAction::Delete);
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    assert!(bench.failures().is_empty(), "not before it is over");
    let refused = Sent::Refused(FailureReason::NotAllowed, Some("ErrorAccessDenied".into()));
    let report: Vec<_> = work
        .into_iter()
        .zip([vec![Sent::Done], vec![refused]])
        .collect();
    let failed = report[1].0.server_id.as_str().to_owned();
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    assert_eq!(bench.message(&failed).folder, bench.inbox);
    let failures = bench.failures();
    let [failure] = &failures[..] else {
        panic!("{failures:?}");
    };
    assert_eq!((failure.failed, failure.messages), (1, 2));
    assert_eq!(failure.kind, ActionKind::Delete);
    assert_eq!(failure.reason, FailureReason::NotAllowed);
    assert_eq!(failure.back_in.as_ref().unwrap().as_str(), "inbox");
    assert_eq!(failure.details.as_deref(), Some("ErrorAccessDenied"));
    assert_eq!(bench.failures(), []);
    // Trying again does only what failed.
    let acted = bench.db(|db| try_again(db, failure.step, NOW));
    assert_eq!(acted.done.unwrap().messages, 1);
    assert_eq!(bench.message(&failed).folder, bench.trash);
}

#[test]
fn a_change_made_while_the_last_one_is_under_way_is_not_lost() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Read(true));
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    bench.act(&["b"], &MailAction::Read(false));
    let refused = Sent::Refused(FailureReason::NotAllowed, None);
    let report = vec![(work[0].clone(), vec![Sent::Done])];
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    assert!(!bench.message("b").read);
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("the second has to be sent too");
    };
    assert_eq!(work[0].sends, [Send::Read(false)]);
    // And the refusal of an old one does not touch a newer one.
    bench.act(&["b"], &MailAction::Read(true));
    let report = vec![(work[0].clone(), vec![refused])];
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    assert!(bench.message("b").read);
}

#[test]
fn a_message_the_server_keeps_failing_at_is_refused_in_the_end() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Read(true));
    let account = bench.account;
    let mut now = NOW;
    let mut sent = 0;
    for _ in 0..20 {
        match bench.work(now) {
            Some(Work::Messages(work)) => {
                sent += 1;
                let report = vec![(work[0].clone(), vec![Sent::Failing])];
                bench.db(|db| queue::sent(db, &report, None, now, &mut Touched::default()));
                let key = account.to_string();
                assert!(bench.db(|db| queue::next_retry(db, &key, NOW)).is_some());
            }
            Some(Work::Ask(ids) | Work::Check(ids)) => {
                let mut there = remote_message("b", 40);
                there.read = false;
                let answer = Answer::There(
                    Box::new(there),
                    Whereabouts::Folder("inbox".parse().unwrap()),
                );
                bench.db(|db| {
                    queue::learn(db, account, &ids[0], &answer, now, &mut Touched::default())
                });
            }
            Some(other) => panic!("{other:?}"),
            None => {}
        }
        now = Timestamp::from_unix_millis(now.unix_millis() + 3_600_000);
    }
    assert_eq!(sent, 5);
    assert!(!bench.message("b").read);
    assert_eq!(bench.failures()[0].reason, FailureReason::NoAnswer);
    assert!(can_try_again(FailureReason::NoAnswer) && !can_try_again(FailureReason::FolderGone));
}

#[test]
fn messages_of_another_account_are_left_and_counted() {
    let mut bench = Bench::new();
    let other = add_account(&mut bench.connection, 2).id;
    let folders = add_folders(
        &mut bench.connection,
        other,
        vec![placed("inbox", FolderRole::Inbox, "top")],
    );
    add_messages(
        &mut bench.connection,
        folders[0],
        vec![remote_message("x", 5)],
    );
    let work = bench.work;
    let acted = bench.act(&["b", "x"], &MailAction::MoveTo(work));
    assert_eq!(acted.done.unwrap().messages, 1);
    assert_eq!(bench.message("x").folder, folders[0]);
    bench.send_all(&Sent::Done);
    let failure = &bench.failures()[0];
    assert_eq!((failure.failed, failure.messages), (1, 2));
    assert_eq!(failure.reason, FailureReason::OtherAccount);
    let account = bench.account.to_string();
    assert_eq!(bench.db(|db| recent_folders(db, &account)), [work]);
}

#[test]
fn junk_is_moved_and_comes_back() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Junk);
    assert_eq!(bench.message("b").folder, bench.junk);
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    assert!(matches!(
        work[0].sends[..],
        [Send::Move { folder, .. }] if folder == bench.junk
    ));
    let report = vec![(work[0].clone(), vec![Sent::Done])];
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    bench.undo().unwrap();
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    assert!(matches!(work[0].sends[..], [Send::Move { .. }]));
    // Only what is in Junk Email is not junk.
    assert_eq!(bench.act(&["a1"], &MailAction::NotJunk).done, None);
}

// ----- Reading everything -----

#[test]
fn everything_is_read_even_what_is_still_coming_in() {
    let mut bench = Bench::new();
    bench
        .connection
        .execute(
            "UPDATE folders SET unread_count = 9 WHERE server_id = 'inbox'",
            [],
        )
        .unwrap();
    messages::restart_sync(&mut bench.connection, path(), bench.inbox).unwrap();
    let scope = ListScope::Folder(bench.inbox);
    let done = bench.db(|db| mark_all_read(db, scope, NOW)).done.unwrap();
    assert_eq!((done.kind, done.messages), (ActionKind::MarkAllRead, 2));
    let mut old = remote_message("old", 5);
    old.read = false;
    let mut new = remote_message("new", NOW.unix_millis() + 5);
    new.read = false;
    let page = |changes, cursor| MessagePage { changes, cursor };
    let inbox = bench.inbox;
    let link: my_mail_model::DeltaLink = "next".parse().unwrap();
    messages::apply(
        &mut bench.connection,
        path(),
        inbox,
        page(
            vec![
                MessageChange::Upsert(old.clone()),
                MessageChange::Upsert(new),
            ],
            DeltaCursor::Next(link.clone()),
        ),
        NOW,
    )
    .unwrap();
    assert!(bench.message("old").read && !bench.message("new").read);
    // Undone, what comes in from now on stays as it is.
    assert_eq!(bench.undo().unwrap().messages, 3);
    assert!(!bench.message("old").read);
    old.server_id = "older".parse().unwrap();
    messages::apply(
        &mut bench.connection,
        path(),
        inbox,
        page(vec![MessageChange::Upsert(old)], DeltaCursor::Next(link)),
        NOW,
    )
    .unwrap();
    assert!(!bench.message("older").read);
}

#[test]
fn an_account_is_read_in_all_its_folders_and_no_other_is() {
    let mut bench = Bench::new();
    let unread = |id: &str| {
        let mut message = remote_message(id, 50);
        message.read = false;
        message
    };
    let (work, junk) = (bench.work, bench.junk);
    add_messages(&mut bench.connection, work, vec![unread("w")]);
    add_messages(&mut bench.connection, junk, vec![unread("j")]);
    let other = add_account(&mut bench.connection, 2).id;
    let inbox = placed("other", FolderRole::Inbox, "top");
    let inbox = add_folders(&mut bench.connection, other, vec![inbox])[0];
    add_messages(&mut bench.connection, inbox, vec![unread("o")]);
    let account = bench.account;
    let done = bench.db(|db| mark_account_read(db, account, NOW));
    let done = done.done.unwrap();
    assert_eq!((done.kind, done.messages), (ActionKind::MarkAllRead, 4));
    for id in ["a3", "b", "w", "j"] {
        assert!(bench.message(id).read, "{id}");
    }
    assert!(!bench.message("o").read);
    assert_eq!(bench.undo().unwrap().messages, 4);
    assert!(!bench.message("w").read && !bench.message("j").read);
    bench.db(|db| mark_account_read(db, account, NOW));
    let again = bench.db(|db| mark_account_read(db, account, NOW));
    assert_eq!(again.done, None, "nothing is left");
}

// ----- Deleting for good -----

#[test]
fn only_what_was_confirmed_is_deleted_and_only_where_it_was() {
    let mut bench = Bench::new();
    bench.act(&["a1", "a2", "b"], &MailAction::Delete);
    while bench.send_all(&Sent::Done) > 0 {}
    let trash = bench.trash;
    let asked = bench.db(|db| empty(db, trash, NOW)).ask.unwrap();
    assert_eq!(asked.messages(), 3);
    assert_eq!(asked.folder().unwrap().as_str(), "trash");
    assert!(!asked.whole_folder());
    // While the question is open, one more comes in and one is taken out.
    let page = ["a1", "a2", "b", "late"].map(|id| remote_message(id, 50));
    add_messages(&mut bench.connection, trash, page.into());
    bench.act(&["b"], &MailAction::MoveTo(bench.inbox));
    let done = bench.db(|db| delete_forever(db, &asked)).done.unwrap();
    assert_eq!((done.messages, done.undo), (2, false));
    assert!(bench.find("a1").is_none() && bench.find("late").is_some());
    assert!(bench.find("b").is_some());
    assert_eq!(bench.send_all(&Sent::Done), 1, "b goes back");
    let Some(Work::Deletions(work)) = bench.work(NOW) else {
        panic!("nothing to delete");
    };
    assert_eq!(work.len(), 2);
    assert!(
        work.iter()
            .all(|one| one.folders == [seen_in("trash", Some("trash"))])
    );
    // A page that still has it does not bring it back; but when somebody took it out, it stays.
    add_messages(&mut bench.connection, trash, vec![remote_message("a1", 10)]);
    assert!(bench.find("a1").is_none());
    let work_folder = bench.work;
    add_messages(
        &mut bench.connection,
        work_folder,
        vec![remote_message("a1", 10)],
    );
    assert_eq!(bench.message("a1").folder, work_folder);
    let (account, id) = (bench.account, "a2".parse().unwrap());
    let result = DeletionResult::Gone;
    bench.db(|db| queue::deleted(db, account, &id, &result, NOW, &mut Touched::default()));
    let failure = &bench.failures()[0];
    assert_eq!(failure.reason, FailureReason::MovedElsewhere);
    // That one, and the one the user moved while the question was open.
    assert_eq!((failure.failed, failure.messages), (2, 3));
    assert_eq!(bench.db(steps::waiting), 0);
}

#[test]
fn deleting_in_deleted_items_asks_and_a_refusal_brings_it_back() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Delete);
    bench.send_all(&Sent::Done);
    let acted = bench.act(&["b"], &MailAction::Delete);
    assert_eq!(acted.done, None);
    let asked = acted.ask.unwrap();
    let done = bench.db(|db| delete_forever(db, &asked)).done.unwrap();
    assert_eq!(done.subject.unwrap().as_str(), "Subject b");
    let (account, id) = (bench.account, "b".parse().unwrap());
    let there = || {
        Answer::There(
            Box::new(remote_message("b", 40)),
            Whereabouts::Folder("trash".parse().unwrap()),
        )
    };
    // The server fails for a while, then says no.
    let failing = DeletionResult::Failing(Some(there()));
    bench.db(|db| queue::deleted(db, account, &id, &failing, NOW, &mut Touched::default()));
    assert_eq!(bench.work(NOW), None, "later");
    assert!(matches!(
        bench.work(later(60_000)),
        Some(Work::Deletions(_))
    ));
    let refused = DeletionResult::Refused(FailureReason::NotAllowed, None, there());
    bench.db(|db| queue::deleted(db, account, &id, &refused, NOW, &mut Touched::default()));
    assert_eq!(bench.message("b").folder, bench.trash);
    let failure = &bench.failures()[0];
    assert_eq!(failure.kind, ActionKind::DeleteForever);
    // Trying again deletes the same message, which has another row by now, where it was seen.
    let acted = bench.db(|db| try_again(db, failure.step, NOW));
    assert_eq!(acted.done.unwrap().messages, 1);
    assert!(bench.find("b").is_none());
}

/// Another device moves "b" out of Deleted Items, and the user deletes it here again, which waits to be sent.
fn rescued_and_deleted_again(bench: &mut Bench) {
    let work = bench.work;
    add_messages(&mut bench.connection, work, vec![remote_message("b", 2)]);
    assert_eq!(bench.message("b").folder, work);
    bench.act(&["b"], &MailAction::Delete);
    assert_eq!(bench.message("b").folder, bench.trash);
}

/// Nothing is deleted for good, and the move goes on and can be undone.
fn stays_with_its_move(bench: &mut Bench) {
    assert!(!bench.db(|db| db.exists("SELECT 1 FROM message_deletions", [])));
    assert_eq!(bench.message("b").folder, bench.trash);
    assert_eq!(bench.failures()[0].reason, FailureReason::MovedElsewhere);
    bench.undo();
    assert_eq!(bench.message("b").folder, bench.work);
}

/// The server had it in Deleted Items when the user said yes. The folder it has it in now is not one they said that
/// about.
#[test]
fn trying_again_deletes_nothing_where_somebody_put_it_since() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Delete);
    while bench.send_all(&Sent::Done) > 0 {}
    let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    let refused = DeletionResult::Refused(FailureReason::NotAllowed, None, there("b", "trash"));
    bench.deleted("b", &refused);
    let failure = bench.failures().remove(0);
    rescued_and_deleted_again(&mut bench);
    bench.db(|db| try_again(db, failure.step, NOW));
    stays_with_its_move(&mut bench);
}

#[test]
fn a_late_yes_deletes_nothing_where_somebody_put_it_since() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Delete);
    while bench.send_all(&Sent::Done) > 0 {}
    let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
    rescued_and_deleted_again(&mut bench);
    bench.db(|db| delete_forever(db, &asked));
    stays_with_its_move(&mut bench);
}

/// Everything the question was about was moved before the answer: nothing is deleted, and that is said.
#[test]
fn a_yes_about_what_has_been_moved_is_answered() {
    let mut bench = Bench::new();
    bench.act(&["a1", "b"], &MailAction::Delete);
    while bench.send_all(&Sent::Done) > 0 {}
    let asked = bench.act(&["a1", "b"], &MailAction::Delete).ask.unwrap();
    let inbox = bench.inbox;
    add_messages(
        &mut bench.connection,
        inbox,
        vec![remote_message("a1", 10), remote_message("b", 40)],
    );
    let acted = bench.db(|db| delete_forever(db, &asked));
    assert_eq!(acted.done, None);
    let failure = bench.failures().remove(0);
    assert_eq!(
        (failure.failed, failure.messages, failure.reason),
        (2, 2, FailureReason::MovedElsewhere)
    );
    // Nothing is deleted. Only a page had them there, which can be older than the move: the server is asked where they are.
    let Some(Work::Check(asked)) = bench.work(NOW) else {
        panic!("they are not asked for");
    };
    assert_eq!(asked.len(), 2);
    for one in asked {
        let (account, there) = (bench.account, there(one.as_str(), "inbox"));
        bench.db(|db| queue::learn(db, account, &one, &there, NOW, &mut Touched::default()));
        assert_eq!(bench.message(one.as_str()).folder, inbox);
    }
    assert_eq!(bench.work(NOW), None);
    // So moving them to Deleted Items was not done either, and that is told too.
    let told = bench.failures();
    assert_eq!((told.len(), told[0].failed), (1, 2));
    assert_eq!(told[0].reason, FailureReason::NoAnswer);
    // The same when they are where they were, but in a folder that has left Deleted Items.
    let mut bench = Bench::with_work_in_trash();
    let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
    bench.work_moves_to("top");
    assert_eq!(bench.db(|db| delete_forever(db, &asked)).done, None);
    let failure = bench.failures().remove(0);
    assert_eq!((failure.failed, failure.messages), (1, 1));
    assert_eq!(failure.subject.unwrap().as_str(), "Subject b");
    // What is gone altogether is what the user wanted.
    let asked = bench.act(&["a1"], &MailAction::DeleteForever).ask.unwrap();
    bench
        .connection
        .execute("DELETE FROM messages WHERE server_id = 'a1'", [])
        .unwrap();
    assert_eq!(bench.db(|db| delete_forever(db, &asked)).done, None);
    assert_eq!(bench.failures(), []);
}

fn seen_in(folder: &str, bin: Option<&str>) -> SeenIn {
    SeenIn {
        folder: folder.parse().unwrap(),
        bin: bin.map(|bin| bin.parse().unwrap()),
    }
}

impl Bench {
    /// "work" with `b` in it, in Deleted Items, here and on the server.
    fn with_work_in_trash() -> Self {
        let mut bench = Self::new();
        let work = bench.work;
        bench.act(&["b"], &MailAction::MoveTo(work));
        bench.send_all(&Sent::Done);
        bench.db(|db| delete_folder(db, work)).unwrap();
        bench.work(NOW);
        bench.folder_sent(work, FolderResult::Now(work_in("trash")));
        bench
    }

    /// The question about deleting "work" for good.
    fn ask_about_work(&mut self) -> Deletion {
        let work = self.work;
        self.db(|db| delete_folder(db, work)).unwrap().ask.unwrap()
    }

    /// Somebody else moved "work".
    fn work_moves_to(&mut self, parent: &str) {
        self.folder_page(vec![FolderChange::Upsert(work_in(parent))]);
    }

    fn deleted(&mut self, server_id: &str, result: &DeletionResult) {
        let (account, id) = (self.account, server_id.parse().unwrap());
        self.db(|db| queue::deleted(db, account, &id, result, NOW, &mut Touched::default()));
    }

    fn deletions(&mut self) -> Vec<DeletionWork> {
        match self.work(NOW) {
            Some(Work::Deletions(work)) => work,
            other => panic!("not deletions: {other:?}"),
        }
    }
}

fn work_in(parent: &str) -> RemoteFolder {
    placed("work", FolderRole::Regular, parent)
}

fn there(id: &str, folder: &str) -> Answer {
    Answer::There(
        Box::new(remote_message(id, 40)),
        Whereabouts::Folder(folder.parse().unwrap()),
    )
}

#[test]
fn trying_again_deletes_only_what_is_where_the_user_saw_it() {
    let mut bench = Bench::new();
    let all = ["a1", "a2", "a3", "b"];
    bench.act(&all, &MailAction::Delete);
    while bench.send_all(&Sent::Done) > 0 {}
    let asked = bench.act(&all, &MailAction::Delete).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    let refused =
        |id: &str| DeletionResult::Refused(FailureReason::NotAllowed, None, there(id, "trash"));
    for id in ["a1", "a2", "a3"] {
        bench.deleted(id, &refused(id));
    }
    // This one was rescued on another device before it could be deleted.
    bench.deleted("b", &DeletionResult::MovedElsewhere(there("b", "work")));
    let failure = bench.failures().remove(0);
    assert_eq!(
        (failure.failed, failure.reason),
        (4, FailureReason::NotAllowed)
    );
    assert!(can_try_again(failure.reason));
    // Of the refused ones the user takes one back, and another device moves one.
    let (inbox, junk) = (bench.inbox, bench.junk);
    bench.act(&["a1"], &MailAction::MoveTo(inbox));
    bench.send_all(&Sent::Done);
    add_messages(&mut bench.connection, junk, vec![remote_message("a2", 20)]);

    let acted = bench.db(|db| try_again(db, failure.step, NOW));
    assert_eq!(acted.done.unwrap().messages, 1);
    let deletions = bench.deletions();
    assert_eq!(deletions.len(), 1);
    assert_eq!(deletions[0].server_id.as_str(), "a3");
    assert_eq!(bench.message("a1").folder, bench.inbox);
    assert_eq!(bench.message("a2").folder, bench.junk);
    assert_eq!(bench.message("b").folder, bench.work);
    // The others are told, and there is nothing to try again about them.
    bench.deleted("a3", &DeletionResult::Gone);
    let told = bench.failures().remove(0);
    assert_eq!(
        (told.failed, told.messages, told.reason),
        (3, 4, FailureReason::MovedElsewhere)
    );
    let again = bench.db(|db| try_again(db, told.step, NOW));
    assert_eq!(again.done, None);
    assert_eq!(bench.work(NOW), None);
}

#[test]
fn trying_again_leaves_what_is_in_a_folder_that_was_taken_out() {
    let mut bench = Bench::with_work_in_trash();
    let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    let refused = DeletionResult::Refused(FailureReason::NotAllowed, None, there("b", "work"));
    bench.deleted("b", &refused);
    let failure = bench.failures().remove(0);
    // The message is in the same folder, but that is not in Deleted Items any more.
    bench.work_moves_to("top");
    let acted = bench.db(|db| try_again(db, failure.step, NOW));
    assert_eq!(acted.done, None);
    assert!(bench.find("b").is_some());
    assert_eq!(bench.failures()[0].reason, FailureReason::MovedElsewhere);
    // Deleted from an ordinary folder it could be, wherever that is now.
    let forever = bench.act(&["b"], &MailAction::DeleteForever).ask.unwrap();
    bench.db(|db| delete_forever(db, &forever));
    assert_eq!(bench.deletions()[0].folders, [seen_in("work", None)]);
    bench.deleted("b", &refused);
    let failure = bench.failures().remove(0);
    bench.work_moves_to("junk");
    let acted = bench.db(|db| try_again(db, failure.step, NOW));
    assert_eq!(acted.done.unwrap().messages, 1);
}

#[test]
fn only_what_can_pass_is_tried_again_in_a_step_with_several_reasons() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench.act(&["b", "a1"], &MailAction::MoveTo(work));
    let Some(Work::Messages(sent)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    let report = sent
        .into_iter()
        .map(|one| {
            let reason = if one.server_id.as_str() == "b" {
                FailureReason::NotAllowed
            } else {
                FailureReason::FolderGone
            };
            (one, vec![Sent::Refused(reason, None)])
        })
        .collect::<Vec<_>>();
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    let failure = bench.failures().remove(0);
    let acted = bench.db(|db| try_again(db, failure.step, NOW));
    assert_eq!(acted.done.unwrap().messages, 1);
    assert_eq!(bench.message("b").folder, work);
    assert_eq!(bench.message("a1").folder, bench.inbox);
}

#[test]
fn a_folder_taken_out_while_the_question_is_open_is_not_deleted() {
    let mut bench = Bench::with_work_in_trash();
    let folder = bench.ask_about_work();
    let message = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
    bench.work_moves_to("top");
    for asked in [folder, message] {
        let acted = bench.db(|db| delete_forever(db, &asked));
        assert_eq!(acted.done, None);
        assert_eq!(bench.failures()[0].reason, FailureReason::MovedElsewhere);
        assert_eq!(bench.work(NOW), None);
        assert!(bench.find("b").is_some() && !bench.folder("work").hidden);
    }
}

#[test]
fn a_folder_taken_out_on_the_server_comes_back_with_its_messages() {
    let mut bench = Bench::with_work_in_trash();
    let asked = bench.ask_about_work();
    bench.db(|db| delete_forever(db, &asked));
    assert_eq!(
        bench.deletions()[0].folders,
        [seen_in("work", Some("trash"))]
    );
    bench.deleted("b", &DeletionResult::MovedElsewhere(there("b", "work")));
    let Some(Work::Folder(sent)) = bench.work(NOW) else {
        panic!("then the folder");
    };
    let task = FolderTask::DeleteForever {
        server_id: "work".parse().unwrap(),
        bin: Some("trash".parse().unwrap()),
    };
    assert_eq!(sent.task, task);
    let work = bench.work;
    bench.folder_sent(work, FolderResult::MovedElsewhere(work_in("top")));
    let folder = bench.folder("work");
    assert_eq!(folder.parent.unwrap().as_str(), "top");
    assert!(!folder.hidden);
    assert_eq!(bench.message("b").folder, work);
    assert_eq!(bench.db(steps::waiting), 0);
    assert_eq!(bench.failures()[0].reason, FailureReason::MovedElsewhere);
}

#[test]
fn a_bin_that_is_no_more_holds_nothing() {
    let mut bench = Bench::with_work_in_trash();
    let asked = bench.ask_about_work();
    bench.db(|db| delete_forever(db, &asked));
    for table in ["message_deletions SET was_bin = 0,", "folder_changes SET"] {
        let sql = format!("UPDATE {table} bin = 0");
        bench.db(|db| db.run(&sql, []).map(drop));
    }
    assert_eq!(bench.deletions()[0].folders, []);
    bench.deleted("b", &DeletionResult::Gone);
    let Some(Work::Folder(sent)) = bench.work(NOW) else {
        panic!("then the folder");
    };
    assert!(matches!(
        sent.task,
        FolderTask::DeleteForever { bin: None, .. }
    ));
}

#[test]
fn a_folder_goes_into_deleted_items_before_anything_of_it_is_deleted_for_good() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench.act(&["b"], &MailAction::MoveTo(work));
    bench.send_all(&Sent::Done);
    bench.db(|db| delete_folder(db, work)).unwrap();
    let asked = bench.ask_about_work();
    bench.db(|db| delete_forever(db, &asked));
    let Some(Work::Folder(sent)) = bench.work(NOW) else {
        panic!("the folder first");
    };
    assert!(matches!(sent.task, FolderTask::Change { .. }));
    // While it is put off, so are the messages.
    bench.folder_sent(work, FolderResult::Failing);
    assert_eq!(bench.work(NOW), None);
    assert!(matches!(bench.work(later(60_000)), Some(Work::Folder(_))));
    bench.folder_sent(work, FolderResult::Now(work_in("trash")));
    assert_eq!(bench.deletions().len(), 1);
}

#[test]
fn a_folder_that_did_not_stay_in_deleted_items_is_not_deleted_for_good() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench.act(&["b"], &MailAction::MoveTo(work));
    bench.send_all(&Sent::Done);
    bench.db(|db| delete_folder(db, work)).unwrap();
    let asked = bench.ask_about_work();
    bench.db(|db| delete_forever(db, &asked));
    // The answer to the move is lost. The folder is at the top: perhaps it never went, perhaps
    // somebody took it out. It goes to Deleted Items, which can be undone, and no further.
    bench.work(NOW);
    let Some(Work::Folder(look)) = bench.work(NOW) else {
        panic!("it is looked for");
    };
    assert!(look.unsure);
    bench.folder_sent(work, FolderResult::Now(work_in("top")));
    let Some(Work::Folder(again)) = bench.work(NOW) else {
        panic!("it is moved");
    };
    assert!(matches!(again.task, FolderTask::Change { .. }));
    bench.folder_sent(work, FolderResult::Now(work_in("trash")));
    assert_eq!(bench.deletions()[0].folders, []);
    bench.deleted("b", &DeletionResult::MovedElsewhere(there("b", "work")));
    let Some(Work::Folder(last)) = bench.work(NOW) else {
        panic!("then the folder");
    };
    assert!(matches!(
        last.task,
        FolderTask::DeleteForever { bin: None, .. }
    ));
}

#[test]
fn where_a_message_was_counts_only_while_its_move_was_never_sent() {
    for sent in [false, true] {
        let mut bench = Bench::new();
        bench.act(&["b"], &MailAction::Delete);
        if sent {
            // No answer: it may have been moved, and been put back by somebody.
            bench.work(NOW);
        }
        let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
        bench.db(|db| delete_forever(db, &asked));
        let mut expected = vec![seen_in("trash", Some("trash"))];
        if !sent {
            expected.push(seen_in("inbox", None));
        }
        assert_eq!(bench.deletions()[0].folders, expected);
    }
}

#[test]
fn where_a_message_was_has_to_lie_in_its_bin_too() {
    let mut bench = Bench::with_work_in_trash();
    // Moved here from a folder in Deleted Items to Deleted Items itself, which is not sent yet.
    let trash = bench.trash;
    bench.act(&["b"], &MailAction::MoveTo(trash));
    let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    assert_eq!(
        bench.deletions()[0].folders,
        [
            seen_in("trash", Some("trash")),
            seen_in("work", Some("trash"))
        ]
    );
}

#[test]
fn a_folder_waits_for_what_the_user_took_out_of_it() {
    let mut bench = Bench::with_work_in_trash();
    let work = bench.work;
    bench.folder_page(vec![FolderChange::Upsert(placed(
        "inside",
        FolderRole::Regular,
        "work",
    ))]);
    let inside = bench.folder("inside").id;
    add_messages(&mut bench.connection, inside, Vec::new());
    let inbox = bench.inbox;
    bench.act(&["b"], &MailAction::MoveTo(inbox));
    bench
        .db(|db| change_folder(db, inside, Rearranged::Into(None)))
        .unwrap();
    let asked = bench.ask_about_work();
    assert_eq!(asked.messages(), 0);
    bench.db(|db| delete_forever(db, &asked));
    // First the folder out of it, then the message, and only then itself.
    let Some(Work::Folder(sent)) = bench.work(NOW) else {
        panic!("the folder in it first");
    };
    assert_eq!(sent.folder, inside);
    bench.folder_sent(inside, FolderResult::Failing);
    assert_eq!(bench.send_all(&Sent::Unknown), 1);
    assert!(matches!(bench.work(NOW), Some(Work::Ask(_))));
    let (account, id) = (bench.account, "b".parse().unwrap());
    let answer = there("b", "inbox");
    bench.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
    assert_eq!(bench.work(NOW), None, "the folder in it is still to go");
    let Some(Work::Folder(sent)) = bench.work(later(60_000)) else {
        panic!("again");
    };
    assert_eq!(sent.folder, inside);
    let out = placed("inside", FolderRole::Regular, "top");
    bench.folder_sent(inside, FolderResult::Now(out));
    let Some(Work::Folder(sent)) = bench.work(NOW) else {
        panic!("now itself");
    };
    assert_eq!(sent.folder, work);
    assert!(matches!(sent.task, FolderTask::DeleteForever { .. }));
}

#[test]
fn a_folder_that_is_not_read_to_its_end_is_not_emptied() {
    let mut bench = Bench::new();
    bench
        .connection
        .execute("UPDATE folders SET total_count = 9", [])
        .unwrap();
    messages::restart_sync(&mut bench.connection, path(), bench.trash).unwrap();
    messages::restart_sync(&mut bench.connection, path(), bench.inbox).unwrap();
    for folder in [bench.trash, bench.inbox] {
        let acted = bench.db(|db| empty(db, folder, NOW));
        assert_eq!((acted.done, acted.ask), (None, None));
        assert_eq!(bench.failures()[0].reason, FailureReason::StillReading);
    }
    assert_eq!(bench.message("b").folder, bench.inbox);
}

#[test]
fn a_folder_in_deleted_items_goes_after_its_messages_and_only_when_empty() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench.act(&["b"], &MailAction::MoveTo(work));
    bench.send_all(&Sent::Done);
    let done = bench
        .db(|db| delete_folder(db, work))
        .unwrap()
        .done
        .unwrap();
    assert!(done.undo);
    let Some(Work::Folder(sent)) = bench.work(NOW) else {
        panic!("nothing to do");
    };
    assert!(matches!(
        sent.task,
        FolderTask::Change {
            to_deleted_items: true,
            name: None,
            ..
        }
    ));
    // The server gave it a number.
    let mut remote = placed("work", FolderRole::Regular, "trash");
    remote.name = FolderName::new("work (2)");
    bench.folder_sent(work, FolderResult::Now(remote));
    assert_eq!(bench.folder("work (2)").id, work);
    assert_eq!(bench.db(steps::waiting), 0);

    let asked = bench.db(|db| delete_folder(db, work)).unwrap().ask.unwrap();
    assert_eq!((asked.messages(), asked.whole_folder()), (1, true));
    bench.db(|db| delete_forever(db, &asked));
    assert!(bench.folder("work (2)").hidden);
    assert!(matches!(bench.work(NOW), Some(Work::Deletions(_))));
    let (account, id) = (bench.account, "b".parse().unwrap());
    let result = DeletionResult::Gone;
    bench.db(|db| queue::deleted(db, account, &id, &result, NOW, &mut Touched::default()));
    let Some(Work::Folder(sent)) = bench.work(NOW) else {
        panic!("now the folder");
    };
    assert!(matches!(sent.task, FolderTask::DeleteForever { .. }));
    let refused = FolderResult::Refused(FailureReason::NotEmpty, None);
    bench.folder_sent(work, refused);
    assert!(!bench.folder("work (2)").hidden);
    assert_eq!(bench.failures()[0].reason, FailureReason::NotEmpty);
    let asked = bench.db(|db| delete_folder(db, work)).unwrap().ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    bench.folder_sent(work, FolderResult::Gone);
    assert!(bench.folders().iter().all(|folder| folder.id != work));
}

#[test]
fn undoing_a_deleted_folder_gives_back_its_name_and_place() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench.db(|db| delete_folder(db, work)).unwrap();
    bench.work(NOW);
    let mut remote = placed("work", FolderRole::Regular, "trash");
    remote.name = FolderName::new("work (2)");
    bench.folder_sent(work, FolderResult::Now(remote));
    bench.undo().unwrap();
    let folder = bench.folder("work");
    assert_eq!(folder.parent.unwrap().as_str(), "top");
    let Some(Work::Folder(sent)) = bench.work(NOW) else {
        panic!("nothing to do");
    };
    assert!(matches!(
        sent.task,
        FolderTask::Change {
            name: Some(_),
            parent: Some(_),
            to_deleted_items: false,
            ..
        }
    ));
}

// ----- Folders -----

#[test]
fn a_new_folder_is_used_at_once_and_its_messages_wait_for_it() {
    let mut bench = Bench::new();
    let chosen = bench.chosen(&["b"]);
    let (folder, acted) = bench.create(" Plans ", Some(&chosen));
    assert_eq!(acted.done.unwrap().messages, 1);
    assert_eq!(bench.message("b").folder, folder);
    assert_eq!(bench.db(steps::waiting), 1);
    let Some(Work::Folder(work)) = bench.work(NOW) else {
        panic!("the folder first");
    };
    let FolderTask::Create { parent, name } = &work.task else {
        panic!("{work:?}");
    };
    assert_eq!(
        (parent.as_ref().unwrap().as_str(), name.as_str()),
        ("top", "Plans")
    );
    // The answer is lost; the folder list has it.
    let mut remote = placed("real", FolderRole::Regular, "top");
    remote.name = FolderName::new("PLANS");
    let applied = bench.folder_page(vec![FolderChange::Upsert(remote)]);
    assert_eq!(applied.added, [folder]);
    assert_eq!(bench.folder("PLANS").server_id.as_str(), "real");
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("then the message");
    };
    assert!(matches!(
        &work[0].sends[..],
        [Send::Move { server_id, .. }] if server_id.as_str() == "real"
    ));
}

#[test]
fn undoing_a_new_folder_takes_it_away() {
    let mut bench = Bench::new();
    let chosen = bench.chosen(&["b"]);
    let (folder, _) = bench.create("Plans", Some(&chosen));
    bench.undo().unwrap();
    assert_eq!(bench.message("b").folder, bench.inbox);
    assert!(bench.folders().iter().all(|known| known.id != folder));
    assert_eq!(bench.work(NOW), None);
    // One the server made for us goes to Deleted Items instead.
    let (folder, _) = bench.create("Plans", None);
    bench.work(NOW);
    bench.folder_sent(folder, FolderResult::Made(plans()));
    assert!(!bench.undo().unwrap().folder_stays);
    let trash = bench.folder("trash").server_id;
    assert_eq!(bench.folder("Plans").parent, Some(trash));
    let Some(Work::Folder(work)) = bench.work(NOW) else {
        panic!("it has to be moved now");
    };
    assert!(matches!(
        work.task,
        FolderTask::Change {
            to_deleted_items: true,
            ..
        }
    ));
    // When the server refuses that, it is deleting the folder that failed, and it can be tried again.
    let refused = FolderResult::Refused(FailureReason::NotAllowed, None);
    bench.folder_sent(folder, refused);
    let failure = bench.failures().remove(0);
    let deleting = ActionKind::DeleteFolder {
        folder: FolderName::new("Plans"),
    };
    assert_eq!(
        (&failure.kind, failure.reason, failure.failed),
        (&deleting, FailureReason::NotAllowed, 0)
    );
    assert_eq!(bench.folder("Plans").parent, Some("top".parse().unwrap()));
    bench.db(|db| try_again(db, failure.step, NOW));
    assert!(matches!(bench.work(NOW), Some(Work::Folder(_))));
}

/// The folder "Plans" as the server has it.
fn plans() -> RemoteFolder {
    RemoteFolder {
        name: FolderName::new("Plans"),
        ..placed("real", FolderRole::Regular, "top")
    }
}

#[test]
fn undoing_a_new_folder_leaves_one_that_may_have_been_there() {
    // How our side learns of the folder: the list had it, or the answer to our request is lost.
    for listed in [true, false] {
        let mut bench = Bench::new();
        let chosen = bench.chosen(&["b"]);
        let (folder, _) = bench.create("Plans", Some(&chosen));
        bench.work(NOW);
        if listed {
            bench.folder_page(vec![FolderChange::Upsert(plans())]);
            // What the server says of it later does not make it ours.
            bench.folder_sent(folder, FolderResult::Now(plans()));
        }
        let undone = bench.undo().unwrap();
        assert_eq!((undone.messages, undone.folder_stays), (1, true));
        let failure = bench.failures().remove(0);
        assert_eq!(failure.reason, FailureReason::NotMadeHere);
        assert!(matches!(failure.kind, ActionKind::DeleteFolder { .. }));
        assert_eq!(
            bench.message("b").folder,
            bench.inbox,
            "its own move is back"
        );
        let top = Some("top".parse().unwrap());
        assert_eq!(bench.folder("Plans").parent, top, "listed: {listed}");
        assert_eq!(bench.folder("Plans").id, folder);
        // Nor does an answer that comes after all.
        bench.folder_sent(folder, FolderResult::Made(plans()));
        assert_eq!(bench.folder("Plans").parent, top);
        assert_eq!(bench.db(steps::waiting), 0);
    }
}

#[test]
fn undoing_a_new_folder_leaves_what_came_into_it_since() {
    for made in [true, false] {
        let mut bench = Bench::new();
        let (folder, acted) = bench.create("Plans", None);
        if made {
            bench.work(NOW);
            bench.folder_sent(folder, FolderResult::Made(plans()));
        }
        bench.act(&["b"], &MailAction::MoveTo(folder));
        let undone = bench
            .db(|db| undo(db, Some(acted.done.unwrap().step)))
            .unwrap();
        assert_eq!((undone.messages, undone.folder_stays), (0, true));
        assert_eq!(bench.failures()[0].reason, FailureReason::NotEmpty);
        assert_eq!(bench.message("b").folder, folder);
        let top = Some("top".parse().unwrap());
        assert_eq!(bench.folder("Plans").parent, top, "made: {made}");
    }
}

#[test]
fn a_refused_folder_gives_back_its_messages() {
    let mut bench = Bench::new();
    let chosen = bench.chosen(&["b"]);
    let (folder, _) = bench.create("Plans", Some(&chosen));
    let account = bench.account;
    let inside = bench
        .db(|db| create_folder(db, account, Some(folder), "Inside", None, NOW))
        .unwrap()
        .0;
    bench.act(&["a1"], &MailAction::MoveTo(inside));
    bench.folder_sent(
        folder,
        FolderResult::Refused(FailureReason::NameTaken, None),
    );
    assert_eq!(bench.message("b").folder, bench.inbox);
    assert_eq!(bench.message("a1").folder, bench.inbox);
    assert_eq!(bench.folders().len(), 4);
    let failures = bench.failures();
    assert_eq!(failures.len(), 3);
    assert_eq!(failures[0].reason, FailureReason::NameTaken);
    assert_eq!(failures[1].reason, FailureReason::FolderGone);
    assert_eq!(bench.db(steps::waiting), 0);
}

#[test]
fn a_folder_removed_on_the_server_loses_nothing_that_is_elsewhere() {
    let mut bench = Bench::new();
    let work = bench.work;
    add_messages(&mut bench.connection, work, vec![remote_message("w", 1)]);
    let others = bench.folder_page(vec![FolderChange::Upsert(placed(
        "other",
        FolderRole::Regular,
        "top",
    ))]);
    let other = others.added[0];
    add_messages(&mut bench.connection, other, vec![remote_message("o", 1)]);
    // Here `b` and the folder `other` are in `work`; the server has not heard yet.
    bench.act(&["b"], &MailAction::MoveTo(work));
    bench
        .db(|db| change_folder(db, other, Rearranged::Into(Some(work))))
        .unwrap();
    let (new, _) = {
        let account = bench.account;
        bench
            .db(|db| create_folder(db, account, Some(work), "New", None, NOW))
            .unwrap()
    };
    bench.act(&["a1"], &MailAction::MoveTo(new));
    let applied = bench.folder_page(vec![FolderChange::Remove("work".parse().unwrap())]);
    assert_eq!(applied.removed, [work]);
    assert_eq!(bench.message("b").folder, bench.inbox);
    assert_eq!(bench.message("a1").folder, bench.inbox);
    assert_eq!(bench.message("o").folder, other);
    assert_eq!(bench.folder("other").parent.unwrap().as_str(), "top");
    assert!(bench.find("w").is_none());
    assert!(applied.touched.messages.contains(&bench.id("b")));
    assert!(
        bench
            .failures()
            .iter()
            .all(|failure| failure.reason == FailureReason::FolderGone)
    );
}

impl Bench {
    /// The folder "other" in "work", with a mail that the user is just flagging.
    fn other_in_work(&mut self) -> FolderId {
        let page = vec![FolderChange::Upsert(placed(
            "other",
            FolderRole::Regular,
            "work",
        ))];
        let other = self.folder_page(page).added[0];
        add_messages(&mut self.connection, other, vec![remote_message("o", 1)]);
        self.act(&["o"], &MailAction::Flag(FlagChange::Set));
        other
    }

    fn folder_sent_for(&mut self, result: FolderResult) {
        assert!(matches!(self.work(NOW), Some(Work::Folder(_))));
        let work = self.work;
        self.folder_sent(work, result);
    }
}

/// Another device took "other" out of "work" and deleted "work"; what we hear first is that "work" is gone: from the list, or as the answer to
/// the user's own change. Nothing says that "other" went with it, so it stays, with what waits in it.
#[test]
fn a_folder_that_was_taken_out_of_one_that_is_gone_stays() {
    for answered in [false, true] {
        let mut bench = Bench::new();
        let (work, other) = (bench.work, bench.other_in_work());
        if answered {
            let renamed = Rearranged::Named("Another");
            bench.db(|db| change_folder(db, work, renamed)).unwrap();
            bench.folder_sent_for(FolderResult::Gone);
        } else {
            let applied = bench.folder_page(vec![FolderChange::Remove("work".parse().unwrap())]);
            assert!(applied.removed.is_empty() && applied.again);
        }
        assert!(bench.folders().iter().any(|one| one.id == work));
        let moved = placed("other", FolderRole::Regular, "top");
        let applied = bench.folder_page(vec![FolderChange::Upsert(moved)]);
        assert_eq!((&applied.removed[..], applied.again), (&[work][..], false));
        assert_eq!(bench.message("o").folder, other, "answered: {answered}");
        assert_eq!(bench.send_all(&Sent::Done), 1, "the flag");
    }
}

/// The next round says nothing of it, or the same one names it: it went as well.
#[test]
fn a_folder_that_went_with_the_one_it_was_in_goes() {
    let gone = |id: &str| FolderChange::Remove(id.parse().unwrap());
    for named in [false, true] {
        let mut bench = Bench::new();
        let (work, other) = (bench.work, bench.other_in_work());
        let mut page = vec![gone("work")];
        if named {
            page.push(gone("other"));
        }
        let mut applied = bench.folder_page(page);
        assert_eq!(applied.again, !named);
        if !named {
            applied = bench.folder_page(Vec::new());
        }
        assert_eq!(applied.removed, [work, other]);
        assert!(!applied.again && bench.find("o").is_none());
    }
}

/// It is said to be gone while a round of the list is being read, by one of its pages or as the answer to the user's own change. That round began
/// before, so its end says nothing about what was in the folder: only the next one does.
#[test]
fn a_folder_that_goes_in_the_middle_of_a_round_waits_for_the_next() {
    for answered in [false, true] {
        let mut bench = Bench::new();
        let (work, other) = (bench.work, bench.other_in_work());
        let mut changes = Vec::new();
        if answered {
            let renamed = Rearranged::Named("Another");
            bench.db(|db| change_folder(db, work, renamed)).unwrap();
        } else {
            changes.push(FolderChange::Remove("work".parse().unwrap()));
        }
        let page = FolderPage {
            changes,
            cursor: DeltaCursor::Next("f2".parse().unwrap()),
        };
        folders::apply(&mut bench.connection, path(), bench.account, page, NOW).unwrap();
        if answered {
            bench.folder_sent_for(FolderResult::Gone);
        }
        let applied = bench.folder_page(Vec::new());
        assert!(applied.removed.is_empty(), "answered: {answered}");
        assert!(applied.again, "answered: {answered}");
        let moved = placed("other", FolderRole::Regular, "top");
        let applied = bench.folder_page(vec![FolderChange::Upsert(moved)]);
        assert_eq!((&applied.removed[..], applied.again), (&[work][..], false));
        assert_eq!(bench.message("o").folder, other, "answered: {answered}");
    }
}

/// It was not gone after all: what the user did to it is sent.
#[test]
fn a_folder_that_is_there_again_is_changed_as_the_user_wants() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench.other_in_work();
    bench.send_all(&Sent::Done);
    let renamed = Rearranged::Named("Another");
    bench.db(|db| change_folder(db, work, renamed)).unwrap();
    bench.folder_sent_for(FolderResult::Gone);
    assert_eq!(bench.work(NOW), None);
    let there = placed("work", FolderRole::Regular, "top");
    let applied = bench.folder_page(vec![FolderChange::Upsert(there)]);
    assert!(applied.removed.is_empty() && !applied.again);
    let Some(Work::Folder(sent)) = bench.work(NOW) else {
        panic!("it is not renamed");
    };
    assert_eq!(sent.folder, work);
}

#[test]
fn the_end_of_a_full_pass_keeps_a_folder_that_is_still_to_be_made() {
    let mut bench = Bench::new();
    let (folder, _) = bench.create("Plans", None);
    folders::restart_sync(&mut bench.connection, path(), bench.account).unwrap();
    let applied = bench.folder_page(vec![
        FolderChange::Upsert(placed("inbox", FolderRole::Inbox, "top")),
        FolderChange::Upsert(placed("trash", FolderRole::DeletedItems, "top")),
    ]);
    assert!(applied.completed_full_pass);
    assert_eq!(applied.removed.len(), 2);
    assert_eq!(bench.folder("Plans").id, folder);
}

#[test]
fn what_is_wrong_with_a_folder_is_said() {
    let mut bench = Bench::new();
    let (account, inbox, work) = (bench.account, bench.inbox, bench.work);
    let gone = FolderId::from_raw(999).unwrap();
    let long = "x".repeat(256);
    for (parent, name, problem) in [
        (None, "WORK", FolderProblem::NameTaken),
        (None, " ", FolderProblem::NoName),
        (None, long.as_str(), FolderProblem::NameTooLong),
        (Some(gone), "x", FolderProblem::Gone),
    ] {
        let answer = bench.db(|db| create_folder(db, account, parent, name, None, NOW));
        assert_eq!(answer.unwrap_err(), problem);
    }
    let (inside, _) = bench
        .db(|db| create_folder(db, account, Some(work), "Inside", None, NOW))
        .unwrap();
    let mut change = |folder, how| bench.db(|db| change_folder(db, folder, how));
    for (folder, how, problem) in [
        (inbox, Rearranged::Named("x"), FolderProblem::Standard),
        (gone, Rearranged::Named("x"), FolderProblem::Gone),
        (work, Rearranged::Named("Inbox"), FolderProblem::NameTaken),
        (
            work,
            Rearranged::Into(Some(inside)),
            FolderProblem::InsideItself,
        ),
        (
            work,
            Rearranged::Into(Some(work)),
            FolderProblem::InsideItself,
        ),
        (work, Rearranged::Into(Some(gone)), FolderProblem::Gone),
    ] {
        assert_eq!(change(folder, how).unwrap_err(), problem);
    }
    assert_eq!(change(work, Rearranged::Named("work")).unwrap().done, None);
    assert_eq!(
        change(work, Rearranged::Named("Work"))
            .unwrap()
            .done
            .unwrap()
            .kind,
        ActionKind::RenameFolder {
            from: FolderName::new("work"),
            to: FolderName::new("Work")
        }
    );
    assert_eq!(
        bench.db(|db| delete_folder(db, inbox)).unwrap_err(),
        FolderProblem::Standard
    );
    assert_eq!(
        bench.db(|db| delete_folder(db, gone)).unwrap_err(),
        FolderProblem::Gone
    );
}

#[test]
fn a_renamed_folder_keeps_its_new_name_over_the_old_one_of_a_page() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench
        .db(|db| change_folder(db, work, Rearranged::Named("Projects")))
        .unwrap();
    bench.folder_page(vec![FolderChange::Upsert(placed(
        "work",
        FolderRole::Regular,
        "top",
    ))]);
    assert_eq!(bench.folder("Projects").id, work);
    let Some(Work::Folder(sent)) = bench.work(NOW) else {
        panic!("nothing to do");
    };
    assert!(!sent.unsure);
    let Some(Work::Folder(again)) = bench.work(NOW) else {
        panic!("without an answer it is done again");
    };
    assert!(again.unsure);
    for _ in 0..5 {
        bench.folder_sent(work, FolderResult::Failing);
    }
    assert_eq!(bench.folder("work").id, work);
    assert_eq!(bench.failures()[0].reason, FailureReason::NoAnswer);
}

// ----- Snoozing -----

#[test]
fn a_snoozed_message_comes_back_at_its_time_unread_and_on_top() {
    let mut bench = Bench::new();
    bench.act(&["a1"], &MailAction::Snooze(later(60_000)));
    let snoozed = bench.folder("Snoozed");
    let message = bench.message("a1");
    assert_eq!(message.folder, snoozed.id);
    assert_eq!(message.snoozed_until, Some(later(60_000)));
    assert_eq!(message.received_at.unix_millis(), 10);
    assert_eq!(bench.db(snooze::next), Some(later(60_000)));
    assert!(bench.db(|db| snooze::wake(db, later(59_999))).is_empty());
    // A later time for the same message is a step of its own.
    bench.act(&["a1"], &MailAction::Snooze(later(70_000)));
    bench.undo().unwrap();
    assert_eq!(bench.message("a1").snoozed_until, Some(later(60_000)));
    let touched = bench.db(|db| snooze::wake(db, later(61_000)));
    assert_eq!(touched.messages.len(), 1);
    let message = bench.message("a1");
    assert_eq!((message.folder, message.read), (bench.inbox, false));
    assert_eq!(message.snoozed_until, None);
    assert_eq!(message.woken_at, Some(later(60_000)));
    assert_eq!(message.listed_at(), later(60_000));
    assert_eq!(bench.db(snooze::next), None);
}

#[test]
fn undoing_and_unsnoozing_bring_it_back_now() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Snooze(later(60_000)));
    assert_eq!(bench.undo().unwrap().back_in.unwrap().as_str(), "inbox");
    let message = bench.message("b");
    assert_eq!((message.snoozed_until, message.woken_at), (None, None));
    assert_eq!(message.listed_at().unix_millis(), 40);
    bench.act(&["b"], &MailAction::Snooze(later(60_000)));
    bench.act(&["b", "a1"], &MailAction::Unsnooze);
    let message = bench.message("b");
    assert_eq!(message.folder, bench.inbox);
    assert_eq!(message.woken_at, Some(NOW));
    // Moved elsewhere, it is not snoozed any more, and undoing the move snoozes it again.
    bench.act(&["b"], &MailAction::Snooze(later(60_000)));
    bench.act(&["b"], &MailAction::Archive);
    assert_eq!(bench.db(snooze::next), None);
    bench.undo().unwrap();
    assert_eq!(bench.message("b").snoozed_until, Some(later(60_000)));
}

#[test]
fn a_refused_snooze_is_no_snooze() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Snooze(later(60_000)));
    let folder = bench.folder("Snoozed").id;
    let remote = RemoteFolder {
        name: FolderName::new("Snoozed"),
        ..placed("real", FolderRole::Regular, "top")
    };
    bench.work(NOW);
    bench.folder_sent(folder, FolderResult::Now(remote));
    bench.send_all(&Sent::Refused(FailureReason::MailboxFull, None));
    let message = bench.message("b");
    assert_eq!((message.folder, message.snoozed_until), (bench.inbox, None));
    assert_eq!(message.listed_at().unix_millis(), 40);
    assert_eq!(bench.db(snooze::next), None);
}

#[test]
fn a_time_outlives_the_row_and_ends_when_the_message_is_taken_out() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Snooze(later(60_000)));
    let folder = bench.folder("Snoozed").id;
    let (account, id) = (bench.account, "b".parse().unwrap());
    // Read again from the start, the message comes in as a new row.
    bench
        .connection
        .execute("DELETE FROM messages WHERE server_id = 'b'", [])
        .unwrap();
    assert!(bench.db(|db| snooze::wake(db, later(61_000))).is_empty());
    assert!(bench.db(snooze::next).is_some(), "kept until it is seen");
    add_messages(&mut bench.connection, folder, vec![remote_message("b", 40)]);
    assert_eq!(bench.message("b").snoozed_until, Some(later(60_000)));
    // Another device moves it to the Inbox.
    let answer = Answer::There(
        Box::new(remote_message("b", 40)),
        Whereabouts::Folder("inbox".parse().unwrap()),
    );
    bench.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
    assert_eq!(bench.message("b").snoozed_until, None);
    assert!(bench.db(|db| snooze::wake(db, later(61_000))).is_empty());
    assert_eq!(bench.db(snooze::next), None);
}

/// `a1` is snoozed, and the server knows. Answers the Snoozed folder.
fn asleep(bench: &mut Bench) -> FolderId {
    bench.act(&["a1"], &MailAction::Snooze(later(60_000)));
    bench.db(|db| {
        db.run("DELETE FROM folder_changes", [])?;
        db.run("DELETE FROM message_changes", [])?;
        db.run("DELETE FROM message_shadows", [])
    });
    bench.folder("Snoozed").id
}

/// Nothing sleeps for ever: a message the server did not delete is snoozed as before, also when it was in Deleted Items here already.
#[test]
fn a_snoozed_message_that_is_not_deleted_after_all_still_comes_back() {
    for in_bin_first in [false, true] {
        for is_refused in [false, true] {
            let mut bench = Bench::new();
            let folder = asleep(&mut bench);
            if in_bin_first {
                // Two moves, neither of them sent.
                bench.act(&["a1"], &MailAction::Archive);
                bench.act(&["a1"], &MailAction::Delete);
            }
            let asked = bench.act(&["a1"], &MailAction::DeleteForever).ask.unwrap();
            bench.db(|db| delete_forever(db, &asked));
            let account = bench.account;
            let server_folder = bench.db(|db| {
                db.first(
                    "SELECT server_id FROM folders WHERE id = ?1",
                    [folder.raw()],
                    |row| row.get::<_, String>(0),
                )
            });
            let there = Answer::There(
                Box::new(remote_message("a1", 10)),
                Whereabouts::Folder(server_folder.unwrap().parse().unwrap()),
            );
            let result = if is_refused {
                DeletionResult::Refused(FailureReason::NotAllowed, None, there)
            } else {
                DeletionResult::Gone
            };
            let id = "a1".parse().unwrap();
            bench.db(|db| queue::deleted(db, account, &id, &result, NOW, &mut Touched::default()));
            if is_refused {
                assert_eq!(bench.message("a1").snoozed_until, Some(later(60_000)));
            } else {
                assert_eq!(bench.db(snooze::next), None, "nothing is left of it");
            }
        }
    }
}

/// The answer to the move was lost, and the server gave the mail a new id. Under the old one it is gone, and that says nothing: when it
/// comes, it has its time.
#[test]
fn a_time_waits_for_a_mail_that_went_from_under_its_id() {
    for is_here_first in [false, true] {
        let mut bench = Bench::new();
        let folder = asleep(&mut bench);
        let row = bench.message("a1").id.raw();
        bench.db(|db| overlay::doubt(db, row));
        let asked = bench.act(&["a1"], &MailAction::DeleteForever).ask.unwrap();
        bench.db(|db| delete_forever(db, &asked));
        let (account, id) = (bench.account, "a1".parse().unwrap());
        for is_page in [is_here_first, !is_here_first] {
            if is_page {
                let page = MessagePage {
                    changes: vec![MessageChange::UpsertNamed(
                        remote_message("new", 10),
                        crate::MailNames::default(),
                    )],
                    cursor: DeltaCursor::Done("m".parse().unwrap()),
                };
                messages::apply(&mut bench.connection, path(), folder, page, NOW).unwrap();
            } else {
                let gone = DeletionResult::Gone;
                bench
                    .db(|db| queue::deleted(db, account, &id, &gone, NOW, &mut Touched::default()));
            }
        }
        assert_eq!(bench.message("new").snoozed_until, Some(later(60_000)));
    }
}

/// The folder it was in before is gone, so it stays in the Snoozed folder, and still comes back.
#[test]
fn undoing_a_snooze_that_cannot_go_back_leaves_its_time() {
    let mut bench = Bench::new();
    bench.act(&["a1"], &MailAction::MoveTo(bench.work));
    bench.act(&["a1"], &MailAction::Snooze(later(60_000)));
    let work = bench.work;
    bench.db(|db| db.run("DELETE FROM folders WHERE id = ?1", [work.raw()]));
    bench.undo().unwrap();
    let message = bench.message("a1");
    assert_eq!(message.folder, bench.folder("Snoozed").id);
    assert_eq!(message.snoozed_until, Some(later(60_000)));
}

/// While it waits to be deleted, it is a change and nothing that sleeps.
#[test]
fn what_is_to_be_deleted_is_not_counted_as_snoozed() {
    let mut bench = Bench::new();
    let folder = asleep(&mut bench);
    // Its folder is being read.
    bench.db(|db| {
        db.run(
            "INSERT OR REPLACE INTO message_sync (folder_id, cursor_kind, cursor, pass, pass_open) \
             VALUES (?1, 'done', 'c', 1, 1)",
            [folder.raw()],
        )
    });
    let account = bench.account.to_string();
    let asked = bench.act(&["a1"], &MailAction::DeleteForever).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    let lost = bench.db(|db| crate::losses::of(db, &account));
    assert_eq!((lost.changes, lost.snoozed), (1, 0));
}

/// Two moves out of the Snoozed folder, and the server refuses: the first of them had ended the snooze.
#[test]
fn a_message_that_has_to_stay_in_the_snoozed_folder_keeps_its_time() {
    let mut bench = Bench::new();
    let folder = asleep(&mut bench);
    bench.act(&["a1"], &MailAction::MoveTo(bench.work));
    bench.act(&["a1"], &MailAction::Delete);
    let sent = bench.send_all(&Sent::Refused(FailureReason::NotAllowed, None));
    assert_eq!(sent, 1);
    let message = bench.message("a1");
    assert_eq!(message.folder, folder);
    assert_eq!(message.snoozed_until, Some(later(60_000)));
}

// ----- Categories and senders -----

fn remote_category(id: &str, name: &str, colour: u8) -> RemoteCategory {
    RemoteCategory {
        server_id: id.parse().unwrap(),
        name: CategoryName::new(name).unwrap(),
        colour: CategoryColour::preset(colour).unwrap(),
    }
}

#[test]
fn a_category_is_created_coloured_and_deleted() {
    let mut bench = Bench::new();
    let account = bench.account;
    let key = account.to_string();
    let chosen = bench.chosen(&["b"]);
    bench
        .db(|db| {
            let colour = CategoryColour::preset(3).unwrap();
            create_category(db, account, "Travel", colour, Some(&chosen), NOW)
        })
        .unwrap();
    assert_eq!(bench.categories(), [("Travel".to_owned(), Some(3), 1)]);
    let work = bench
        .db(|db| organise::category_work(db, &key, NOW, Turn::New))
        .unwrap();
    assert_eq!(
        work.task,
        CategoryTask::Create(CategoryColour::preset(3).unwrap())
    );
    // Without an answer, the list is read before it is done again.
    let work = bench
        .db(|db| organise::category_work(db, &key, NOW, Turn::New))
        .unwrap();
    assert_eq!(work.task, CategoryTask::ReadList);
    let list = [
        remote_category("c1", "Travel", 3),
        remote_category("c2", "Home", 1),
    ];
    assert!(bench.db(|db| organise::heard_categories(db, &key, &list)));
    assert_eq!(bench.categories().len(), 2);
    assert_eq!(
        bench.db(|db| organise::category_work(db, &key, NOW, Turn::New)),
        None
    );
    // Another colour, then off the list; both are undone.
    let name = CategoryName::new("travel").unwrap();
    let red = CategoryColour::preset(0);
    bench
        .db(|db| change_category(db, account, &name, red))
        .unwrap();
    bench
        .db(|db| change_category(db, account, &name, None))
        .unwrap();
    assert_eq!(bench.categories(), [("Home".to_owned(), Some(1), 0)]);
    let work = bench
        .db(|db| organise::category_work(db, &key, NOW, Turn::New))
        .unwrap();
    assert_eq!(work.task, CategoryTask::Delete("c1".parse().unwrap()));
    bench.db(|db| organise::category_done(db, &key, &name, CategoryResult::Gone, NOW));
    bench.undo().unwrap();
    assert_eq!(bench.categories()[1], ("Travel".to_owned(), Some(0), 1));
    bench.undo().unwrap();
    assert_eq!(bench.categories()[1], ("Travel".to_owned(), Some(3), 1));
    let work = bench
        .db(|db| organise::category_work(db, &key, NOW, Turn::New))
        .unwrap();
    assert_eq!(
        work.task,
        CategoryTask::Create(CategoryColour::preset(3).unwrap())
    );
    let now = CategoryResult::Now(remote_category("c3", "Travel", 3));
    bench.db(|db| organise::category_done(db, &key, &name, now, NOW));
    assert_eq!(
        bench.db(|db| organise::category_work(db, &key, NOW, Turn::New)),
        None
    );
}

#[test]
fn what_is_wrong_with_a_category_is_said_and_a_refusal_is_told() {
    let mut bench = Bench::new();
    let (account, key) = (bench.account, bench.account.to_string());
    bench.category("Travel", 1).unwrap();
    assert_eq!(bench.category("TRAVEL", 2), Err(CategoryProblem::NameTaken));
    assert_eq!(bench.category("\n", 2), Err(CategoryProblem::NoName));
    assert_eq!(
        bench.category(&"x".repeat(256), 2),
        Err(CategoryProblem::NameTooLong)
    );
    let gone = CategoryName::new("Gone").unwrap();
    assert_eq!(
        bench.db(|db| change_category(db, account, &gone, None)),
        Err(CategoryProblem::Gone)
    );
    let name = CategoryName::new("Travel").unwrap();
    let refused = CategoryResult::Refused(FailureReason::NotAllowed, None);
    bench.db(|db| organise::category_done(db, &key, &name, refused, NOW));
    assert_eq!(bench.categories(), []);
    let failure = bench.failures().remove(0);
    assert_eq!(failure.kind, ActionKind::CreateCategory(name.clone()));
    assert_eq!((failure.failed, failure.messages), (0, 0));
    bench.db(|db| try_again(db, failure.step, NOW));
    assert_eq!(bench.categories().len(), 1);
    for _ in 0..5 {
        bench.db(|db| organise::category_done(db, &key, &name, CategoryResult::Failing, NOW));
    }
    assert_eq!(bench.categories(), []);
    assert_eq!(bench.failures()[0].reason, FailureReason::NoAnswer);
}

#[test]
fn a_sender_s_mail_goes_there_from_now_on_until_it_is_undone() {
    let mut bench = Bench::new();
    let key = bench.account.to_string();
    let step = bench
        .act(&["b", "a1"], &MailAction::Focus(Classification::Other))
        .done
        .unwrap()
        .step;
    assert_eq!(
        bench.db(|db| always_for_sender(db, step)),
        1,
        "both are from one"
    );
    assert_eq!(bench.db(|db| always_for_sender(db, step)), 0);
    let work = bench
        .db(|db| organise::sender_work(db, &key, NOW, Turn::New))
        .unwrap();
    assert!(work.look_first);
    let had = SenderResult::Had(Some(Classification::Focused));
    bench.db(|db| organise::sender_done(db, &key, &work, had, NOW));
    let work = bench
        .db(|db| organise::sender_work(db, &key, NOW, Turn::New))
        .unwrap();
    assert_eq!(
        (work.look_first, work.wanted),
        (false, Some(Classification::Other))
    );
    bench.db(|db| organise::sender_done(db, &key, &work, SenderResult::Done, NOW));
    assert_eq!(
        bench.db(|db| organise::sender_work(db, &key, NOW, Turn::New)),
        None
    );
    // Undo takes back both, and the sender gets the rule it had.
    assert_eq!(bench.undo().unwrap().messages, 2);
    let work = bench
        .db(|db| organise::sender_work(db, &key, NOW, Turn::New))
        .unwrap();
    assert_eq!(work.wanted, Some(Classification::Focused));
    let refused = SenderResult::Refused(FailureReason::Refused, None);
    bench.db(|db| organise::sender_done(db, &key, &work, refused, NOW));
    bench.send_all(&Sent::Done);
    assert_eq!(bench.failures().len(), 1);
}

/// A server that says OK and does nothing, or says nothing at all: whatever it is, the change is sent a few times, each later than the one
/// before in the end, and then the user hears that it was not done.
#[test]
fn a_change_the_server_never_does_comes_to_an_end() {
    for outcome in [Sent::Unknown, Sent::Failing, Sent::Done] {
        let mut bench = Bench::new();
        let (work, inbox, account) = (bench.work, bench.inbox, bench.account);
        bench.act(&["b"], &MailAction::MoveTo(work));
        let (mut now, mut sent, mut last) = (NOW, 0, NOW);
        let mut waits = Vec::new();
        for _ in 0..200 {
            match bench.work(now) {
                Some(Work::Messages(all)) => {
                    sent += 1;
                    if sent > 1 {
                        waits.push(now.unix_millis() - last.unix_millis());
                    }
                    last = now;
                    let report: Vec<_> = all
                        .into_iter()
                        .map(|one| {
                            let outcomes = vec![outcome.clone(); one.sends.len()];
                            (one, outcomes)
                        })
                        .collect();
                    bench.db(|db| queue::sent(db, &report, None, now, &mut Touched::default()));
                }
                Some(Work::Ask(ids) | Work::Check(ids)) => {
                    let there = Answer::There(
                        Box::new(remote_message("b", 40)),
                        Whereabouts::Folder("inbox".parse().unwrap()),
                    );
                    for id in ids {
                        bench.db(|db| {
                            queue::learn(db, account, &id, &there, now, &mut Touched::default())
                        });
                    }
                }
                Some(other) => panic!("{other:?}"),
                None => {
                    now = Timestamp::from_unix_millis(now.unix_millis() + 10_000);
                    // Its new folder is read, and names nothing.
                    let page = MessagePage {
                        changes: vec![],
                        cursor: DeltaCursor::Done("m".parse().unwrap()),
                    };
                    messages::apply(&mut bench.connection, path(), work, page, now).unwrap();
                }
            }
        }
        // What nobody can say is sent some times at the pace of the engine first.
        let (expected, at_once) = match outcome {
            Sent::Done => (1, 0),
            Sent::Unknown => (15, 10),
            _ => (5, 0),
        };
        assert_eq!(sent, expected, "{outcome:?}");
        assert!(
            waits.iter().skip(at_once).all(|wait| *wait >= 30_000),
            "{waits:?}"
        );
        assert!(waits.is_sorted(), "{waits:?}");
        assert_eq!(bench.message("b").folder, inbox);
        let told = bench.failures();
        assert_eq!(told.len(), 1, "{outcome:?}");
        assert_eq!(told[0].reason, FailureReason::NoAnswer);
        assert_eq!(bench.db(steps::waiting), 0);
    }
}

/// The server is too busy, or away, for a whole day: that says nothing about the change, which goes through afterwards.
#[test]
fn a_day_of_a_busy_server_ends_no_change() {
    for outcome in [Sent::Unknown, Sent::Failing] {
        for wait in [None, Some(600_000)] {
            let mut bench = Bench::new();
            let (work, account) = (bench.work, bench.account);
            bench.act(&["b"], &MailAction::MoveTo(work));
            let until = |now: Timestamp| {
                wait.map(|wait| Timestamp::from_unix_millis(now.unix_millis() + wait))
            };
            let (mut now, mut asked, mut due) = (NOW, 0, NOW);
            while now.unix_millis() < NOW.unix_millis() + 24 * 3_600_000 {
                match bench.work(now) {
                    Some(Work::Messages(all)) => {
                        asked += 1;
                        assert!(now >= due, "before the server said to come back");
                        due = until(now).unwrap_or(now);
                        let report = [(all[0].clone(), vec![outcome.clone()])];
                        let stopped = Some(Stopped { until: until(now) });
                        bench.db(|db| {
                            queue::sent(db, &report, stopped, now, &mut Touched::default())
                        });
                    }
                    Some(Work::Ask(ids) | Work::Check(ids)) => {
                        let there = there("b", "inbox");
                        bench.db(|db| {
                            queue::learn(db, account, &ids[0], &there, now, &mut Touched::default())
                        });
                    }
                    Some(other) => panic!("{other:?}"),
                    None => {}
                }
                now = Timestamp::from_unix_millis(now.unix_millis() + 60_000);
                assert_eq!(bench.message("b").folder, work);
            }
            assert!(asked > 20, "{asked}");
            assert_eq!(bench.failures(), []);
            // It is there again.
            for _ in 0..20 {
                match bench.work(now) {
                    Some(Work::Messages(all)) => {
                        let report = [(all[0].clone(), vec![Sent::Done])];
                        bench.db(|db| queue::sent(db, &report, None, now, &mut Touched::default()));
                    }
                    Some(Work::Ask(ids) | Work::Check(ids)) => {
                        let there = there("b", "inbox");
                        bench.db(|db| {
                            queue::learn(db, account, &ids[0], &there, now, &mut Touched::default())
                        });
                    }
                    _ => {}
                }
                now = Timestamp::from_unix_millis(now.unix_millis() + 60_000);
            }
            assert_eq!(bench.db(steps::waiting), 0);
            assert_eq!(bench.failures(), []);
            assert_eq!(bench.message("b").folder, work);
        }
    }
}

type Begin = fn(&mut Bench);
type IsIt = fn(&Work) -> bool;

/// What is sent beside the changes of messages: its name, how it begins and which work it is.
fn kinds_of_work() -> [(&'static str, Begin, IsIt); 4] {
    [
        (
            "folder",
            |bench| {
                bench.create("New", None);
            },
            |work| matches!(work, Work::Folder(_)),
        ),
        (
            "category",
            |bench| {
                bench.category("New", 3).unwrap();
            },
            |work| matches!(work, Work::Category(_)),
        ),
        (
            "sender",
            |bench| {
                let to = MailAction::Focus(Classification::Other);
                let step = bench.act(&["b"], &to).done.unwrap().step;
                bench.send_all(&Sent::Done);
                bench.db(|db| always_for_sender(db, step));
            },
            |work| matches!(work, Work::Sender(_)),
        ),
        (
            "deletion",
            |bench| {
                bench.act(&["b"], &MailAction::Delete);
                bench.send_all(&Sent::Done);
                let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
                bench.db(|db| delete_forever(db, &asked));
            },
            |work| matches!(work, Work::Deletions(_)),
        ),
    ]
}

/// The same for everything else that is sent: work that ends without a report, as the server is busy or away, is handed out again for as long as
/// that lasts, and what the user did stays.
#[test]
fn a_day_without_a_report_ends_no_work_of_any_kind() {
    for (what, begin, is_it) in kinds_of_work() {
        let mut bench = Bench::new();
        begin(&mut bench);
        let mut now = NOW;
        for _ in 0..24 * 12 {
            let work = bench.work(now);
            assert!(work.as_ref().is_some_and(is_it), "{what}: {work:?}");
            now = Timestamp::from_unix_millis(now.unix_millis() + 300_000);
        }
        assert_eq!(bench.failures(), [], "{what}");
        assert_eq!(bench.db(steps::waiting), 1, "{what}");
        // One answer that says that it failed is the first one, as if there had been no such day.
        let key = bench.account.to_string();
        match bench.work(now).unwrap() {
            Work::Folder(work) => {
                bench.folder_sent(work.folder, FolderResult::Failing);
            }
            Work::Category(work) => bench.db(|db| {
                organise::category_done(db, &key, &work.name, CategoryResult::Failing, now)
            }),
            Work::Sender(work) => {
                bench.db(|db| organise::sender_done(db, &key, &work, SenderResult::Failing, now));
            }
            Work::Deletions(_) => {
                bench.deleted("b", &DeletionResult::Failing(Some(there("b", "trash"))));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(bench.failures(), [], "{what}");
        bench.folder_page(Vec::new());
        now = Timestamp::from_unix_millis(now.unix_millis() + 60_000);
        assert!(bench.work(now).as_ref().is_some_and(is_it), "{what}");
        // The server had time for it, so it is not one that waits by itself: it goes out again at once.
        assert!(bench.work(now).as_ref().is_some_and(is_it), "{what}");
    }
}

/// The server says how a mail is, and that what was wanted of it is not so: it answered, so what is sent anew does not wait as one it never has
/// time for.
#[test]
fn a_mail_the_server_answers_for_does_not_wait_by_itself() {
    let mut bench = Bench::new();
    let account = bench.account;
    bench.act(&["b"], &MailAction::Flag(FlagChange::Set));
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    let report = vec![(work[0].clone(), vec![Sent::Unknown])];
    bench.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    assert!(matches!(bench.work(NOW), Some(Work::Ask(_))));
    let id = "b".parse().unwrap();
    bench.db(|db| {
        let answer = there("b", "inbox");
        queue::learn(db, account, &id, &answer, NOW, &mut Touched::default())
    });
    bench.folder_page(Vec::new());
    assert!(matches!(bench.work(NOW), Some(Work::Messages(_))));
    // Nobody said what became of that, so it is asked about, at once.
    assert!(matches!(bench.work(NOW), Some(Work::Ask(_))));
}

impl Bench {
    /// The server answers one piece of work, as an engine tells it, unless `is_busy` says that it has no time. Answers whether it had.
    fn serve(&mut self, work: Work, is_busy: impl Fn(&Work) -> bool) -> bool {
        if is_busy(&work) {
            return false;
        }
        let (account, key) = (self.account, self.account.to_string());
        self.db(|db| {
            let touched = &mut Touched::default();
            match work {
                Work::Ask(ids) | Work::Check(ids) => {
                    for id in ids {
                        let there = there(id.as_str(), "inbox");
                        queue::learn(db, account, &id, &there, NOW, touched)?;
                    }
                }
                Work::Messages(all) => {
                    let report: Vec<_> = all
                        .into_iter()
                        .map(|one| {
                            let done = vec![Sent::Done; one.sends.len()];
                            (one, done)
                        })
                        .collect();
                    queue::sent(db, &report, None, NOW, touched)?;
                }
                Work::Deletions(all) => {
                    for one in all {
                        let gone = DeletionResult::Gone;
                        queue::deleted(db, account, &one.server_id, &gone, NOW, touched)?;
                    }
                }
                Work::Folder(work) => {
                    let remote = match work.task {
                        organise::FolderTask::Change { name, .. } => RemoteFolder {
                            name: name.unwrap(),
                            ..placed("work", FolderRole::Regular, "top")
                        },
                        other => panic!("{other:?}"),
                    };
                    organise::folder_done(
                        db,
                        work.folder,
                        FolderResult::Now(remote),
                        NOW,
                        touched,
                    )?;
                }
                Work::Category(work) => {
                    organise::category_done(db, &key, &work.name, CategoryResult::Gone, NOW)?;
                }
                Work::Sender(work) => {
                    organise::sender_done(db, &key, &work, SenderResult::Done, NOW)?;
                }
            }
            Ok(())
        });
        true
    }
}

/// The server never has time for one folder's new name. Everything else goes past it, and the name goes on waiting.
#[test]
fn a_folder_the_server_never_has_time_for_holds_up_nothing_else() {
    let mut bench = Bench::new();
    let (work, account) = (bench.work, bench.account);
    bench.act(&["a1"], &MailAction::Delete);
    bench.send_all(&Sent::Done);
    bench
        .db(|db| change_folder(db, work, Rearranged::Named("Projects")))
        .unwrap();
    bench.act(&["b", "a3"], &MailAction::Read(true));
    bench.act(&["a2"], &MailAction::MoveTo(work));
    let asked = bench.act(&["a1"], &MailAction::Delete).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    let to = MailAction::Focus(Classification::Other);
    let step = bench.act(&["b"], &to).done.unwrap().step;
    bench.db(|db| always_for_sender(db, step));
    bench.category("New", 3).unwrap();
    let is_folder = |work: &Work| matches!(work, Work::Folder(_));
    let mut in_vain = 0;
    for minute in 0..20 {
        while let Some(work) = bench.work(later(minute * 60_000)) {
            if !bench.serve(work, is_folder) {
                in_vain += 1;
                break;
            }
        }
    }
    assert!(in_vain > 3, "it is tried again and again: {in_vain}");
    assert_eq!(bench.db(steps::waiting), 1, "only the name waits");
    assert_eq!(bench.message("a2").folder, work);
    assert!(bench.find("a1").is_none());
    assert_eq!(bench.folder("Projects").id, work);
    assert_eq!(bench.failures(), []);
    // What is new goes first again.
    bench.act(&["b"], &MailAction::Read(false));
    let hour = later(3_600_000);
    assert!(matches!(bench.work(hour), Some(Work::Messages(_))));
    let account = account.to_string();
    let turns = bench.db(|db| pace::turns(db, &account));
    assert_eq!(turns.len(), 2);
    // In the end it has time.
    for hours in 2..6 {
        if let Some(work) = bench.work(later(hours * 3_600_000)) {
            bench.serve(work, |_| false);
        }
    }
    assert_eq!(bench.db(steps::waiting), 0);
    assert_eq!(bench.folder("Projects").id, work);
}

/// The engine stops at the message the server has no time for, wherever it stands in the piece: those behind it are done soon all the same.
#[test]
fn a_message_the_server_never_has_time_for_holds_up_no_other_one() {
    for position in [0, 1, 150, 299] {
        let mut bench = Bench::new();
        let (work, inbox) = (bench.work, bench.inbox);
        let names: Vec<String> = (0..300).map(|number| format!("n{number}")).collect();
        let mails = names
            .iter()
            .zip(100..)
            .map(|(name, at)| remote_message(name, at));
        add_messages(&mut bench.connection, inbox, mails.collect());
        for name in &names {
            bench.act(&[name], &MailAction::MoveTo(work));
        }
        let account = bench.account;
        let mut pieces = 0;
        while bench.db(steps::waiting) > 1 {
            pieces += 1;
            assert!(pieces < 60, "{} still wait", bench.db(steps::waiting));
            let stops = |id: &str| id == names[position];
            let Some(work) = bench.work(later(pieces * 60_000)) else {
                continue;
            };
            match work {
                Work::Ask(ids) | Work::Check(ids) if ids.iter().any(|id| stops(id.as_str())) => {}
                Work::Messages(all) if all.iter().any(|one| stops(one.server_id.as_str())) => {
                    let mut is_over = false;
                    let report: Vec<_> = all
                        .into_iter()
                        .map(|one| {
                            is_over |= stops(one.server_id.as_str());
                            (one, vec![if is_over { Sent::Unknown } else { Sent::Done }])
                        })
                        .collect();
                    let stopped = Some(Stopped { until: None });
                    bench.db(|db| queue::sent(db, &report, stopped, NOW, &mut Touched::default()));
                }
                Work::Ask(ids) | Work::Check(ids) => bench.db(|db| {
                    for id in ids {
                        let there = there(id.as_str(), "inbox");
                        queue::learn(db, account, &id, &there, NOW, &mut Touched::default())?;
                    }
                    Ok(())
                }),
                work => {
                    bench.serve(work, |_| false);
                }
            }
        }
        assert_eq!(bench.failures(), []);
        assert_eq!(bench.message(&names[position]).folder, work);
    }
}

/// The list of categories, read on its own while the server has no time for a mail, is no answer to the change of that mail: the next piece is smaller
/// all the same. Asked for because a category was changed, it is one.
#[test]
fn a_list_of_categories_answers_only_who_asked_for_it() {
    let mut bench = Bench::new();
    let account = bench.account.to_string();
    let size = |bench: &mut Bench| bench.db(|db| pace::size(db, &account));
    bench.act(&["b", "a1"], &MailAction::Read(false));
    assert_eq!(size(&mut bench), pace::LARGEST);
    assert!(matches!(bench.work(NOW), Some(Work::Messages(_))));
    let smaller = size(&mut bench);
    assert!(smaller < pace::LARGEST);
    bench.db(|db| organise::heard_categories(db, &account, &[]));
    assert_eq!(size(&mut bench), smaller);

    let mut bench = Bench::new();
    let account = bench.account.to_string();
    bench.category("Travel", 3).unwrap();
    assert!(matches!(bench.work(NOW), Some(Work::Category(_))));
    assert!(matches!(bench.work(NOW), Some(Work::Category(_))));
    bench.db(|db| organise::heard_categories(db, &account, &[]));
    let is_open = "SELECT is_open FROM sending_pace";
    let is_open = bench.db(|db| db.first(is_open, [], |row| row.get::<_, bool>(0)));
    assert_eq!(is_open, Some(false));
}

/// While the server answers nothing at all, nothing waits longer for that: it all goes out as soon as it is back. One change it has no time for
/// while it answers others waits by itself, so that it does not slow those down.
#[test]
fn only_what_the_server_answers_past_waits_longer() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench
        .db(|db| change_folder(db, work, Rearranged::Named("Projects")))
        .unwrap();
    let account = bench.account.to_string();
    for _ in 0..50 {
        assert!(bench.work(NOW).is_some(), "an outage");
    }
    assert_eq!(bench.db(|db| queue::next_retry(db, &account, NOW)), None);
    let mut now = NOW;
    let mut waits = Vec::new();
    for _ in 0..9 {
        // Something else is answered.
        bench.folder_page(Vec::new());
        assert!(bench.work(now).is_some());
        let next = bench.db(|db| queue::next_retry(db, &account, now)).unwrap();
        waits.push((next.unix_millis() - now.unix_millis()) / 1000);
        assert_eq!(bench.work(now), None, "it waits by itself");
        now = next;
    }
    assert_eq!(waits, [30, 60, 120, 240, 480, 900, 900, 900, 900]);
    // Another wish is a new one.
    bench
        .db(|db| change_folder(db, work, Rearranged::Named("Plans")))
        .unwrap();
    // At the time of the last answer the old one had to wait for a quarter of an hour.
    let before = Timestamp::from_unix_millis(now.unix_millis() - 1000);
    assert!(bench.work(before).is_some());
}

/// A new name that another folder has at the server still is not sent before that one's, and not refused for it.
#[test]
fn a_name_waits_until_the_server_has_time_to_free_it() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench
        .db(|db| change_folder(db, work, Rearranged::Named("Old")))
        .unwrap();
    let name = bench.folder("Old").id;
    assert_eq!(name, work);
    bench.create("Work", None);
    for _ in 0..5 {
        let Some(Work::Folder(given)) = bench.work(NOW) else {
            panic!("nothing");
        };
        assert_eq!(given.folder, work);
    }
    let old = RemoteFolder {
        name: FolderName::new("Old"),
        ..placed("work", FolderRole::Regular, "top")
    };
    bench.folder_sent(work, FolderResult::Now(old));
    let Some(Work::Folder(given)) = bench.work(NOW) else {
        panic!("nothing");
    };
    assert!(matches!(given.task, organise::FolderTask::Create { .. }));
}

/// Whatever it is that the server has no time for while it answers others: it waits by itself, longer each time, and is known to be due then.
#[test]
fn every_kind_of_work_waits_by_itself() {
    for (what, begin, is_it) in kinds_of_work() {
        let mut bench = Bench::new();
        begin(&mut bench);
        let account = bench.account.to_string();
        let mut now = NOW;
        assert!(bench.work(now).as_ref().is_some_and(is_it), "{what}");
        for seconds in [30, 60, 120] {
            bench.folder_page(Vec::new());
            assert!(bench.work(now).as_ref().is_some_and(is_it), "{what}");
            let due = Timestamp::from_unix_millis(now.unix_millis() + seconds * 1000);
            let just_before = Timestamp::from_unix_millis(due.unix_millis() - 1);
            assert_eq!(bench.work(just_before), None, "{what}");
            let next = bench.db(|db| queue::next_retry(db, &account, just_before));
            assert_eq!(next, Some(due), "{what}");
            now = due;
        }
    }
}

/// The clock was a year ahead when it was sent, or put off, and is right again: nothing waits for that date.
#[test]
fn a_clock_that_was_set_ahead_holds_nothing() {
    let ahead = later(365 * 24 * 3_600_000);
    for (what, begin, is_it) in kinds_of_work() {
        for column in ["held_until", "retry_at"] {
            let mut bench = Bench::new();
            begin(&mut bench);
            assert!(bench.work(ahead).as_ref().is_some_and(is_it), "{what}");
            for table in [
                "message_deletions",
                "folder_changes",
                "categories",
                "sender_rules",
            ] {
                let sql = format!("UPDATE {table} SET held_until = NULL, {column} = ?1");
                bench.db(|db| db.run(&sql, [ahead.unix_millis()]));
            }
            assert!(
                bench.work(NOW).as_ref().is_some_and(is_it),
                "{what} {column}"
            );
        }
    }
    let mut bench = Bench::new();
    let account = bench.account;
    bench.act(&["b"], &MailAction::Flag(FlagChange::Set));
    for outcome in [Sent::Unknown, Sent::Failing] {
        let Some(Work::Messages(work)) = bench.work(ahead) else {
            panic!("nothing to send");
        };
        let report = vec![(work[0].clone(), vec![outcome])];
        let stopped = Some(Stopped { until: Some(ahead) });
        bench.db(|db| queue::sent(db, &report, stopped, ahead, &mut Touched::default()));
        assert!(matches!(bench.work(NOW), Some(Work::Ask(_))));
        let answer = there("b", "inbox");
        let id = "b".parse().unwrap();
        bench.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
    }
}

/// The categories were asked for while the clock was ahead: how fresh they are nobody knows, and they are asked for again before they are changed.
#[test]
fn what_was_asked_for_with_a_clock_set_ahead_is_not_fresh_for_ever() {
    let mut bench = Bench::new();
    let categories = MailAction::Categories {
        add: vec![CategoryName::new("Green").unwrap()],
        remove: Vec::new(),
    };
    bench.act(&["b"], &categories);
    let ahead = later(365 * 24 * 3_600_000);
    bench.db(|db| {
        let sql = "UPDATE message_shadows SET asked_at = ?1";
        db.run(sql, [ahead.unix_millis()])
    });
    assert!(matches!(bench.work(NOW), Some(Work::Ask(_))));
}

/// A server may ask for more patience than a day; that is cut, and not taken for a clock that was wrong.
#[test]
fn a_very_long_pause_is_cut_to_a_day() {
    let mut bench = Bench::new();
    let account = bench.account.to_string();
    bench.act(&["b"], &MailAction::Flag(FlagChange::Set));
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    let report = vec![(work[0].clone(), vec![Sent::Unknown])];
    let day = 24 * 3_600_000;
    let stopped = Some(Stopped {
        until: Some(later(30 * day)),
    });
    bench.db(|db| queue::sent(db, &report, stopped, NOW, &mut Touched::default()));
    assert_eq!(bench.work(NOW), None);
    let next = bench.db(|db| queue::next_retry(db, &account, NOW));
    assert_eq!(next, Some(later(day)));
    // Nor is the server asked early when the clock is set right by some minutes meanwhile.
    assert_eq!(bench.work(later(-10 * 60_000)), None);
    let next = bench.db(|db| queue::next_retry(db, &account, NOW));
    assert_eq!(next, Some(later(day)));
    assert!(bench.work(later(day)).is_some());
}

/// A report takes the turn back, unless the server had no time: what it answered about is not behind all others.
#[test]
fn an_answer_ends_the_turn_of_a_change() {
    for (stopped, turns) in [(None, 0), (Some(Stopped { until: None }), 1)] {
        let mut bench = Bench::new();
        let (account, key) = (bench.account, bench.account.to_string());
        bench.act(&["b"], &MailAction::Flag(FlagChange::Set));
        bench.act(&["b"], &MailAction::Read(true));
        let Some(Work::Messages(work)) = bench.work(NOW) else {
            panic!("nothing to send");
        };
        assert_eq!(work[0].sends.len(), 2);
        let report = vec![(work[0].clone(), vec![Sent::Unknown, Sent::Unknown])];
        bench.db(|db| queue::sent(db, &report, stopped, NOW, &mut Touched::default()));
        assert_eq!(bench.db(|db| pace::turns(db, &key)).len(), turns);
        // The question has its own turn. When some of it was done after all, that one is over as well.
        assert!(matches!(bench.work(NOW), Some(Work::Ask(_))));
        assert_eq!(bench.db(|db| pace::turns(db, &key)).len(), 1);
        let mut message = remote_message("b", 40);
        message.read = true;
        let answer = Answer::There(
            Box::new(message),
            Whereabouts::Folder("inbox".parse().unwrap()),
        );
        let id = "b".parse().unwrap();
        bench.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
        assert_eq!(bench.db(steps::waiting), 1, "the flag is left");
        assert_eq!(bench.db(|db| pace::turns(db, &key)), [0; 0]);
    }
}

/// Since when a change waits is when the user made it.
#[test]
fn a_step_knows_when_it_was_taken() {
    let mut bench = Bench::new();
    let before = Timestamp::now();
    bench.act(&["b"], &MailAction::Read(true));
    let waits = bench.db(|db| pace::waiting_since(db, Timestamp::now()));
    let [wait] = waits[..] else {
        panic!("one account has it: {waits:?}");
    };
    assert!(before <= wait.since && wait.since <= Timestamp::now());
    assert_eq!(wait.changes, 1);
}

#[test]
fn what_waits_for_long_is_known() {
    let mut bench = Bench::new();
    let waits = |bench: &mut Bench, before| {
        let waits = bench.db(|db| pace::waiting_since(db, before));
        let waits = waits.into_iter().map(|wait| (wait.changes, wait.since));
        waits.collect::<Vec<_>>()
    };
    assert_eq!(waits(&mut bench, later(9000)), []);
    let work = bench.work;
    bench.act(&["b"], &MailAction::MoveTo(work));
    bench.send_all(&Sent::Done);
    bench.act(&["a3"], &MailAction::Read(true));
    bench.act(&["a1", "a2"], &MailAction::MoveTo(work));
    bench.db(|db| {
        db.run(
            "UPDATE action_steps SET begun_at = ?1 + 1000 * (SELECT count(*) FROM action_steps AS o WHERE o.id < action_steps.id)",
            [NOW.unix_millis()],
        )
    });
    // The first one is done, and waits no more.
    let one = (1, later(1000));
    assert_eq!(waits(&mut bench, later(1000)), [one]);
    assert!(
        waits(&mut bench, later(999)).is_empty(),
        "that is not long ago yet"
    );
    // Two messages moved together are one thing the user did.
    assert_eq!(waits(&mut bench, later(2000)), [(2, later(1000))]);
    bench.db(|db| db.run("UPDATE accounts SET removal_pending = 1", []));
    assert_eq!(waits(&mut bench, later(9000)), []);
}

/// Some of it was done after all: the server listens, and what is left has all its tries.
#[test]
fn what_is_left_of_a_change_that_was_done_in_part_has_all_its_tries() {
    /// Sends what waits of `b` until it is given up, and answers how often. The server has it `read` or not, and never flags it.
    fn until_given_up(bench: &mut Bench, read: bool, at_most: usize) -> usize {
        let account = bench.account;
        let (mut now, mut sent) = (NOW, 0);
        for _ in 0..500 {
            match bench.work(now) {
                Some(Work::Messages(all)) => {
                    if sent == at_most {
                        return sent;
                    }
                    sent += 1;
                    let report = [(all[0].clone(), vec![Sent::Unknown; all[0].sends.len()])];
                    bench.db(|db| queue::sent(db, &report, None, now, &mut Touched::default()));
                }
                Some(Work::Ask(ids) | Work::Check(ids)) => {
                    let mut message = remote_message("b", 40);
                    message.read = read;
                    let there = Answer::There(
                        Box::new(message),
                        Whereabouts::Folder("inbox".parse().unwrap()),
                    );
                    bench.db(|db| {
                        queue::learn(db, account, &ids[0], &there, now, &mut Touched::default())
                    });
                }
                Some(other) => panic!("{other:?}"),
                None => {}
            }
            now = Timestamp::from_unix_millis(now.unix_millis() + 600_000);
        }
        sent
    }
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Flag(FlagChange::Set));
    let all = until_given_up(&mut bench, false, usize::MAX);
    assert!(all > 3, "{all}");
    assert_eq!(bench.failures().len(), 1);

    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Flag(FlagChange::Set));
    bench.act(&["b"], &MailAction::Read(true));
    assert_eq!(until_given_up(&mut bench, false, all - 1), all - 1);
    assert_eq!(bench.failures(), []);
    // The one sending that was given out and the answer after it: it is read now.
    assert_eq!(until_given_up(&mut bench, true, usize::MAX), all);
    assert_eq!(bench.failures().len(), 1);
}

impl Bench {
    /// A round of `folder` ends, and names `there` in it.
    fn round(&mut self, folder: FolderId, there: Vec<RemoteMessage>) {
        let page = MessagePage {
            changes: there.into_iter().map(MessageChange::Upsert).collect(),
            cursor: DeltaCursor::Done("m".parse().unwrap()),
        };
        messages::apply(&mut self.connection, path(), folder, page, NOW).unwrap();
    }

    /// The server said that it moved `b` into `folder`, no round of that names it, and then the server says that it is in `real`.
    fn is_still_in(&mut self, folder: FolderId, real: &str) {
        assert_eq!(self.send_all(&Sent::Done), 1);
        self.round(folder, Vec::new());
        let account = self.account;
        let answer = there("b", real);
        let id = "b".parse().unwrap();
        self.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
    }

    /// `b` is snoozed until `until`. The folder for it is at the server, as `asleep`.
    fn snooze(&mut self, until: Timestamp) -> FolderId {
        self.act(&["b"], &MailAction::Snooze(until));
        let folder = self.folder("Snoozed").id;
        let remote = RemoteFolder {
            name: FolderName::new("Snoozed"),
            ..placed("asleep", FolderRole::Regular, "top")
        };
        assert!(matches!(self.work(NOW), Some(Work::Folder(_))));
        self.folder_sent(folder, FolderResult::Now(remote));
        folder
    }

    /// `b` sleeps until `until`, at the server too.
    fn asleep(&mut self, until: Timestamp) -> FolderId {
        let folder = self.snooze(until);
        assert_eq!(self.send_all(&Sent::Done), 1);
        self.round(folder, vec![remote_message("b", 40)]);
        folder
    }

    fn time_of_b(&mut self) -> Option<Timestamp> {
        let id = self.id("b").raw();
        self.db(|db| snooze::time_of(db, id))
    }

    fn try_again(&mut self, now: Timestamp) -> Acted {
        let told = self.failures();
        assert_eq!(told.len(), 1);
        self.db(|db| try_again(db, told[0].step, now))
    }
}

/// The server said that it moved a mail into the Snoozed folder and did not: it is not snoozed. Tried again it is, with its time, and not when that
/// has passed.
#[test]
fn a_snooze_that_was_not_done_sleeps_with_its_time_or_not_at_all() {
    let until = later(60_000);
    for has_passed in [false, true] {
        let mut bench = Bench::new();
        let folder = bench.snooze(until);
        bench.is_still_in(folder, "inbox");
        let message = bench.message("b");
        assert_eq!(message.folder, bench.inbox);
        assert_eq!((message.snoozed_until, message.woken_at), (None, None));
        assert_eq!(bench.db(snooze::next), None, "nothing sleeps");
        let now = if has_passed { later(61_000) } else { NOW };
        bench.db(|db| snooze::wake(db, now));
        bench.try_again(now);
        let (at, time) = if has_passed {
            (bench.inbox, None)
        } else {
            (folder, Some(until))
        };
        assert_eq!(bench.message("b").folder, at);
        assert_eq!(bench.time_of_b(), time);
    }
}

/// The same when the server refuses to snooze it.
#[test]
fn a_refused_snooze_is_not_tried_again_after_its_time() {
    let mut bench = Bench::new();
    bench.snooze(later(60_000));
    bench.send_all(&Sent::Refused(FailureReason::NotAllowed, None));
    let told = bench.try_again(later(61_000));
    assert_eq!(told.done, None);
    assert_eq!(bench.message("b").folder, bench.inbox);
    assert_eq!(bench.db(snooze::next), None);
}

/// A mail that is moved out of the Snoozed folder and is still there keeps its time, whether the server refused or said that it did it. When the
/// time has passed meanwhile, it comes back at once.
#[test]
fn a_mail_that_did_not_leave_the_snoozed_folder_wakes_all_the_same() {
    let until = later(60_000);
    for is_refused in [false, true] {
        for has_passed in [false, true] {
            let mut bench = Bench::new();
            let (work, inbox) = (bench.work, bench.inbox);
            let folder = bench.asleep(until);
            bench.act(&["b"], &MailAction::MoveTo(work));
            assert_eq!(bench.time_of_b(), None);
            if is_refused {
                let now = if has_passed { later(61_000) } else { NOW };
                let Some(Work::Messages(all)) = bench.work(NOW) else {
                    panic!("nothing");
                };
                let refused = Sent::Refused(FailureReason::NotAllowed, None);
                let report = [(all[0].clone(), vec![refused])];
                bench.db(|db| queue::sent(db, &report, None, now, &mut Touched::default()));
            } else {
                bench.is_still_in(work, "asleep");
            }
            assert_eq!(bench.message("b").folder, folder);
            assert_eq!(bench.time_of_b(), Some(until));
            assert_eq!(bench.failures().len(), 1);
            bench.db(|db| snooze::wake(db, later(61_000)));
            assert_eq!(bench.message("b").folder, inbox);
        }
    }
}

/// The server does not let a mail out of the Snoozed folder when its time comes: the user is told, and it is tried again a day later, and not in a
/// loop.
#[test]
fn a_mail_that_could_not_wake_wakes_the_next_day() {
    const DAY: i64 = 24 * 3_600_000;
    let until = later(-1000);
    for is_refused in [false, true] {
        let mut bench = Bench::new();
        let inbox = bench.inbox;
        let folder = bench.asleep(until);
        bench.db(|db| snooze::wake(db, NOW));
        assert_eq!(bench.message("b").folder, inbox);
        if is_refused {
            bench.send_all(&Sent::Refused(FailureReason::NotAllowed, None));
        } else {
            bench.is_still_in(inbox, "asleep");
        }
        assert_eq!(bench.message("b").folder, folder);
        assert_eq!(bench.time_of_b(), Some(later(DAY)));
        let told = bench.failures();
        assert_eq!((told.len(), &told[0].kind), (1, &ActionKind::Woke));
        bench.db(|db| snooze::wake(db, later(DAY)));
        assert_eq!(bench.message("b").folder, inbox);
    }
}

/// The folder a mail was to be moved to out of the Snoozed one is gone: tried again, it stays asleep, and its time with it.
#[test]
fn a_mail_with_nowhere_to_go_keeps_its_time_when_it_is_tried_again() {
    let until = later(60_000);
    let mut bench = Bench::new();
    let work = bench.work;
    let folder = bench.asleep(until);
    bench.act(&["b"], &MailAction::MoveTo(work));
    bench.send_all(&Sent::Refused(FailureReason::NotAllowed, None));
    assert_eq!(bench.time_of_b(), Some(until));
    bench.db(|db| db.run("DELETE FROM folders WHERE id = ?1", [work.raw()]));
    bench.try_again(NOW);
    assert_eq!(bench.message("b").folder, folder);
    assert_eq!(bench.time_of_b(), Some(until));
}

/// The lists were read anew between bringing a mail back and Undo: it sleeps again with its time.
#[test]
fn an_undone_waking_has_its_time_though_the_mail_came_in_anew() {
    let until = later(60_000);
    let mut bench = Bench::new();
    let folder = bench.asleep(until);
    bench.act(&["b"], &MailAction::Unsnooze);
    bench.send_all(&Sent::Done);
    let id = bench.id("b").raw();
    bench.db(|db| {
        db.run(
            "UPDATE messages SET stands_at = NULL, received_at = coalesce(arrived_at, received_at), arrived_at = NULL WHERE id = ?1",
            [id],
        )
    });
    bench.undo().unwrap();
    assert_eq!(bench.message("b").folder, folder);
    assert_eq!(bench.time_of_b(), Some(until));
}

/// How often it was sent says nothing about how often it is looked for, once it left its folder.
#[test]
fn a_change_that_failed_does_not_shorten_the_search() {
    let mut bench = Bench::new();
    let (inbox, account) = (bench.inbox, bench.account);
    bench.act(&["b"], &MailAction::Flag(my_mail_model::FlagChange::Set));
    bench.send_all(&Sent::Failing);
    let page = MessagePage {
        changes: vec![MessageChange::Remove("b".parse().unwrap())],
        cursor: DeltaCursor::Done("m".parse().unwrap()),
    };
    messages::apply(&mut bench.connection, path(), inbox, page, NOW).unwrap();
    let id = "b".parse().unwrap();
    for _ in 0..5 {
        bench.db(|db| queue::not_found(db, account, &id, NOW, &mut Touched::default()));
    }
    assert!(bench.find("b").is_some());
    assert_eq!(bench.failures(), []);
    // Found in time, it is changed there, with all its tries.
    let answer = there("b", "work");
    bench.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
    assert_eq!(bench.failures(), []);
    assert_eq!(bench.send_all(&Sent::Done), 1);
    assert_eq!(bench.message("b").flag, my_mail_model::FlagStatus::Flagged);
    assert_eq!(bench.db(steps::waiting), 0);
}

/// A round of the new folder does not name it, and the server has it there all the same: nothing failed.
#[test]
fn a_move_that_was_done_is_not_told_as_failed() {
    let mut bench = Bench::new();
    let (work, account) = (bench.work, bench.account);
    bench.act(&["b"], &MailAction::MoveTo(work));
    bench.send_all(&Sent::Done);
    let page = MessagePage {
        changes: vec![],
        cursor: DeltaCursor::Done("m".parse().unwrap()),
    };
    messages::apply(&mut bench.connection, path(), work, page, NOW).unwrap();
    let id = "b".parse().unwrap();
    for folder in ["work", "trash"] {
        // In the second place another device put it, which is not where it was before.
        let there = there("b", folder);
        bench.db(|db| queue::learn(db, account, &id, &there, NOW, &mut Touched::default()));
        assert_eq!(bench.failures().len(), 0);
    }
}

/// Another device flagged it before our move, and no page of its old folder told. The page of the new folder says only what changed since
/// its own cursor, which is no word about the flag.
#[test]
fn part_of_a_moved_message_is_not_taken_for_all_of_it() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench.act(&["b"], &MailAction::MoveTo(work));
    assert_eq!(bench.send_all(&Sent::Done), 1);
    let part = |read: bool| MessageChange::Update {
        server_id: "b".parse().unwrap(),
        patch: my_mail_model::MessagePatch {
            read: Some(read),
            ..Default::default()
        },
    };
    let page = |bench: &mut Bench, changes: Vec<MessageChange>| {
        let page = MessagePage {
            changes,
            cursor: DeltaCursor::Done("m".parse().unwrap()),
        };
        messages::apply(&mut bench.connection, path(), work, page, NOW).unwrap()
    };
    let applied = page(&mut bench, vec![part(false)]);
    assert!(applied.asks);
    assert!(!bench.message("b").read);
    let id: ServerId = "b".parse().unwrap();
    assert_eq!(bench.work(NOW), Some(Work::Check(vec![id.clone()])));
    let mut whole = remote_message("b", 40);
    whole.read = false;
    whole.flag = my_mail_model::FlagStatus::Flagged;
    let answer = Answer::There(
        Box::new(whole),
        Whereabouts::Folder("work".parse().unwrap()),
    );
    let account = bench.account;
    bench.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
    assert_eq!(bench.message("b").flag, my_mail_model::FlagStatus::Flagged);
    // From here on the pages of this folder tell all of it.
    assert!(!page(&mut bench, vec![part(true)]).asks);
    assert_eq!(bench.work(NOW), None);
}

#[test]
fn a_page_of_an_unanswered_change_waits_for_the_question() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Delete);
    assert!(matches!(bench.work(NOW), Some(Work::Messages(_))));
    // The answer was lost; the Inbox says that the message left.
    let inbox = bench.inbox;
    let page = MessagePage {
        changes: vec![MessageChange::Remove("b".parse().unwrap())],
        cursor: DeltaCursor::Done("m".parse().unwrap()),
    };
    let applied = messages::apply(&mut bench.connection, path(), inbox, page, NOW).unwrap();
    assert_eq!(applied.removed, []);
    assert_eq!(bench.message("b").folder, bench.trash);
    let account = bench.account;
    let id = "b".parse().unwrap();
    assert!(matches!(bench.work(NOW), Some(Work::Ask(_))));
    bench.db(|db| queue::ask_later(db, account, &id, NOW));
    assert_eq!(bench.work(NOW), None);
    // It is in a folder nobody here knows: it goes until that folder is read.
    let answer = Answer::There(
        Box::new(remote_message("b", 40)),
        Whereabouts::Folder("unknown".parse().unwrap()),
    );
    bench.undo();
    let mut touched = Touched::default();
    bench.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut touched));
    assert!(
        bench.find("b").is_some(),
        "the way back is still to be sent"
    );
    assert_eq!(bench.send_all(&Sent::Done), 1);
    assert_eq!(bench.message("b").folder, bench.inbox);
}

/// A step counts once for each account it is about, whatever it did there.
#[test]
fn waiting_steps_are_told_apart_by_account() {
    let mut bench = Bench::new();
    let other = add_account(&mut bench.connection, 2).id;
    let folders = add_folders(
        &mut bench.connection,
        other,
        vec![placed("elsewhere", FolderRole::Inbox, "top")],
    );
    add_messages(
        &mut bench.connection,
        folders[0],
        vec![remote_message("x", 50)],
    );
    assert_eq!(bench.waiting(other), (0, 0, 0));
    // One step on messages of both, then a deletion, a folder and a category of the first.
    bench.act(&["a3", "b", "x"], &MailAction::Flag(FlagChange::Set));
    let asked = bench.act(&["a1"], &MailAction::DeleteForever).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    bench.create("Plans", None);
    bench.category("Red", 1).unwrap();
    assert_eq!(bench.waiting(other), (4, 1, 4));
}

/// A message counts as snoozed once the server has it in the Snoozed folder. Before, it is a change: when that
/// is lost, the message is where it was.
#[test]
fn what_would_stay_snoozed_for_ever_is_counted() {
    let mut bench = Bench::new();
    let account = bench.account.to_string();
    let lost = |bench: &mut Bench| {
        let lost = bench.db(|db| crate::losses::of(db, &account));
        (lost.changes, lost.snoozed)
    };
    assert_eq!(lost(&mut bench), (0, 0));
    bench.act(&["a1"], &MailAction::Snooze(later(60_000)));
    assert_eq!(lost(&mut bench), (1, 0), "on its way");
    // The server has both now.
    bench.db(|db| {
        db.run("DELETE FROM folder_changes", [])?;
        db.run("DELETE FROM message_shadows", [])
    });
    assert_eq!(lost(&mut bench), (0, 1));
    // Moved out, it is not snoozed any more, and that is a change until the server knows.
    bench.act(&["a1"], &MailAction::MoveTo(bench.work));
    assert_eq!(lost(&mut bench), (1, 0));
}

/// "Mark all as read" while mail is still to come in: that wish is nowhere but here.
#[test]
fn a_mark_that_waits_for_mail_is_counted() {
    let mut bench = Bench::new();
    let account = bench.account.to_string();
    let inbox = bench.inbox;
    bench.db(|db| {
        db.run(
            "INSERT INTO read_marks (folder_id, until, step_id) VALUES (?1, 5, 9)",
            [inbox.raw()],
        )
    });
    assert_eq!(bench.db(|db| steps::waiting_of(db, &account)), 1);
    assert_eq!(bench.db(steps::waiting), 0, "it is not on its way yet");
}

/// A mail the server never answered for goes at once when the user wants something else of it.
#[test]
fn another_wish_for_a_mail_does_not_wait() {
    let mut bench = Bench::new();
    bench.act(&["b"], &MailAction::Read(true));
    for _ in 0..3 {
        bench.work(NOW);
        bench.folder_page(Vec::new());
    }
    assert_eq!(bench.work(NOW), None);
    bench.act(&["b"], &MailAction::Flag(FlagChange::Set));
    assert!(bench.work(NOW).is_some());
}

// ----- Moves that take several steps -----

const BEGUN: &str = "work: 7 of 1, copied into inbox";

impl Bench {
    /// "b" is to go into `folder`; its move is handed out, and what the adapter notes of it is kept. Answers what was handed out.
    fn begin(&mut self, folder: FolderId) -> Vec<queue::MessageWork> {
        self.act(&["b"], &MailAction::MoveTo(folder));
        let Some(Work::Messages(work)) = self.work(NOW) else {
            panic!("no move");
        };
        let account = self.account;
        let moves = [(work[0].server_id.clone(), BEGUN.to_owned())];
        assert!(self.db(|db| begun::begin(db, account, &moves)));
        work
    }

    fn report(&mut self, work: Vec<queue::MessageWork>, outcome: &Sent) {
        let report: Vec<_> = work
            .into_iter()
            .map(|one| (one, vec![outcome.clone()]))
            .collect();
        self.db(|db| queue::sent(db, &report, None, NOW, &mut Touched::default()));
    }

    fn begun(&mut self, server_id: &str) -> Option<String> {
        let account = self.account;
        let ids = vec![server_id.parse().unwrap()];
        self.db(|db| begun::begun(db, account, ids))
            .into_values()
            .next()
    }

    /// The server says that "b" is in `folder`, or that it is gone.
    fn answer(&mut self, folder: Option<FolderId>) {
        let (account, id) = (self.account, "b".parse().unwrap());
        let mut there = remote_message("b", 40);
        there.read = false;
        let answer = folder.map_or(queue::Answer::Gone, |folder| {
            let folder = self.folders().into_iter().find(|one| one.id == folder);
            let place = my_mail_model::Whereabouts::Folder(folder.unwrap().server_id);
            queue::Answer::There(Box::new(there), place)
        });
        self.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
    }

    fn is_asked(&mut self) -> bool {
        matches!(self.work(NOW), Some(Work::Ask(_) | Work::Check(_)))
    }
}

#[test]
fn what_was_begun_is_kept_until_the_server_is_heard() {
    // Certain or not.
    for (outcome, ends) in [
        (Sent::Done, true),
        (Sent::Moved("b2".parse().unwrap()), true),
        (Sent::Refused(FailureReason::NotAllowed, None), true),
        (Sent::Failing, false),
        (Sent::Unknown, false),
    ] {
        let mut bench = Bench::new();
        let folder = bench.work;
        let work = bench.begin(folder);
        assert_eq!(bench.begun("b").as_deref(), Some(BEGUN));
        bench.report(work, &outcome);
        let id = if matches!(outcome, Sent::Moved(_)) {
            "b2"
        } else {
            "b"
        };
        assert_eq!(bench.begun(id).is_none(), ends, "{outcome:?}");
    }
    // An answer is certain, wherever it is. That nobody finds it is none.
    for place in [Some(true), Some(false), None] {
        let mut bench = Bench::new();
        let (inbox, folder) = (bench.inbox, bench.work);
        bench.begin(folder);
        let (account, id) = (bench.account, "b".parse().unwrap());
        bench.db(|db| queue::not_found(db, account, &id, NOW, &mut Touched::default()));
        assert!(bench.begun("b").is_some());
        bench.answer(place.map(|is_there| if is_there { folder } else { inbox }));
        assert_eq!(bench.begun("b"), None);
    }
}

/// The user takes the move back before anybody knows what came of it: nothing is left to be sent, and still it is asked about.
#[test]
fn a_move_that_was_begun_is_asked_about_when_it_was_taken_back() {
    let mut bench = Bench::new();
    let (inbox, folder) = (bench.inbox, bench.work);
    let work = bench.begin(folder);
    bench.undo().unwrap();
    bench.report(work, &Sent::Unknown);
    assert!(bench.is_asked());
    assert_eq!(bench.begun("b").as_deref(), Some(BEGUN));
    bench.answer(Some(inbox));
    assert_eq!((bench.begun("b"), bench.work(NOW)), (None, None));
    assert_eq!(bench.message("b").folder, inbox);
}

/// A report on something sent before comes late, and is certain about that. It says nothing of the move that was begun since, which is not
/// sent a second time but asked about.
#[test]
fn a_certain_report_on_something_else_does_not_end_a_move_that_was_begun() {
    let mut bench = Bench::new();
    let (inbox, folder) = (bench.inbox, bench.work);
    bench.act(&["b"], &MailAction::Flag(FlagChange::Set));
    let Some(Work::Messages(late)) = bench.work(NOW) else {
        panic!("no flag");
    };
    assert_eq!(late[0].sends.len(), 1);
    bench.answer(Some(inbox));
    bench.begin(folder);
    bench.report(late, &Sent::Done);
    assert_eq!(bench.begun("b").as_deref(), Some(BEGUN));
    assert!(bench.is_asked());
}

/// The folder is numbered anew before the server was heard: the note goes with the message, word for word.
#[test]
fn what_was_begun_goes_with_the_message_to_its_new_id() {
    let mut bench = Bench::new();
    let folder = bench.work;
    bench.begin(folder);
    let (account, old, new) = (bench.account, "b".parse().unwrap(), "b9".parse().unwrap());
    bench.db(|db| {
        crate::ids::rename(
            db,
            &account.to_string(),
            &old,
            &new,
            &mut Touched::default(),
        )
    });
    assert_eq!(bench.begun("b"), None);
    assert_eq!(bench.begun("b9").as_deref(), Some(BEGUN));
    let asked = bench.work(NOW);
    assert!(matches!(asked, Some(Work::Ask(ids)) if ids == [new]));
}

/// A page named the message under its new id before anybody knew that it is the same one, and a move was begun with that row.
#[test]
fn what_was_begun_with_a_row_that_is_the_same_mail_stays() {
    let mut bench = Bench::new();
    let (account, inbox) = (bench.account, bench.inbox);
    let mut again = remote_message("b9", 40);
    again.subject = bench.message("b").subject;
    again.read = false;
    add_messages(&mut bench.connection, inbox, vec![again]);
    // Only what agrees in everything is one mail.
    bench.db(|db| {
        db.run(
            "UPDATE messages SET internet_id = '<b@example.com>' WHERE server_id IN ('b', 'b9')",
            [],
        )
    });
    let (old, new) = ("b".parse().unwrap(), "b9".parse().unwrap());
    let moves = [(new, BEGUN.to_owned())];
    assert!(bench.db(|db| begun::begin(db, account, &moves)));
    let [(new, _)] = moves;
    let key = account.to_string();
    let renamed = bench.db(|db| crate::ids::rename(db, &key, &old, &new, &mut Touched::default()));
    assert_eq!(renamed, crate::ids::Renamed::United);
    assert_eq!(bench.begun("b9").as_deref(), Some(BEGUN));
    assert!(bench.is_asked());
}

/// Given up, nothing is asked any more.
#[test]
fn what_nobody_finds_does_not_stay_begun() {
    let mut bench = Bench::new();
    let folder = bench.work;
    bench.begin(folder);
    let (account, id) = (bench.account, "b".parse().unwrap());
    for _ in 0..10 {
        bench.db(|db| queue::not_found(db, account, &id, NOW, &mut Touched::default()));
    }
    assert_eq!((bench.begun("b"), bench.work(NOW)), (None, None));
}

/// Two mail servers number their messages alike, so an id says nothing without its account.
#[test]
fn what_was_begun_is_known_in_its_account_alone() {
    let mut bench = Bench::new();
    let folder = bench.work;
    bench.begin(folder);
    let other = add_account(&mut bench.connection, 2).id;
    let folders = add_folders(
        &mut bench.connection,
        other,
        vec![placed("elsewhere", FolderRole::Inbox, "top")],
    );
    add_messages(
        &mut bench.connection,
        folders[0],
        vec![remote_message("b", 50)],
    );
    let begun = |bench: &mut Bench, account| {
        let ids = vec!["b".parse().unwrap()];
        let mut all = bench.db(|db| begun::begun(db, account, ids));
        all.remove(&"b".parse().unwrap())
    };
    let first = bench.account;
    assert_eq!(begun(&mut bench, other), None);
    assert_eq!(begun(&mut bench, first).as_deref(), Some(BEGUN));

    let moves = [("b".parse().unwrap(), "another".to_owned())];
    assert!(bench.db(|db| begun::begin(db, other, &moves)));
    assert_eq!(begun(&mut bench, other).as_deref(), Some("another"));
    assert_eq!(begun(&mut bench, first).as_deref(), Some(BEGUN));
}

/// All or nothing: what is not here can't be begun, as nobody could say later what became of it.
#[test]
fn a_message_that_is_gone_cannot_be_begun() {
    let mut bench = Bench::new();
    let account = bench.account;
    let moves = ["b", "nobody"].map(|id| (id.parse().unwrap(), BEGUN.to_owned()));
    assert!(!bench.db(|db| begun::begin(db, account, &moves)));
    assert_eq!((bench.begun("b"), bench.work(NOW)), (None, None));
}

/// Into B, back, into B again, and the answer to the second is lost. That the message is not in B says that the second was done, not that
/// the first or the third failed.
#[test]
fn a_move_that_was_followed_by_another_is_not_told_as_failed() {
    for refused in [false, true] {
        let mut bench = Bench::new();
        let (inbox, folder) = (bench.inbox, bench.work);
        bench.act(&["b"], &MailAction::MoveTo(folder));
        assert_eq!(bench.send_all(&Sent::Done), 1);
        bench.act(&["b"], &MailAction::MoveTo(inbox));
        let Some(Work::Messages(work)) = bench.work(NOW) else {
            panic!("no second move");
        };
        if refused {
            // It is still awaited there, so that it is not there says something again.
            bench.report(work, &Sent::Refused(FailureReason::NotAllowed, None));
            assert_eq!(bench.failures().len(), 1);
            bench.answer(Some(inbox));
            let told = bench.failures();
            assert_eq!(told.len(), 1);
            assert_eq!(told[0].reason, FailureReason::NoAnswer);
            continue;
        }
        bench.act(&["b"], &MailAction::MoveTo(folder));
        bench.report(work, &Sent::Unknown);
        assert!(bench.is_asked());
        bench.answer(Some(inbox));
        assert_eq!(bench.failures(), Vec::new());
        assert_eq!(bench.send_all(&Sent::Done), 1, "the third");
        assert_eq!(bench.message("b").folder, folder);
        assert_eq!(bench.failures(), Vec::new());
    }
}

/// Nothing is asked of the server that would delete "b" for good.
fn assert_not_deleted(bench: &mut Bench) {
    assert!(!bench.db(|db| db.exists("SELECT 1 FROM message_deletions", [])));
    assert!(bench.find("b").is_some());
    assert_eq!(bench.failures()[0].reason, FailureReason::MovedElsewhere);
}

/// The user is asked while their move is not sent. It is sent, the telephone puts the mail back where it was, and
/// they delete it again: everything looks as when they were asked, but that is another deletion, which can be undone.
#[test]
fn a_late_yes_deletes_nothing_that_was_put_back_where_it_was() {
    for is_sent_again in [false, true] {
        let mut bench = Bench::new();
        let (inbox, trash) = (bench.inbox, bench.trash);
        let origin = bench.message("b").folder;
        bench.act(&["b"], &MailAction::Delete);
        let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
        while bench.send_all(&Sent::Done) > 0 {}
        add_messages(&mut bench.connection, trash, vec![remote_message("b", 40)]);
        add_messages(&mut bench.connection, origin, vec![remote_message("b", 40)]);
        assert_eq!((bench.message("b").folder, origin), (inbox, inbox));
        bench.act(&["b"], &MailAction::Delete);
        while is_sent_again && bench.send_all(&Sent::Done) > 0 {}
        bench.db(|db| delete_forever(db, &asked));
        assert_not_deleted(&mut bench);
        assert_eq!(bench.message("b").folder, trash);
        bench.undo();
        assert_eq!(bench.message("b").folder, inbox);
    }
}

/// The user takes it back and deletes it again, all before anything was sent.
#[test]
fn a_late_yes_deletes_nothing_that_the_user_took_back() {
    let mut bench = Bench::new();
    let inbox = bench.inbox;
    bench.act(&["b"], &MailAction::Delete);
    let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
    bench.act(&["b"], &MailAction::MoveTo(inbox));
    bench.act(&["b"], &MailAction::Delete);
    bench.db(|db| delete_forever(db, &asked));
    assert_not_deleted(&mut bench);
}

/// "b" is shown in Deleted Items, and on the server still in "work", which lies there too: "work" is taken out while the
/// user is asked, and "b" with it.
#[test]
fn a_late_yes_deletes_nothing_in_a_folder_that_was_rescued_with_it() {
    for comes_back in [false, true] {
        let mut bench = Bench::with_work_in_trash();
        let trash = bench.trash;
        assert_eq!(bench.message("b").folder, bench.work);
        bench.act(&["b"], &MailAction::MoveTo(trash));
        let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
        bench.work_moves_to("top");
        if comes_back {
            bench.work_moves_to("trash");
        }
        bench.db(|db| delete_forever(db, &asked));
        assert_not_deleted(&mut bench);
    }
}

/// The folder the user saw it in was taken out and is back, by either hand; so for the folder itself.
#[test]
fn a_late_yes_deletes_nothing_in_a_folder_that_was_out_of_the_bin() {
    for (is_folder, by_the_user) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut bench = Bench::with_work_in_trash();
        let (work, trash) = (bench.work, bench.trash);
        let asked = if is_folder {
            bench.ask_about_work()
        } else {
            bench.act(&["b"], &MailAction::Delete).ask.unwrap()
        };
        if by_the_user {
            bench
                .db(|db| change_folder(db, work, Rearranged::Into(None)))
                .unwrap();
            bench
                .db(|db| change_folder(db, work, Rearranged::Into(Some(trash))))
                .unwrap();
        } else {
            bench.work_moves_to("top");
            bench.work_moves_to("trash");
        }
        let acted = bench.db(|db| delete_forever(db, &asked));
        assert_eq!(acted.done, None);
        assert_not_deleted(&mut bench);
        assert!(!bench.db(|db| db.exists("SELECT 1 FROM folder_changes WHERE forever = 1", [])));
    }
}

/// The same after the yes, before it is sent: it is not asked for in that folder any more.
#[test]
fn a_deletion_that_waits_is_over_when_its_folder_was_out_of_the_bin() {
    let mut bench = Bench::with_work_in_trash();
    let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
    bench.db(|db| delete_forever(db, &asked));
    assert_eq!(
        bench.deletions()[0].folders,
        [seen_in("work", Some("trash"))]
    );
    bench.work_moves_to("top");
    bench.work_moves_to("trash");
    assert_eq!(bench.deletions()[0].folders, []);
    bench.deleted("b", &DeletionResult::MovedElsewhere(there("b", "work")));
    assert_not_deleted(&mut bench);

    // An empty folder itself: the server is asked for it without a bin, which deletes nothing.
    let mut bench = Bench::with_work_in_trash();
    bench
        .connection
        .execute("DELETE FROM messages WHERE server_id = 'b'", [])
        .unwrap();
    let asked = bench.ask_about_work();
    bench.db(|db| delete_forever(db, &asked));
    let bin_of = |bench: &mut Bench| match bench.work(NOW) {
        Some(Work::Folder(work)) => match work.task {
            FolderTask::DeleteForever { bin, .. } => bin,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    assert_eq!(bin_of(&mut bench), Some("trash".parse().unwrap()));
    bench.work_moves_to("top");
    bench.work_moves_to("trash");
    assert_eq!(bin_of(&mut bench), None);
}

/// "Try again" is about where it came back to, when nothing has moved it since.
#[test]
fn trying_again_deletes_nothing_that_was_rescued_and_is_back() {
    for by_folder in [false, true] {
        let mut bench = Bench::with_work_in_trash();
        let (inbox, work) = (bench.inbox, bench.work);
        let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
        bench.db(|db| delete_forever(db, &asked));
        let refused = DeletionResult::Refused(FailureReason::NotAllowed, None, there("b", "work"));
        bench.deleted("b", &refused);
        let failure = bench.failures().remove(0);
        if by_folder {
            bench.work_moves_to("top");
            bench.work_moves_to("trash");
        } else {
            add_messages(&mut bench.connection, inbox, vec![remote_message("b", 40)]);
            add_messages(&mut bench.connection, work, vec![remote_message("b", 40)]);
        }
        assert_eq!(bench.message("b").folder, work);
        bench.db(|db| try_again(db, failure.step, NOW));
        assert_not_deleted(&mut bench);
    }
}

/// The user's own move, made before the question, may be sent and arrive while they think: that is no change.
#[test]
fn a_late_yes_counts_when_only_the_users_own_move_arrived() {
    for (is_sent, is_seen) in [(false, false), (true, false), (true, true)] {
        let mut bench = Bench::new();
        let trash = bench.trash;
        bench.act(&["b"], &MailAction::Delete);
        let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
        while is_sent && bench.send_all(&Sent::Done) > 0 {}
        if is_seen {
            add_messages(&mut bench.connection, trash, vec![remote_message("b", 40)]);
        }
        let acted = bench.db(|db| delete_forever(db, &asked));
        assert_eq!(acted.done.unwrap().messages, 1);
        assert!(
            bench.deletions()[0]
                .folders
                .contains(&seen_in("trash", Some("trash")))
        );
        // Refused, it came back, and nothing has moved it: it can be tried again.
        let refused = DeletionResult::Refused(FailureReason::NotAllowed, None, there("b", "trash"));
        bench.deleted("b", &refused);
        let failure = bench.failures().remove(0);
        let again = bench.db(|db| try_again(db, failure.step, NOW));
        assert_eq!(again.done.unwrap().messages, 1);
        bench.deleted("b", &DeletionResult::Gone);
        assert_eq!(bench.failures(), []);
    }
}

/// A folder's own move arrives too, also into one that was only made here when the user was asked.
#[test]
fn a_late_yes_counts_when_the_folders_own_move_arrived() {
    let mut bench = Bench::new();
    let work = bench.work;
    bench.act(&["b"], &MailAction::MoveTo(work));
    bench.send_all(&Sent::Done);
    bench.db(|db| delete_folder(db, work)).unwrap();
    let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
    bench.work(NOW);
    bench.folder_sent(work, FolderResult::Now(work_in("trash")));
    bench.work_moves_to("trash");
    let acted = bench.db(|db| delete_forever(db, &asked));
    assert_eq!(acted.done.unwrap().messages, 1);
    assert_eq!(
        bench.deletions()[0].folders,
        [seen_in("work", Some("trash"))]
    );
}

/// "work" lies in a folder made here inside Deleted Items. While the user is asked, it goes to another one made here outside, and back:
/// no server has heard of either, and still the yes is for what was there before.
#[test]
fn a_late_yes_does_not_count_after_a_way_between_two_new_folders() {
    for is_moved in [false, true] {
        let mut bench = Bench::with_work_in_trash();
        let (account, work, trash) = (bench.account, bench.work, bench.trash);
        let make = |bench: &mut Bench, parent, name| {
            let made = bench.db(|db| create_folder(db, account, parent, name, None, NOW));
            made.unwrap().0
        };
        let inside = make(&mut bench, Some(trash), "Inside");
        let outside = make(&mut bench, None, "Outside");
        let into = |bench: &mut Bench, parent| {
            bench
                .db(|db| change_folder(db, work, Rearranged::Into(Some(parent))))
                .unwrap();
        };
        into(&mut bench, inside);
        let asked = bench.act(&["b"], &MailAction::Delete).ask.unwrap();
        if is_moved {
            into(&mut bench, outside);
            into(&mut bench, inside);
        }
        bench.db(|db| delete_forever(db, &asked));
        let waits = bench.db(|db| db.exists("SELECT 1 FROM message_deletions", []));
        assert_eq!(waits, !is_moved);
        assert!(bench.find("b").is_some() || !is_moved);
    }
}

/// A folder is deleted only when it is known what is in it. That doubt keeps the user waiting, so it does not stand behind others that nothing
/// waits for; and as long as it stands, nothing of the folder is deleted.
#[test]
fn a_folder_that_is_to_be_deleted_has_its_doubts_asked_about_first() {
    let mut bench = Bench::with_work_in_trash();
    let (inbox, trash, work) = (bench.inbox, bench.trash, bench.work);
    bench.act(&["b"], &MailAction::MoveTo(inbox));
    bench.act(&["a1"], &MailAction::MoveTo(trash));
    while bench.send_all(&Sent::Done) > 0 {}
    // A page has both where they were: nobody knows whether it is older than the moves.
    add_messages(&mut bench.connection, inbox, vec![remote_message("a1", 10)]);
    add_messages(&mut bench.connection, work, vec![remote_message("b", 40)]);
    assert_eq!(bench.message("b").folder, inbox);
    let asked = bench.ask_about_work();
    bench.db(|db| delete_forever(db, &asked));

    let b: ServerId = "b".parse().unwrap();
    let a1: ServerId = "a1".parse().unwrap();
    assert_eq!(bench.work(NOW), Some(Work::Ask(vec![b.clone()])));
    let account = bench.account;
    let moved = there("b", "inbox");
    bench.db(|db| queue::learn(db, account, &b, &moved, NOW, &mut Touched::default()));
    let Some(Work::Folder(deletion)) = bench.work(NOW) else {
        panic!("the folder still waits");
    };
    assert!(matches!(
        deletion.task,
        FolderTask::DeleteForever { bin: Some(_), .. }
    ));
    bench.folder_sent(work, FolderResult::Gone);
    assert_eq!(bench.work(NOW), Some(Work::Check(vec![a1])));
}

/// The top of a mailbox that has no folder for it, a folder that is gone, and an account whose folders nobody has read are three things.
#[test]
fn no_top_is_not_a_folder_that_is_gone() {
    for root in [None, Some("root")] {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        transaction(&mut connection, Path::new("mail.db"), |db| {
            let made = create_folder(db, account, None, "Sent", None, NOW)?;
            assert_eq!(made.unwrap_err(), FolderProblem::NotReadYet);
            Ok(())
        })
        .unwrap();
        let folder = |id: &str, role, parent: Option<&str>| RemoteFolder {
            parent: parent.map(|parent| parent.parse().unwrap()),
            ..remote_folder(id, role)
        };
        let folders = vec![
            folder("in", FolderRole::Inbox, root),
            folder("work", FolderRole::Regular, root),
            folder("inner", FolderRole::Regular, Some("work")),
        ];
        let ids = add_folders(&mut connection, account, folders);
        let gone = FolderId::from_raw(999).unwrap();
        transaction(&mut connection, Path::new("mail.db"), |db| {
            let (sent, _) = create_folder(db, account, None, "Sent", None, NOW)?.unwrap();
            let sent = organise::folder(db, sent.raw())?.unwrap();
            assert_eq!(sent.placed.parent.as_deref(), root);
            let in_gone = create_folder(db, account, Some(gone), "x", None, NOW)?;
            assert_eq!(in_gone.unwrap_err(), FolderProblem::Gone);
            change_folder(db, ids[2], Rearranged::Into(None))?.unwrap();
            let moved = organise::folder(db, ids[2].raw())?.unwrap();
            assert_eq!(moved.placed.parent.as_deref(), root);
            undo(db, None)?.unwrap();
            let back = organise::folder(db, ids[2].raw())?.unwrap();
            assert_eq!(back.placed.parent.as_deref(), Some("work"));
            Ok(())
        })
        .unwrap();
        // The list without an inbox is not a mailbox that has no top.
        connection
            .execute(
                "UPDATE folders SET role = 'regular' WHERE role = 'inbox'",
                [],
            )
            .unwrap();
        transaction(&mut connection, Path::new("mail.db"), |db| {
            let to_top = change_folder(db, ids[2], Rearranged::Into(None))?;
            assert_eq!(to_top.unwrap_err(), FolderProblem::NotReadYet);
            Ok(())
        })
        .unwrap();
    }
}
