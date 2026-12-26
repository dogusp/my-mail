use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::PathBuf;

use my_mail_model::{DeltaCursor, FolderId, RemoteMessage, Subject};
use proptest::prelude::*;

use super::*;
use crate::testing::{in_conversation, person, remote_folder, remote_message};
use crate::{
    FolderChange, FolderPage, InvitationAnswer, KeptReplies, MessageChange, MessagePage,
    PendingAnswer, ToFetch,
};

const DAY: i64 = 86_400_000;

struct Bench {
    store: Store,
    directory: tempfile::TempDir,
    account: AccountId,
    inbox: FolderId,
}

impl Bench {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let account = add_account(&store, 1).await;
        let inbox = add_folder(&store, account, "inbox", FolderRole::Inbox).await;
        Self {
            store,
            directory,
            account,
            inbox,
        }
    }

    async fn write(&self, folder: FolderId, changes: Vec<MessageChange>) -> Vec<MessageId> {
        let page = MessagePage {
            changes,
            cursor: DeltaCursor::Done("delta".parse().unwrap()),
        };
        let applied = self.store.apply_message_page(folder, page).await.unwrap();
        [applied.added, applied.changed].concat()
    }

    async fn message(&self, message: RemoteMessage) -> MessageId {
        self.write(self.inbox, vec![MessageChange::Upsert(message)])
            .await[0]
    }

    async fn numbered(&self, count: usize) -> Vec<MessageId> {
        let mut ids = Vec::new();
        for n in 0..count {
            ids.push(self.message(recent(&format!("m-{n}"))).await);
        }
        ids
    }

    async fn keep(&self, id: MessageId, body: KeptBody) -> Keeping {
        let revision = self.revision(id).await;
        self.store
            .keep_body(id, revision, Arc::new(body))
            .await
            .unwrap()
    }

    async fn revision(&self, id: MessageId) -> BodyRevision {
        self.store
            .message_to_read(id)
            .await
            .unwrap()
            .unwrap()
            .revision
    }

    async fn content(&self, id: MessageId) -> Option<String> {
        Some(self.store.body(id).await.unwrap()?.0.content)
    }

    async fn sql(&self, sql: &'static str) {
        self.store
            .call(move |connection, _| {
                connection.execute_batch(sql).unwrap();
                Ok(())
            })
            .await
            .unwrap();
    }

    /// How many bytes are kept, by the database.
    async fn bytes(&self) -> u64 {
        self.store.space().await.unwrap()[0].1
    }

    /// The files of contents on the disk.
    fn files(&self) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let mut open = vec![self.directory.path().join("bodies")];
        while let Some(directory) = open.pop() {
            for entry in fs::read_dir(directory).into_iter().flatten() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    open.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        files
    }
}

async fn add_account(store: &Store, number: u8) -> AccountId {
    use my_mail_model::{AppRegistration, IdentityKey, NewAccount, ObjectId};
    let mut bytes = [0x44; 16];
    bytes[15] = number;
    let new = NewAccount::microsoft(
        IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: ObjectId::from_bytes(bytes).unwrap(),
        },
        format!("User{number}@example.com").parse().unwrap(),
        DisplayName::new("User"),
        AppRegistration::MyMail,
    );
    store.add_account(new).await.unwrap().id
}

async fn add_folder(store: &Store, account: AccountId, name: &str, role: FolderRole) -> FolderId {
    let page = FolderPage {
        changes: vec![FolderChange::Upsert(remote_folder(name, role))],
        cursor: DeltaCursor::Next("folders".parse().unwrap()),
    };
    store.apply_folder_page(account, page).await.unwrap().added[0]
}

fn recent(server_id: &str) -> RemoteMessage {
    remote_message(server_id, Timestamp::now().unix_millis())
}

fn sender(name: &str, address: &str) -> Mailbox {
    Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    }
}

fn text(content: &str) -> KeptBody {
    KeptBody {
        kind: BodyKind::Text,
        content: content.to_owned(),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        web_link: None,
        attachments: Vec::new(),
        meeting: None,
    }
}

fn picture(server_id: &str) -> AttachmentRecord {
    AttachmentRecord {
        server_id: server_id.parse().unwrap(),
        kind: AttachmentKind::File,
        name: "A picture".into(),
        file_name: SafeFileName::new("picture.png"),
        media_type: "image/png".into(),
        size: 12,
        is_inline: true,
        content_id: Some("picture@example.com".into()),
    }
}

fn part(content: &[u8]) -> Arc<Vec<u8>> {
    Arc::new(content.to_vec())
}

#[tokio::test]
async fn a_body_comes_back_as_it_was_kept() {
    let bench = Bench::new().await;
    let id = bench.message(recent("m")).await;
    assert_eq!(bench.store.body(id).await.unwrap(), None);
    assert_eq!(bench.store.without_body(vec![id]).await.unwrap(), [id]);
    let kinds = [
        AttachmentKind::File,
        AttachmentKind::Item,
        AttachmentKind::Link,
        AttachmentKind::Other,
    ];
    let mut body = KeptBody {
        kind: BodyKind::Html,
        reply_to: vec![person("Answers")],
        bcc: vec![person("Hidden"), person("Other")],
        web_link: Some("https://example.com/mail".into()),
        meeting: Some("{}".into()),
        ..text("<p>Grüße</p>")
    };
    for (n, kind) in kinds.into_iter().enumerate() {
        body.attachments.push(AttachmentRecord {
            kind,
            is_inline: n == 0,
            content_id: None,
            ..picture(&format!("a-{n}"))
        });
    }
    assert_eq!(bench.keep(id, body.clone()).await, Keeping::Kept);
    assert_eq!(
        bench.store.body(id).await.unwrap(),
        Some((body.clone(), true))
    );
    assert_eq!(bench.store.without_body(vec![id]).await.unwrap(), []);
    bench.store.keep_meeting(id, "new".into()).await.unwrap();
    body.meeting = Some("new".into());
    assert_eq!(bench.store.body(id).await.unwrap(), Some((body, true)));
    let debug = format!("{:?}", bench.store.body(id).await.unwrap());
    for private in ["Grüße", "Hidden", "picture"] {
        assert!(!debug.contains(private), "{debug}");
    }
}

#[tokio::test]
async fn what_the_text_said_of_a_meeting_is_kept() {
    let bench = Bench::new().await;
    let id = bench.message(recent("m")).await;
    bench.keep(id, text("one")).await;
    let marked = async || {
        let row = bench.store.message_to_read(id).await.unwrap().unwrap();
        row.message.meeting
    };
    assert_eq!(marked().await, None);
    let mark = |meeting| bench.store.mark_meeting(id, meeting);
    assert!(mark(MeetingMessage::Notice).await.unwrap());
    assert!(!mark(MeetingMessage::Notice).await.unwrap());
    assert!(mark(MeetingMessage::Request).await.unwrap());
    // The text that said it is no older for that.
    assert!(bench.store.body(id).await.unwrap().unwrap().1);
    // A page that knows nothing of it takes nothing away, and one that knows is believed.
    let mut read = recent("m");
    read.read = !read.read;
    bench.message(read.clone()).await;
    assert_eq!(marked().await, Some(MeetingMessage::Request));
    read.meeting = Some(MeetingMessage::Response);
    bench.message(read).await;
    assert_eq!(marked().await, Some(MeetingMessage::Response));
    // One that is not here any more is no news.
    let gone = MessageId::from_raw(id.raw() + 1).unwrap();
    let marked = bench.store.mark_meeting(gone, MeetingMessage::Request);
    assert!(!marked.await.unwrap());
}

#[tokio::test]
async fn only_news_of_the_body_make_it_old() {
    let bench = Bench::new().await;
    let id = bench.message(recent("m")).await;
    bench.keep(id, text("one")).await;
    let current = async || bench.store.body(id).await.unwrap().unwrap().1;
    // Read elsewhere: the body is the same.
    let mut read = recent("m");
    read.read = false;
    bench.message(read).await;
    assert!(current().await);
    let mut renamed = recent("m");
    renamed.subject = Subject::new("Another subject");
    bench.message(renamed.clone()).await;
    assert!(!current().await);
    assert_eq!(bench.store.without_body(vec![id]).await.unwrap(), [id]);
    // A body asked for before the news arrived does not count as current either.
    let before = bench.revision(id).await;
    renamed.draft = true;
    bench.message(renamed.clone()).await;
    bench
        .store
        .keep_body(id, before, Arc::new(text("late")))
        .await
        .unwrap();
    assert!(!current().await);
    // Of a draft, any news may mean another body.
    bench.keep(id, text("draft")).await;
    assert!(current().await);
    bench.message(renamed).await;
    assert!(!current().await);
    assert_eq!(
        bench.content(id).await.unwrap(),
        "draft",
        "shown until the new one is here"
    );
}

#[tokio::test]
async fn a_broken_or_missing_file_is_no_body() {
    let bench = Bench::new().await;
    let ids = bench.numbered(2).await;
    for id in &ids {
        bench.keep(*id, text(&format!("body {}", id.raw()))).await;
    }
    assert_eq!(bench.files().len(), 2);
    for file in bench.files() {
        fs::write(file, "another body").unwrap();
    }
    assert_eq!(bench.content(ids[0]).await, None);
    assert_eq!(
        bench.store.without_body(ids.clone()).await.unwrap(),
        [ids[0]]
    );
    fs::remove_file(&bench.files()[0]).unwrap();
    assert_eq!(bench.content(ids[1]).await, None);
    assert_eq!(bench.bytes().await, 0);
    bench.keep(ids[0], text("again")).await;
    assert_eq!(bench.content(ids[0]).await.unwrap(), "again");
}

#[tokio::test]
async fn equal_contents_share_a_file_until_the_last_is_gone() {
    let bench = Bench::new().await;
    let ids = bench.numbered(2).await;
    for id in &ids {
        bench.keep(*id, text("same")).await;
    }
    assert_eq!(bench.files().len(), 1);
    let gone = MessageChange::Remove("m-0".parse().unwrap());
    bench.write(bench.inbox, vec![gone]).await;
    bench.store.tidy_bodies(None, false).await.unwrap();
    assert_eq!(bench.content(ids[1]).await.unwrap(), "same");
    bench.keep(ids[1], text("different")).await;
    assert_eq!(bench.files().len(), 1);
    assert_eq!(bench.bytes().await, 9);
}

#[tokio::test]
async fn pictures_are_kept_with_their_message() {
    let bench = Bench::new().await;
    let id = bench.message(recent("m")).await;
    let attachment = || "a".parse::<ServerId>().unwrap();
    let keep = async |content: &[u8]| {
        bench
            .store
            .keep_part(id, attachment(), part(content))
            .await
            .unwrap()
    };
    assert_eq!(keep(b"early").await, Keeping::Gone);
    assert_eq!(bench.files(), Vec::<std::path::PathBuf>::new());
    let mut body = text("body");
    body.attachments = vec![picture("a")];
    bench.keep(id, body.clone()).await;
    assert_eq!(bench.store.part(id, attachment()).await.unwrap(), None);
    assert_eq!(keep(b"one").await, Keeping::Kept);
    assert_eq!(keep(b"two").await, Keeping::Kept);
    assert_eq!(bench.files().len(), 2, "the first picture's file went");
    // The body is read again: the picture need not be.
    body.content = "body 2".into();
    bench.keep(id, body).await;
    let kept = bench.store.part(id, attachment()).await.unwrap();
    assert_eq!(kept.unwrap(), b"two");
    bench.keep(id, text("no picture any more")).await;
    assert_eq!(bench.store.part(id, attachment()).await.unwrap(), None);
    assert_eq!(bench.files().len(), 1);
}

#[tokio::test]
async fn mail_older_than_the_chosen_time_goes() {
    let bench = Bench::new().await;
    let now = Timestamp::now().unix_millis();
    let old = bench.message(remote_message("old", now - 100 * DAY)).await;
    let opened = bench
        .message(remote_message("opened", now - 100 * DAY))
        .await;
    let new = bench.message(remote_message("new", now - 80 * DAY)).await;
    for id in [old, opened, new] {
        bench.keep(id, text(&id.raw().to_string())).await;
    }
    bench.sql("UPDATE message_bodies SET used_at = 0").await;
    bench.content(opened).await.unwrap();
    let store = &bench.store;
    let left = async || store.without_body(vec![old, opened, new]).await.unwrap();
    store.tidy_bodies(None, true).await.unwrap();
    assert_eq!(left().await, [], "everything is kept");
    store.tidy_bodies(Some(3), false).await.unwrap();
    assert_eq!(left().await, [old], "what was opened lately stays");
    store.tidy_bodies(Some(3), true).await.unwrap();
    assert_eq!(left().await, [old, opened], "the user chose a shorter time");
    store.tidy_bodies(Some(1), true).await.unwrap();
    assert_eq!(left().await, [old, opened, new]);
    assert_eq!(bench.files(), Vec::<PathBuf>::new());
}

#[tokio::test]
async fn the_space_is_told_by_account_and_given_back() {
    let bench = Bench::new().await;
    let store = &bench.store;
    let other = add_account(store, 2).await;
    let folder = add_folder(store, other, "inbox", FolderRole::Inbox).await;
    assert_eq!(
        store.space().await.unwrap(),
        [(bench.account, 0), (other, 0)]
    );
    assert_eq!(store.free_up().await.unwrap(), 0);
    let ids = bench.numbered(3).await;
    let theirs = bench
        .write(folder, vec![MessageChange::Upsert(recent("m"))])
        .await[0];
    let mut with_file = text("aaaa");
    with_file.attachments = vec![picture("a")];
    bench.keep(ids[0], with_file).await;
    // The same text twice takes the room of one.
    bench.keep(ids[1], text("bb")).await;
    bench.keep(ids[2], text("bb")).await;
    bench.keep(theirs, text("bb")).await;
    let picture = store.keep_part(ids[0], "a".parse().unwrap(), part(b"12345"));
    assert_eq!(picture.await.unwrap(), Keeping::Kept);
    assert_eq!(
        store.space().await.unwrap(),
        [(bench.account, 11), (other, 2)]
    );
    assert_eq!(store.free_up().await.unwrap(), 11);
    assert_eq!(
        store.space().await.unwrap(),
        [(bench.account, 0), (other, 0)]
    );
    assert_eq!(bench.files(), Vec::<PathBuf>::new());
    assert_eq!(bench.content(ids[0]).await, None);
    assert!(store.message(ids[0]).await.unwrap().is_some());
}

#[tokio::test]
async fn what_is_missing_is_fetched_ahead_the_newest_first() {
    let bench = Bench::new().await;
    let store = &bench.store;
    let now = Timestamp::now().unix_millis();
    let message = async |folder, name: &str, days: i64| {
        let message = remote_message(name, now - days * DAY);
        bench
            .write(folder, vec![MessageChange::Upsert(message)])
            .await[0]
    };
    let junk = add_folder(store, bench.account, "junk", FolderRole::JunkEmail).await;
    let sent = add_folder(store, bench.account, "sent", FolderRole::SentItems).await;
    let other = add_account(store, 2).await;
    let elsewhere = add_folder(store, other, "inbox", FolderRole::Inbox).await;
    let first = message(bench.inbox, "first", 1).await;
    let answer = message(sent, "answer", 2).await;
    let files = message(bench.inbox, "files", 3).await;
    let whole = message(bench.inbox, "whole", 4).await;
    let old = message(bench.inbox, "old", 200).await;
    message(junk, "junk", 1).await;
    let theirs = message(elsewhere, "theirs", 1).await;
    let mut body = text("with files");
    body.attachments = vec![picture("a"), picture("b"), {
        let mut link = picture("c");
        link.kind = AttachmentKind::Link;
        link
    }];
    bench.keep(files, body).await;
    let kept = store.keep_part(files, "a".parse().unwrap(), part(b"1"));
    kept.await.unwrap();
    bench.keep(whole, text("whole")).await;
    let missing = async |account, months, before, limit| {
        store
            .to_fetch_ahead(account, months, before, limit)
            .await
            .unwrap()
    };
    let what = |found: &[(Timestamp, ToFetch)]| {
        found
            .iter()
            .map(|(_, what)| what.clone())
            .collect::<Vec<_>>()
    };
    let all = missing(bench.account, Some(3), None, 9).await;
    let expected = [
        ToFetch::Body(first),
        ToFetch::Body(answer),
        ToFetch::Files(files, vec!["b".parse().unwrap()]),
    ];
    assert_eq!(what(&all), expected);
    assert_eq!(
        what(&missing(bench.account, None, None, 9).await).last(),
        Some(&ToFetch::Body(old))
    );
    assert_eq!(
        what(&missing(other, Some(3), None, 9).await),
        [ToFetch::Body(theirs)]
    );
    // Read on after the last one looked at.
    let two = missing(bench.account, Some(3), None, 2).await;
    assert_eq!(what(&two), expected[..2]);
    let after = Some((two[1].0, two[1].1.message()));
    assert_eq!(
        what(&missing(bench.account, Some(3), after, 2).await),
        expected[2..]
    );
    // Freed space is not filled again but with what comes later.
    assert!(!store.freed_within(None).await.unwrap());
    store.free_up().await.unwrap();
    assert!(store.freed_within(None).await.unwrap());
    assert!(store.freed_within(Some(1)).await.unwrap());
    assert!(!store.freed_within(Some(0)).await.unwrap(), "longer ago");
    assert_eq!(missing(bench.account, None, None, 9).await, []);
    let later = bench.message(remote_message("later", now + DAY)).await;
    assert_eq!(
        what(&missing(bench.account, None, None, 9).await),
        [ToFetch::Body(later)]
    );
    store.fetch_ahead_again().await.unwrap();
    assert!(!store.freed_within(None).await.unwrap());
    assert_eq!(missing(bench.account, None, None, 9).await.len(), 6);
}

#[tokio::test]
async fn allowed_senders_are_listed_once_and_come_back_with_undo() {
    let bench = Bench::new().await;
    let store = &bench.store;
    let other = add_account(store, 2).await;
    let mara = Mailbox {
        name: DisplayName::new("Mara"),
        address: ClaimedAddress::new("Mara@Example.com"),
    };
    let nobody = Mailbox {
        name: DisplayName::new("Nobody"),
        address: ClaimedAddress::new(""),
    };
    let list = sender("", "list@example.com");
    store.allow_pictures(bench.account, nobody).await.unwrap();
    store
        .allow_pictures(bench.account, mara.clone())
        .await
        .unwrap();
    bench.sql("UPDATE picture_senders SET allowed_at = 5").await;
    store.allow_pictures(bench.account, list).await.unwrap();
    bench
        .sql("UPDATE picture_senders SET allowed_at = 7 WHERE name = ''")
        .await;
    let again = Mailbox {
        name: DisplayName::new("Mara L."),
        ..mara.clone()
    };
    store.allow_pictures(other, again).await.unwrap();
    bench
        .sql("UPDATE picture_senders SET allowed_at = 6 WHERE name = 'Mara L.'")
        .await;
    let listed = async || {
        let all = store.picture_senders().await.unwrap();
        all.iter()
            .map(|sender| {
                let at = sender.allowed_at.unix_millis();
                (
                    sender.name.to_string(),
                    sender.address.as_str().to_owned(),
                    at,
                )
            })
            .collect::<Vec<_>>()
    };
    let both = [
        (String::new(), "list@example.com".to_owned(), 7),
        ("Mara L.".to_owned(), "mara@example.com".to_owned(), 6),
    ];
    assert_eq!(listed().await, both);
    let blocked = store.block_everywhere(mara.address.clone()).await.unwrap();
    assert!(!format!("{blocked:?}").contains("ara"));
    assert_eq!(listed().await, both[..1]);
    // One of the accounts goes before the undo.
    store.set_removal_pending(other, true).await.unwrap();
    store.remove_account(other).await.unwrap();
    store.allow_again(blocked).await.unwrap();
    assert_eq!(
        listed().await[1],
        ("Mara".to_owned(), "mara@example.com".to_owned(), 5)
    );
    store
        .block_pictures(bench.account, mara.address)
        .await
        .unwrap();
    assert_eq!(listed().await, both[..1]);
}

#[tokio::test]
async fn automatic_replies_are_kept_with_their_account() {
    let bench = Bench::new().await;
    let store = &bench.store;
    assert_eq!(store.kept_replies().await.unwrap(), []);
    let kept = KeptReplies {
        known: Some(("private known".into(), Timestamp::from_unix_millis(4))),
        unsaved: Some("private text".into()),
        turned_off: None,
    };
    assert!(!format!("{kept:?}").contains("private"));
    store
        .keep_replies(bench.account, kept.clone())
        .await
        .unwrap();
    assert_eq!(store.kept_replies().await.unwrap(), [(bench.account, kept)]);
    let less = KeptReplies {
        turned_off: Some("before".into()),
        ..KeptReplies::default()
    };
    store
        .keep_replies(bench.account, less.clone())
        .await
        .unwrap();
    assert_eq!(
        store.kept_replies().await.unwrap(),
        [(bench.account, less.clone())]
    );
    store
        .set_removal_pending(bench.account, true)
        .await
        .unwrap();
    store.remove_account(bench.account).await.unwrap();
    assert_eq!(store.kept_replies().await.unwrap(), []);
    let error = store.keep_replies(bench.account, less).await.unwrap_err();
    assert!(matches!(error, StoreError::NotFound { .. }), "{error:?}");
}

#[tokio::test]
async fn which_accounts_sort_their_mail() {
    let bench = Bench::new().await;
    let store = &bench.store;
    let other = add_account(store, 2).await;
    store.set_sorts_focused(other, false).await.unwrap();
    assert_eq!(
        store.sorts_focused().await.unwrap(),
        [(bench.account, true), (other, false)]
    );
    store.set_sorts_focused(other, true).await.unwrap();
    assert!(store.sorts_focused().await.unwrap()[1].1);
    store.set_removal_pending(other, true).await.unwrap();
    assert_eq!(
        store.sorts_focused().await.unwrap(),
        [(bench.account, true)]
    );
    store.remove_account(other).await.unwrap();
    let error = store.set_sorts_focused(other, true).await.unwrap_err();
    assert!(matches!(error, StoreError::NotFound { .. }), "{error:?}");
}

#[tokio::test]
async fn the_clean_up_finds_what_a_crash_left() {
    let bench = Bench::new().await;
    let id = bench.message(recent("m")).await;
    bench.keep(id, text("kept")).await;
    // Placed, and the row never committed.
    let contents = bench.store.contents();
    let hash = Hash::of(b"left behind");
    contents
        .place(contents.write(b"left behind").unwrap(), hash)
        .unwrap();
    assert_eq!(bench.files().len(), 2);
    bench.store.tidy_bodies(None, false).await.unwrap();
    assert_eq!(bench.files().len(), 1);
    assert_eq!(bench.content(id).await.unwrap(), "kept");
}

#[tokio::test]
async fn a_restart_keeps_the_bodies() {
    let bench = Bench::new().await;
    let id = bench.message(recent("m")).await;
    bench.keep(id, text("kept")).await;
    bench.store.clone().close().await.unwrap();
    assert!(matches!(
        bench.store.body(id).await,
        Err(StoreError::Closed)
    ));
    let store = Store::open(bench.directory.path()).await.unwrap();
    assert_eq!(store.body(id).await.unwrap().unwrap().0.content, "kept");
}

#[tokio::test]
async fn an_account_takes_everything_of_its_own_along() {
    let bench = Bench::new().await;
    let store = &bench.store;
    let id = bench.message(recent("m")).await;
    let other = add_account(store, 2).await;
    let folder = add_folder(store, other, "inbox", FolderRole::Inbox).await;
    let theirs = bench
        .write(folder, vec![MessageChange::Upsert(recent("m"))])
        .await[0];
    bench.keep(id, text("mine")).await;
    bench.keep(theirs, text("theirs")).await;
    let sender = sender("Sender", "sender@example.com");
    for account in [bench.account, other] {
        store.allow_pictures(account, sender.clone()).await.unwrap();
        store.put_answer(answer(account)).await.unwrap();
    }
    store
        .set_removal_pending(bench.account, true)
        .await
        .unwrap();
    store.remove_account(bench.account).await.unwrap();
    assert_eq!(bench.files().len(), 1);
    assert_eq!(bench.content(theirs).await.unwrap(), "theirs");
    assert_eq!(bench.keep_gone(id).await, Keeping::Gone);
    assert_eq!(bench.files().len(), 1);
    assert_eq!(store.pending_answers().await.unwrap(), [answer(other)]);
    let gone = StoreError::NotFound { id: bench.account }.to_string();
    let errors = [
        store
            .allow_pictures(bench.account, sender)
            .await
            .unwrap_err(),
        store.put_answer(answer(bench.account)).await.unwrap_err(),
    ];
    for error in errors {
        assert_eq!(error.to_string(), gone);
    }
}

impl Bench {
    /// Keeps a body for a message that went while it was on its way.
    async fn keep_gone(&self, id: MessageId) -> Keeping {
        self.store
            .keep_body(id, BodyRevision(0), Arc::new(text("late")))
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn what_is_read_of_a_message() {
    let bench = Bench::new().await;
    let mut message = recent("m");
    message.to = (0..5).map(|n| person(&format!("To{n}"))).collect();
    message.cc = vec![person("Copy")];
    let id = bench.message(message.clone()).await;
    let store = &bench.store;
    let read = async || store.message_to_read(id).await.unwrap().unwrap();
    let first = read().await;
    assert_eq!((first.to, first.cc), (message.to, message.cc));
    assert_eq!(first.role, FolderRole::Inbox);
    assert_eq!(first.own, ["user1@example.com"]);
    assert!(!first.pictures_allowed);
    // The address counts, in any case; not its name or its domain, and not in another account.
    let allow = async |address: &str, allow| {
        let sender = sender("Name", address);
        if allow {
            store.allow_pictures(bench.account, sender).await.unwrap();
        } else {
            let blocked = store.block_pictures(bench.account, sender.address);
            blocked.await.unwrap();
        }
    };
    allow("example.com", true).await;
    allow("Sender", true).await;
    allow("", true).await;
    assert!(!read().await.pictures_allowed);
    allow("SENDER@Example.com", true).await;
    allow("sender@example.com", true).await;
    assert!(read().await.pictures_allowed);
    allow("Sender@example.com", false).await;
    assert!(!read().await.pictures_allowed);
    let none = MessageId::from_raw(999).unwrap();
    assert_eq!(store.message_to_read(none).await.unwrap(), None);
    assert_eq!(store.without_body(vec![none]).await.unwrap(), []);
}

#[tokio::test]
async fn a_conversation_has_the_answers_too() {
    let bench = Bench::new().await;
    let store = &bench.store;
    let sent = add_folder(store, bench.account, "sent", FolderRole::SentItems).await;
    let deleted = add_folder(store, bench.account, "deleted", FolderRole::DeletedItems).await;
    let other = add_account(store, 2).await;
    let elsewhere = add_folder(store, other, "inbox", FolderRole::Inbox).await;
    let mut ids = HashMap::new();
    for (folder, name, at) in [
        (bench.inbox, "first", 1),
        (sent, "answer", 2),
        (bench.inbox, "last", 3),
        (deleted, "deleted", 4),
        (elsewhere, "not ours", 5),
    ] {
        let message = in_conversation(remote_message(&name.replace(' ', "-"), at), "talk");
        let id = bench
            .write(folder, vec![MessageChange::Upsert(message)])
            .await[0];
        ids.insert(name, id);
    }
    bench.message(recent("alone")).await;
    let read = async |folder: FolderId| {
        store
            .conversation_to_read(ConversationKey {
                place: folder.into(),
                conversation: "talk".parse().unwrap(),
            })
            .await
            .unwrap()
    };
    let named = |names: &[&str]| names.iter().map(|name| ids[name]).collect::<Vec<_>>();
    let inbox = read(bench.inbox).await;
    let listed = |parts: &[ConversationPart]| parts.iter().map(|part| part.id).collect::<Vec<_>>();
    assert_eq!(listed(&inbox), named(&["last", "answer", "first"]));
    assert!(inbox.iter().all(|part| !part.kept && part.from.is_some()));
    assert_eq!(inbox[0].received_at.unix_millis(), 3);
    assert_eq!(read(deleted).await.len(), 4, "opened from Deleted Items");
    assert_eq!(listed(&read(elsewhere).await), named(&["not ours"]));
    let gone = FolderId::from_raw(999).unwrap();
    assert_eq!(read(gone).await, []);
    bench.keep(ids["answer"], text("kept")).await;
    let kept: Vec<_> = read(bench.inbox)
        .await
        .iter()
        .map(|part| part.kept)
        .collect();
    assert_eq!(kept, [false, true, false]);
}

fn answer(account: AccountId) -> PendingAnswer {
    PendingAnswer {
        account,
        event: "event".parse().unwrap(),
        message: MessageId::from_raw(1).unwrap(),
        answer: InvitationAnswer::Tentative,
        before: Some(InvitationAnswer::Accepted),
        propose: Some((
            Timestamp::from_unix_millis(5),
            Timestamp::from_unix_millis(6),
        )),
        comment: "private words".into(),
        due_at: Timestamp::from_unix_millis(10),
        asked_at: None,
    }
}

#[tokio::test]
async fn answers_wait_and_the_newest_counts() {
    let bench = Bench::new().await;
    let store = &bench.store;
    let first = answer(bench.account);
    store.put_answer(first.clone()).await.unwrap();
    let later = PendingAnswer {
        answer: InvitationAnswer::Declined,
        before: None,
        propose: None,
        asked_at: Some(Timestamp::from_unix_millis(20)),
        ..first
    };
    store.put_answer(later.clone()).await.unwrap();
    let accepted = PendingAnswer {
        event: "another".parse().unwrap(),
        answer: InvitationAnswer::Accepted,
        due_at: Timestamp::from_unix_millis(1),
        ..later.clone()
    };
    store.put_answer(accepted.clone()).await.unwrap();
    assert_eq!(
        store.pending_answers().await.unwrap(),
        [accepted, later.clone()]
    );
    assert!(!format!("{later:?}").contains("private"));
    let another = "another".parse().unwrap();
    store.drop_answer(bench.account, another).await.unwrap();
    assert_eq!(store.pending_answers().await.unwrap(), [later]);
}

#[derive(Debug, Clone)]
enum Step {
    Keep(usize, u8, u16),
    Part(usize, u8, u16),
    Read(usize),
    Remove(usize),
    FreeUp,
    Tidy,
    Break(usize),
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let message = 0..5_usize;
    prop::collection::vec(
        prop_oneof![
            6 => (message.clone(), 0..4_u8, 0..600_u16).prop_map(|(m, c, s)| Step::Keep(m, c, s)),
            3 => (message.clone(), 0..4_u8, 0..600_u16).prop_map(|(m, c, s)| Step::Part(m, c, s)),
            3 => message.clone().prop_map(Step::Read),
            1 => message.prop_map(Step::Remove),
            1 => Just(Step::FreeUp),
            1 => Just(Step::Tidy),
            1 => (0..8_usize).prop_map(Step::Break),
        ],
        1..40,
    )
}

/// What `kind` and `size` make: often the same for two messages.
fn made(kind: u8, size: u16) -> String {
    char::from(b'a' + kind).to_string().repeat(size.into())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whatever happens: a message never gets anything but what was last kept for it,
    /// and there is exactly one file for each content there is a row for.
    #[test]
    fn the_cache_keeps_its_promises(steps in steps()) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let bench = Bench::new().await;
            let ids = bench.numbered(5).await;
            let attachment = || "a".parse::<ServerId>().unwrap();
            let mut bodies: BTreeMap<usize, String> = BTreeMap::new();
            let mut parts: BTreeMap<usize, String> = BTreeMap::new();
            let mut broken = false;
            for step in steps {
                match step {
                    Step::Keep(m, kind, size) => {
                        let mut body = text(&made(kind, size));
                        body.attachments = vec![picture("a")];
                        let kept = bench
                            .store
                            .keep_body(ids[m], BodyRevision(0), Arc::new(body))
                            .await
                            .unwrap();
                        if kept == Keeping::Kept {
                            bodies.insert(m, made(kind, size));
                        }
                    }
                    Step::Part(m, kind, size) => {
                        let content = made(kind, size);
                        let kept = bench
                            .store
                            .keep_part(ids[m], attachment(), part(content.as_bytes()))
                            .await
                            .unwrap();
                        if kept == Keeping::Kept {
                            parts.insert(m, content);
                        }
                    }
                    Step::Read(m) => {
                        bench.store.body(ids[m]).await.unwrap();
                    }
                    Step::Remove(m) => {
                        let gone = MessageChange::Remove(format!("m-{m}").parse().unwrap());
                        bench.write(bench.inbox, vec![gone]).await;
                        bench.store.tidy_bodies(None, false).await.unwrap();
                        prop_assert_eq!(bench.content(ids[m]).await, None);
                        bodies.remove(&m);
                        parts.remove(&m);
                    }
                    Step::FreeUp => {
                        let before = bench.bytes().await;
                        prop_assert_eq!(bench.store.free_up().await.unwrap(), before);
                        prop_assert_eq!(bench.bytes().await, 0);
                        bodies.clear();
                        parts.clear();
                    }
                    Step::Tidy => bench.store.tidy_bodies(None, false).await.unwrap(),
                    Step::Break(n) => {
                        if let Some(file) = bench.files().get(n) {
                            fs::write(file, "broken").unwrap();
                            broken = true;
                        }
                    }
                }
                let bytes = bench.bytes().await;
                let files = bench.files();
                let names: HashSet<_> = files.iter().collect();
                prop_assert_eq!(names.len(), files.len());
                if !broken {
                    let on_disk: u64 = files.iter().map(|f| fs::metadata(f).unwrap().len()).sum();
                    prop_assert_eq!(on_disk, bytes);
                }
                for (m, id) in ids.iter().enumerate() {
                    if let Some(content) = bench.content(*id).await {
                        prop_assert_eq!(Some(&content), bodies.get(&m));
                    }
                    if let Some(content) = bench.store.part(*id, attachment()).await.unwrap() {
                        let kept = parts.get(&m).map(String::as_bytes);
                        prop_assert_eq!(Some(content.as_slice()), kept);
                    }
                }
            }
            Ok(())
        })?;
    }
}

mod protected {
    use my_mail_model::{MessageProtection, Preview};

    use super::*;
    use crate::OpenedNote;

    const SOURCE: &[u8] = b"Subject: ...\r\n\r\nclosed";

    fn note(subject: Option<&str>, key: Option<u8>) -> OpenedNote {
        OpenedNote {
            protection: MessageProtection::Encrypted,
            subject: subject.map(Subject::new),
            hides_subject: subject.is_some(),
            key: key.map(|key| vec![key]),
        }
    }

    impl Bench {
        async fn keep_closed(&self, id: MessageId, source: &[u8]) -> Keeping {
            let revision = self.revision(id).await;
            let source = Arc::new(source.to_vec());
            let body = Arc::new(text("closed"));
            let kept = self
                .store
                .keep_protected_body(id, revision, body, source)
                .await;
            kept.unwrap()
        }

        async fn summary(&self, id: MessageId) -> MessageSummary {
            self.store
                .message_to_read(id)
                .await
                .unwrap()
                .unwrap()
                .message
        }
    }

    #[tokio::test]
    async fn a_message_stays_as_it_came_for_as_long_as_its_body() {
        let bench = Bench::new().await;
        let id = bench.message(recent("m")).await;
        assert_eq!(bench.store.source(id).await.unwrap(), None);
        assert_eq!(bench.keep_closed(id, SOURCE).await, Keeping::Kept);
        assert_eq!(
            bench.store.source(id).await.unwrap().as_deref(),
            Some(SOURCE)
        );
        let bytes = (SOURCE.len() + "closed".len()) as u64;
        assert_eq!(bench.store.space().await.unwrap(), [(bench.account, bytes)]);
        bench.store.tidy_bodies(None, false).await.unwrap();
        assert!(bench.store.source(id).await.unwrap().is_some());

        // Another one in its place, and then a body with nothing protected in it.
        bench.keep_closed(id, b"again").await;
        assert_eq!(
            bench.store.source(id).await.unwrap().as_deref(),
            Some(&b"again"[..])
        );
        bench.keep(id, text("open")).await;
        assert_eq!(bench.store.source(id).await.unwrap(), None);
        assert_eq!(bench.store.space().await.unwrap(), [(bench.account, 4)]);

        let gone = MessageId::from_raw(999).unwrap();
        let revision = bench.revision(id).await;
        let kept =
            bench
                .store
                .keep_protected_body(gone, revision, Arc::new(text("x")), Arc::new(vec![1]));
        assert_eq!(kept.await.unwrap(), Keeping::Gone);
        assert!(
            !bench
                .store
                .note_opened(gone, note(None, None))
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn the_subject_inside_stays_whatever_the_server_says() {
        let bench = Bench::new().await;
        let outside = |subject: &str| RemoteMessage {
            subject: Subject::new(subject),
            preview: Preview::new("MIAGCSqGSIb3DQEHA6CA"),
            protection: Some(MessageProtection::Signed),
            ..recent("m")
        };
        let id = bench.message(outside("...")).await;
        assert_eq!(
            bench.summary(id).await.protection,
            Some(MessageProtection::Signed)
        );
        assert!(!bench.summary(id).await.hides_subject);
        bench.keep_closed(id, SOURCE).await;
        let news = bench
            .store
            .note_opened(id, note(Some("Board minutes"), Some(7)));
        assert!(news.await.unwrap());
        let shown = async || {
            let summary = bench.summary(id).await;
            (
                summary.subject.as_str().to_owned(),
                summary.preview.as_str().to_owned(),
                summary.protection,
                summary.hides_subject,
            )
        };
        let expected = (
            "Board minutes".to_owned(),
            String::new(),
            Some(MessageProtection::Encrypted),
            true,
        );
        assert_eq!(shown().await, expected);
        // The body is as current as before, also when the list says the outer subject again or another one.
        for subject in ["...", "[...]"] {
            bench.message(outside(subject)).await;
            assert_eq!(shown().await, expected);
            assert!(bench.store.body(id).await.unwrap().unwrap().1);
        }
        // Opened again there is nothing new, and one that stays closed takes nothing away.
        let again = bench
            .store
            .note_opened(id, note(Some("Board minutes"), None));
        assert!(!again.await.unwrap());
        assert!(!bench.store.note_opened(id, note(None, None)).await.unwrap());
        assert_eq!(shown().await, expected);
        assert_eq!(bench.store.messages_opened_with(vec![7]).await.unwrap(), 1);
        assert_eq!(bench.store.messages_opened_with(vec![8]).await.unwrap(), 0);
        // Another preview is news of the body, as with any message.
        let other = RemoteMessage {
            preview: Preview::new("other"),
            ..outside("...")
        };
        bench.message(other).await;
        assert!(!bench.store.body(id).await.unwrap().unwrap().1);
    }

    #[tokio::test]
    async fn that_a_subject_is_hidden_is_news_also_when_it_stood_there() {
        let bench = Bench::new().await;
        let id = bench.message(recent("m")).await;
        let own = bench.summary(id).await.subject;
        let opened = |subject: Option<&str>| bench.store.note_opened(id, note(subject, None));
        assert!(opened(None).await.unwrap(), "that it is encrypted");
        assert!(!bench.summary(id).await.hides_subject);
        assert!(opened(Some(own.as_str())).await.unwrap());
        assert!(!opened(Some(own.as_str())).await.unwrap());
        let summary = bench.summary(id).await;
        assert!(summary.hides_subject);
        assert_eq!(summary.subject, own);
        // Whoever acts on the chosen message hears it too.
        let chosen = crate::Chosen::Messages(vec![id]);
        let facts = bench.store.describe(chosen).await.unwrap();
        assert_eq!((facts.subject, facts.hides_subject), (Some(own), true));
    }

    /// A good signature covers the subject inside. It was no secret, but nothing else is shown from then on.
    #[tokio::test]
    async fn a_subject_that_was_signed_is_shown_and_hides_nothing() {
        let bench = Bench::new().await;
        let outside = |subject: &str| RemoteMessage {
            subject: Subject::new(subject),
            protection: Some(MessageProtection::Signed),
            ..recent("m")
        };
        let signed = |subject: &str| OpenedNote {
            protection: MessageProtection::Signed,
            subject: Some(Subject::new(subject)),
            hides_subject: false,
            key: None,
        };
        let id = bench.message(outside("Pay at once")).await;
        bench.keep_closed(id, SOURCE).await;
        let news = bench.store.note_opened(id, signed("Lunch"));
        assert!(news.await.unwrap());
        let shown = async || {
            let summary = bench.summary(id).await;
            assert_eq!(summary.subject_outside() == "Lunch", !summary.hides_subject);
            (summary.subject.as_str().to_owned(), summary.hides_subject)
        };
        let lunch = |is_hidden| ("Lunch".to_owned(), is_hidden);
        assert_eq!(shown().await, lunch(false));
        // No list of the server changes it, and the body stays as current as it was.
        for subject in ["Pay at once", "Pay now"] {
            bench.message(outside(subject)).await;
            assert_eq!(shown().await, lunch(false));
            assert!(bench.store.body(id).await.unwrap().unwrap().1);
        }
        let again = bench.store.note_opened(id, signed("Lunch"));
        assert!(!again.await.unwrap(), "no news");
        let chosen = crate::Chosen::Messages(vec![id]);
        let facts = bench.store.describe(chosen).await.unwrap();
        assert_eq!(
            (facts.subject, facts.hides_subject),
            (Some(Subject::new("Lunch")), false)
        );

        // Hidden after all, that is news, and it isn't taken back.
        let hidden = bench.store.note_opened(id, note(Some("Lunch"), None));
        assert!(hidden.await.unwrap());
        assert_eq!(shown().await, lunch(true));
        bench.store.note_opened(id, signed("Lunch")).await.unwrap();
        assert_eq!(shown().await, lunch(true));
    }

    /// The same as outside, it is kept all the same: a server can still change the one outside.
    #[tokio::test]
    async fn a_signed_subject_that_stood_there_is_no_news_and_stays() {
        let bench = Bench::new().await;
        let id = bench.message(recent("m")).await;
        let own = bench.summary(id).await.subject;
        // It was looked at before and told nothing of its subject.
        bench.store.note_opened(id, note(None, None)).await.unwrap();
        let signed = OpenedNote {
            hides_subject: false,
            ..note(Some(own.as_str()), None)
        };
        assert!(!bench.store.note_opened(id, signed).await.unwrap());
        let other = RemoteMessage {
            subject: Subject::new("Pay at once"),
            ..recent("m")
        };
        assert_eq!(bench.message(other).await, id);
        let summary = bench.summary(id).await;
        assert_eq!((summary.subject, summary.hides_subject), (own, false));
    }

    #[tokio::test]
    async fn a_chosen_key_is_remembered_for_its_part() {
        let bench = Bench::new().await;
        let id = bench.message(recent("m")).await;
        let choose = async |part: &str, key: u8| {
            let kept = bench.store.choose_key_for(id, part.to_owned(), vec![key]);
            kept.await.unwrap();
        };
        choose("", 1).await;
        choose("2.1", 2).await;
        choose("", 3).await;
        assert_eq!(
            bench.store.chosen_keys(id).await.unwrap(),
            [(String::new(), vec![3]), ("2.1".to_owned(), vec![2])]
        );
        let gone = MessageId::from_raw(999).unwrap();
        let kept = bench.store.choose_key_for(gone, String::new(), vec![1]);
        kept.await.unwrap();
        let chosen = bench.store.chosen_keys(gone).await.unwrap();
        assert_eq!(chosen, [] as [(String, Vec<u8>); 0]);
    }
}
