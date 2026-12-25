//! The user's changes, and what became of them.

use my_mail_model::{Classification, FailureReason, FolderId, MessageId as Ours};
use my_mail_store::{DeletionResult, DeletionWork, MessageWork, Send, Sent};

use super::*;

const ALL_MAIL: &str = "all-mail";

fn work(id: &MessageId, sends: Vec<Send>) -> MessageWork {
    MessageWork {
        message: Ours::from_raw(1).unwrap(),
        server_id: server(id),
        sends,
    }
}

fn to(folder: &str) -> Send {
    Send::Move {
        folder: FolderId::from_raw(1).unwrap(),
        server_id: folder.parse().unwrap(),
        places: None,
    }
}

fn flag(status: FlagStatus) -> Send {
    Send::Flag {
        status,
        dates: None,
        clear_first: false,
    }
}

fn categories(names: &[&str]) -> Send {
    instead_of(&[], names)
}

/// The message had the categories `old` and is to have `names`.
fn instead_of(old: &[&str], names: &[&str]) -> Send {
    let all = |names: &[&str]| names.iter().map(|name| category(name)).collect();
    Send::Categories {
        add: all(names),
        remove: all(old),
        all: all(names),
    }
}

fn labels(gmail: &FakeGmail, id: &MessageId) -> Vec<String> {
    gmail.message(id).unwrap().labels.into_iter().collect()
}

/// What became of each change of each message.
async fn act(mailbox: &GmailMailbox, work: Vec<MessageWork>) -> Vec<Vec<Sent>> {
    let sent = mailbox.act(work).await.unwrap();
    assert!(sent.stopped.is_none(), "{:?}", sent.stopped);
    sent.report.into_iter().map(|(_, sent)| sent).collect()
}

#[tokio::test]
async fn what_was_done_to_a_message_goes_in_one_request() {
    let gmail = FakeGmail::start().await;
    let trip = gmail.add_label("Trip");
    let old = gmail.add_label("Old");
    let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    gmail.relabel(&id, &[old.as_str(), "IMPORTANT"], &[]);
    let mailbox = mailbox(&gmail);
    let sends = vec![
        Send::Read(true),
        flag(FlagStatus::Flagged),
        instead_of(&["old"], &["trip"]),
        to(ALL_MAIL),
    ];
    let sent = act(&mailbox, vec![work(&id, sends)]).await;
    assert_eq!(sent, [vec![Sent::Done; 4]]);
    // What my-mail does not show stays as it is.
    assert_eq!(labels(&gmail, &id), ["IMPORTANT", trip.as_str(), "STARRED"]);
    assert_eq!(count(&gmail, "/modify"), 1);
    // As it is already: nothing is asked for but the labels it has.
    let _ = gmail.take_asked();
    let sent = act(&mailbox, vec![work(&id, vec![categories(&["Trip"])])]).await;
    assert_eq!(sent, [[Sent::Done]]);
    assert_eq!(count(&gmail, "/modify"), 0);

    // What is done has no star, and there are no Focused and Other.
    let sends = vec![
        flag(FlagStatus::Complete),
        Send::Focus(Classification::Other),
    ];
    let sent = act(&mailbox, vec![work(&id, sends)]).await;
    assert_eq!(
        sent,
        [[Sent::Done, Sent::Refused(FailureReason::NotAllowed, None)]]
    );
    assert_eq!(labels(&gmail, &id), ["IMPORTANT", trip.as_str()]);
}

#[tokio::test]
async fn a_message_is_where_it_was_moved_to_and_nowhere_else() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    for from in [&["INBOX"][..], &["SPAM"], &["TRASH"], &["SENT"], &[]] {
        for (folder, place) in [
            ("INBOX", Some(Place::Inbox)),
            ("SPAM", Some(Place::Spam)),
            ("TRASH", Some(Place::Bin)),
            (ALL_MAIL, None),
        ] {
            let raw = b"From: ada@example.com\r\nSubject: Hello\r\n\r\nHello\r\n";
            let id = gmail.deliver(raw, from);
            assert_eq!(
                act(&mailbox, vec![work(&id, vec![to(folder)])]).await,
                [[Sent::Done]]
            );
            let now = mailbox.message(&server(&id)).await.unwrap().unwrap();
            let Some(Whereabouts::Places(places)) = now.place else {
                panic!("it says where it is");
            };
            // Sent mail stays sent mail.
            let mut wanted: Vec<Place> = place.into_iter().collect();
            wanted.extend(from.contains(&"SENT").then_some(Place::Sent));
            assert_eq!(places, wanted.into_iter().collect(), "{from:?} {folder}");
        }
    }
    let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    let moved = mailbox
        .act(vec![work(&id, vec![to("Label_77"), Send::Read(true)])])
        .await
        .unwrap();
    assert!(moved.folder_gone);
    assert_eq!(
        moved.report[0].1,
        [Sent::Refused(FailureReason::FolderGone, None), Sent::Done]
    );
}

/// Undo: the folder alone does not say that a draft was in the inbox too.
#[tokio::test]
async fn a_message_goes_back_into_every_place_it_was_in() {
    let gmail = FakeGmail::start().await;
    let mailbox = mailbox(&gmail);
    let raw = b"From: ada@example.com\r\nSubject: Hello\r\n\r\nHello\r\n";
    for (before, away) in [
        (&["DRAFT", "INBOX"][..], ALL_MAIL),
        (&["DRAFT", "INBOX"], "TRASH"),
        (&["INBOX", "SENT"], "TRASH"),
    ] {
        let id = gmail.deliver(raw, before);
        let sent = act(&mailbox, vec![work(&id, vec![to(away)])]).await;
        assert_eq!(sent, [[Sent::Done]]);
        let places = [Place::Inbox].into_iter().collect();
        let back = Send::Move {
            folder: FolderId::from_raw(1).unwrap(),
            server_id: before[0].parse().unwrap(),
            places: Some(places),
        };
        let sent = act(&mailbox, vec![work(&id, vec![back])]).await;
        assert_eq!(sent, [[Sent::Done]]);
        assert_eq!(labels(&gmail, &id), before);
    }
}

#[tokio::test]
async fn many_messages_with_the_same_change_go_together() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..30)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mailbox = mailbox(&gmail);
    let all = ids
        .iter()
        .map(|id| work(id, vec![Send::Read(true)]))
        .collect();
    let sent = act(&mailbox, all).await;
    assert!(sent.iter().all(|one| *one == [Sent::Done]));
    assert_eq!(count(&gmail, "POST"), 1);
    assert!(ids.iter().all(|id| labels(&gmail, id) == ["INBOX"]));

    // One of them is gone: the others are done all the same.
    gmail.delete(&ids[4]);
    let all = ids
        .iter()
        .map(|id| work(id, vec![flag(FlagStatus::Flagged)]))
        .collect();
    let sent = mailbox.act(all).await.unwrap();
    assert_eq!(sent.gone, [server(&ids[4])]);
    for (index, (_, sent)) in sent.report.iter().enumerate() {
        let wanted = if index == 4 {
            Sent::Unknown
        } else {
            Sent::Done
        };
        assert_eq!(*sent, [wanted], "{index}");
    }
}

#[tokio::test]
async fn a_category_nobody_has_yet_is_made_and_one_that_went_is_looked_up() {
    let gmail = FakeGmail::start().await;
    let trip = gmail.add_label("Trip");
    let ids: Vec<MessageId> = (0..2)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mailbox = mailbox(&gmail);
    let all = ids
        .iter()
        .map(|id| work(id, vec![categories(&["Trip", "New"])]))
        .collect();
    assert_eq!(act(&mailbox, all).await, [[Sent::Done], [Sent::Done]]);
    assert_eq!(count(&gmail, "POST labels"), 1, "it is made once");
    let placed = mailbox.message(&server(&ids[1])).await.unwrap().unwrap();
    assert_eq!(placed.message.categories.len(), 2);

    // The label goes on another device, and one of the same name comes; the message is asked about and sent anew.
    super::mailbox(&gmail)
        .client()
        .delete_label(&trip)
        .await
        .unwrap();
    let again = gmail.add_label("Trip");
    let sent = act(
        &mailbox,
        vec![work(
            &ids[0],
            vec![instead_of(&["New"], &["Trip"]), Send::Read(true)],
        )],
    )
    .await;
    assert_eq!(sent, [[Sent::Unknown, Sent::Unknown]]);
    let sent = act(
        &mailbox,
        vec![work(
            &ids[0],
            vec![instead_of(&["New"], &["Trip"]), Send::Read(true)],
        )],
    )
    .await;
    assert_eq!(sent, [[Sent::Done, Sent::Done]]);
    assert_eq!(labels(&gmail, &ids[0]), ["INBOX", again.as_str()]);

    // One that Gmail does not make is that change's refusal, and no other's.
    gmail.fail("POST labels", 1, Fault::status(400, "invalidArgument"));
    let sent = act(
        &mailbox,
        vec![work(
            &ids[0],
            vec![categories(&["Inbox"]), flag(FlagStatus::Flagged)],
        )],
    )
    .await;
    assert!(
        matches!(&sent[0][0], Sent::Refused(FailureReason::Refused, Some(_))),
        "{sent:?}"
    );
    assert_eq!(sent[0][1], Sent::Done);
}

#[tokio::test]
async fn a_message_that_is_gone_is_said_to_be() {
    let gmail = FakeGmail::start().await;
    let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    gmail.delete(&id);
    let mailbox = mailbox(&gmail);
    for sends in [
        vec![Send::Read(true)],
        vec![categories(&[]), Send::Read(true)],
        vec![to("TRASH")],
    ] {
        let count = sends.len();
        let sent = mailbox.act(vec![work(&id, sends)]).await.unwrap();
        assert_eq!(sent.gone, [server(&id)]);
        assert_eq!(sent.report[0].1, vec![Sent::Unknown; count]);
        assert!(sent.stopped.is_none());
    }
}

#[tokio::test]
async fn a_refusal_is_of_one_change() {
    let gmail = FakeGmail::start().await;
    let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    let mailbox = mailbox(&gmail);
    // Together they are refused, then the first alone, and the second is taken.
    gmail.fail("/modify", 2, Fault::status(400, "failedPrecondition"));
    let sends = vec![Send::Read(true), flag(FlagStatus::Flagged)];
    let sent = act(&mailbox, vec![work(&id, sends)]).await;
    assert!(
        matches!(&sent[0][0], Sent::Refused(FailureReason::Refused, Some(_))),
        "{sent:?}"
    );
    assert_eq!(sent[0][1], Sent::Done);
    assert_eq!(labels(&gmail, &id), ["INBOX", "STARRED", "UNREAD"]);

    gmail.fail("/modify", 9, Fault::status(500, "backendError"));
    let sent = act(&mailbox, vec![work(&id, vec![Send::Read(true)])]).await;
    assert_eq!(sent, [[Sent::Failing]]);
}

#[tokio::test]
async fn trouble_ends_it_and_nothing_is_called_done_that_was_not_answered() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..3)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mailbox = mailbox(&gmail);
    gmail.fail("/modify", 1, Fault::throttled(40));
    let all = vec![
        work(&ids[0], vec![Send::Read(true)]),
        work(&ids[1], vec![flag(FlagStatus::Flagged)]),
        work(&ids[2], vec![to(ALL_MAIL)]),
    ];
    let sent = mailbox.act(all).await.unwrap();
    let stopped = sent.stopped.unwrap();
    assert_eq!(stopped.kind(), ErrorKind::Throttled);
    assert!(stopped.retry_after().unwrap() > Duration::from_secs(30));
    assert!(sent.report.iter().all(|(_, sent)| *sent == [Sent::Unknown]));
    assert_eq!(sent.gone, []);

    // It was done, and the answer lost: the message is asked about.
    let mailbox = super::mailbox(&gmail);
    gmail.fail("POST batch", 9, Fault::LostAnswer);
    let sent = mailbox
        .act(vec![work(&ids[0], vec![Send::Read(true)])])
        .await
        .unwrap();
    assert!(sent.stopped.is_some());
    assert_eq!(sent.report[0].1, [Sent::Unknown]);
    assert_eq!(labels(&gmail, &ids[0]), ["INBOX"]);

    gmail.end_sign_in();
    let mailbox = super::mailbox(&gmail);
    let sent = mailbox
        .act(vec![work(&ids[1], vec![Send::Read(true)])])
        .await
        .unwrap();
    assert_eq!(sent.stopped.unwrap().kind(), ErrorKind::SignInAgain);
}

#[tokio::test]
async fn messages_are_asked_about() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..3)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    gmail.relabel(&ids[1], &["TRASH"], &["INBOX"]);
    gmail.delete(&ids[2]);
    let mailbox = mailbox(&gmail);
    let servers: Vec<ServerId> = ids.iter().map(server).collect();
    let told = mailbox.ask(servers.clone()).await.unwrap();
    let is_in = |told: &Told, place: Place| {
        let place = Whereabouts::Places([place].into_iter().collect());
        matches!(told, Told::Is(Answer::There(_, there)) if *there == place)
    };
    assert_eq!(
        told.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
        servers
    );
    assert!(is_in(&told[0].1, Place::Inbox) && is_in(&told[1].1, Place::Bin));
    assert_eq!(told[2].1, Told::Is(Answer::Gone));

    // One that Gmail fails to give is said nothing of, and the others are.
    gmail.fail(
        &format!("GET messages/{}", ids[0].as_str()),
        99,
        Fault::status(500, "backendError"),
    );
    let told = mailbox.ask(servers).await.unwrap();
    assert_eq!(told[0].1, Told::Nothing);
    assert!(is_in(&told[1].1, Place::Bin));
}

#[tokio::test]
async fn nothing_is_deleted_for_good() {
    let gmail = FakeGmail::start().await;
    let there = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    let gone = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    gmail.delete(&gone);
    let mailbox = mailbox(&gmail);
    let work = |id: &MessageId| DeletionWork {
        server_id: server(id),
        folders: Vec::new(),
        facts: None,
    };
    let deleted = mailbox
        .delete_forever(vec![work(&there), work(&gone)])
        .await;
    assert!(matches!(
        deleted.results[0].1,
        DeletionResult::Refused(FailureReason::NotAllowed, None, Answer::There(..))
    ));
    assert_eq!(deleted.results[1].1, DeletionResult::Gone);
    assert!(gmail.message(&there).is_some());
    // Gmail fails at one of them, which is a try of that one only.
    let part = format!("GET messages/{there}");
    gmail.fail(&part, 6, Fault::status(500, "backendError"));
    let deleted = mailbox
        .delete_forever(vec![work(&gone), work(&there), work(&gone)])
        .await;
    let results: Vec<_> = deleted.results.into_iter().map(|(_, one)| one).collect();
    let (gone, failing) = (DeletionResult::Gone, DeletionResult::Failing(None));
    assert_eq!(results, [gone.clone(), failing, gone]);
    assert!(deleted.stopped.is_none());
    // It is away, which is a try of none.
    let away = [
        Fault::LostRequest,
        Fault::status(503, "backendError"),
        Fault::status(504, "backendError"),
        later(500, "backendError", 60),
    ];
    for fault in away {
        let gmail = FakeGmail::start().await;
        let there = gmail.deliver_text("bob@example.com", "Hello", "Hello");
        gmail.fail("messages/", 9, fault.clone());
        gmail.fail("POST batch", 9, fault);
        let deleted = super::mailbox(&gmail)
            .delete_forever(vec![work(&there)])
            .await;
        assert!(deleted.results.is_empty() && deleted.stopped.is_some());
    }
}

/// A question between two changes fails: what was done before it is still reported.
#[tokio::test]
async fn what_was_done_is_reported_when_a_question_fails() {
    let gmail = FakeGmail::start().await;
    let trip = gmail.add_label("Trip");
    let ids: Vec<MessageId> = (0..2)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mailbox = mailbox(&gmail);
    let _ = mailbox.categories().await.unwrap();
    super::mailbox(&gmail)
        .client()
        .delete_label(&trip)
        .await
        .unwrap();
    // The one is taken; the other's label is gone, and the labels cannot be looked up.
    gmail.fail("GET labels", 9, Fault::status(500, "backendError"));
    let sent = mailbox
        .act(vec![
            work(&ids[0], vec![Send::Read(true)]),
            work(&ids[1], vec![categories(&["Trip"])]),
        ])
        .await
        .unwrap();
    assert_eq!(sent.stopped.unwrap().kind(), ErrorKind::ServiceUnavailable);
    assert_eq!(sent.report[0].1, [Sent::Done]);
    assert_eq!(sent.report[1].1, [Sent::Unknown]);
    assert_eq!(labels(&gmail, &ids[0]), ["INBOX"]);
}

/// Gmail says "not found" of a message that is there: nothing is taken away for that.
#[tokio::test]
async fn only_a_message_gmail_does_not_have_is_gone() {
    let gmail = FakeGmail::start().await;
    let trip = gmail.add_label("Trip");
    let ids: Vec<MessageId> = (0..3)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mailbox = mailbox(&gmail);
    for (what, sends) in [
        ("modify", vec![Send::Read(true)]),
        ("trash", vec![to("TRASH")]),
        ("modify", vec![categories(&["Trip"])]),
        ("modify", vec![Send::Read(true), to(ALL_MAIL)]),
    ] {
        let count = sends.len();
        let what = format!("{}/{what}", ids[0].as_str());
        gmail.fail(&what, 1, Fault::status(404, "notFound"));
        let sent = mailbox.act(vec![work(&ids[0], sends)]).await.unwrap();
        assert_eq!(sent.gone, [], "{what}");
        assert_eq!(sent.report[0].1, vec![Sent::Failing; count], "{what}");
        assert!(sent.stopped.is_none());
        assert_eq!(labels(&gmail, &ids[0]), ["INBOX", "UNREAD"]);
    }

    // The label went, the message did not, and another went with its label.
    let _ = mailbox.categories().await.unwrap();
    let elsewhere = super::mailbox(&gmail);
    let sends = || vec![categories(&["Trip"])];
    elsewhere.client().delete_label(&trip).await.unwrap();
    gmail.fail(
        &format!("{}/modify", ids[1].as_str()),
        1,
        Fault::status(404, "notFound"),
    );
    let sent = mailbox.act(vec![work(&ids[1], sends())]).await.unwrap();
    assert_eq!((sent.gone, sent.stopped.is_none()), (Vec::new(), true));
    assert_eq!(sent.report[0].1, [Sent::Unknown]);

    // Nobody can say whether it is there: then it is not taken for gone, and the others go on.
    let one = ids[0].as_str();
    gmail.fail(&format!("{one}/modify"), 1, Fault::status(404, "notFound"));
    gmail.fail(
        &format!("GET messages/{one}"),
        9,
        Fault::status(500, "backendError"),
    );
    let sent = mailbox
        .act(vec![
            work(&ids[0], vec![Send::Read(true)]),
            work(&ids[2], vec![flag(FlagStatus::Flagged)]),
        ])
        .await
        .unwrap();
    assert_eq!((sent.gone, sent.stopped.is_none()), (Vec::new(), true));
    assert_eq!(sent.report[0].1, [Sent::Unknown]);
    assert_eq!(sent.report[1].1, [Sent::Done]);
}

#[tokio::test]
async fn whether_it_is_gone_waits_with_everything_else() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..2)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mailbox = mailbox(&gmail);
    gmail.delete(&ids[0]);
    gmail.fail("GET messages/", 1, Fault::throttled(40));
    let sent = mailbox
        .act(
            ids.iter()
                .map(|id| work(id, vec![Send::Read(true)]))
                .collect(),
        )
        .await
        .unwrap();
    assert_eq!(sent.stopped.unwrap().kind(), ErrorKind::Throttled);
    assert_eq!(sent.gone, []);
    assert_eq!(sent.report[0].1, [Sent::Unknown]);
    assert_eq!(sent.report[1].1, [Sent::Done]);
}

/// What the bin's own request follows has to be done first, and what it did not get to is not called done.
#[tokio::test]
async fn the_bin_comes_after_the_labels_and_only_then() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..2)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let all = || -> Vec<MessageWork> {
        let sends = || vec![Send::Read(true), to("TRASH")];
        ids.iter().map(|id| work(id, sends())).collect()
    };
    let first = ids[0].as_str();
    // The labels of one were not changed: it does not go to the bin, and the other does.
    gmail.fail(
        &format!("{first}/modify"),
        9,
        Fault::status(500, "backendError"),
    );
    let sent = act(&mailbox(&gmail), all()).await;
    assert_eq!(sent, [vec![Sent::Failing; 2], vec![Sent::Done; 2]]);
    assert_eq!(count(&gmail, &format!("{first}/trash")), 0);
    assert_eq!(labels(&gmail, &ids[0]), ["INBOX", "UNREAD"]);
    assert!(labels(&gmail, &ids[1]).contains(&"TRASH".to_owned()));

    // Gmail has enough after the labels of one: neither is called done.
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..2)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let all = |ids: &[MessageId]| -> Vec<MessageWork> {
        let sends = || vec![Send::Read(true), to("TRASH")];
        ids.iter().map(|id| work(id, sends())).collect()
    };
    gmail.fail(
        &format!("{}/modify", ids[1].as_str()),
        1,
        Fault::throttled(40),
    );
    let sent = mailbox(&gmail).act(all(&ids)).await.unwrap();
    assert_eq!(sent.stopped.unwrap().kind(), ErrorKind::Throttled);
    assert_eq!(count(&gmail, "/trash"), 0);
    for (_, sent) in &sent.report {
        assert_eq!(*sent, [Sent::Unknown, Sent::Unknown]);
    }

    // The same when Gmail says no more than that the day's quota is used up, with which the client does not wait by itself.
    let used_up = Fault::status(403, "dailyLimitExceeded");
    gmail.fail(&format!("{}/modify", ids[1].as_str()), 1, used_up);
    let sent = mailbox(&gmail).act(all(&ids)).await.unwrap();
    assert!(sent.stopped.is_some());
    assert_eq!(count(&gmail, "/trash"), 0);
    assert_eq!(sent.report[0].1, [Sent::Unknown, Sent::Unknown]);

    // And after the bin's first.
    gmail.fail(
        &format!("{}/trash", ids[1].as_str()),
        1,
        Fault::throttled(40),
    );
    let sent = mailbox(&gmail).act(all(&ids)).await.unwrap();
    assert_eq!(sent.stopped.unwrap().kind(), ErrorKind::Throttled);
    assert_eq!(sent.report[0].1, [Sent::Done, Sent::Done]);
    assert_eq!(sent.report[1].1, [Sent::Unknown, Sent::Unknown]);
}

/// A failure of one message that says when to come back stops everything until then.
#[tokio::test]
async fn a_failure_that_says_when_to_come_back_is_the_mailboxs() {
    let gmail = FakeGmail::start().await;
    let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    gmail.fail("/modify", 1, later(503, "backendError", 40));
    let sent = mailbox(&gmail)
        .act(vec![work(&id, vec![Send::Read(true)])])
        .await
        .unwrap();
    let wait = sent.stopped.unwrap().retry_after().unwrap();
    assert!(wait > Duration::from_secs(30), "{wait:?}");
    assert_eq!(sent.report[0].1, [Sent::Unknown]);
}

/// A 500 is the message's own trouble; a 502, 503 or 504 is the service's, and its changes wait. Whose it is can be told wrongly, so the
/// others are tried, until it says so twice.
#[tokio::test]
async fn a_service_that_is_away_is_not_a_failed_change() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..4)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    let mailbox = mailbox(&gmail);
    let modify = |id: &MessageId| format!("{}/modify", id.as_str());
    for status in [502, 503, 504] {
        gmail.fail(&modify(&ids[0]), 3, Fault::status(status, "backendError"));
        let sent = mailbox
            .act(vec![
                work(&ids[0], vec![Send::Read(true)]),
                work(&ids[1], vec![Send::Read(true)]),
                work(&ids[2], vec![flag(FlagStatus::Flagged)]),
                work(&ids[3], vec![to("TRASH")]),
            ])
            .await
            .unwrap();
        // It is there for the others, and that makes it no try of this one.
        let stopped = sent.stopped.unwrap();
        assert_eq!(stopped.kind(), ErrorKind::ServiceUnavailable, "{status}");
        assert_eq!(sent.report[0].1, [Sent::Unknown], "{status}");
        for (_, sent) in &sent.report[1..] {
            assert_eq!(*sent, [Sent::Done], "{status}");
        }
    }
    // Not even the batch gets through. Each is sent three times, and after the second nothing more is asked: a third would be done.
    gmail.fail("POST batch", 6, Fault::status(503, "backendError"));
    let sent = mailbox
        .act(vec![
            work(&ids[0], vec![Send::Read(true)]),
            work(&ids[1], vec![flag(FlagStatus::Flagged)]),
            work(&ids[2], vec![to(ALL_MAIL)]),
            work(&ids[3], vec![Send::Read(false), to("INBOX")]),
        ])
        .await
        .unwrap();
    assert!(sent.stopped.is_some());
    assert!(
        sent.report
            .iter()
            .flat_map(|(_, sent)| sent)
            .all(|sent| *sent == Sent::Unknown)
    );
}

/// Whatever Gmail answers about one mail, that one holds up nobody.
#[tokio::test]
async fn a_mail_whose_labels_cannot_be_read_holds_up_no_other() {
    for (status, reason) in [
        (400, "failedPrecondition"),
        (403, "forbidden"),
        (500, "backendError"),
        (503, "backendError"),
    ] {
        let gmail = FakeGmail::start().await;
        gmail.add_label("Trip");
        let ids: Vec<MessageId> = (0..3)
            .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
            .collect();
        let mailbox = mailbox(&gmail);
        let part = format!("GET messages/{}", ids[0]);
        gmail.fail(&part, 1_000, Fault::status(status, reason));
        let sent = mailbox
            .act(vec![
                work(&ids[0], vec![categories(&["Trip"]), Send::Read(true)]),
                work(&ids[1], vec![categories(&["Trip"])]),
                work(&ids[2], vec![Send::Read(true)]),
            ])
            .await
            .unwrap();
        // Only an answer counts as a try.
        let is_away = status == 503;
        assert_eq!(sent.stopped.is_some(), is_away, "{status}");
        let first = if is_away {
            Sent::Unknown
        } else {
            Sent::Failing
        };
        assert_eq!(sent.gone, []);
        // Its other change is done.
        assert_eq!(sent.report[0].1, [first, Sent::Done], "{status}");
        assert_eq!(sent.report[1].1, [Sent::Done], "{status}");
        assert_eq!(sent.report[2].1, [Sent::Done], "{status}");
    }
    // It is the only one that is asked about: nobody can say whose trouble a 503 is, and what is known to go goes.
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..2)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    gmail.fail("GET messages/", 1_000, Fault::status(503, "backendError"));
    let sent = mailbox(&gmail)
        .act(vec![
            work(&ids[0], vec![categories(&["Trip"])]),
            work(&ids[1], vec![Send::Read(true)]),
        ])
        .await
        .unwrap();
    assert!(sent.stopped.is_some());
    assert_eq!(sent.report[0].1, [Sent::Unknown]);
    assert_eq!(sent.report[1].1, [Sent::Done]);
}

/// However many there are, whichever comes first, and whether they are changed together or not.
#[tokio::test]
async fn mails_that_always_fail_hold_up_no_other() {
    for status in [500, 502, 503, 504] {
        for is_together in [false, true] {
            let gmail = FakeGmail::start().await;
            let ids: Vec<MessageId> = (0..14)
                .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
                .collect();
            for id in &ids[..5] {
                let part = format!("{id}/modify");
                gmail.fail(&part, 1_000, Fault::status(status, "backendError"));
            }
            // A request about all of them fails for the five.
            gmail.fail("batchModify", 1_000, Fault::status(status, "backendError"));
            // Otherwise each goes in a request of its own.
            let label = |index: usize| gmail.add_label(&format!("Label {index}"));
            let sends = |index: usize| {
                if is_together {
                    return vec![Send::Read(true)];
                }
                label(index);
                vec![categories(&[&format!("Label {index}")])]
            };
            let all = ids.iter().enumerate();
            let all = all.map(|(index, id)| work(id, sends(index))).collect();
            let sent = mailbox(&gmail).act(all).await.unwrap();
            let is_away = status != 500;
            assert_eq!(sent.stopped.is_some(), is_away, "{status}");
            let stuck = if is_away {
                Sent::Unknown
            } else {
                Sent::Failing
            };
            for (index, (_, sent)) in sent.report.iter().enumerate() {
                let expected = if index < 5 { &stuck } else { &Sent::Done };
                assert_eq!(sent, std::slice::from_ref(expected), "{status}: {index}");
            }
        }
    }
}

#[tokio::test]
async fn a_mail_that_cannot_be_looked_at_holds_up_no_deletion() {
    let gmail = FakeGmail::start().await;
    let ids: Vec<MessageId> = (0..3)
        .map(|number| gmail.deliver_text("bob@example.com", &format!("{number}"), "Hello"))
        .collect();
    for id in &ids[..2] {
        let part = format!("GET messages/{id}");
        gmail.fail(&part, 1_000, Fault::status(503, "backendError"));
    }
    let work = ids.iter().map(|id| DeletionWork {
        server_id: server(id),
        folders: Vec::new(),
        facts: None,
    });
    let deleted = mailbox(&gmail).delete_forever(work.collect()).await;
    // It answers for the third and has no time for the two: that is no try of theirs.
    let stopped = deleted.stopped.unwrap();
    assert_eq!(stopped.kind(), ErrorKind::ServiceUnavailable);
    let [(third, result)] = &deleted.results[..] else {
        panic!("{:?}", deleted.results);
    };
    assert_eq!(*third, server(&ids[2]));
    assert!(matches!(result, DeletionResult::Refused(..)));
}

/// Only a 500 is an answer about the message, and a try of its deletion.
#[tokio::test]
async fn a_service_without_time_is_no_try_of_a_deletion() {
    let gmail = FakeGmail::start().await;
    let other = gmail.deliver_text("bob@example.com", "Hello", "Hello");
    let mailbox = mailbox(&gmail);
    let work = |id: &MessageId| DeletionWork {
        server_id: server(id),
        folders: Vec::new(),
        facts: None,
    };
    for status in [500, 502, 503, 504] {
        let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
        let part = format!("GET messages/{id}");
        gmail.fail(&part, 1_000, Fault::status(status, "backendError"));
        let deleted = mailbox.delete_forever(vec![work(&id), work(&other)]).await;
        let mut results = deleted.results;
        let (last, result) = results.pop().unwrap();
        assert_eq!(last, server(&other), "{status}");
        assert!(matches!(result, DeletionResult::Refused(..)), "{status}");
        if status == 500 {
            assert_eq!(results, [(server(&id), DeletionResult::Failing(None))]);
            assert!(deleted.stopped.is_none());
        } else {
            assert_eq!(results, [], "{status}");
            let stopped = deleted.stopped.unwrap();
            assert_eq!(stopped.kind(), ErrorKind::ServiceUnavailable, "{status}");
        }
    }
}

/// Nobody else is answered, so it can be an outage: it is no try.
#[tokio::test]
async fn a_busy_answer_about_the_only_mail_proves_nothing() {
    for status in [502, 503, 504] {
        let gmail = FakeGmail::start().await;
        let id = gmail.deliver_text("bob@example.com", "Hello", "Hello");
        gmail.fail("/modify", 1_000, Fault::status(status, "backendError"));
        let sent = mailbox(&gmail)
            .act(vec![work(&id, vec![Send::Read(true)])])
            .await
            .unwrap();
        assert!(sent.stopped.is_some(), "{status}");
        assert_eq!(sent.report[0].1, [Sent::Unknown], "{status}");
    }
}
