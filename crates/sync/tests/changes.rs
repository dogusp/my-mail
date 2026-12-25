//! What the user changed, from the store's queue to a fake mailbox: every kind of change, what the
//! server refuses, what it does without saying so, and what others did meanwhile.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::fake::{Trouble, error};
use common::{Bench, PATIENCE};
use my_mail_auth as _;
use my_mail_graph::TokenProblem;
use my_mail_model::{
    CategoryColour, CategoryName, Classification, Day, FailureReason, FlagChange, FlagDates,
    MailAction, Timestamp,
};
use my_mail_sync::{Activity, Connectivity, Notice};
use serde_json::json;

const FIRST: &str = "f-inbox-0000";
const SECOND: &str = "f-inbox-0001";

fn name(name: &str) -> CategoryName {
    CategoryName::new(name).unwrap()
}

#[tokio::test]
async fn every_change_of_a_message_reaches_the_server() {
    let mut bench = Bench::ready().await;
    let dates = FlagDates {
        start: Day::new(2026, 12, 23).unwrap(),
        due: Day::new(2026, 12, 24).unwrap(),
    };
    let work = bench.folder("work").await;
    for action in [
        MailAction::Read(true),
        MailAction::Flag(FlagChange::Until(dates)),
        MailAction::Categories {
            add: vec![name("Trips")],
            remove: vec![],
        },
        MailAction::Focus(Classification::Other),
        MailAction::MoveTo(work),
    ] {
        bench.act(&[FIRST], action).await;
    }
    bench.sent().await;
    {
        let mailbox = bench.fake.mailbox();
        let message = &mailbox.messages[FIRST];
        assert!(message.read && message.flag == "flagged" && !message.focused);
        assert_eq!(message.categories, ["Trips"]);
        assert_eq!(message.folder, "work");
        assert!(message.days.is_some());
    }
    bench.refresh().await;
    bench.assert_same().await;
    let moved = bench.messages("work").await;
    let moved = moved.iter().find(|one| one.server_id.as_str() == FIRST);
    assert_eq!(moved.unwrap().flag_dates, Some(dates), "the same days");
    assert_eq!(bench.failures().await, []);
}

#[tokio::test]
async fn a_flag_without_its_days_is_cleared_first() {
    let mut bench = Bench::ready().await;
    let day = Day::new(2026, 12, 24).unwrap();
    let dates = FlagDates {
        start: day,
        due: day,
    };
    bench
        .act(&[FIRST], MailAction::Flag(FlagChange::Until(dates)))
        .await;
    bench.sent().await;
    assert!(bench.fake.mailbox().messages[FIRST].days.is_some());
    bench
        .act(&[FIRST], MailAction::Flag(FlagChange::Clear))
        .await;
    bench.sent().await;
    bench
        .act(&[FIRST], MailAction::Flag(FlagChange::Until(dates)))
        .await;
    bench.sent().await;
    bench.store.undo(None).await.unwrap().unwrap();
    bench.engine().changed();
    bench.sent().await;
    let mailbox = bench.fake.mailbox();
    let message = &mailbox.messages[FIRST];
    assert!(message.flag == "notFlagged" && message.days.is_none());
}

#[tokio::test]
async fn undo_before_and_after_sending() {
    let mut bench = Bench::ready().await;
    bench.network.send(Connectivity::Offline).unwrap();
    bench
        .status(|activity| matches!(activity, Activity::Offline { .. }))
        .await;
    bench.act(&[FIRST, SECOND], MailAction::Delete).await;
    assert_eq!(bench.ids("f-deleted").await.len(), 2);
    bench.store.undo(None).await.unwrap().unwrap();
    bench.engine().changed();
    bench.network.send(Connectivity::Online).unwrap();
    bench.refresh().await;
    assert_eq!(
        bench.fake.mailbox().writes,
        [""; 0],
        "nothing was left to send"
    );
    bench.act(&[FIRST, SECOND], MailAction::Delete).await;
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().messages[FIRST].folder, "f-deleted");
    bench.store.undo(None).await.unwrap().unwrap();
    bench.engine().changed();
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().messages[FIRST].folder, "f-inbox");
    bench.refresh().await;
    bench.assert_same().await;
}

#[tokio::test]
async fn what_was_done_offline_is_sent_by_the_next_run() {
    let mut bench = Bench::ready().await;
    bench.stop().await;
    let chosen = bench.chosen(&[FIRST]).await;
    bench.store.act(chosen, MailAction::Archive).await.unwrap();
    bench.start();
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().messages[FIRST].folder, "f-archive");
}

#[tokio::test]
async fn a_refusal_brings_only_that_message_back_and_says_why() {
    let mut bench = Bench::ready().await;
    bench.fake.mailbox().write_fails(
        &format!("messages/{FIRST}/move"),
        1,
        Trouble::Refused(403, "ErrorAccessDenied"),
    );
    bench.act(&[FIRST, SECOND], MailAction::Delete).await;
    bench.sent().await;
    let failures = bench.failures().await;
    assert_eq!(failures.len(), 1);
    assert_eq!(
        (failures[0].reason, failures[0].failed, failures[0].messages),
        (FailureReason::NotAllowed, 1, 2)
    );
    assert!(bench.ids("f-inbox").await.contains(&FIRST.to_owned()));
    assert_eq!(bench.ids("f-deleted").await, [SECOND]);
    bench.store.try_again(failures[0].step).await.unwrap();
    bench.engine().changed();
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().messages[FIRST].folder, "f-deleted");
}

#[tokio::test]
async fn one_refused_change_does_not_hold_the_next_of_the_same_message() {
    let mut bench = Bench::ready().await;
    bench.stop().await;
    for action in [MailAction::Read(true), MailAction::Archive] {
        let chosen = bench.chosen(&[FIRST]).await;
        bench.store.act(chosen, action).await.unwrap();
    }
    bench.fake.mailbox().write_fails(
        &format!("PATCH /me/messages/{FIRST}"),
        1,
        Trouble::Refused(400, "ErrorInvalidProperty"),
    );
    bench.start();
    bench.sent().await;
    let mailbox = bench.fake.mailbox();
    let message = &mailbox.messages[FIRST];
    assert_eq!(
        (message.read, message.folder.as_str()),
        (false, "f-archive")
    );
}

#[tokio::test]
async fn a_message_that_went_meanwhile_goes_here_too() {
    let mut bench = Bench::ready().await;
    bench.fake.mailbox().delete(FIRST);
    bench.act(&[FIRST, SECOND], MailAction::Read(true)).await;
    bench.sent().await;
    assert!(!bench.ids("f-inbox").await.contains(&FIRST.to_owned()));
    assert!(bench.fake.mailbox().messages[SECOND].read);
    assert_eq!(bench.failures().await, [], "there is nothing to try again");
}

#[tokio::test]
async fn a_move_into_a_folder_that_went_is_refused() {
    let mut bench = Bench::ready().await;
    let work = bench.folder("work").await;
    bench.fake.mailbox().remove_folder("work");
    bench.act(&[FIRST], MailAction::MoveTo(work)).await;
    bench
        .until(|notice| matches!(notice, Notice::Folders(changes) if !changes.removed.is_empty()))
        .await;
    bench.sent().await;
    bench.refresh().await;
    let failures = bench.failures().await;
    assert_eq!(failures[0].reason, FailureReason::FolderGone);
    bench.assert_same().await;
}

#[tokio::test]
async fn what_the_server_did_without_saying_so_is_asked_and_not_repeated_wrongly() {
    let mut bench = Bench::ready().await;
    // The batch is done, and its answer lost, for as often as the client asks.
    bench
        .fake
        .mailbox()
        .fail("$batch", 2, error(504, "ErrorTimeout"));
    bench.act(&[FIRST], MailAction::Archive).await;
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().messages[FIRST].folder, "f-archive");
    assert!(bench.fake.mailbox().asked(&format!("/me/messages/{FIRST}")) > 0);
    bench.refresh().await;
    bench.assert_same().await;
}

#[tokio::test]
async fn a_sign_in_that_ran_out_is_no_failure() {
    let mut bench = Bench::ready().await;
    *bench.tokens.problem.lock().unwrap() = Some(TokenProblem::SignInAgain);
    bench.act(&[FIRST], MailAction::Read(true)).await;
    bench
        .status(|activity| *activity == Activity::NeedsSignIn)
        .await;
    assert_eq!(bench.failures().await, []);
    assert_eq!(bench.store.waiting_steps().await.unwrap(), 1);
    // After the new sign-in there is a new engine.
    *bench.tokens.problem.lock().unwrap() = None;
    bench.stop().await;
    bench.start();
    bench.sent().await;
    assert!(bench.fake.mailbox().messages[FIRST].read);
}

#[tokio::test]
async fn deleting_for_good_deletes_what_is_still_there_and_nothing_else() {
    let mut bench = Bench::ready().await;
    bench.act(&[FIRST, SECOND], MailAction::Delete).await;
    bench.sent().await;
    let acted = bench.act(&[FIRST, SECOND], MailAction::Delete).await;
    let question = acted.ask.expect("asks before it deletes for good");
    assert_eq!(question.messages(), 2);
    assert_eq!(bench.fake.mailbox().destroyed, [""; 0]);
    // While the question is open the other one is rescued on the telephone.
    bench.fake.mailbox().move_message(SECOND, "work");
    bench.store.delete_forever(question).await.unwrap();
    bench.engine().changed();
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().destroyed, [FIRST]);
    let failures = bench.failures().await;
    assert_eq!(failures[0].reason, FailureReason::MovedElsewhere);
    bench.refresh().await;
    bench.assert_same().await;
    assert!(bench.ids("work").await.contains(&SECOND.to_owned()));
}

#[tokio::test]
async fn a_message_nobody_can_find_is_not_deleted() {
    let mut bench = Bench::ready().await;
    bench.act(&[FIRST], MailAction::Delete).await;
    bench.sent().await;
    let question = bench.act(&[FIRST], MailAction::Delete).await.ask.unwrap();
    bench.fake.mailbox().fail(
        &format!("/me/messages/{FIRST}"),
        2,
        error(500, "ErrorInternalServerError"),
    );
    bench.store.delete_forever(question).await.unwrap();
    bench.engine().changed();
    while bench
        .store
        .next_retry(bench.account, Timestamp::now())
        .await
        .unwrap()
        .is_none()
    {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert_eq!(bench.fake.mailbox().destroyed, [""; 0]);
    assert_eq!(bench.store.waiting_steps().await.unwrap(), 1);
}

#[tokio::test]
async fn a_new_folder_can_be_used_before_the_server_has_it() {
    let mut bench = Bench::ready().await;
    bench.stop().await;
    let chosen = bench.chosen(&[FIRST]).await;
    let (folder, _) = bench
        .store
        .create_folder(bench.account, None, "Trips".to_owned(), Some(chosen))
        .await
        .unwrap()
        .unwrap();
    // The first answer is lost: the folder is there all the same, and becomes this one.
    bench
        .fake
        .mailbox()
        .write_fails("POST /me/mailFolders", 1, Trouble::DoneButFailed);
    bench.start();
    bench.sent().await;
    bench.refresh().await;
    bench.assert_same().await;
    let stored = bench.store.folder(folder).await.unwrap().unwrap();
    assert_eq!(stored.server_id.as_str(), "made1");
    assert_eq!(bench.fake.mailbox().messages[FIRST].folder, "made1");
    assert_eq!(bench.failures().await, []);
}

#[tokio::test]
async fn folders_are_renamed_moved_deleted_and_brought_back() {
    let mut bench = Bench::ready().await;
    let (work, archive) = (bench.folder("work").await, bench.folder("f-archive").await);
    bench
        .store
        .rename_folder(work, "Office".to_owned())
        .await
        .unwrap()
        .unwrap();
    bench
        .store
        .move_folder(work, Some(archive))
        .await
        .unwrap()
        .unwrap();
    bench.engine().changed();
    bench.sent().await;
    {
        let mailbox = bench.fake.mailbox();
        let folder = &mailbox.folders["work"];
        assert_eq!(
            (folder.name.as_str(), folder.parent.as_str()),
            ("Office", "f-archive")
        );
    }
    // Deleted Items has an "Office" already.
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.add_folder("older", "f-deleted");
        mailbox.change_folder("older", |folder| folder.name = "Office".to_owned());
    }
    bench.store.delete_folder(work).await.unwrap().unwrap();
    bench.engine().changed();
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().folders["work"].parent, "f-deleted");
    bench.refresh().await;
    bench.assert_same().await;
    bench.store.undo(None).await.unwrap().unwrap();
    bench.engine().changed();
    bench.sent().await;
    {
        let mailbox = bench.fake.mailbox();
        let folder = &mailbox.folders["work"];
        assert_eq!(
            (folder.name.as_str(), folder.parent.as_str()),
            ("Office", "f-archive")
        );
    }
    bench.refresh().await;
    bench.assert_same().await;
    assert_eq!(bench.failures().await, []);
}

#[tokio::test]
async fn a_folder_with_new_mail_in_it_is_not_deleted_for_good() {
    let mut bench = Bench::ready().await;
    let work = bench.folder("work").await;
    bench.store.delete_folder(work).await.unwrap().unwrap();
    bench.engine().changed();
    bench.sent().await;
    let question = bench
        .store
        .delete_folder(work)
        .await
        .unwrap()
        .unwrap()
        .ask
        .unwrap();
    bench.fake.mailbox().add_message("late", "work", 50);
    bench.store.delete_forever(question).await.unwrap();
    bench.engine().changed();
    bench.sent().await;
    assert!(bench.fake.mailbox().messages.contains_key("late"));
    assert_eq!(bench.fake.mailbox().destroyed, ["work-0000"]);
    assert_eq!(bench.failures().await[0].reason, FailureReason::NotEmpty);
    bench.refresh().await;
    bench.assert_same().await;
}

/// Another device takes a folder out of one and deletes that one, and the user renames the deleted one here before anybody heard of it: the
/// answer is that it is gone. The folder that was in it is the same as before.
#[tokio::test]
async fn a_folder_that_was_saved_from_a_deleted_one_stays_the_same() {
    let mut bench = Bench::ready().await;
    bench.fake.mailbox().add_folder("inner", "work");
    bench.refresh().await;
    let (work, inner) = (bench.folder("work").await, bench.folder("inner").await);
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.change_folder("inner", |folder| "root".clone_into(&mut folder.parent));
        mailbox.remove_folder("work");
    }
    let name = "Work again".to_owned();
    bench
        .store
        .rename_folder(work, name)
        .await
        .unwrap()
        .unwrap();
    bench.engine().changed();
    bench.sent().await;
    let folders = bench.folders().await;
    assert_eq!(folders.get("inner").map(|folder| folder.id), Some(inner));
    assert!(!folders.contains_key("work"));
    bench.refresh().await;
    bench.assert_same().await;
}

/// The server names only the folder that was deleted, not the one in it. The list is read once more at once, and until then nothing is asked of
/// a folder that is gone.
#[tokio::test]
async fn a_folder_that_went_with_the_one_it_was_in_is_gone_at_once() {
    let mut bench = Bench::ready().await;
    bench.fake.mailbox().add_folder("inner", "work");
    bench.refresh().await;
    bench.folder("inner").await;
    let asked = {
        let mut mailbox = bench.fake.mailbox();
        mailbox.remove_folder("work");
        mailbox.requests.len()
    };
    bench.refresh().await;
    let folders = bench.folders().await;
    assert!(!folders.contains_key("work") && !folders.contains_key("inner"));
    let asked: Vec<String> = bench.fake.mailbox().requests[asked..]
        .iter()
        .map(|(_, asked)| asked.clone())
        .collect();
    let of = |part: &str| asked.iter().filter(|one| one.contains(part)).count();
    assert_eq!(of("/mailFolders/delta"), 2, "{asked:?}");
    assert_eq!((of("/work/"), of("/inner/")), (0, 0), "{asked:?}");
}

#[tokio::test]
async fn the_list_of_categories_is_kept_and_changed() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().fill("f-inbox", 1);
    bench.fake.mailbox().categories = vec![
        ("c1".to_owned(), "Blue".to_owned(), "preset7".to_owned()),
        ("c2".to_owned(), "Plain".to_owned(), "none".to_owned()),
    ];
    bench.start();
    bench.until(|notice| *notice == Notice::Categories).await;
    let account = bench.account;
    let red = CategoryColour::preset(0).unwrap();
    let list = bench.store.categories(account).await.unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].colour, CategoryColour::preset(7).unwrap());
    let create = |wanted: &str| {
        bench
            .store
            .create_category(account, wanted.to_owned(), red, None)
    };
    create("Trips").await.unwrap().unwrap();
    // Made on another device since: ours becomes that one.
    bench.fake.mailbox().categories.push((
        "c9".to_owned(),
        "Family".to_owned(),
        "preset3".to_owned(),
    ));
    create("Family").await.unwrap().unwrap();
    bench
        .store
        .change_category(account, name("Blue"), Some(red))
        .await
        .unwrap()
        .unwrap();
    bench
        .store
        .change_category(account, name("Plain"), None)
        .await
        .unwrap()
        .unwrap();
    bench.engine().changed();
    bench.sent().await;
    let mut there: Vec<(String, String)> = bench
        .fake
        .mailbox()
        .categories
        .iter()
        .map(|(_, name, colour)| (name.clone(), colour.clone()))
        .collect();
    there.sort();
    let expected = ["Blue", "Family", "Trips"].map(|name| (name.to_owned(), "preset0".to_owned()));
    assert_eq!(there, expected);
    assert_eq!(bench.failures().await, []);
}

#[tokio::test]
async fn a_senders_mail_goes_where_it_was_told_and_undo_restores_the_old_rule() {
    for before in [None, Some("focused")] {
        let mut bench = Bench::ready().await;
        let rule = |bench: &Bench| {
            let mailbox = bench.fake.mailbox();
            mailbox.overrides.get("someone@example.com").cloned()
        };
        if let Some(before) = before {
            bench
                .fake
                .mailbox()
                .overrides
                .insert("someone@example.com".to_owned(), before.to_owned());
        }
        let done = bench
            .act(&[FIRST], MailAction::Focus(Classification::Other))
            .await
            .done
            .unwrap();
        assert_eq!(bench.store.always_for_sender(done.step).await.unwrap(), 1);
        bench.engine().changed();
        bench.sent().await;
        assert_eq!(rule(&bench).as_deref(), Some("other"));
        bench.store.undo(Some(done.step)).await.unwrap().unwrap();
        bench.engine().changed();
        bench.sent().await;
        assert_eq!(rule(&bench).as_deref(), before);
        assert!(bench.fake.mailbox().messages[FIRST].focused);
    }
}

#[tokio::test]
async fn a_snoozed_message_waits_in_a_folder_of_the_mailbox_and_comes_back() {
    let mut bench = Bench::ready().await;
    let until = Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 3_600_000);
    bench.act(&[FIRST], MailAction::Snooze(until)).await;
    bench.sent().await;
    let snoozed = bench.fake.mailbox().messages[FIRST].folder.clone();
    assert_eq!(bench.fake.mailbox().folders[&snoozed].name, "Snoozed");
    bench.refresh().await;
    bench.assert_same().await;
    assert_eq!(bench.store.next_wake().await.unwrap(), Some(until));
    bench.store.wake(until).await.unwrap();
    bench.engine().changed();
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().messages[FIRST].folder, "f-inbox");
}

#[tokio::test]
async fn hundreds_go_out_in_batches() {
    let mut bench = Bench::new().await;
    bench.fake.mailbox().page = 500;
    bench.fake.mailbox().fill("f-inbox", 450);
    bench.start();
    bench.up_to_date().await;
    let folder = bench.folder("f-inbox").await;
    bench
        .store
        .empty_folder(folder)
        .await
        .unwrap()
        .done
        .unwrap();
    bench.engine().changed();
    bench.sent().await;
    let mailbox = bench.fake.mailbox();
    assert!(
        mailbox
            .messages
            .values()
            .all(|message| message.folder == "f-deleted")
    );
    assert_eq!(mailbox.wrote("/move"), 450);
    assert!(mailbox.asked("$batch") <= 25, "{}", mailbox.asked("$batch"));
}

#[tokio::test]
async fn a_page_that_comes_while_a_change_waits_does_not_take_it_back() {
    let mut bench = Bench::ready().await;
    bench
        .fake
        .mailbox()
        .fail("$batch", 6, error(503, "ErrorServerBusy"));
    bench.act(&[FIRST], MailAction::Read(true)).await;
    bench.fake.mailbox().rename(FIRST, "Changed on the server");
    bench.engine().refresh();
    // Pages are answered and the change is not, so it waits by itself for a while.
    bench.sent_in_the_end().await;
    let first = bench.messages("f-inbox").await;
    let first = first
        .iter()
        .find(|one| one.server_id.as_str() == FIRST)
        .unwrap();
    assert!(first.read);
    tokio::time::sleep(Duration::from_millis(1)).await;
    bench.refresh().await;
    bench.assert_same().await;
    assert!(bench.fake.mailbox().messages[FIRST].read);
    assert_ne!(
        json!(null),
        json!(bench.fake.mailbox().messages[FIRST].subject)
    );
}

#[tokio::test]
async fn what_changed_before_our_own_move_is_heard_of_in_the_new_folder() {
    let mut bench = Bench::ready().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.partial = true;
        mailbox.bare_arrivals = true;
        // The Inbox can't be read for a while: nobody here hears of the flag, and Work is read past it.
        mailbox.fail("f-inbox/messages", 100_000, error(500, "generalException"));
        mailbox.flag(FIRST, true);
        mailbox.add_message("later", "work", 9);
    }
    bench.engine().refresh();
    // The others are read meanwhile, whichever comes first.
    bench
        .status(|activity| matches!(activity, Activity::Problem { .. }))
        .await;
    let began = std::time::Instant::now();
    while !bench.ids("work").await.contains(&"later".to_owned()) {
        assert!(began.elapsed() < PATIENCE, "Work is not read");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let work = bench.folder("work").await;
    bench.act(&[FIRST], MailAction::MoveTo(work)).await;
    bench.sent().await;
    bench.fake.mailbox().heal();
    // It finds out by itself.
    bench.up_to_date().await;
    bench.refresh().await;
    bench.assert_same().await;
}

/// Microsoft is busy or away for much longer than a change that fails is tried: the user's change waits, and goes through in the end.
#[tokio::test]
async fn a_long_outage_ends_no_change() {
    for trouble in [
        Trouble::Refused(429, "TooManyRequests"),
        Trouble::Refused(503, "ErrorServerBusy"),
        Trouble::Refused(504, "UnknownError"),
        Trouble::Refused(500, "ErrorMailboxStoreUnavailable"),
    ] {
        outlives(trouble).await;
    }
}

/// Two that Microsoft always answers so, before all others: the others go past them.
#[tokio::test]
async fn messages_that_always_fail_hold_up_no_other() {
    for (status, code) in [
        (500, "ErrorInternalServerError"),
        (503, "ErrorServerBusy"),
        (504, "UnknownError"),
    ] {
        let bench = Bench::ready().await;
        let all = bench.ids("f-inbox").await;
        for stuck in [FIRST, SECOND] {
            let part = format!("messages/{stuck}");
            let trouble = Trouble::Refused(status, code);
            bench.fake.mailbox().write_fails(&part, 100_000, trouble);
        }
        let ids: Vec<&str> = all.iter().map(String::as_str).collect();
        bench.act(&ids, MailAction::Read(true)).await;
        let began = std::time::Instant::now();
        let is_done = |bench: &Bench| {
            let mailbox = bench.fake.mailbox();
            all.iter()
                .filter(|id| ![FIRST, SECOND].contains(&id.as_str()))
                .all(|id| mailbox.messages[id].read)
        };
        while !is_done(&bench) {
            assert!(began.elapsed() < PATIENCE, "{status}: the others wait");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(!bench.fake.mailbox().messages[FIRST].read);
        // What the user does next goes past them too, whatever it is.
        let mut others = all
            .iter()
            .filter(|id| ![FIRST, SECOND].contains(&id.as_str()));
        let last = others.next().unwrap();
        bench.act(&[last], MailAction::Delete).await;
        while bench.fake.mailbox().messages[last].folder != "f-deleted" {
            assert!(
                began.elapsed() < PATIENCE * 2,
                "{status}: the next one waits"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

/// The same for a folder, a category and a sender's rule.
#[tokio::test]
async fn a_long_outage_ends_no_change_of_the_lists() {
    let mut bench = Bench::ready().await;
    let done = bench
        .act(&[FIRST], MailAction::Focus(Classification::Other))
        .await
        .done
        .unwrap();
    bench.sent().await;
    let parts = ["mailFolders", "masterCategories", "inferenceClassification"];
    for part in parts {
        let mut mailbox = bench.fake.mailbox();
        mailbox.write_fails(part, 30, Trouble::Refused(503, "ErrorServerBusy"));
        mailbox.write_fails(part, 30, Trouble::Refused(429, "TooManyRequests"));
    }
    let account = bench.account;
    let red = CategoryColour::preset(0).unwrap();
    bench
        .store
        .create_category(account, "Trips".to_owned(), red, None)
        .await
        .unwrap()
        .unwrap();
    let work = bench.folder("work").await;
    let new = "Work again".to_owned();
    bench.store.rename_folder(work, new).await.unwrap().unwrap();
    bench.store.always_for_sender(done.step).await.unwrap();
    bench.engine().changed();
    // Only these fail and the pages come, so each waits by itself for longer and longer.
    bench.sent_in_the_end().await;
    {
        let mailbox = bench.fake.mailbox();
        for part in parts {
            assert!(mailbox.wrote(part) > 60, "{part}");
        }
        assert_eq!(mailbox.folders["work"].name, "Work again");
        assert_eq!(mailbox.categories.len(), 1);
        assert_eq!(mailbox.overrides["someone@example.com"], "other");
    }
    assert_eq!(bench.failures().await, []);
}

async fn outlives(trouble: Trouble) {
    let mut bench = Bench::ready().await;
    // Nobody is answered: what strikes one of them only is that one's own trouble. Each time they are sent twice.
    let part = "PATCH /me/messages/";
    bench.fake.mailbox().write_fails(part, 120, trouble);
    bench.act(&[FIRST, SECOND], MailAction::Read(true)).await;
    // The pages come meanwhile, so they wait by themselves for longer and longer.
    bench.sent_in_the_end().await;
    {
        let mailbox = bench.fake.mailbox();
        assert!(mailbox.wrote(part) > 120);
        assert!(mailbox.messages[FIRST].read && mailbox.messages[SECOND].read);
    }
    assert_eq!(bench.failures().await, []);
    bench.refresh().await;
    bench.assert_same().await;
}

/// A folder, a category and a sender's rule that Microsoft always fails at: what else the user did goes past them.
#[tokio::test]
async fn a_list_entry_that_always_fails_holds_up_nothing_else() {
    for (status, code) in [(500, "ErrorInternalServerError")] {
        for part in ["mailFolders", "masterCategories", "inferenceClassification"] {
            let mut bench = Bench::ready().await;
            let trouble = Trouble::Refused(status, code);
            let done = bench
                .act(&[SECOND], MailAction::Focus(Classification::Other))
                .await;
            bench.sent().await;
            bench.fake.mailbox().write_fails(part, 100_000, trouble);
            let red = CategoryColour::preset(0).unwrap();
            match part {
                "mailFolders" => {
                    let work = bench.folder("work").await;
                    let new = "Work again".to_owned();
                    bench.store.rename_folder(work, new).await.unwrap().unwrap();
                }
                "masterCategories" => {
                    let new = "Trips".to_owned();
                    let made = bench.store.create_category(bench.account, new, red, None);
                    made.await.unwrap().unwrap();
                }
                _ => {
                    let step = done.done.unwrap().step;
                    bench.store.always_for_sender(step).await.unwrap();
                }
            }
            bench.engine().changed();
            tokio::time::sleep(Duration::from_millis(300)).await;
            bench.act(&[FIRST], MailAction::Read(true)).await;
            let began = std::time::Instant::now();
            while !bench.fake.mailbox().messages[FIRST].read {
                assert!(began.elapsed() < PATIENCE, "{status}, {part}: it waits");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
}

/// A mailbox whose top is a folder of its own: what is made there or goes there.
#[tokio::test]
async fn the_top_is_the_folder_the_mailbox_has_for_it() {
    let mut bench = Bench::ready().await;
    // There is no Archive.
    bench.fake.mailbox().remove_folder("f-archive");
    bench.refresh().await;
    bench.act(&[FIRST], MailAction::Archive).await;
    let (plans, made) = bench
        .store
        .create_folder(bench.account, None, "Plans".to_owned(), None)
        .await
        .unwrap()
        .unwrap();
    let work = bench.folder("work").await;
    let (inner, _) = bench
        .store
        .create_folder(bench.account, Some(work), "Inner".to_owned(), None)
        .await
        .unwrap()
        .unwrap();
    bench.engine().changed();
    bench.sent().await;
    bench.store.move_folder(inner, None).await.unwrap().unwrap();
    bench.engine().changed();
    bench.sent().await;
    bench.refresh().await;
    bench.assert_same().await;
    let parent = |bench: &Bench, name: &str| {
        let mailbox = bench.fake.mailbox();
        let mut found = mailbox.folders.values().filter(|one| one.name == name);
        let parent = found.next().map(|one| one.parent.clone());
        assert!(found.next().is_none(), "two of {name}");
        parent
    };
    for name in ["Archive", "Plans", "Inner"] {
        assert_eq!(parent(&bench, name).as_deref(), Some("root"), "{name}");
    }
    let stored = bench.store.folder(plans).await.unwrap().unwrap();
    assert!(!stored.server_id.is_provisional());
    // Into a folder and back to the top, and the new one away.
    let store = bench.store.clone();
    store.move_folder(inner, Some(work)).await.unwrap().unwrap();
    bench.engine().changed();
    bench.sent().await;
    assert_eq!(parent(&bench, "Inner").as_deref(), Some("work"));
    store.undo(None).await.unwrap().unwrap();
    store
        .undo(made.done.map(|done| done.step))
        .await
        .unwrap()
        .unwrap();
    bench.engine().changed();
    bench.sent().await;
    assert_eq!(parent(&bench, "Inner").as_deref(), Some("root"));
    assert_ne!(parent(&bench, "Plans").as_deref(), Some("root"));
    assert_eq!(bench.failures().await, []);
}
