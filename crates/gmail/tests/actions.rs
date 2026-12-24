//! Labels on and off, the bin and back; the automatic reply, filters and addresses.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::Duration;

use common::{count, mailbox};
use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_gmail::sign_in::{GoogleAuthenticator, GoogleSession, SignInConfig, scope};
use my_mail_gmail::{
    ErrorKind, FilterAction, FilterCriteria, GmailClient, LabelChange, Marked, MessageId,
    SystemLabel, Vacation,
};

mod session;

fn mails(gmail: &FakeGmail, count: usize) -> Vec<MessageId> {
    (0..count)
        .map(|n| gmail.deliver_text("bob@example.com", &n.to_string(), "x"))
        .collect()
}

fn done(marked: &[Marked]) -> usize {
    marked
        .iter()
        .filter(|marked| matches!(marked, Marked::Done))
        .count()
}

#[tokio::test]
async fn a_few_messages_are_changed_one_by_one() {
    let (gmail, client) = mailbox().await;
    let mut ids = mails(&gmail, 3);
    ids.push(MessageId::new("ffff").unwrap());
    let marked = client
        .change_labels(&ids, &LabelChange::read(true))
        .await
        .unwrap();
    assert_eq!(done(&marked), 3);
    assert!(matches!(marked[3], Marked::Gone));
    assert!(!gmail.message(&ids[0]).unwrap().labels.contains("UNREAD"));
    assert_eq!(gmail.units(), 20);
    // Doing it again changes nothing.
    client
        .change_labels(&ids[..3], &LabelChange::read(true))
        .await
        .unwrap();
    client
        .change_labels(&ids[..1], &LabelChange::spam(true))
        .await
        .unwrap();
    let labels = gmail.message(&ids[0]).unwrap().labels;
    assert!(labels.contains("SPAM") && !labels.contains("INBOX"));
}

#[tokio::test]
async fn many_messages_are_changed_at_once() {
    let (gmail, client) = mailbox().await;
    let ids = mails(&gmail, 1100);
    let marked = client
        .change_labels(&ids, &LabelChange::starred(true))
        .await
        .unwrap();
    assert_eq!(done(&marked), 1100);
    assert_eq!(count(&gmail, "batchModify"), 2);
    assert_eq!(gmail.units(), 100);
    assert!(
        gmail
            .messages()
            .iter()
            .all(|m| m.labels.contains("STARRED"))
    );
}

#[tokio::test]
async fn one_that_is_gone_does_not_hold_the_others_back() {
    let (gmail, client) = mailbox().await;
    let ids = mails(&gmail, 12);
    gmail.delete(&ids[4]);
    let marked = client
        .change_labels(&ids, &LabelChange::archive())
        .await
        .unwrap();
    assert_eq!(done(&marked), 11);
    assert!(matches!(marked[4], Marked::Gone));
    assert!(gmail.messages().iter().all(|m| !m.labels.contains("INBOX")));
}

#[tokio::test]
async fn one_failure_is_told_for_its_message_alone() {
    let (gmail, client) = mailbox().await;
    let ids = mails(&gmail, 2);
    gmail.fail(
        &format!("{}/modify", ids[0]),
        1,
        Fault::status(403, "forbidden"),
    );
    let marked = client
        .change_labels(&ids, &LabelChange::read(true))
        .await
        .unwrap();
    let Marked::Failed(error) = &marked[0] else {
        panic!("{marked:?}")
    };
    assert_eq!(error.kind(), ErrorKind::AccessDenied);
    assert!(matches!(marked[1], Marked::Done));
}

#[tokio::test]
async fn what_was_changed_before_a_failure_is_told() {
    let (gmail, client) = mailbox().await;
    let ids = mails(&gmail, 2001);
    gmail.fail("batchModify", 1, Fault::Slow(Duration::ZERO));
    gmail.fail("batchModify", 1, Fault::throttled(3_600));
    let marked = client
        .change_labels(&ids, &LabelChange::archive())
        .await
        .unwrap();
    assert_eq!((marked.len(), done(&marked)), (2001, 1000));
    for (id, marked) in ids.iter().zip(&marked) {
        let is_archived = !gmail.message(id).unwrap().labels.contains("INBOX");
        assert_eq!(is_archived, matches!(marked, Marked::Done));
        if let Marked::Failed(error) = marked {
            assert_eq!(error.kind(), ErrorKind::Throttled);
        }
    }
    // When nothing was changed at all, that is the error.
    gmail.fail("batchModify", 1, Fault::throttled(3_600));
    let error = client.change_labels(&ids, &LabelChange::archive()).await;
    assert_eq!(error.unwrap_err().kind(), ErrorKind::Throttled);
}

/// A request about many can fail for one of them, whatever Gmail calls it: then each is asked for by itself.
#[tokio::test]
async fn one_message_that_fails_all_is_left_behind_alone() {
    for (status, reason) in [
        (403, "forbidden"),
        (500, "backendError"),
        (503, "backendError"),
    ] {
        let (gmail, client) = mailbox().await;
        let ids = mails(&gmail, 12);
        let part = format!("{}/modify", ids[4]);
        for part in ["batchModify", &part] {
            gmail.fail(part, 100, Fault::status(status, reason));
        }
        let change = LabelChange::archive();
        let marked = client.change_labels(&ids, &change).await.unwrap();
        assert_eq!(done(&marked), 11, "{status}");
        assert!(matches!(marked[4], Marked::Failed(_)), "{status}");
    }
}

/// The same for messages that go one by one: they travel 25 at a time.
#[tokio::test]
async fn a_batch_that_fails_does_not_hide_the_one_before() {
    let (gmail, client) = mailbox().await;
    let ids = mails(&gmail, 60);
    gmail.fail("POST batch", 1, Fault::Slow(Duration::ZERO));
    gmail.fail("POST batch", 1, Fault::status(403, "forbidden"));
    let marked = client.trash(&ids).await.unwrap();
    assert_eq!((marked.len(), done(&marked)), (60, 25));
    for (id, marked) in ids.iter().zip(&marked) {
        let is_in_the_bin = gmail.message(id).unwrap().labels.contains("TRASH");
        assert_eq!(is_in_the_bin, matches!(marked, Marked::Done));
    }
    // One of a batch is asked again, and that fails: the others are done.
    gmail.fail("POST batch", 1, Fault::Slow(Duration::ZERO));
    gmail.fail("POST batch", 1, Fault::status(403, "forbidden"));
    gmail.fail(&format!("{}/untrash", ids[0]), 1, Fault::status(500, ""));
    let marked = client.untrash(&ids[..3]).await.unwrap();
    assert!(matches!(
        marked[..],
        [Marked::Failed(_), Marked::Done, Marked::Done]
    ));
    // The same for more than ten whose request for all was refused.
    gmail.fail("batchModify", 1, Fault::status(400, "invalidArgument"));
    gmail.fail("POST batch", 1, Fault::Slow(Duration::ZERO));
    gmail.fail("POST batch", 1, Fault::status(403, "forbidden"));
    let marked = client
        .change_labels(&ids, &LabelChange::starred(true))
        .await
        .unwrap();
    assert_eq!((marked.len(), done(&marked)), (60, 25));
}

#[tokio::test]
async fn messages_go_into_the_bin_and_come_back() {
    let (gmail, client) = mailbox().await;
    let ids = mails(&gmail, 2);
    assert_eq!(done(&client.trash(&ids).await.unwrap()), 2);
    assert!(gmail.message(&ids[0]).unwrap().labels.contains("TRASH"));
    assert_eq!(gmail.units(), 40);
    assert_eq!(done(&client.untrash(&ids).await.unwrap()), 2);
    assert!(!gmail.message(&ids[0]).unwrap().labels.contains("TRASH"));
    // Nothing here deletes for good.
    assert_eq!(gmail.messages().len(), 2);
    assert_eq!(count(&gmail, "DELETE"), 0);
}

#[tokio::test]
async fn the_automatic_reply_is_read_and_set() {
    let (_gmail, client) = mailbox().await;
    assert_eq!(client.vacation().await.unwrap(), Vacation::default());
    let mut vacation = Vacation::default();
    vacation.is_on = true;
    vacation.html = "<p>Away</p>".to_owned();
    assert_eq!(client.set_vacation(&vacation).await.unwrap(), vacation);
    assert_eq!(client.vacation().await.unwrap(), vacation);
}

#[tokio::test]
async fn filters_are_made_and_deleted() {
    let (gmail, client) = mailbox().await;
    assert_eq!(client.filters().await.unwrap(), []);
    let mut criteria = FilterCriteria::default();
    criteria.from = "news@example.com".to_owned();
    let mut action = FilterAction::default();
    action.remove.push(SystemLabel::Inbox.id());
    let filter = client.create_filter(&criteria, &action).await.unwrap();
    assert_eq!(
        client.filters().await.unwrap(),
        std::slice::from_ref(&filter)
    );
    client.delete_filter(&filter.id).await.unwrap();
    client.delete_filter(&filter.id).await.unwrap();
    assert_eq!(client.filters().await.unwrap(), []);
    // A lost answer leaves it open, and it is not made twice.
    gmail.fail("POST settings/filters", 1, Fault::LostAnswer);
    let error = client.create_filter(&criteria, &action).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
    assert_eq!(client.filters().await.unwrap().len(), 1);
}

#[tokio::test]
async fn addresses_to_send_from_are_read() {
    let (_gmail, client) = mailbox().await;
    let addresses = client.send_as().await.unwrap();
    assert!(addresses[0].is_primary && addresses[0].is_usable);
    assert_eq!(addresses[0].signature, "<div>Ada</div>");
    assert!(!addresses[1].is_usable);
}

#[tokio::test]
async fn settings_need_a_permission_of_their_own() {
    let gmail = FakeGmail::start().await;
    let session = GoogleSession::new(
        GoogleAuthenticator::new(SignInConfig::default().with_accounts(gmail.accounts())).unwrap(),
        gmail.client(),
        session::account(),
        gmail.signed_in_before(&[scope::GMAIL]),
        session::Memory::default(),
    );
    let client = GmailClient::new(common::config(&gmail), session).unwrap();
    client.vacation().await.unwrap();
    let error = client.set_vacation(&Vacation::default()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::PermissionMissing);
}
