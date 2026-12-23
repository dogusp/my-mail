//! The history, its end, and the inventory that follows it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{count, mailbox};
use my_mail_gmail::AccessTokens;
use my_mail_gmail::fake::{FakeGmail, Fault};
use my_mail_gmail::{
    ErrorKind, GmailClient, HistoryId, LabelId, ListQuery, MessageChange, MessageId, SystemLabel,
};
use my_mail_model::Timestamp;

/// What my-mail would keep: each message with its labels.
type Store = BTreeMap<MessageId, BTreeSet<LabelId>>;

fn truth(gmail: &FakeGmail) -> Store {
    gmail
        .messages()
        .into_iter()
        .map(|message| {
            let labels = message
                .labels
                .iter()
                .filter_map(|label| LabelId::new(label));
            (message.id, labels.collect())
        })
        .collect()
}

/// Follows the history as the sync will.
async fn follow<T: AccessTokens>(
    client: &GmailClient<T>,
    store: &mut Store,
    since: HistoryId,
) -> HistoryId {
    let changes = client.changes_since(since).await.unwrap();
    let mut fetch = Vec::new();
    for (id, change) in changes.messages {
        match change {
            MessageChange::Arrived | MessageChange::Look => fetch.push(id),
            MessageChange::Gone => {
                store.remove(&id);
            }
            MessageChange::Labels { added, removed } => {
                let labels = store.get_mut(&id).unwrap();
                labels.retain(|label| !removed.contains(label));
                labels.extend(added);
            }
        }
    }
    for (id, message) in fetch
        .iter()
        .zip(client.message_labels(&fetch).await.unwrap())
    {
        match message {
            Some(message) => store.insert(id.clone(), message.labels.into_iter().collect()),
            None => store.remove(id),
        };
    }
    changes.cursor
}

/// Does what an inventory says, as the sync will, and gives the next cursor. Only messages that are
/// new or in doubt are read.
async fn resync<T: AccessTokens>(
    gmail: &FakeGmail,
    client: &GmailClient<T>,
    store: &mut Store,
    labels: &[LabelId],
) -> HistoryId {
    let inventory = client.inventory(labels, None).await.unwrap();
    let _ = gmail.take_asked();
    let mut difference = inventory.compare(store.clone());
    let read = difference.new.len() + difference.doubtful.len();
    let new: Vec<MessageId> = difference.new.iter().map(|new| new.id.clone()).collect();
    for message in client
        .message_labels(&new)
        .await
        .unwrap()
        .into_iter()
        .flatten()
    {
        store.insert(message.id, message.labels.into_iter().collect());
    }
    for (id, labels) in difference.labelled {
        store.get_mut(&id).unwrap().extend(labels);
    }
    while !difference.doubtful.is_empty() {
        let looked = client.look_at(&mut difference.doubtful).await.unwrap();
        for id in looked.gone {
            store.remove(&id);
        }
        for message in looked.there {
            store.insert(message.id, message.labels.into_iter().collect());
        }
    }
    assert_eq!(count(gmail, "GET messages/"), read);
    inventory.cursor()
}

fn inbox(ids: &[MessageId]) -> Store {
    let labels = BTreeSet::from([SystemLabel::Inbox.id(), SystemLabel::Unread.id()]);
    ids.iter().map(|id| (id.clone(), labels.clone())).collect()
}

#[tokio::test]
async fn what_changed_is_followed_from_a_cursor() {
    let (gmail, client) = mailbox().await;
    gmail.page_size(2);
    let kept = gmail.deliver_text("bob@example.com", "1", "x");
    let mut store = truth(&gmail);
    let cursor = client.profile().await.unwrap().history_id;

    let new = gmail.deliver_text("bob@example.com", "2", "x");
    let short = gmail.deliver_text("bob@example.com", "3", "x");
    gmail.relabel(&kept, &["STARRED"], &["UNREAD"]);
    gmail.relabel(&kept, &["TRASH"], &["INBOX", "STARRED"]);
    gmail.relabel(&new, &[], &["UNREAD"]);
    gmail.delete(&short);
    let cursor = follow(&client, &mut store, cursor).await;
    assert_eq!(store, truth(&gmail));
    assert_eq!(cursor, gmail.history_id());
    assert!(count(&gmail, "GET history") > 1);

    // Nothing new: nothing to do, and the cursor stays.
    let quiet = client.changes_since(cursor).await.unwrap();
    assert_eq!((quiet.cursor, quiet.messages), (cursor, Vec::new()));
}

#[tokio::test]
async fn an_expired_history_leads_to_an_inventory_that_loses_nothing() {
    let (gmail, client) = mailbox().await;
    gmail.page_size(3);
    let work = gmail.add_label("Work");
    let old: Vec<MessageId> = (0..5)
        .map(|n| gmail.deliver_text("bob@example.com", &n.to_string(), "x"))
        .collect();
    let mut store = truth(&gmail);
    let cursor = client.profile().await.unwrap().history_id;

    gmail.relabel(&old[1], &[work.as_str()], &["UNREAD"]);
    gmail.relabel(&old[2], &["TRASH"], &["INBOX"]);
    gmail.delete(&old[3]);
    let new = gmail.deliver_text("bob@example.com", "new", "x");
    gmail.expire_history();
    let error = client.changes_since(cursor).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::HistoryExpired);

    let labels: Vec<LabelId> = client
        .labels()
        .await
        .unwrap()
        .into_iter()
        .map(|label| label.id)
        .collect();
    let cursor = resync(&gmail, &client, &mut store, &labels).await;
    assert_eq!(store, truth(&gmail));
    assert!(store.contains_key(&new));

    // From its cursor on the history works again.
    gmail.relabel(&old[0], &["STARRED"], &[]);
    follow(&client, &mut store, cursor).await;
    assert_eq!(store, truth(&gmail));
}

/// Whatever a list leaves out, no message is removed and no label taken off because of it.
#[tokio::test]
async fn an_empty_answer_removes_nothing() {
    let labels = [SystemLabel::Inbox.id(), SystemLabel::Unread.id()];
    for body in [
        "{}",
        r#"{"resultSizeEstimate":0}"#,
        r#"{"messages":[],"resultSizeEstimate":5}"#,
    ] {
        // Every list once, and every list always.
        for times in [1, 3, 99] {
            let (gmail, client) = mailbox().await;
            let ids: Vec<MessageId> = (0..5)
                .map(|n| gmail.deliver_text("bob@example.com", &n.to_string(), "x"))
                .collect();
            let mut store = inbox(&ids);
            gmail.fail("GET messages?", times, Fault::Body(body.to_owned()));
            resync(&gmail, &client, &mut store, &labels).await;
            assert_eq!(store, truth(&gmail), "{body} {times}");
        }
    }
}

#[tokio::test]
async fn a_message_in_doubt_is_gone_only_when_gmail_says_so() {
    let (gmail, client) = mailbox().await;
    let there = gmail.deliver_text("bob@example.com", "1", "x");
    let gone = MessageId::new("ffff").unwrap();
    let binned = MessageId::new("fffe").unwrap();
    let inventory = client
        .inventory(&[SystemLabel::Inbox.id()], None)
        .await
        .unwrap();
    let mut difference = inventory.compare(inbox(&[there, gone.clone(), binned.clone()]));
    assert_eq!(difference.doubtful.len(), 2);

    // A failure is no answer: all of them stay in doubt.
    gmail.fail(gone.as_str(), 1, Fault::status(403, "forbidden"));
    assert!(client.look_at(&mut difference.doubtful).await.is_err());
    assert_eq!(difference.doubtful.len(), 2);

    let body = format!(r#"{{"id":"{binned}","labelIds":["TRASH"]}}"#);
    gmail.fail(binned.as_str(), 1, Fault::Body(body));
    let looked = client.look_at(&mut difference.doubtful).await.unwrap();
    assert_eq!(looked.gone, [gone]);
    assert_eq!(looked.there[0].id, binned);
    assert!(looked.there[0].has(SystemLabel::Trash));
    assert!(difference.doubtful.is_empty());
}

/// How often all messages were listed.
fn readings(gmail: &FakeGmail) -> usize {
    gmail
        .take_asked()
        .iter()
        .filter(|asked| asked.path.starts_with("messages?") && !asked.path.contains("labelIds"))
        .count()
}

#[tokio::test]
async fn lists_are_read_until_they_agree_and_nothing_left_them() {
    let (gmail, client) = mailbox().await;
    let id = gmail.deliver_text("bob@example.com", "1", "x");
    let labels = [SystemLabel::Inbox.id()];
    assert!(client.inventory(&labels, None).await.unwrap().is_complete());
    assert_eq!(readings(&gmail), 2);

    // The first reading lacked everything, so the second had more, and a third is needed.
    gmail.fail("GET messages?", 2, Fault::Body("{}".to_owned()));
    let inventory = client.inventory(&labels, None).await.unwrap();
    assert!(inventory.is_complete());
    assert_eq!(inventory.compare(Store::new()).new.len(), 1);
    // The fake does not count the reading it was made to answer wrongly.
    assert_eq!(readings(&gmail), 2);

    let now = gmail.history_id();
    let off = r#""labelsRemoved":[{"message":{"id":"new"},"labelIds":["INBOX"]}]"#;
    for left in [
        off.to_owned(),
        r#""messagesDeleted":[{"message":{"id":"old"}}]"#.to_owned(),
        // It came and was archived: the sum of it is only "arrived".
        format!(r#""messagesAdded":[{{"message":{{"id":"new"}}}}]}},{{"id":"2",{off}"#),
    ] {
        let body = format!(r#"{{"historyId":"{now}","history":[{{"id":"1",{left}}}]}}"#);
        gmail.fail("GET history", 1, Fault::Body(body.clone()));
        assert!(client.inventory(&labels, None).await.unwrap().is_complete());
        assert_eq!(readings(&gmail), 3, "{left}");
        // A mailbox that never rests is said to be one.
        gmail.fail("GET history", 3, Fault::Body(body));
        let inventory = client.inventory(&labels, None).await.unwrap();
        assert!(!inventory.is_complete());
        assert_eq!(readings(&gmail), 4, "{left}");
        assert!(
            inventory
                .compare(inbox(std::slice::from_ref(&id)))
                .doubtful
                .is_empty()
        );
    }
    // An arrival moves nothing out of reach.
    let body = format!(
        r#"{{"historyId":"{now}","history":[{{"id":"1","messagesAdded":[{{"message":{{"id":"new"}}}}]}}]}}"#
    );
    gmail.fail("GET history", 1, Fault::Body(body));
    assert!(client.inventory(&labels, None).await.unwrap().is_complete());
    assert_eq!(readings(&gmail), 2);
}

/// New mail came and was archived while the inbox was listed, and an old message slipped between the
/// pages.
#[tokio::test]
async fn an_old_message_that_slips_between_the_pages_keeps_its_place() {
    let (gmail, client) = mailbox().await;
    let ids: Vec<MessageId> = (0..4)
        .map(|n| gmail.deliver_text("bob@example.com", &n.to_string(), "x"))
        .collect();
    let mut store = inbox(&ids);
    let page = format!(
        r#"{{"messages":[{{"id":"{}"}},{{"id":"{}"}}]}}"#,
        ids[3], ids[0]
    );
    gmail.fail("labelIds=INBOX", 9, Fault::Body(page));
    resync(&gmail, &client, &mut store, &[SystemLabel::Inbox.id()]).await;
    assert_eq!(store, truth(&gmail));
}

/// What happens between two pages may be told by neither, so the next round begins at the lowest.
#[tokio::test]
async fn the_cursor_is_the_lowest_a_page_named() {
    for pages in [["2100", "2200"], ["2200", "2100"]] {
        let (gmail, client) = mailbox().await;
        let first = format!(r#"{{"historyId":"{}","nextPageToken":"b"}}"#, pages[0]);
        gmail.fail("GET history", 1, Fault::Body(first));
        let second = format!(r#"{{"historyId":"{}"}}"#, pages[1]);
        gmail.fail("pageToken=b", 1, Fault::Body(second));
        let changes = client.changes_since(HistoryId::new(2000)).await.unwrap();
        assert_eq!(changes.cursor, HistoryId::new(2100));
    }
}

#[tokio::test]
async fn an_inventory_of_recent_mail_leaves_the_rest_out() {
    let (gmail, client) = mailbox().await;
    gmail.deliver_text("bob@example.com", "1", "x");
    let later = Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 60_000);
    let labels = [SystemLabel::Inbox.id()];
    let inventory = client.inventory(&labels, Some(later)).await.unwrap();
    let difference = inventory.compare(Store::new());
    assert_eq!(difference.new.len(), 0);
}

#[tokio::test]
async fn a_history_that_fails_half_way_gives_no_cursor() {
    let (gmail, client) = mailbox().await;
    gmail.page_size(1);
    let cursor = gmail.history_id();
    for _ in 0..3 {
        gmail.deliver_text("bob@example.com", "1", "x");
    }
    gmail.fail("pageToken=page-2", 1, Fault::status(400, "badRequest"));
    assert!(client.changes_since(cursor).await.is_err());
    // The same round again tells everything.
    assert_eq!(
        client.changes_since(cursor).await.unwrap().messages.len(),
        3
    );
}

#[tokio::test]
async fn a_history_that_would_run_backwards_keeps_the_cursor() {
    let (gmail, client) = mailbox().await;
    gmail.fail(
        "GET history",
        1,
        Fault::Body(r#"{"historyId":"5"}"#.to_owned()),
    );
    let changes = client.changes_since(HistoryId::new(2000)).await.unwrap();
    assert_eq!(changes.cursor, HistoryId::new(2000));
}

#[tokio::test]
async fn mail_that_moves_between_pages_is_listed_once() {
    let (gmail, client) = mailbox().await;
    let page = |ids: &str, next: &str| Fault::Body(format!(r#"{{"messages":[{ids}]{next}}}"#));
    gmail.fail(
        "GET messages",
        1,
        page(r#"{"id":"1"},{"id":"2"}"#, r#","nextPageToken":"a""#),
    );
    gmail.fail("pageToken=a", 1, page(r#"{"id":"2"},{"id":"3"}"#, ""));
    let all = client.all_messages(&ListQuery::all()).await.unwrap();
    let ids: Vec<&str> = all.iter().map(|message| message.id.as_str()).collect();
    assert_eq!(ids, ["1", "2", "3"]);
}
