//! Deleting for good, against a mailbox another device changes at the same time: only what the user
//! confirmed goes, and only while it is where they saw it.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::fake::{Addresses, Look, State, Trouble, error};
use common::{Bench, PATIENCE};
use my_mail_auth as _;
use my_mail_graph::{GraphClient, RetryPolicy};
use my_mail_model::{FailureReason, MailAction, Timestamp};
use my_mail_store::{Deletion, can_try_again};
use my_mail_sync::{Engine, Parts};
use serde_json as _;

const A: &str = "f-inbox-0000";
const B: &str = "f-inbox-0001";
const C: &str = "f-inbox-0002";

impl Bench {
    /// The question about deleting messages that are in Deleted Items for good.
    async fn trash(&mut self, servers: &[&str]) -> Deletion {
        self.act(servers, MailAction::Delete).await;
        self.sent().await;
        let acted = self.act(servers, MailAction::Delete).await;
        acted.ask.unwrap()
    }

    /// The question about deleting the folder "work" for good, once it is in Deleted Items.
    async fn trash_work(&mut self) -> Deletion {
        self.delete_work().await;
        self.sent().await;
        self.delete_work().await.unwrap()
    }

    async fn delete_work(&self) -> Option<Deletion> {
        let work = self.folder("work").await;
        let acted = self.store.delete_folder(work).await.unwrap().unwrap();
        self.changed();
        acted.ask
    }

    async fn confirm(&self, question: Deletion) {
        self.store.delete_forever(question).await.unwrap();
        self.changed();
    }

    fn destroyed(&self) -> Vec<String> {
        self.fake.mailbox().destroyed.clone()
    }

    /// Everything is sent, and here it is as there.
    async fn settled(&mut self) {
        self.sent().await;
        self.refresh().await;
        self.assert_same().await;
    }
}

#[tokio::test]
async fn a_folder_taken_out_of_deleted_items_elsewhere_stays_with_its_mail() {
    for confirmed_while_stopped in [true, false] {
        let mut bench = Bench::ready().await;
        bench.fake.mailbox().add_folder("inside", "work");
        bench.fake.mailbox().fill("inside", 1);
        bench.refresh().await;
        let question = bench.trash_work().await;
        assert_eq!(question.messages(), 2);
        let take_out = |bench: &Bench| {
            bench
                .fake
                .mailbox()
                .change_folder("work", |folder| "root".clone_into(&mut folder.parent));
        };
        if confirmed_while_stopped {
            bench.stop().await;
            bench.confirm(question).await;
            take_out(&bench);
            bench.start();
        } else {
            take_out(&bench);
            bench.confirm(question).await;
        }
        bench.sent().await;
        assert_eq!(bench.destroyed(), [""; 0]);
        {
            let mailbox = bench.fake.mailbox();
            assert_eq!(mailbox.folders["work"].parent, "root");
            assert_eq!(mailbox.folders["inside"].parent, "work");
            assert_eq!(mailbox.messages["work-0000"].folder, "work");
        }
        assert_eq!(
            bench.failures().await[0].reason,
            FailureReason::MovedElsewhere
        );
        bench.settled().await;
        assert_eq!(bench.ids("work").await, ["work-0000"]);
        assert_eq!(bench.ids("inside").await, ["inside-0000"]);
    }
}

#[tokio::test]
async fn a_folder_deep_in_deleted_items_goes_with_everything_in_it() {
    let mut bench = Bench::ready().await;
    bench.fake.mailbox().add_folder("inside", "work");
    bench.fake.mailbox().fill("inside", 2);
    bench.refresh().await;
    let question = bench.trash_work().await;
    bench.confirm(question).await;
    bench.settled().await;
    let mut destroyed = bench.destroyed();
    destroyed.sort();
    assert_eq!(destroyed, ["inside-0000", "inside-0001", "work-0000"]);
    assert!(!bench.folders().await.contains_key("work"));
    assert_eq!(bench.failures().await, []);
}

#[tokio::test]
async fn a_message_whose_folder_does_not_answer_waits() {
    let mut bench = Bench::ready().await;
    bench.trash_work().await;
    let acted = bench.act(&["work-0000"], MailAction::Delete).await;
    bench.fake.mailbox().fail(
        "/mailFolders/work?",
        2,
        error(500, "ErrorInternalServerError"),
    );
    bench.confirm(acted.ask.unwrap()).await;
    bench.put_off().await;
}

#[tokio::test]
async fn trying_again_leaves_what_was_rescued_elsewhere() {
    let mut bench = Bench::ready().await;
    let question = bench.trash(&[A, B, C]).await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.move_message(B, "work");
        mailbox.write_fails(
            "permanentDelete",
            2,
            Trouble::Refused(403, "ErrorAccessDenied"),
        );
    }
    bench.confirm(question).await;
    bench.sent().await;
    let failure = bench.failures().await.remove(0);
    assert_eq!(
        (failure.failed, failure.reason),
        (3, FailureReason::NotAllowed)
    );
    assert!(can_try_again(failure.reason));
    bench.refresh().await;
    bench.store.try_again(failure.step).await.unwrap();
    bench.changed();
    bench.settled().await;
    assert_eq!(bench.destroyed(), [A, C]);
    assert_eq!(bench.fake.mailbox().messages[B].folder, "work");
    let told = bench.failures().await.remove(0);
    assert_eq!(
        (told.failed, told.reason),
        (1, FailureReason::MovedElsewhere)
    );
}

#[tokio::test]
async fn trying_again_leaves_what_the_user_took_back() {
    let mut bench = Bench::ready().await;
    let question = bench.trash(&[A]).await;
    bench.fake.mailbox().write_fails(
        "permanentDelete",
        1,
        Trouble::Refused(403, "ErrorAccessDenied"),
    );
    bench.confirm(question).await;
    bench.sent().await;
    let failure = bench.failures().await.remove(0);
    let inbox = bench.folder("f-inbox").await;
    bench.act(&[A], MailAction::MoveTo(inbox)).await;
    bench.sent().await;
    bench.store.try_again(failure.step).await.unwrap();
    bench.changed();
    bench.settled().await;
    assert_eq!(bench.destroyed(), [""; 0]);
    assert_eq!(bench.fake.mailbox().messages[A].folder, "f-inbox");
    assert_eq!(
        bench.failures().await[0].reason,
        FailureReason::MovedElsewhere
    );
}

#[tokio::test]
async fn undoing_a_new_folder_leaves_one_that_was_there_already() {
    let mut bench = Bench::ready().await;
    bench.stop().await;
    {
        let mut mailbox = bench.fake.mailbox();
        mailbox.add_folder("phone", "root");
        mailbox.change_folder("phone", |folder| "Trips".clone_into(&mut folder.name));
        mailbox.fill("phone", 3);
    }
    let chosen = bench.chosen(&[A]).await;
    bench
        .store
        .create_folder(bench.account, None, "Trips".to_owned(), Some(chosen))
        .await
        .unwrap()
        .unwrap();
    bench.start();
    bench.sent().await;
    assert_eq!(bench.fake.mailbox().messages[A].folder, "phone");
    bench.store.undo(None).await.unwrap().unwrap();
    bench.changed();
    bench.settled().await;
    let mailbox = bench.fake.mailbox();
    assert_eq!(mailbox.folders["phone"].parent, "root");
    assert_eq!(mailbox.messages[A].folder, "f-inbox");
}

#[tokio::test]
async fn undoing_a_new_folder_takes_away_the_one_that_was_made_for_it() {
    let mut bench = Bench::ready().await;
    let chosen = bench.chosen(&[A]).await;
    bench
        .store
        .create_folder(bench.account, None, "Trips".to_owned(), Some(chosen))
        .await
        .unwrap()
        .unwrap();
    bench.changed();
    bench.sent().await;
    bench.store.undo(None).await.unwrap().unwrap();
    bench.changed();
    bench.settled().await;
    let mailbox = bench.fake.mailbox();
    assert_eq!(mailbox.folders["made1"].parent, "f-deleted");
    assert_eq!(mailbox.messages[A].folder, "f-inbox");
}

#[tokio::test]
async fn a_folder_goes_after_what_the_user_took_out_of_it() {
    let mut bench = Bench::ready().await;
    bench.trash_work().await;
    bench.stop().await;
    let chosen = bench.chosen(&["work-0000"]).await;
    let inbox = bench.folder("f-inbox").await;
    bench
        .store
        .act(chosen, MailAction::MoveTo(inbox))
        .await
        .unwrap();
    let question = bench.delete_work().await.unwrap();
    assert_eq!(question.messages(), 0);
    bench.confirm(question).await;
    bench.start();
    bench.settled().await;
    assert_eq!(bench.destroyed(), [""; 0]);
    {
        let mailbox = bench.fake.mailbox();
        assert_eq!(mailbox.messages["work-0000"].folder, "f-inbox");
        assert!(
            !mailbox.folders.contains_key("work"),
            "it was empty by then"
        );
    }
    assert_eq!(bench.failures().await, []);
}

/// Throttled between the look and the deletion, with a client that sits through long waits, as the
/// real one does.
#[tokio::test]
async fn a_throttled_deletion_is_looked_at_again_before_it_is_sent_again() {
    let mut bench = Bench::ready().await;
    let question = bench.trash(&[A, B]).await;
    bench.stop().await;
    bench.confirm(question).await;
    let throttled = error(429, "TooManyRequests").insert_header("Retry-After", "2");
    let before = {
        let mut mailbox = bench.fake.mailbox();
        mailbox.fail("$batch", 1, throttled);
        mailbox.asked("$batch")
    };
    let (sender, _notices) = tokio::sync::mpsc::unbounded_channel();
    let patient = RetryPolicy::new(4, Duration::from_secs(1), Duration::from_secs(60));
    let engine = Engine::start(Parts {
        account: bench.account,
        mailbox: GraphClient::new(
            bench.fake.config().with_retry(patient),
            Arc::clone(&bench.tokens),
        )
        .unwrap()
        .into(),
        store: bench.store.clone(),
        network: bench.network.subscribe(),
        notices: sender,
        opened: None,
        config: bench.config,
    });
    while bench.fake.mailbox().asked("$batch") == before {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    bench.fake.mailbox().move_message(A, "work");
    bench.sent().await;
    engine.stop().await;
    assert_eq!(bench.destroyed(), [B]);
    assert_eq!(bench.fake.mailbox().messages[A].folder, "work");
    let failures = bench.failures().await;
    assert_eq!(failures[0].reason, FailureReason::MovedElsewhere);
    assert_eq!(failures[0].failed, 1);
}

/// How long before something was deleted for good the mailbox may have said where it is; a slow answer
/// about something else takes longer.
const JUST_NOW: Duration = Duration::from_millis(1500);
const SLOW: Duration = Duration::from_secs(2);

impl Bench {
    /// Waits until the mailbox has been asked for `part` after `before` times.
    async fn asked_again(&self, part: &str, before: usize) {
        let asked = async {
            while self.fake.mailbox().asked(part) == before {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), asked)
            .await
            .expect("nobody asked");
    }

    /// Something was put off, and nothing was destroyed.
    async fn put_off(&self) {
        let put_off = async {
            while self
                .store
                .next_retry(self.account, Timestamp::now())
                .await
                .unwrap()
                .is_none()
            {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), put_off)
            .await
            .expect("the deletion was not put off");
        assert_eq!(self.destroyed(), [""; 0]);
        assert_eq!(self.store.waiting_steps().await.unwrap(), 1);
    }

    /// The only failure there is.
    async fn failure(&mut self) -> FailureReason {
        let failures = self.failures().await;
        assert_eq!(failures.len(), 1, "{failures:?}");
        failures[0].reason
    }

    /// The question about deleting the empty folder "inner", which lies in "work" in Deleted Items.
    async fn trash_inner(&mut self) -> Deletion {
        self.fake.mailbox().add_folder("inner", "work");
        self.refresh().await;
        self.trash_work().await;
        let inner = self.folder("inner").await;
        let acted = self.store.delete_folder(inner).await.unwrap().unwrap();
        acted.ask.unwrap()
    }
}

#[tokio::test]
async fn no_message_waits_for_the_look_at_another() {
    let mut bench = Bench::ready().await;
    let question = bench.trash(&[A, B, C]).await;
    {
        let mut mailbox = bench.fake.mailbox();
        // The look alone has to be enough.
        mailbox.by_folder = Addresses::ById;
        mailbox.slow(Look::Message, B, 1, SLOW);
    }
    bench.confirm(question).await;
    bench.settled().await;
    let mailbox = bench.fake.mailbox();
    assert_eq!(mailbox.destroyed, [A, C, B]);
    for destruction in &mailbox.destructions {
        assert!(destruction.age < JUST_NOW, "{destruction:?}");
    }
}

#[tokio::test]
async fn a_message_rescued_after_the_look_at_it_stays() {
    let mut bench = Bench::ready().await;
    let question = bench.trash(&[A, B]).await;
    bench
        .fake
        .mailbox()
        .after_look(A, 1, |mailbox| mailbox.move_message(A, "work"));
    bench.confirm(question).await;
    bench.settled().await;
    assert_eq!(bench.destroyed(), [B]);
    assert_eq!(bench.fake.mailbox().messages[A].folder, "work");
    assert_eq!(bench.failure().await, FailureReason::MovedElsewhere);
}

/// The message goes with its folder, or the folder alone, after the last look at it.
#[tokio::test]
async fn what_a_folder_above_is_rescued_with_after_the_look_stays() {
    let rescue = |mailbox: &mut State| {
        mailbox.change_folder("work", |folder| "root".clone_into(&mut folder.parent));
    };
    let mut bench = Bench::ready().await;
    bench.trash_work().await;
    let acted = bench.act(&["work-0000"], MailAction::Delete).await;
    bench.fake.mailbox().after_look("work-0000", 1, rescue);
    bench.confirm(acted.ask.unwrap()).await;
    bench.settled().await;
    assert_eq!(bench.destroyed(), [""; 0]);
    assert_eq!(bench.failure().await, FailureReason::MovedElsewhere);

    let mut bench = Bench::ready().await;
    let question = bench.trash_inner().await;
    // It is looked at before the way up from it, and again after that.
    bench.fake.mailbox().after_look("inner", 2, rescue);
    bench.confirm(question).await;
    bench.settled().await;
    assert_eq!(bench.fake.mailbox().folders["inner"].parent, "work");
    assert_eq!(bench.failure().await, FailureReason::MovedElsewhere);
}

/// Whatever an address through a folder finds, the look before keeps what has gone from there.
#[tokio::test]
async fn the_look_protects_when_addresses_find_things_anywhere() {
    let mut bench = Bench::ready().await;
    bench.fake.mailbox().by_folder = Addresses::ById;
    let question = bench.trash(&[A, B]).await;
    bench.stop().await;
    bench.confirm(question).await;
    bench.fake.mailbox().move_message(A, "work");
    bench.start();
    bench.settled().await;
    assert_eq!(bench.destroyed(), [B]);
    assert_eq!(bench.failure().await, FailureReason::MovedElsewhere);
}

#[tokio::test]
async fn mail_that_comes_into_a_folder_during_the_check_stays() {
    for by_folder in [Addresses::ByPlace, Addresses::ById] {
        let mut bench = Bench::ready().await;
        let question = bench.trash_inner().await;
        let before = {
            let mut mailbox = bench.fake.mailbox();
            mailbox.by_folder = by_folder;
            mailbox.slow(Look::Folder, "work", 1, SLOW);
            mailbox.asked("/mailFolders/work?")
        };
        bench.confirm(question).await;
        bench.asked_again("/mailFolders/work?", before).await;
        bench.fake.mailbox().move_message(A, "inner");
        bench.settled().await;
        assert_eq!(bench.destroyed(), [""; 0]);
        assert_eq!(bench.fake.mailbox().messages[A].folder, "inner");
        assert_eq!(bench.failure().await, FailureReason::NotEmpty);
        assert_eq!(bench.ids("inner").await, [A], "the folder is shown again");
    }
}

#[tokio::test]
async fn a_check_that_takes_too_long_deletes_nothing() {
    let too_long = Duration::from_millis(5200);
    let mut bench = Bench::ready().await;
    let question = bench.trash(&[A]).await;
    bench.fake.mailbox().slow(Look::Message, A, 1, too_long);
    bench.confirm(question).await;
    bench.put_off().await;

    let mut bench = Bench::ready().await;
    let question = bench.trash_inner().await;
    bench.fake.mailbox().slow(Look::Folder, "work", 1, too_long);
    bench.confirm(question).await;
    bench.put_off().await;
    assert!(bench.fake.mailbox().folders.contains_key("inner"));
}

/// If Microsoft's addresses through a folder found nothing at all, nothing would be deleted, and the user
/// would hear of it in the end.
#[tokio::test]
async fn what_its_address_does_not_find_is_put_off() {
    let mut bench = Bench::ready().await;
    let question = bench.trash(&[A]).await;
    bench.fake.mailbox().by_folder = Addresses::Broken;
    bench.confirm(question).await;
    bench.put_off().await;

    let mut bench = Bench::ready().await;
    let question = bench.trash_inner().await;
    bench.fake.mailbox().by_folder = Addresses::Broken;
    bench.confirm(question).await;
    bench.put_off().await;
}

/// Microsoft is away for much longer than a deletion that fails is tried, before it says how the thing is or when it is to go.
#[tokio::test]
async fn a_long_outage_ends_no_deletion() {
    let away = |mailbox: &mut State, part: &str| {
        for (status, code) in [(503, "ErrorServerBusy"), (504, "UnknownError")] {
            mailbox.fail(part, 30, error(status, code));
        }
    };
    for part in ["/messages/f-inbox-0000", "/mailFolders/f-deleted"] {
        let mut bench = Bench::ready().await;
        let question = bench.trash(&[A]).await;
        away(&mut bench.fake.mailbox(), part);
        bench.confirm(question).await;
        bench.settled().await;
        assert_eq!(bench.destroyed(), [A], "{part}");
        assert_eq!(bench.failures().await, []);
    }
    let mut bench = Bench::ready().await;
    let question = bench.trash_inner().await;
    away(&mut bench.fake.mailbox(), "/mailFolders/inner");
    bench.confirm(question).await;
    bench.settled().await;
    assert!(!bench.fake.mailbox().folders.contains_key("inner"));
    assert_eq!(bench.failures().await, []);
}

/// Two messages Microsoft always fails at, when it is asked how they are or when they are to go: the third goes all the same.
#[tokio::test]
async fn messages_that_always_fail_hold_up_no_other_deletion() {
    for (status, code) in [(500, "ErrorInternalServerError"), (503, "ErrorServerBusy")] {
        for is_look in [true, false] {
            let mut bench = Bench::ready().await;
            let question = bench.trash(&[A, B, C]).await;
            for stuck in [A, B] {
                let mut mailbox = bench.fake.mailbox();
                if is_look {
                    let part = format!("/messages/{stuck}");
                    mailbox.fail(&part, 100_000, error(status, code));
                } else {
                    let part = format!("messages/{stuck}/permanentDelete");
                    mailbox.write_fails(&part, 100_000, Trouble::Refused(status, code));
                }
            }
            bench.confirm(question).await;
            let began = std::time::Instant::now();
            while bench.destroyed() != [C] {
                assert!(began.elapsed() < PATIENCE, "{status} {is_look}: it waits");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    }
}

/// The first request of a batch says why nothing was deleted, not the ones that depend on it.
#[tokio::test]
async fn a_busy_server_inside_the_batch_puts_it_off() {
    let mut bench = Bench::ready().await;
    let question = bench.trash(&[A]).await;
    bench
        .fake
        .mailbox()
        .write_fails("GET ", 1, Trouble::Refused(500, "ErrorInternalServerError"));
    bench.confirm(question).await;
    bench.put_off().await;
}
