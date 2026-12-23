//! Tests of the user's side and of the rules a random history does not name: selections, folders,
//! categories, senders, snoozing, deleting for good, undo and failures.

use my_mail_model::{Day, DeltaCursor, FlagChange, ListFilter, RemoteFolder};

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
        self.db(|db| queue::sent(db, &report, NOW, &mut Touched::default()));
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
    let answer = Answer::There(Box::new(elsewhere), "inbox".parse().unwrap());
    bench.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("nothing to send");
    };
    assert_eq!(
        work[0].sends,
        [Send::Categories(vec![name("Finance"), name("Travel")])]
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
    bench.db(|db| queue::sent(db, &report, NOW, &mut Touched::default()));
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
    bench.db(|db| queue::sent(db, &report, NOW, &mut Touched::default()));
    assert!(!bench.message("b").read);
    let Some(Work::Messages(work)) = bench.work(NOW) else {
        panic!("the second has to be sent too");
    };
    assert_eq!(work[0].sends, [Send::Read(false)]);
    // And the refusal of an old one does not touch a newer one.
    bench.act(&["b"], &MailAction::Read(true));
    let report = vec![(work[0].clone(), vec![refused])];
    bench.db(|db| queue::sent(db, &report, NOW, &mut Touched::default()));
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
                bench.db(|db| queue::sent(db, &report, now, &mut Touched::default()));
                let key = account.to_string();
                assert!(bench.db(|db| queue::next_retry(db, &key)).is_some());
            }
            Some(Work::Ask(ids)) => {
                let mut there = remote_message("b", 40);
                there.read = false;
                let answer = Answer::There(Box::new(there), "inbox".parse().unwrap());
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
    bench.db(|db| queue::sent(db, &report, NOW, &mut Touched::default()));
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
    let there = || Answer::There(Box::new(remote_message("b", 40)), "trash".parse().unwrap());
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
    assert_eq!(bench.work(NOW), None);
    let failure = bench.failures().remove(0);
    assert_eq!(
        (failure.failed, failure.messages, failure.reason),
        (2, 2, FailureReason::MovedElsewhere)
    );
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
    Answer::There(Box::new(remote_message(id, 40)), folder.parse().unwrap())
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
    bench.db(|db| queue::sent(db, &report, NOW, &mut Touched::default()));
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
    let answer = Answer::There(Box::new(remote_message("b", 40)), "inbox".parse().unwrap());
    bench.db(|db| queue::learn(db, account, &id, &answer, NOW, &mut Touched::default()));
    assert_eq!(bench.message("b").snoozed_until, None);
    assert!(bench.db(|db| snooze::wake(db, later(61_000))).is_empty());
    assert_eq!(bench.db(snooze::next), None);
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
        .db(|db| organise::category_work(db, &key, NOW))
        .unwrap();
    assert_eq!(
        work.task,
        CategoryTask::Create(CategoryColour::preset(3).unwrap())
    );
    // Without an answer, the list is read before it is done again.
    let work = bench
        .db(|db| organise::category_work(db, &key, NOW))
        .unwrap();
    assert_eq!(work.task, CategoryTask::ReadList);
    let list = [
        remote_category("c1", "Travel", 3),
        remote_category("c2", "Home", 1),
    ];
    assert!(bench.db(|db| organise::heard_categories(db, &key, &list)));
    assert_eq!(bench.categories().len(), 2);
    assert_eq!(bench.db(|db| organise::category_work(db, &key, NOW)), None);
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
        .db(|db| organise::category_work(db, &key, NOW))
        .unwrap();
    assert_eq!(work.task, CategoryTask::Delete("c1".parse().unwrap()));
    bench.db(|db| organise::category_done(db, &key, &name, CategoryResult::Gone, NOW));
    bench.undo().unwrap();
    assert_eq!(bench.categories()[1], ("Travel".to_owned(), Some(0), 1));
    bench.undo().unwrap();
    assert_eq!(bench.categories()[1], ("Travel".to_owned(), Some(3), 1));
    let work = bench
        .db(|db| organise::category_work(db, &key, NOW))
        .unwrap();
    assert_eq!(
        work.task,
        CategoryTask::Create(CategoryColour::preset(3).unwrap())
    );
    let now = CategoryResult::Now(remote_category("c3", "Travel", 3));
    bench.db(|db| organise::category_done(db, &key, &name, now, NOW));
    assert_eq!(bench.db(|db| organise::category_work(db, &key, NOW)), None);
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
    let work = bench.db(|db| organise::sender_work(db, &key, NOW)).unwrap();
    assert!(work.look_first);
    let had = SenderResult::Had(Some(Classification::Focused));
    bench.db(|db| organise::sender_done(db, &key, &work, had, NOW));
    let work = bench.db(|db| organise::sender_work(db, &key, NOW)).unwrap();
    assert_eq!(
        (work.look_first, work.wanted),
        (false, Some(Classification::Other))
    );
    bench.db(|db| organise::sender_done(db, &key, &work, SenderResult::Done, NOW));
    assert_eq!(bench.db(|db| organise::sender_work(db, &key, NOW)), None);
    // Undo takes back both, and the sender gets the rule it had.
    assert_eq!(bench.undo().unwrap().messages, 2);
    let work = bench.db(|db| organise::sender_work(db, &key, NOW)).unwrap();
    assert_eq!(work.wanted, Some(Classification::Focused));
    let refused = SenderResult::Refused(FailureReason::Refused, None);
    bench.db(|db| organise::sender_done(db, &key, &work, refused, NOW));
    bench.send_all(&Sent::Done);
    assert_eq!(bench.failures().len(), 1);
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
        "unknown".parse().unwrap(),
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
