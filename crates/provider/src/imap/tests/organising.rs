//! What the user does to folders and categories.

use my_mail_model::{CategoryColour, CategoryName, FailureReason, FolderName, Mailbox};
use my_mail_store::{
    CategoryResult, CategoryTask, CategoryWork, FolderResult, FolderTask, FolderWork, NewParent,
    SenderResult, SenderWork,
};

use super::common::{EVERYTHING, Folder as Box_, PLAIN, Trick, mail};
use super::*;
use crate::changes::{CategorySent, FolderSent};
use crate::error::ErrorKind;

fn work(task: FolderTask, unsure: bool) -> FolderWork {
    FolderWork {
        folder: FolderId::from_raw(1).unwrap(),
        task,
        unsure,
    }
}

fn create(parent: Option<&ServerId>, name: &str) -> FolderWork {
    let task = FolderTask::Create {
        parent: parent.cloned(),
        name: FolderName::new(name),
    };
    work(task, false)
}

fn change(
    folder: &ServerId,
    name: Option<&str>,
    parent: Option<&ServerId>,
    to_deleted_items: bool,
) -> FolderTask {
    FolderTask::Change {
        server_id: folder.clone(),
        name: name.map(FolderName::new),
        parent: parent.cloned().map(NewParent::Folder),
        to_deleted_items,
    }
}

fn delete(folder: &ServerId, bin: Option<&ServerId>) -> FolderWork {
    let task = FolderTask::DeleteForever {
        server_id: folder.clone(),
        bin: bin.cloned(),
    };
    work(task, false)
}

fn add(fake: &Fake, names: &[&str]) {
    for name in names {
        let new = Box_::new("");
        fake.state().folders.insert((*name).to_owned(), new);
    }
}

fn has(fake: &Fake, name: &str) -> bool {
    fake.state().folders.contains_key(name)
}

impl Holder {
    /// What the engine does with it: the paths are stored, and a round of the list has nothing new to say.
    async fn at(&mut self, mailbox: &ImapMailbox, sent: FolderSent) -> FolderResult {
        let FolderSent::At(result, paths) = sent else {
            panic!("{sent:?}");
        };
        for (token, path) in paths {
            self.paths.insert(token, path);
        }
        mailbox.paths().renew(self.paths.clone());
        let before: Vec<ServerId> = self.paths.keys().cloned().collect();
        self.folders(mailbox).await.unwrap();
        assert_eq!(self.paths.len(), before.len());
        assert!(before.iter().all(|token| self.paths.contains_key(token)));
        result
    }
}

#[tokio::test(start_paused = true)]
async fn a_new_folder_is_the_one_the_list_has() {
    for capabilities in [EVERYTHING, PLAIN] {
        let fake = Fake::new(capabilities);
        let (mailbox, mut holder, _) = ready(&fake).await;
        let sent = mailbox.change_folder(&create(None, "Köln")).await.unwrap();
        let FolderResult::Made(made) = holder.at(&mailbox, sent).await else {
            panic!("not made");
        };
        assert_eq!(made.name.as_str(), "Köln");
        assert_eq!(holder.token("Köln"), made.server_id);
        let inside = create(Some(&made.server_id), "Inner");
        let sent = mailbox.change_folder(&inside).await.unwrap();
        holder.at(&mailbox, sent).await;
        assert_eq!(holder.named("Inner").parent, Some(made.server_id));
        // The same again is there already.
        let sent = mailbox.change_folder(&inside).await.unwrap();
        assert!(matches!(sent, FolderSent::Taken(_)));
        // The separator would make two levels of it.
        let sent = mailbox.change_folder(&create(None, "a/b")).await.unwrap();
        assert!(matches!(
            sent,
            FolderSent::Result(FolderResult::Refused(FailureReason::Refused, _))
        ));
    }
}

#[tokio::test(start_paused = true)]
async fn a_folder_made_without_an_answer_is_not_made_twice() {
    let fake = Fake::new(EVERYTHING);
    let (mailbox, _, _) = ready(&fake).await;
    fake.trick("CREATE", Trick::DoAndCut);
    let error = mailbox
        .change_folder(&create(None, "New"))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let sent = mailbox.change_folder(&create(None, "New")).await.unwrap();
    assert!(matches!(sent, FolderSent::Taken(_)));
    assert_eq!(fake.count("CREATE"), 1);
}

#[tokio::test(start_paused = true)]
async fn a_renamed_folder_keeps_its_token_and_those_inside_it_theirs() {
    for lost in [false, true] {
        let fake = Fake::new(PLAIN);
        add(&fake, &["Work", "Work/A", "Work/A/B", "Workshop"]);
        let (mailbox, mut holder, _) = ready(&fake).await;
        let tokens = ["Work", "A", "B", "Workshop"].map(|name| holder.token(name));
        let task = change(&tokens[0], Some("Play"), None, false);
        if lost {
            fake.trick("RENAME", Trick::DoAndCut);
            let sent = mailbox.change_folder(&work(task.clone(), false)).await;
            assert_eq!(sent.unwrap_err().kind(), ErrorKind::OutcomeUnknown);
        }
        let sent = mailbox.change_folder(&work(task, lost)).await.unwrap();
        assert_eq!(fake.count("RENAME"), 1);
        let FolderResult::Now(now) = holder.at(&mailbox, sent).await else {
            panic!("not renamed");
        };
        assert_eq!((now.name.as_str(), &now.server_id), ("Play", &tokens[0]));
        let after = ["Play", "A", "B", "Workshop"].map(|name| holder.token(name));
        assert_eq!(after, tokens);
        assert_eq!(holder.named("A").parent.as_ref(), Some(&tokens[0]));
    }
}

#[tokio::test(start_paused = true)]
async fn a_rename_that_never_arrived_is_still_to_be_done() {
    let fake = Fake::new(PLAIN);
    add(&fake, &["Work"]);
    let (mailbox, mut holder, _) = ready(&fake).await;
    let token = holder.token("Work");
    let task = change(&token, Some("Play"), None, false);
    let sent = mailbox.change_folder(&work(task, true)).await.unwrap();
    let FolderResult::Now(now) = holder.at(&mailbox, sent).await else {
        panic!("not there");
    };
    assert_eq!(now.name.as_str(), "Work");
    assert_eq!(fake.count("RENAME"), 0);
}

#[tokio::test(start_paused = true)]
async fn a_folder_goes_to_the_bin_under_a_free_name() {
    let fake = Fake::new(EVERYTHING);
    add(&fake, &["Work", "Trash/Work", "Trash/Work 2"]);
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    let bin = holder.token("Trash");
    let work_folder = holder
        .folders
        .iter()
        .find(|folder| folder.name.as_str() == "Work" && folder.parent.is_none())
        .unwrap()
        .server_id
        .clone();
    // Anywhere else a name that is taken is said to be.
    add(&fake, &["Other"]);
    holder.folders(&mailbox).await.unwrap();
    let taken = change(&work_folder, Some("Other"), None, false);
    let sent = mailbox.change_folder(&work(taken, false)).await.unwrap();
    assert!(matches!(
        sent,
        FolderSent::Result(FolderResult::Refused(FailureReason::NameTaken, _))
    ));
    let task = change(&work_folder, None, Some(&bin), true);
    let sent = mailbox.change_folder(&work(task, false)).await.unwrap();
    let FolderResult::Now(now) = holder.at(&mailbox, sent).await else {
        panic!("not moved");
    };
    assert_eq!((now.name.as_str(), now.parent), ("Work 3", Some(bin)));
    assert!(has(&fake, "Trash/Work 3") && !has(&fake, "Work"));
    // Out again, to the top.
    let task = FolderTask::Change {
        server_id: work_folder.clone(),
        name: Some(FolderName::new("Back")),
        parent: Some(NewParent::Top),
        to_deleted_items: false,
    };
    let sent = mailbox.change_folder(&work(task, false)).await.unwrap();
    let FolderResult::Now(now) = holder.at(&mailbox, sent).await else {
        panic!("not moved");
    };
    assert_eq!((now.name.as_str(), now.parent), ("Back", None));
    assert!(has(&fake, "Back") && !has(&fake, "Trash/Work 3"));
    // One that is gone.
    fake.state().folders.remove("Other");
    let other = holder.token("Other");
    let task = change(&other, None, Some(&inbox), false);
    let sent = mailbox.change_folder(&work(task, false)).await.unwrap();
    assert!(matches!(sent, FolderSent::Result(FolderResult::Gone)));
}

#[tokio::test(start_paused = true)]
async fn only_an_empty_folder_in_the_bin_is_deleted_for_good() {
    let fake = Fake::new(EVERYTHING);
    add(
        &fake,
        &["Work", "Trash/Full", "Trash/Tree", "Trash/Tree/Leaf"],
    );
    fake.folder("Trash/Full", |folder| folder.add(&mail(1)));
    let (mailbox, holder, _) = ready(&fake).await;
    let bin = holder.token("Trash");
    for (name, reason) in [
        ("Full", true),
        ("Tree", true),
        ("Work", false),
        ("Trash", false),
    ] {
        let task = delete(&holder.token(name), Some(&bin));
        let FolderSent::Result(result) = mailbox.change_folder(&task).await.unwrap() else {
            panic!("{name}");
        };
        match result {
            FolderResult::Refused(FailureReason::NotEmpty, None) => assert!(reason, "{name}"),
            FolderResult::MovedElsewhere(folder) => {
                assert!(!reason, "{name}");
                assert_eq!(folder.server_id, holder.token(name));
            }
            other => panic!("{name}: {other:?}"),
        }
    }
    // Nobody said where it lay.
    let leaf = holder.token("Leaf");
    let sent = mailbox.change_folder(&delete(&leaf, None)).await.unwrap();
    assert!(matches!(
        sent,
        FolderSent::Result(FolderResult::MovedElsewhere(_))
    ));
    fake.trick("DELETE", Trick::DoAndCut);
    let task = delete(&leaf, Some(&bin));
    let error = mailbox.change_folder(&task).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    let sent = mailbox.change_folder(&task).await.unwrap();
    assert!(matches!(sent, FolderSent::Result(FolderResult::Gone)));
    assert_eq!(fake.count("DELETE"), 1);
    assert!(has(&fake, "Trash/Tree") && has(&fake, "Work"));
}

#[tokio::test(start_paused = true)]
async fn the_list_of_categories_is_my_mails_own() {
    let fake = Fake::new(PLAIN);
    let (mailbox, _, _) = ready(&fake).await;
    let blue = CategoryColour::preset(7).unwrap();
    let of = |task| CategoryWork {
        name: CategoryName::new("Follow up").unwrap(),
        task,
    };
    let result = async |task| match mailbox.change_category(&of(task)).await.unwrap() {
        CategorySent::Result(result) => result,
        list @ CategorySent::List(..) => panic!("{list:?}"),
    };
    let CategoryResult::Now(made) = result(CategoryTask::Create(blue)).await else {
        panic!("not made");
    };
    assert_eq!((made.server_id.as_str(), made.colour), ("follow_up", blue));
    let id = made.server_id;
    assert!(matches!(
        result(CategoryTask::Recolour(id.clone(), CategoryColour::NONE)).await,
        CategoryResult::Now(_)
    ));
    assert_eq!(result(CategoryTask::Delete(id)).await, CategoryResult::Gone);
    let sender = |look_first| SenderWork {
        sender: Mailbox {
            name: my_mail_model::DisplayName::new("Bo"),
            address: my_mail_model::ClaimedAddress::new("bo@example.org"),
        },
        wanted: None,
        look_first,
    };
    assert_eq!(
        mailbox.change_sender(&sender(true)),
        SenderResult::Had(None)
    );
    assert!(matches!(
        mailbox.change_sender(&sender(false)),
        SenderResult::Refused(..)
    ));
}

/// A server that is busy or away, at whatever step, says nothing about the folder: nothing is reported, and the change waits. Only an
/// answer about this very step is a failed try.
#[tokio::test(start_paused = true)]
async fn an_outage_is_no_answer_about_a_folder() {
    let busy = |says: &str| Trick::Say(format!("{{tag}} NO {says}\r\n"));
    for (command, number) in [("CREATE", 0), ("RENAME", 1), ("DELETE", 2)] {
        for step in ["LIST", command] {
            for (trick, is_outage) in [
                (busy("[UNAVAILABLE] x"), true),
                (busy("[INUSE] x"), true),
                (busy("Server busy, try again later"), true),
                (Trick::Cut, true),
                (Trick::DoAndCut, true),
                (busy("[SERVERBUG] x"), step == "LIST"),
            ] {
                let fake = Fake::new(EVERYTHING);
                add(&fake, &["Trash/Leaf", "Work"]);
                let (mailbox, holder, _) = ready(&fake).await;
                let task = |unsure| match number {
                    0 => FolderWork {
                        unsure,
                        ..create(None, "New")
                    },
                    1 => work(
                        change(&holder.token("Work"), Some("Job"), None, false),
                        unsure,
                    ),
                    _ => FolderWork {
                        unsure,
                        ..delete(&holder.token("Leaf"), Some(&holder.token("Trash")))
                    },
                };
                let at = format!("{command} at {step}: {trick:?}");
                // The connection is tried twice where nothing was asked for yet.
                let times = if step == "LIST" { 3 } else { 1 };
                for _ in 0..times {
                    fake.trick(step, trick.clone());
                }
                let answer = mailbox.change_folder(&task(false)).await;
                if is_outage {
                    let error = answer.expect_err(&at);
                    assert!(!matches!(error.kind(), ErrorKind::Other), "{at}: {error}");
                } else {
                    let answer = answer.expect(&at);
                    let failing = matches!(answer, FolderSent::Result(FolderResult::Failing));
                    assert!(failing, "{at}: {answer:?}");
                }
                // The server is back, and the change goes through.
                fake.state().tricks.clear();
                let again = mailbox.change_folder(&task(true)).await.expect(&at);
                let failed = matches!(
                    again,
                    FolderSent::Result(FolderResult::Failing | FolderResult::Refused(..))
                );
                assert!(!failed, "{at}: {again:?}");
            }
        }
    }
}

/// Categories and senders need no server here: while it is away their changes are done, or refused, as always, and nobody is asked.
#[tokio::test(start_paused = true)]
async fn an_outage_is_nothing_to_categories_and_senders() {
    let fake = Fake::new(PLAIN);
    let (mailbox, _, _) = ready(&fake).await;
    let before = fake.state().commands.len();
    for _ in 0..10 {
        fake.trick("", Trick::Cut);
    }
    let made = CategoryWork {
        name: CategoryName::new("Follow up").unwrap(),
        task: CategoryTask::Create(CategoryColour::NONE),
    };
    assert!(matches!(
        mailbox.change_category(&made).await,
        Ok(CategorySent::Result(CategoryResult::Now(_)))
    ));
    let sender = SenderWork {
        sender: Mailbox {
            name: my_mail_model::DisplayName::new("Bo"),
            address: my_mail_model::ClaimedAddress::new("bo@example.org"),
        },
        wanted: None,
        look_first: true,
    };
    assert_eq!(mailbox.change_sender(&sender), SenderResult::Had(None));
    assert_eq!(fake.state().commands.len(), before);
}

/// `OK` to a deletion after which the folder is still in the list.
#[tokio::test(start_paused = true)]
async fn a_folder_is_gone_when_the_list_says_so() {
    let fake = Fake::with_mails(EVERYTHING, 1);
    add(&fake, &["Trash/Old"]);
    let (mailbox, holder, _) = ready(&fake).await;
    let (old, bin) = (holder.token("Old"), holder.token("Trash"));
    fake.trick("DELETE", Trick::Say("{tag} OK done\r\n".to_owned()));
    for expected in [FolderResult::Failing, FolderResult::Gone] {
        let sent = mailbox
            .change_folder(&delete(&old, Some(&bin)))
            .await
            .unwrap();
        let (FolderSent::Result(result) | FolderSent::At(result, _)) = sent else {
            panic!("{sent:?}");
        };
        assert_eq!(result, expected);
        assert_eq!(has(&fake, "Trash/Old"), expected == FolderResult::Failing);
    }
}
