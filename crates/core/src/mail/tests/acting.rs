//! What the user does, through the hub: the answers, what is told after, and the server behind it.

use my_mail_model::{
    ActionKind, Capabilities, CategoryColour, CategoryName, FailureReason, FlagChange, MailAction,
    MessageId, StepId, Tags, Timestamp,
};

use super::fake::Trouble;
use super::*;
use crate::mail::{
    AccountCategories, ActionCommand, ActionDone, ActionEvent, ActionFailed, CategoryProblem,
    FolderProblem, NamedFolder, Question, QuestionId, QuestionKind, Selection, SelectionFacts,
    WaitingChanges,
};
use my_mail_store::LongWait;

impl Bench {
    /// Four messages in the Inbox, one in Deleted Items, a folder Work; all of it told, and the interface is there.
    async fn ready() -> (Self, AccountId) {
        let (bench, account) = Self::unheard().await;
        bench.act(ActionCommand::Listen);
        (bench, account)
    }

    /// The same before the interface is there.
    async fn unheard() -> (Self, AccountId) {
        let mut bench = Self::new(1, |mailbox| {
            mailbox.fill("f-inbox", 4);
            mailbox.add_folder("work", "root");
            mailbox.add_message("old", "f-deleted", 1);
            mailbox
                .categories
                .push(("c1".into(), "Trips".into(), "preset3".into()));
        })
        .await;
        let account = bench.account(0);
        bench.synced(account).await;
        (bench, account)
    }

    fn act(&self, command: ActionCommand) {
        self.send(MailCommand::Do(command));
    }

    fn act_on(&self, messages: Vec<MessageId>, action: MailAction) {
        self.act(ActionCommand::Act {
            selection: Selection::Messages(messages),
            action,
        });
    }

    async fn did<T>(&mut self, wanted: impl Fn(&ActionEvent) -> Option<T>) -> T {
        loop {
            if let MailEvent::Did(event) = self.event().await
                && let Some(found) = wanted(&event)
            {
                return found;
            }
        }
    }

    async fn done(&mut self) -> ActionDone {
        self.did(|event| match event {
            ActionEvent::Done(done) => Some(done.clone()),
            ActionEvent::NotDone { details } => panic!("{details}"),
            _ => None,
        })
        .await
    }

    async fn failed(&mut self) -> ActionFailed {
        self.did(|event| match event {
            ActionEvent::Failed(failed) => Some(failed.clone()),
            _ => None,
        })
        .await
    }

    /// So many steps failed that the user was not told of.
    async fn untold(&self, wanted: usize) {
        let started = std::time::Instant::now();
        while self.store.failures().await.unwrap().len() != wanted {
            assert!(started.elapsed() < PATIENCE, "not {wanted}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Nothing is said to have failed, for as long as anything is said.
    async fn no_failure(&mut self) {
        let pause = Duration::from_millis(400);
        while let Ok(event) = tokio::time::timeout(pause, self.events.recv()).await {
            let event = event.unwrap();
            let is_failure = matches!(event, Event::Mail(MailEvent::Did(ActionEvent::Failed(_))));
            assert!(!is_failure, "{event:?}");
        }
    }

    async fn asked(&mut self) -> Question {
        self.did(|event| match event {
            ActionEvent::Ask(question) => Some(question.clone()),
            _ => None,
        })
        .await
    }

    /// Waits until the server has everything, and the last count told says so. A change that was sent
    /// before it could be counted is never told as waiting.
    async fn sent(&mut self) {
        let started = std::time::Instant::now();
        while self.store.waiting_steps().await.unwrap() > 0 {
            assert!(started.elapsed() < PATIENCE, "changes are still waiting");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let none = MailEvent::Did(ActionEvent::Waiting(WaitingChanges { changes: 0 }));
        let count = |event: &&MailEvent| matches!(event, MailEvent::Did(ActionEvent::Waiting(_)));
        while self.heard.iter().rfind(count) != Some(&none) {
            self.event().await;
        }
    }

    async fn folder_answer(&mut self, wanted: u64) -> Result<FolderId, FolderProblem> {
        self.did(|event| match event {
            ActionEvent::FolderAnswer { request, result } if *request == wanted => {
                Some(result.clone())
            }
            _ => None,
        })
        .await
    }

    async fn folders_named(&mut self, wanted: u64) -> Result<(), FolderProblem> {
        self.did(|event| match event {
            ActionEvent::FoldersNamed { request, result } if *request == wanted => {
                Some(result.clone())
            }
            _ => None,
        })
        .await
    }

    async fn category_answer(&mut self, wanted: u64) -> Result<(), CategoryProblem> {
        self.did(|event| match event {
            ActionEvent::CategoryAnswer { request, result } if *request == wanted => {
                Some(result.clone())
            }
            _ => None,
        })
        .await
    }

    async fn categories(&mut self) -> AccountCategories {
        self.did(|event| match event {
            ActionEvent::Categories(categories) => Some(categories.clone()),
            _ => None,
        })
        .await
    }

    async fn facts(&mut self, selection: Selection) -> SelectionFacts {
        self.act(ActionCommand::DescribeSelection {
            request: 5,
            selection,
        });
        self.did(|event| match event {
            ActionEvent::Selection { request: 5, facts } => Some(facts.clone()),
            _ => None,
        })
        .await
    }

    /// The messages of a folder as the store has them, the newest first.
    async fn in_folder(&self, folder: FolderId) -> Vec<MessageId> {
        self.store
            .list_window(folder_view(folder), WindowStart::Offset(0), 100)
            .await
            .unwrap()
            .rows
            .iter()
            .map(|row| row.message.id)
            .collect()
    }
}

fn name(name: &str) -> CategoryName {
    CategoryName::new(name).unwrap()
}

#[tokio::test]
async fn an_action_shows_at_once_is_sent_and_can_be_undone() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let list = bench.open_list(folder_view(inbox));
    bench.list().await;
    let ids = bench.in_folder(inbox).await;

    bench.act_on(ids[..2].to_vec(), MailAction::Archive);
    let done = bench.done().await;
    assert_eq!((done.kind.clone(), done.messages), (ActionKind::Archive, 2));
    assert!(done.toast && done.undo && !done.always_for);
    let update = bench.named().await;
    assert_eq!((update.list, update.state.rows), (list, 2));
    assert_eq!(update_of(&update.change), (0, 2, 0));
    bench
        .did(|event| match event {
            ActionEvent::History(history) => history
                .newest
                .as_ref()
                .map(|newest| assert_eq!((newest.step, newest.messages), (done.step, 2))),
            _ => None,
        })
        .await;
    bench.sent().await;
    let archived = |bench: &Bench| {
        let mailbox = bench.fake.mailbox();
        mailbox
            .messages
            .values()
            .filter(|one| one.folder == "f-archive")
            .count()
    };
    assert_eq!(archived(&bench), 2);

    bench.act(ActionCommand::Undo {
        step: Some(done.step),
    });
    let undone = bench
        .did(|event| match event {
            ActionEvent::Undone(undone) => Some(undone.clone()),
            _ => None,
        })
        .await;
    assert_eq!((undone.kind, undone.messages), (ActionKind::Archive, 2));
    let inbox_name = bench.store.folder(inbox).await.unwrap().unwrap().name;
    assert_eq!(undone.back_in, Some(inbox_name));
    assert_eq!(bench.named().await.state.rows, 4);
    bench.sent().await;
    assert_eq!(archived(&bench), 0);

    // Its toast is pressed once more: what can be undone is told again, and nothing else happens.
    bench.act(ActionCommand::Undo {
        step: Some(done.step),
    });
    bench
        .did(|event| match event {
            ActionEvent::Undone(_) => panic!("undone twice"),
            ActionEvent::History(history) => {
                assert_eq!(history.newest, None);
                Some(())
            }
            _ => None,
        })
        .await;
    bench.stop().await;
}

#[tokio::test]
async fn reading_and_flagging_one_message_needs_no_toast() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    bench.act_on(ids[..1].to_vec(), MailAction::Flag(FlagChange::Set));
    let done = bench.done().await;
    assert!(!done.toast && done.undo && done.subject.is_some());
    bench.act_on(ids[..3].to_vec(), MailAction::Flag(FlagChange::Set));
    assert!(bench.done().await.toast, "two more");
    bench.act(ActionCommand::MarkAllRead {
        scope: ListScope::Folder(inbox),
    });
    let done = bench.done().await;
    assert_eq!((done.kind, done.toast), (ActionKind::MarkAllRead, true));
    bench.sent().await;
    assert!(
        bench
            .fake
            .mailbox()
            .messages
            .values()
            .filter(|one| one.folder == "f-inbox")
            .all(|one| one.read)
    );
    bench.stop().await;
}

#[tokio::test]
async fn all_of_an_account_is_read_in_one_step() {
    let (mut bench, account) = Bench::ready().await;
    bench.act(ActionCommand::MarkAccountRead { account });
    let done = bench.done().await;
    assert_eq!((done.kind, done.toast), (ActionKind::MarkAllRead, true));
    assert!(done.undo);
    bench.sent().await;
    let unread = |bench: &Bench| {
        let mailbox = bench.fake.mailbox();
        mailbox.messages.values().filter(|one| !one.read).count()
    };
    assert_eq!(unread(&bench), 0);
    bench.stop().await;
}

#[tokio::test]
async fn what_the_server_refuses_comes_back_and_can_be_tried_again() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    bench
        .fake
        .mailbox()
        .write_fails("", 1, Trouble::Refused(403, "ErrorAccessDenied"));
    bench.act_on(vec![ids[0]], MailAction::Archive);
    let step = bench.done().await.step;
    let failed = bench.failed().await;
    assert_eq!((failed.failure, failed.kind), (step, ActionKind::Archive));
    assert_eq!((failed.failed, failed.messages), (1, 1));
    assert_eq!(failed.reason, FailureReason::NotAllowed);
    assert!(failed.try_again && failed.back_in.is_some() && failed.subject.is_some());
    assert_eq!(bench.in_folder(inbox).await.len(), 4);

    bench.act(ActionCommand::TryAgain { failure: step });
    assert_eq!(bench.done().await.messages, 1);
    bench.sent().await;
    assert_eq!(bench.in_folder(inbox).await.len(), 3);
    bench.stop().await;
}

/// The server refuses while nobody listens: before there is a window, or right before the end. It is said to whoever listens, and again
/// in every run until the user has seen it.
#[tokio::test]
async fn what_failed_is_said_when_somebody_listens_and_until_it_was_seen() {
    let (mut bench, account) = Bench::unheard().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    let mut steps = Vec::new();
    for id in &ids[..2] {
        let trouble = Trouble::Refused(403, "ErrorAccessDenied");
        bench.fake.mailbox().write_fails("", 1, trouble);
        bench.act_on(vec![*id], MailAction::Archive);
        steps.push(bench.done().await.step);
        bench.untold(steps.len()).await;
    }
    bench.no_failure().await;

    bench.starts_again().await;
    bench.no_failure().await;
    bench.untold(2).await;
    bench.act(ActionCommand::Listen);
    let told = [bench.failed().await.failure, bench.failed().await.failure];
    assert_eq!(told, steps[..]);
    // Each is said once in a run.
    bench.send(MailCommand::Query);
    bench.act(ActionCommand::Listen);
    bench.no_failure().await;
    // It was said, and nobody has seen it yet.
    bench.untold(2).await;
    bench.act(ActionCommand::Seen { failure: steps[0] });
    bench.untold(1).await;

    bench.starts_again().await;
    bench.act(ActionCommand::Listen);
    assert_eq!(bench.failed().await.failure, steps[1]);
    bench.act(ActionCommand::Seen { failure: steps[1] });
    bench.untold(0).await;
    bench.no_failure().await;
    bench.stop().await;
}

/// With a full disk it can't be written down that the user saw it: nothing repeats it in this run for that.
#[tokio::test]
async fn a_failure_that_was_seen_is_not_repeated_when_that_cant_be_stored() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    let trouble = Trouble::Refused(403, "ErrorAccessDenied");
    bench.fake.mailbox().write_fails("", 1, trouble);
    bench.act_on(vec![ids[0]], MailAction::Archive);
    let failure = bench.failed().await.failure;
    let database = rusqlite::Connection::open(bench.dir.path().join("mail.db")).unwrap();
    database
        .execute_batch(
            "CREATE TRIGGER full BEFORE UPDATE OF told ON action_steps \
             BEGIN SELECT RAISE(FAIL, 'full'); END;",
        )
        .unwrap();
    bench.act(ActionCommand::Seen { failure });
    // The steps change, so that they are told again.
    bench.act_on(vec![ids[1]], MailAction::Archive);
    bench.done().await;
    bench.no_failure().await;
    bench.untold(1).await;

    database.execute_batch("DROP TRIGGER full").unwrap();
    bench.starts_again().await;
    bench.act(ActionCommand::Listen);
    assert_eq!(bench.failed().await.failure, failure, "said once more");
    bench.act(ActionCommand::Seen { failure });
    bench.untold(0).await;
    bench.stop().await;
}

#[tokio::test]
async fn deleting_for_good_waits_for_the_answer_to_the_last_question() {
    let (mut bench, account) = Bench::ready().await;
    let (inbox, trash) = (
        bench.folder(account, "f-inbox").await,
        bench.folder(account, "f-deleted").await,
    );
    let ids = bench.in_folder(inbox).await;
    bench.act_on(vec![ids[0]], MailAction::DeleteForever);
    let first = bench.asked().await;
    assert_eq!((first.kind, first.messages), (QuestionKind::Messages, 1));
    bench.act(ActionCommand::EmptyFolder { folder: trash });
    let second = bench.asked().await;
    assert_eq!(second.messages, 1);
    assert!(matches!(second.kind, QuestionKind::Empty { .. }));
    assert_ne!(first.question, second.question);

    // Yes to the first, which nobody sees any more, deletes nothing; no deletes nothing; and a
    // question is answered once.
    for (question, yes) in [
        (first.question, true),
        (QuestionId(99), true),
        (second.question, false),
        (second.question, true),
    ] {
        bench.act(ActionCommand::Answer { question, yes });
    }
    assert_eq!(
        bench.facts(Selection::Messages(ids.clone())).await.messages,
        4
    );
    assert_eq!(bench.in_folder(trash).await.len(), 1);

    bench.act(ActionCommand::EmptyFolder { folder: trash });
    let question = bench.asked().await.question;
    bench.act(ActionCommand::Answer {
        question,
        yes: true,
    });
    let done = bench.done().await;
    assert_eq!((done.messages, done.undo), (1, false));
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().destroyed, ["old"]);
    bench.stop().await;
}

#[tokio::test]
async fn a_selection_is_of_the_open_list() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    let list = bench.open_list(folder_view(inbox));
    bench.list().await;
    let all_but = |list, up_to| Selection::AllBut {
        list,
        rows: vec![ids[0]],
        messages: Vec::new(),
        up_to,
    };
    let facts = bench.facts(all_but(list, None)).await;
    assert_eq!((facts.messages, facts.folder), (3, Some(inbox)));
    let up_to = facts.up_to;
    assert!(up_to.is_some());

    // Of a list that is not open nothing is selected, and nothing is done to it.
    let closed = ListId(500);
    assert_eq!(
        bench.facts(all_but(closed, None)).await,
        SelectionFacts::default()
    );
    bench.act(ActionCommand::Act {
        selection: all_but(closed, None),
        action: MailAction::Delete,
    });
    // What came in after the user looked is not touched.
    bench
        .refresh_after(|mailbox| mailbox.add_message("late", "f-inbox", 900))
        .await;
    bench.named().await;
    bench.act(ActionCommand::Act {
        selection: all_but(list, up_to),
        action: MailAction::Delete,
    });
    assert_eq!(bench.done().await.messages, 3);
    assert_eq!(bench.in_folder(inbox).await.len(), 2);
    let rows = Selection::Rows {
        list,
        rows: vec![ids[0]],
        messages: Vec::new(),
        up_to: None,
    };
    assert_eq!(bench.facts(rows).await.messages, 1);
    bench.stop().await;
}

#[tokio::test]
async fn folders_are_created_renamed_moved_and_deleted() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let work = bench.folder(account, "work").await;
    let ids = bench.in_folder(inbox).await;
    let create = |request, name: &str, then_move| ActionCommand::CreateFolder {
        request,
        account,
        parent: Some(work),
        name: name.into(),
        then_move,
    };
    bench.act(create(1, "  ", None));
    assert_eq!(bench.folder_answer(1).await, Err(FolderProblem::NoName));
    bench.act(create(
        2,
        "Reports",
        Some(Selection::Messages(vec![ids[0]])),
    ));
    let made = bench.folder_answer(2).await.unwrap();
    bench.sent().await;
    let tree = bench.store.action_folders(account).await.unwrap();
    assert_eq!(tree.1, [made], "told as used last");
    assert_eq!(bench.in_folder(made).await, [ids[0]]);
    bench.act(create(3, "reports", None));
    assert_eq!(bench.folder_answer(3).await, Err(FolderProblem::NameTaken));

    bench.act(ActionCommand::RenameFolder {
        request: 4,
        folder: made,
        name: "Papers".into(),
    });
    assert_eq!(bench.folder_answer(4).await, Ok(made));
    bench.act(ActionCommand::RenameFolder {
        request: 5,
        folder: inbox,
        name: "Mine".into(),
    });
    assert_eq!(bench.folder_answer(5).await, Err(FolderProblem::Standard));
    bench.act(ActionCommand::MoveFolder {
        request: 6,
        folder: work,
        parent: Some(made),
    });
    assert_eq!(
        bench.folder_answer(6).await,
        Err(FolderProblem::InsideItself)
    );
    bench.act(ActionCommand::MoveFolder {
        request: 7,
        folder: made,
        parent: None,
    });
    assert_eq!(bench.folder_answer(7).await, Ok(made));
    bench.act(ActionCommand::DeleteFolder { folder: made });
    let done = loop {
        let done = bench.done().await;
        if matches!(done.kind, ActionKind::DeleteFolder { .. }) {
            break done;
        }
    };
    assert!(done.undo && done.toast);
    bench.sent().await;
    {
        let mailbox = bench.fake.mailbox();
        let papers = mailbox
            .folders
            .values()
            .find(|folder| folder.name == "Papers");
        assert_eq!(papers.unwrap().parent, "f-deleted");
    }
    // The Inbox stays, without a word: no menu offers it.
    bench.act(ActionCommand::DeleteFolder { folder: inbox });
    assert_eq!(bench.in_folder(inbox).await.len(), 3);
    let gone = FolderId::from_raw(9999).unwrap();
    bench.act(ActionCommand::RenameFolder {
        request: 8,
        folder: gone,
        name: "X".into(),
    });
    assert_eq!(bench.folder_answer(8).await, Err(FolderProblem::Gone));
    bench.stop().await;
}

#[tokio::test]
async fn categories_are_told_created_recoloured_and_deleted() {
    let (mut bench, account) = Bench::ready().await;
    let told: Vec<_> = bench
        .heard
        .iter()
        .filter_map(|event| match event {
            MailEvent::Did(ActionEvent::Categories(list)) => Some(list.clone()),
            _ => None,
        })
        .collect();
    let list = match told.last() {
        Some(list) if !list.categories.is_empty() => list.clone(),
        _ => bench.categories().await,
    };
    assert_eq!(list.account, account);
    assert_eq!(list.categories[0].name, name("Trips"));

    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    let create = |request, name: &str, account| ActionCommand::CreateCategory {
        request,
        account,
        name: name.into(),
        colour: CategoryColour::preset(4).unwrap(),
        add_to: Some(Selection::Messages(vec![ids[0]])),
    };
    bench.act(create(1, "TRIPS", account));
    assert_eq!(
        bench.category_answer(1).await,
        Err(CategoryProblem::NameTaken)
    );
    bench.act(create(2, "Home", account));
    assert_eq!(bench.category_answer(2).await, Ok(()));
    let list = bench.categories().await;
    assert_eq!(
        list.categories
            .iter()
            .map(|one| (one.name.as_str(), one.messages))
            .collect::<Vec<_>>(),
        [("Home", 1), ("Trips", 0)]
    );
    bench.act_on(
        vec![ids[1]],
        MailAction::Categories {
            add: vec![name("Home")],
            remove: Vec::new(),
        },
    );
    assert_eq!(bench.categories().await.categories[0].messages, 2);
    bench.act(ActionCommand::RecolourCategory {
        account,
        name: name("Home"),
        colour: CategoryColour::NONE,
    });
    assert_eq!(
        bench.categories().await.categories[0].colour,
        CategoryColour::NONE
    );
    bench.act(ActionCommand::DeleteCategory {
        account,
        name: name("Home"),
    });
    assert_eq!(bench.categories().await.categories.len(), 1);
    // It is not there any more: the list as it is, is told again.
    bench.act(ActionCommand::DeleteCategory {
        account,
        name: name("Home"),
    });
    assert_eq!(bench.categories().await.categories.len(), 1);
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().categories.len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_label_has_a_list_that_follows_it_and_closes_with_it() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    bench.act_on(
        vec![ids[0]],
        MailAction::Categories {
            add: vec![name("Trips")],
            remove: Vec::new(),
        },
    );
    bench.done().await;
    let trips = bench.store.categories(account).await.unwrap()[0].clone();
    assert!(trips.shown);
    let list = bench.open_list(ListView::new(ListScope::Label(trips.id)));
    assert_eq!(bench.list().await.state.rows, 1);
    assert_eq!(bench.ids(list).await.len(), 1);
    // A message that gets the label comes in, one that loses it goes.
    bench.act_on(
        vec![ids[1]],
        MailAction::Categories {
            add: vec![name("Trips")],
            remove: Vec::new(),
        },
    );
    while bench.list().await.state.rows != 2 {}
    bench.act_on(vec![ids[0]], MailAction::Archive);
    bench.done().await;
    assert_eq!(bench.ids(list).await.len(), 2, "wherever it is");

    // Hidden in the folder pane, and told so; its list stays open.
    bench.act(ActionCommand::ShowLabels {
        account,
        labels: vec![(trips.id, false)],
    });
    loop {
        if !bench.categories().await.categories[0].shown {
            break;
        }
    }
    assert_eq!(bench.ids(list).await.len(), 2);

    bench.act(ActionCommand::DeleteCategory {
        account,
        name: name("Trips"),
    });
    let closed = |list| MailEvent::ListClosed {
        list,
        reason: ListClosed::FolderGone,
    };
    bench.until(|event| *event == closed(list)).await;
    // Opening it again is answered the same way.
    let list = bench.open_list(ListView::new(ListScope::Label(trips.id)));
    bench.until(|event| *event == closed(list)).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_snoozed_message_comes_back_by_itself() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    let until = Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 1500);
    bench.act_on(vec![ids[2]], MailAction::Snooze(until));
    assert_eq!(bench.done().await.kind, ActionKind::Snooze(until));
    let snoozed = loop {
        if let Some(folder) = bench.tree().await.snoozed {
            break folder;
        }
    };
    assert_eq!(bench.in_folder(snoozed).await, [ids[2]]);
    assert_eq!(
        bench
            .facts(Selection::Messages(vec![ids[2]]))
            .await
            .snoozed_until,
        Some(until)
    );
    while !bench.in_folder(snoozed).await.is_empty() {
        bench.event().await;
    }
    assert!(Timestamp::now().unix_millis() >= until.unix_millis());
    // On top, unread.
    assert_eq!(bench.in_folder(inbox).await[0], ids[2]);
    bench.sent().await;
    bench.stop().await;
}

/// The hub was busy when the time came, and plans its next look only afterwards.
#[tokio::test]
async fn a_folder_made_for_snoozing_counts_what_its_list_shows() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    let until = Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 86_400_000);
    bench.act_on(vec![ids[1], ids[2]], MailAction::Snooze(until));
    let snoozed = loop {
        if let Some(folder) = bench.tree().await.snoozed {
            break folder;
        }
    };
    // Whether the server has heard of the folder by now or not.
    let list = bench.open_list(folder_view(snoozed));
    let opened = bench
        .until(|event| matches!(event, MailEvent::ListChanged(update) if update.list == list))
        .await;
    let MailEvent::ListChanged(update) = opened else {
        unreachable!("only this was waited for");
    };
    assert_eq!((update.state.rows, update.state.messages), (2, 2));
    bench.sent().await;
    bench.stop().await;
}

#[tokio::test]
async fn a_snooze_time_that_passes_unnoticed_is_not_missed() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    let past = Timestamp::from_unix_millis(Timestamp::now().unix_millis() - 1000);
    bench.act_on(vec![ids[2]], MailAction::Snooze(past));
    assert_eq!(bench.done().await.kind, ActionKind::Snooze(past));
    while bench.in_folder(inbox).await.first() != Some(&ids[2]) {
        bench.event().await;
    }
    bench.sent().await;
    bench.stop().await;
}

#[tokio::test]
async fn senders_can_go_to_other_for_good() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    bench.act_on(vec![ids[0]], MailAction::Focus(Classification::Other));
    let done = bench.done().await;
    assert!(done.always_for);
    bench.act(ActionCommand::AlwaysForSender { step: done.step });
    // Of a step that is not there nothing comes.
    bench.act(ActionCommand::AlwaysForSender {
        step: StepId::from_raw(999).unwrap(),
    });
    bench.sent().await;
    while bench.fake.mailbox().overrides.is_empty() {
        bench.event().await;
    }
    assert_eq!(bench.fake.mailbox().overrides.len(), 1);
    bench.stop().await;
}

/// The server is too busy for a change, day after day, which is no problem of the account.
#[tokio::test]
async fn what_waits_for_more_than_a_day_is_told() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    let busy = Trouble::Refused(503, "ErrorServerBusy");
    bench.fake.mailbox().write_fails("", 1000, busy);
    bench.act_on(ids[..2].to_vec(), MailAction::Archive);
    bench.done().await;
    let database = rusqlite::Connection::open(bench.dir.path().join("mail.db")).unwrap();
    let began = |at: i64| {
        let change = "UPDATE action_steps SET begun_at = ?1";
        database.execute(change, [at]).unwrap();
    };
    // The same can be told twice.
    let long = |count: usize| {
        move |event: &ActionEvent| match event {
            ActionEvent::WaitsLong(waits) if waits.len() == count => Some(waits.clone()),
            _ => None,
        }
    };
    let now = Timestamp::now().unix_millis();
    let day = 24 * 60 * 60 * 1000;
    let yesterday = now - day - 60_000;
    began(yesterday);
    bench.send(MailCommand::Query);
    let wait = LongWait {
        account,
        changes: 1,
        since: Timestamp::from_unix_millis(yesterday),
    };
    assert_eq!(bench.did(long(1)).await, [wait]);
    // Not a day yet: it goes with the next thing that happens.
    began(now - day + 600_000);
    bench.act_on(vec![ids[2]], MailAction::Archive);
    bench.did(long(0)).await;
    bench.stop().await;
}

#[tokio::test]
async fn asking_again_tells_everything_again() {
    let (mut bench, _) = Bench::ready().await;
    bench.refresh_after(|_| {}).await;
    bench.send(MailCommand::Query);
    let (mut waiting, mut history, mut categories) = (false, false, false);
    while !(waiting && history && categories) {
        if let MailEvent::Did(event) = bench.event().await {
            waiting |= matches!(event, ActionEvent::Waiting(_));
            history |= matches!(event, ActionEvent::History(_));
            categories |= matches!(event, ActionEvent::Categories(_));
        }
    }
    bench.stop().await;
}

#[tokio::test]
async fn a_broken_database_is_said_and_changes_nothing() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    bench.store.clone().close().await.unwrap();
    bench.act_on(vec![ids[0]], MailAction::Archive);
    let details = bench
        .did(|event| match event {
            ActionEvent::NotDone { details } => Some(details.clone()),
            _ => None,
        })
        .await;
    assert_ne!(details, "");
    bench.act(ActionCommand::CreateFolder {
        request: 1,
        account,
        parent: None,
        name: "X".into(),
        then_move: None,
    });
    assert!(matches!(
        bench.folder_answer(1).await,
        Err(FolderProblem::Storage { .. })
    ));
    bench.act(ActionCommand::CreateCategory {
        request: 2,
        account,
        name: "X".into(),
        colour: CategoryColour::NONE,
        add_to: None,
    });
    assert!(matches!(
        bench.category_answer(2).await,
        Err(CategoryProblem::Storage { .. })
    ));
    assert_eq!(
        bench.facts(Selection::Messages(ids)).await,
        SelectionFacts::default()
    );
}

#[tokio::test]
async fn messages_that_are_dragged_are_named() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let known = bench.in_folder(inbox).await;
    let mut name = async |selection| {
        bench.act(ActionCommand::NameMessages {
            request: 6,
            selection,
        });
        bench
            .did(|event| match event {
                ActionEvent::MessagesNamed {
                    request: 6,
                    messages,
                } => Some(messages.clone()),
                _ => None,
            })
            .await
    };
    let one = vec![known[0]];
    assert_eq!(name(Selection::Messages(one.clone())).await, one);
    // Of a list that is not open.
    let elsewhere = Selection::AllBut {
        list: ListId(99),
        rows: Vec::new(),
        messages: Vec::new(),
        up_to: None,
    };
    assert_eq!(name(elsewhere).await, []);
}

#[test]
fn a_core_without_mail_answers_what_waits_for_an_answer() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let events = EventSink::new(tx);
    let account: AccountId = "00000000-0000-4000-8000-000000000001".parse().unwrap();
    let folder = FolderId::from_raw(1).unwrap();
    for command in [
        ActionCommand::DescribeSelection {
            request: 1,
            selection: Selection::Messages(Vec::new()),
        },
        ActionCommand::RenameFolder {
            request: 2,
            folder,
            name: "X".into(),
        },
        ActionCommand::CreateCategory {
            request: 3,
            account,
            name: "X".into(),
            colour: CategoryColour::NONE,
            add_to: None,
        },
        ActionCommand::NameFolders {
            request: 4,
            account,
            folders: Vec::new(),
        },
        ActionCommand::Undo { step: None },
    ] {
        crate::mail::answer_without_mail(&MailCommand::Do(command), &events);
    }
    let mut kinds = Vec::new();
    while let Ok(event) = rx.try_recv() {
        kinds.push(event.kind());
    }
    assert_eq!(
        kinds,
        [
            "Mail::Selection",
            "Mail::FolderAnswer",
            "Mail::CategoryAnswer",
            "Mail::FoldersNamed"
        ]
    );
}

/// What the user did in an account that was removed waits: nothing of it is sent while the removal can be
/// undone, all of it when it was, and nothing ever when it was not.
#[tokio::test]
async fn changes_of_a_removed_account_wait_for_it_to_come_back() {
    for undone in [true, false] {
        let mut bench = Bench::new(1, |_| {}).await;
        let boxes = bench.mailboxes.borrow().clone();
        let account = boxes[0].0;
        bench.synced(account).await;
        bench
            .store
            .set_removal_pending(account, true)
            .await
            .unwrap();
        bench.mailboxes.send_replace(Vec::new());
        // Made in the moment before the engine stopped, for instance.
        let colour = CategoryColour::preset(3).unwrap();
        bench
            .store
            .create_category(account, "Red".to_owned(), colour, None)
            .await
            .unwrap()
            .unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(bench.fake.mailbox().writes, [""; 0]);
        let waits = bench.store.not_on_server(account).await.unwrap();
        assert_eq!(waits.changes, 1);
        if undone {
            bench
                .store
                .set_removal_pending(account, false)
                .await
                .unwrap();
            bench.mailboxes.send_replace(boxes);
            bench.sent().await;
            let there = bench.fake.mailbox().categories.clone();
            assert!(there.iter().any(|(_, name, _)| name == "Red"));
        } else {
            bench.store.remove_account(account).await.unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert_eq!(bench.fake.mailbox().writes, [""; 0]);
        }
        bench.stop().await;
    }
}

/// Undoing a new folder that has mail in it by now: it stays, and that is what is told.
#[tokio::test]
async fn a_folder_that_stays_after_undo_is_told_as_a_failure() {
    let mut bench = Bench::new(1, |mailbox| mailbox.fill("f-inbox", 1)).await;
    let account = bench.account(0);
    bench.synced(account).await;
    bench.act(ActionCommand::Listen);
    bench.act(ActionCommand::CreateFolder {
        request: 1,
        account,
        parent: None,
        name: "Plans".to_owned(),
        then_move: None,
    });
    let step = bench.done().await.step;
    bench.folder_answer(1).await.unwrap();
    bench.sent().await;
    bench
        .refresh_after(|mailbox| mailbox.fill("made1", 1))
        .await;
    bench.synced(account).await;
    bench.heard.clear();
    bench.act(ActionCommand::Undo { step: Some(step) });
    let failed = bench.failed().await;
    assert_eq!(failed.reason, FailureReason::NotEmpty);
    assert!(matches!(failed.kind, ActionKind::DeleteFolder { .. }));
    let undone = |event: &MailEvent| matches!(event, MailEvent::Did(ActionEvent::Undone(_)));
    assert!(!bench.heard.iter().any(undone), "it is not gone again");
    bench.stop().await;
}

/// "Which folder is which?": the guesses, the folders that are there, a new one, and what can't be.
#[tokio::test]
async fn the_user_says_which_folder_is_which() {
    let (mut bench, account) = Bench::ready().await;
    let inbox = bench.folder(account, "f-inbox").await;
    let work = bench.folder(account, "work").await;
    let name = |request, folders: Vec<(FolderRole, NamedFolder)>| ActionCommand::NameFolders {
        request,
        account,
        folders,
    };
    let new = |name: &str| NamedFolder::New(name.to_owned());
    let before = bench.store.folders(account).await.unwrap().len();
    let gone = FolderId::from_raw(9999).unwrap();
    for (request, folders, problem) in [
        (
            1,
            vec![
                (FolderRole::SentItems, NamedFolder::This(work)),
                (FolderRole::Archive, NamedFolder::This(work)),
            ],
            FolderProblem::NamedTwice,
        ),
        (
            2,
            vec![
                (FolderRole::Archive, new("One")),
                (FolderRole::Archive, new("Two")),
            ],
            FolderProblem::NamedTwice,
        ),
        (
            3,
            vec![(FolderRole::Inbox, NamedFolder::This(work))],
            FolderProblem::Standard,
        ),
        (
            4,
            vec![(FolderRole::Archive, NamedFolder::This(inbox))],
            FolderProblem::Standard,
        ),
        (
            5,
            vec![
                (FolderRole::Archive, new("Never made")),
                (FolderRole::SentItems, NamedFolder::This(gone)),
            ],
            FolderProblem::Gone,
        ),
        (
            6,
            vec![(FolderRole::Archive, new(" "))],
            FolderProblem::NoName,
        ),
    ] {
        bench.act(name(request, folders));
        assert_eq!(bench.folders_named(request).await, Err(problem));
    }
    let folders = bench.store.folders(account).await.unwrap();
    assert_eq!(folders.len(), before, "nothing was made");

    bench.act(name(
        7,
        vec![
            (FolderRole::SentItems, NamedFolder::This(work)),
            (FolderRole::Archive, new("Old mail")),
        ],
    ));
    assert_eq!(bench.folders_named(7).await, Ok(()));
    // The new folder gets its real id from the server, and is still the archive.
    bench.sent().await;
    let of = async |bench: &Bench, role: FolderRole| {
        let mut folders = bench.store.folders(account).await.unwrap();
        folders.retain(|folder| folder.role == role);
        let mut names = folders.iter().map(|folder| folder.name.to_string());
        let name = names.next();
        assert_eq!(names.next(), None, "one at most");
        name
    };
    let archive = of(&bench, FolderRole::Archive).await;
    assert_eq!(archive.as_deref(), Some("Old mail"));
    let sent = bench.store.folder(work).await.unwrap().unwrap();
    assert_eq!(sent.role, FolderRole::SentItems);
    let confirmed = bench.store.confirmed_folders(account).await.unwrap();
    let ids: Vec<String> = confirmed.iter().map(|(_, id)| id.to_string()).collect();
    assert_eq!(ids.len(), 2);
    bench.refresh_after(|_| {}).await;
    bench.synced(account).await;
    let archive = of(&bench, FolderRole::Archive).await;
    assert_eq!(
        archive.as_deref(),
        Some("Old mail"),
        "the server can't undo it"
    );
}

/// Whether an account has labels or categories is told with them, and with what the user did.
#[tokio::test]
async fn labels_are_told_as_labels() {
    let (mut bench, account) = Bench::ready().await;
    bench.send(MailCommand::Query);
    assert_eq!(bench.categories().await.tags, Tags::Categories);
    bench
        .store
        .set_capabilities(account, Capabilities::GMAIL)
        .await
        .unwrap();
    bench.send(MailCommand::Query);
    while bench.categories().await.tags != Tags::Labels {}
    let inbox = bench.folder(account, "f-inbox").await;
    let ids = bench.in_folder(inbox).await;
    let action = MailAction::Categories {
        add: vec![name("Trips")],
        remove: Vec::new(),
    };
    bench.act_on(vec![ids[0]], action);
    assert_eq!(bench.done().await.account, Some(account));
    bench.act(ActionCommand::Undo { step: None });
    let undone = bench
        .did(|event| match event {
            ActionEvent::Undone(undone) => Some(undone.clone()),
            _ => None,
        })
        .await;
    assert_eq!(undone.account, Some(account));
    bench.stop().await;
}
