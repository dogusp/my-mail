//! The index beside real changes of the stored mail, and what a search says of it.

use std::sync::Arc;

use my_mail_model::{
    AccountId, AppRegistration, CategoryName, ClaimedAddress, DeltaCursor, DisplayName, FolderId,
    FolderRole, IdentityKey, Mailbox, MessageId, NewAccount, ObjectId, Preview, RemoteMessage,
    SafeFileName, Subject, Timestamp,
};
use my_mail_search::{Calendar, Highlighter, Query, Weekday};

use super::*;
use crate::testing::{in_conversation, person, remote_folder, remote_message};
use crate::{
    AttachmentKind, AttachmentRecord, BodyKind, FolderChange, FolderPage, Keeping, KeptBody,
    MessageChange, MessagePage, NewDraft, OpenedTexts, ServerCopy, Store, StoreError,
};

/// 1 December 2026, 00:00 UTC, in seconds; the messages come a minute after each other.
const START: i64 = 1_796_083_200;

struct Bench {
    store: Store,
    directory: tempfile::TempDir,
    account: AccountId,
    inbox: FolderId,
}

async fn add_account(store: &Store, number: u8) -> AccountId {
    let mut bytes = [0x44; 16];
    bytes[15] = number;
    let new = NewAccount::microsoft(
        IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: ObjectId::from_bytes(bytes).unwrap(),
        },
        format!("user{number}@example.com").parse().unwrap(),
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

fn mail(name: &str, minute: i64, subject: &str) -> RemoteMessage {
    RemoteMessage {
        subject: Subject::new(subject),
        ..remote_message(name, (START + minute * 60) * 1000)
    }
}

fn body(kind: BodyKind, content: &str) -> KeptBody {
    KeptBody {
        kind,
        content: content.to_owned(),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        web_link: None,
        attachments: Vec::new(),
        meeting: None,
    }
}

fn attachment(name: &str, is_inline: bool) -> AttachmentRecord {
    AttachmentRecord {
        server_id: name.parse().unwrap(),
        kind: AttachmentKind::File,
        name: name.to_owned(),
        file_name: SafeFileName::new(name),
        media_type: String::new(),
        size: 4,
        is_inline,
        content_id: None,
    }
}

fn query(text: &str) -> MailQuery {
    MailQuery {
        query: Query::parse(text),
        calendar: Calendar::system(Weekday::Monday),
    }
}

impl Bench {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let account = add_account(&store, 1).await;
        let inbox = add_folder(&store, account, "Inbox", FolderRole::Inbox).await;
        Self {
            store,
            directory,
            account,
            inbox,
        }
    }

    async fn change(&self, folder: FolderId, changes: Vec<MessageChange>) -> Vec<MessageId> {
        let page = MessagePage {
            changes,
            cursor: DeltaCursor::Done("delta".parse().unwrap()),
        };
        let applied = self.store.apply_message_page(folder, page).await.unwrap();
        [applied.added, applied.changed].concat()
    }

    async fn write(&self, message: RemoteMessage) -> MessageId {
        self.change(self.inbox, vec![MessageChange::Upsert(message)])
            .await[0]
    }

    async fn keep(&self, id: MessageId, body: KeptBody) {
        let revision = self
            .store
            .message_to_read(id)
            .await
            .unwrap()
            .unwrap()
            .revision;
        self.store
            .keep_body(id, revision, Arc::new(body))
            .await
            .unwrap();
    }

    async fn index(&self) {
        while self.store.index_waiting().await.unwrap() {}
    }

    async fn found(&self, text: &str) -> Vec<MessageId> {
        self.store
            .find_messages(query(text), SearchOrder::Newest, MAX_FOUND)
            .await
            .unwrap()
    }

    async fn waiting(&self) -> u32 {
        self.store.waiting_to_be_indexed().await.unwrap()
    }

    async fn number(&self, sql: &'static str) -> i64 {
        self.store
            .call(move |connection, _| Ok(connection.query_row(sql, [], |row| row.get(0)).unwrap()))
            .await
            .unwrap()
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
}

#[tokio::test]
async fn what_is_written_waits_and_is_then_found_by_everything_it_says() {
    let bench = Bench::new().await;
    let mut message = mail("a", 0, "Quarterly budget");
    message.from = Some(person("Nadia"));
    message.sender = Some(person("Assistant"));
    message.to = vec![person("Omar")];
    message.cc = vec![person("Petra")];
    message.categories = vec![CategoryName::new("Büro Trips").unwrap()];
    let a = bench.write(message).await;
    let b = bench.write(mail("b", 1, "Lunch")).await;
    assert_eq!(bench.waiting().await, 2);
    assert_eq!(bench.found("budget").await, []);
    bench.index().await;
    assert_eq!(bench.waiting().await, 0);
    assert!(!bench.store.index_waiting().await.unwrap());
    for text in [
        "budget",
        "from:nadia",
        "from:assistant",
        "to:omar",
        "cc:petra",
        "category:buro",
        "nadia budget",
    ] {
        assert_eq!(bench.found(text).await, [a], "{text}");
    }
    assert_eq!(bench.found("").await, [b, a]);
    let first = bench
        .store
        .find_messages(query(""), SearchOrder::Newest, 1)
        .await
        .unwrap();
    assert_eq!(first, [b]);
    let best = bench
        .store
        .find_messages(query("lunch"), SearchOrder::Best, 5)
        .await
        .unwrap();
    assert_eq!(best, [b]);
}

#[tokio::test]
async fn texts_and_attachments_are_found_once_they_are_here_and_not_after() {
    let bench = Bench::new().await;
    let a = bench.write(mail("a", 0, "One")).await;
    let b = bench.write(mail("b", 1, "Two")).await;
    bench.index().await;
    let mut html = body(
        BodyKind::Html,
        "<style>.hidden{}</style><p>The <b>contract</b> is signed</p>",
    );
    html.attachments = vec![attachment("offer.pdf", false), attachment("logo.png", true)];
    bench.keep(a, html).await;
    bench
        .keep(b, body(BodyKind::Text, "a <b>plain</b> agreement"))
        .await;
    assert_eq!(bench.waiting().await, 2);
    bench.index().await;
    assert_eq!(bench.found("contract").await, [a]);
    assert_eq!(bench.found("attachment:offer").await, [a]);
    assert_eq!(bench.found("agreement").await, [b]);
    // Neither the style sheet nor a picture of the text.
    assert_eq!(bench.found("hidden").await, []);
    assert_eq!(bench.found("attachment:logo").await, []);
    // A text that is no longer kept is not kept in the index either.
    bench.sql("DELETE FROM message_bodies").await;
    bench.index().await;
    assert_eq!(bench.found("contract").await, []);
    assert_eq!(bench.found("one").await, [a]);
}

#[tokio::test]
async fn a_text_that_cannot_be_read_does_not_stop_the_others() {
    let bench = Bench::new().await;
    let a = bench.write(mail("a", 0, "One")).await;
    let b = bench.write(mail("b", 1, "Two")).await;
    bench.keep(a, body(BodyKind::Text, "contract")).await;
    let mut open = vec![bench.directory.path().join("bodies")];
    while let Some(directory) = open.pop() {
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else {
                std::fs::remove_file(path).unwrap();
            }
        }
    }
    bench.index().await;
    assert_eq!(bench.found("one").await, [a]);
    assert_eq!(bench.found("two").await, [b]);
    assert_eq!(bench.found("contract").await, []);
}

#[tokio::test]
async fn news_that_change_no_word_do_not_write_the_index_again() {
    let bench = Bench::new().await;
    let a = bench.write(mail("a", 0, "Budget")).await;
    bench.index().await;
    // A row of the index that is written again gets the print again.
    bench
        .sql("CREATE TEMP TABLE written (n); CREATE TEMP TRIGGER prints AFTER INSERT ON main.search_prints BEGIN INSERT INTO written VALUES (1); END;")
        .await;
    let mut read = mail("a", 0, "Budget");
    read.read = false;
    read.categories = vec![CategoryName::new("Trips").unwrap()];
    bench.write(read).await;
    bench.index().await;
    assert_eq!(bench.number("SELECT count(*) FROM written").await, 0);
    assert_eq!(bench.found("is:unread category:trips").await, [a]);
    bench.write(mail("a", 0, "Forecast")).await;
    bench.index().await;
    assert_eq!(bench.number("SELECT count(*) FROM written").await, 1);
    assert_eq!(bench.found("forecast").await, [a]);
    assert_eq!(bench.found("budget").await, []);
    assert_eq!(bench.found("category:trips").await, []);
}

/// Before the text of a message is here the list shows how it begins, so that is found.
#[tokio::test]
async fn what_the_list_shows_is_found_before_the_text_is_here() {
    let bench = Bench::new().await;
    let mut message = mail("a", 0, "One");
    message.preview = Preview::new("Within the allowance we agreed on");
    let id = bench.write(message).await;
    bench.index().await;
    assert_eq!(bench.found("allowance").await, [id]);
    // Its text says more.
    bench
        .keep(
            id,
            body(
                BodyKind::Text,
                "Within the allowance we agreed on. Bring the ledger.",
            ),
        )
        .await;
    bench.index().await;
    assert_eq!(bench.found("allowance ledger").await, [id]);
}

/// The filters of a search read the messages they are true of from an index: the rows are scattered over
/// the disk, and reading them all took ten seconds when they were not in memory.
#[tokio::test]
async fn filters_are_answered_by_indexes_alone() {
    let bench = Bench::new().await;
    for condition in [
        "is_read = 0",
        "flag = 1",
        "has_attachments = 1",
        "folder_id IN (1, 2)",
    ] {
        let sql = format!("EXPLAIN QUERY PLAN SELECT id FROM messages WHERE {condition}");
        let plan: String = bench
            .store
            .call(move |connection, _| {
                Ok(connection.query_row(&sql, [], |row| row.get(3)).unwrap())
            })
            .await
            .unwrap();
        assert!(plan.contains("USING COVERING INDEX"), "{condition}: {plan}");
    }
}

#[tokio::test]
async fn moves_and_deletions_are_right_at_once() {
    let bench = Bench::new().await;
    let old = add_folder(&bench.store, bench.account, "Old", FolderRole::Regular).await;
    let a = bench.write(mail("a", 0, "Budget")).await;
    bench.write(mail("b", 1, "Budget")).await;
    bench.index().await;
    bench
        .change(old, vec![MessageChange::Upsert(mail("a", 0, "Budget"))])
        .await;
    assert_eq!(bench.found("budget in:old").await, [a]);
    bench
        .change(
            bench.inbox,
            vec![MessageChange::Remove("b".parse().unwrap())],
        )
        .await;
    assert_eq!(bench.found("budget").await, [a]);
}

#[tokio::test]
async fn an_account_that_is_removed_leaves_nothing() {
    let bench = Bench::new().await;
    let a = bench.write(mail("a", 0, "Budget")).await;
    bench.keep(a, body(BodyKind::Text, "contract")).await;
    bench.index().await;
    bench.write(mail("b", 1, "Waiting")).await;
    // Hidden as soon as it is on its way out.
    bench
        .store
        .set_removal_pending(bench.account, true)
        .await
        .unwrap();
    assert_eq!(bench.found("budget").await, []);
    bench.store.remove_account(bench.account).await.unwrap();
    for table in [
        "SELECT count(*) FROM search_documents",
        "SELECT count(*) FROM search_index",
        "SELECT count(*) FROM search_categories",
        "SELECT count(*) FROM search_queue",
        "SELECT count(*) FROM search_prints",
    ] {
        assert_eq!(bench.number(table).await, 0, "{table}");
    }
    while bench.store.tidy_index().await.unwrap() {}
}

#[tokio::test]
async fn a_message_that_changes_while_it_is_indexed_stays_in_the_queue() {
    let bench = Bench::new().await;
    let a = bench.write(mail("a", 0, "Budget")).await;
    let piece = bench
        .store
        .call(|connection, path| fill::take(connection, path))
        .await
        .unwrap();
    bench.write(mail("a", 0, "Forecast")).await;
    bench
        .store
        .call(move |connection, path| fill::write(connection, path, piece))
        .await
        .unwrap();
    assert_eq!(bench.waiting().await, 1);
    bench.index().await;
    assert_eq!(bench.found("forecast").await, [a]);
    assert_eq!(bench.found("budget").await, []);
}

#[tokio::test]
async fn a_piece_has_an_end_and_the_newest_mail_goes_first() {
    let bench = Bench::new().await;
    let long = "word ".repeat(40_000);
    let mut ids = Vec::new();
    for n in 0..3 {
        let id = bench.write(mail(&format!("m{n}"), n, "Long")).await;
        bench
            .keep(id, body(BodyKind::Text, &format!("{n} {long}")))
            .await;
        ids.push(id);
    }
    assert!(bench.store.index_waiting().await.unwrap());
    assert_eq!(bench.found("long").await, [ids[2]]);
    bench.index().await;
    assert_eq!(bench.found("word").await.len(), 3);
}

#[tokio::test]
async fn mail_from_before_the_index_and_what_fell_out_of_it_is_indexed() {
    let bench = Bench::new().await;
    let a = bench.write(mail("a", 0, "Budget")).await;
    bench.index().await;
    assert_eq!(bench.store.index_missing().await.unwrap(), 0);
    bench
        .sql("DELETE FROM search_documents; DELETE FROM search_prints;")
        .await;
    assert_eq!(bench.store.index_missing().await.unwrap(), 1);
    assert_eq!(bench.store.index_missing().await.unwrap(), 0);
    bench.index().await;
    assert_eq!(bench.found("budget").await, [a]);
}

#[tokio::test]
async fn writes_are_told_and_reads_are_not() {
    let bench = Bench::new().await;
    let mut written = bench.store.written();
    // A write is told right after its answer, so before the next request is begun: one more answer
    // means that it was told.
    bench.store.accounts().await.unwrap();
    written.mark_unchanged();
    bench.found("budget").await;
    bench.store.accounts().await.unwrap();
    bench.store.accounts().await.unwrap();
    assert!(!written.has_changed().unwrap());
    bench.write(mail("a", 0, "Budget")).await;
    bench.store.accounts().await.unwrap();
    assert!(written.has_changed().unwrap());
    bench.store.close().await.unwrap();
    written.mark_unchanged();
    assert!(written.changed().await.is_err());
}

#[tokio::test]
async fn a_result_shows_its_folder_its_conversation_and_the_words() {
    let bench = Bench::new().await;
    let mut preview = in_conversation(mail("a", 0, "One"), "talk");
    preview.preview = Preview::new("The contract is ready");
    let a = bench.write(preview).await;
    let b = bench
        .write(in_conversation(mail("b", 1, "Two"), "talk"))
        .await;
    let c = bench.write(mail("c", 2, "Three")).await;
    let far = format!("{} the contract at last", "Something else. ".repeat(60));
    bench
        .keep(b, body(BodyKind::Html, &format!("<p>{far}</p>")))
        .await;
    bench.index().await;
    let marks = Highlighter::new(&Query::parse("contract"));
    let found = bench
        .store
        .found_messages(vec![c, b, MessageId::from_raw(999).unwrap(), a], marks)
        .await
        .unwrap();
    let ids: Vec<MessageId> = found.iter().map(|found| found.message.id).collect();
    assert_eq!(ids, [c, b, a]);
    assert_eq!(found[0].snippet, None);
    assert_eq!(found[0].conversation_count, 1);
    assert_eq!(found[1].conversation_count, 2);
    assert_eq!(found[1].folder.as_str(), "Inbox");
    assert_eq!(found[1].role, FolderRole::Inbox);
    for found in &found[1..] {
        let snippet = found.snippet.as_ref().unwrap();
        assert_eq!(&snippet.text[snippet.matches[0].clone()], "contract");
        assert!(snippet.text.chars().count() <= SNIPPET_CHARS);
    }
    // Nothing is looked for in a text: none is read.
    let marks = Highlighter::new(&Query::parse("from:nadia"));
    let found = bench.store.found_messages(vec![b], marks).await.unwrap();
    assert_eq!(found[0].snippet, None);
}

#[tokio::test]
async fn people_have_every_word_and_are_not_the_user() {
    let bench = Bench::new().await;
    let someone = |name: &str, address: &str| Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    };
    let write = async |n: i64, from: Mailbox, to: Mailbox| {
        let mut message = mail(&format!("m{n}"), n, "Hello");
        message.from = Some(from);
        message.to = vec![to];
        bench.write(message).await;
    };
    let me = || someone("Nadia User", "USER1@example.com");
    write(0, someone("", "nadia.stone@example.com"), me()).await;
    write(1, me(), someone("Nadia Stone", "Nadia.Stone@example.com")).await;
    write(2, someone("Nadia Berg", "nb@example.com"), me()).await;
    bench.index().await;
    let people = async |text: &str| -> Vec<(String, String, u32)> {
        let found = bench.store.find_people(query(text), 8).await.unwrap();
        found
            .into_iter()
            .map(|person| {
                (
                    person.mailbox.name.as_str().to_owned(),
                    person.mailbox.address.key(),
                    person.messages,
                )
            })
            .collect()
    };
    let stone = (
        "Nadia Stone".to_owned(),
        "nadia.stone@example.com".to_owned(),
        2,
    );
    let berg = ("Nadia Berg".to_owned(), "nb@example.com".to_owned(), 1);
    assert_eq!(people("nadia").await, [stone.clone(), berg.clone()]);
    assert_eq!(people("stone nadia").await, std::slice::from_ref(&stone));
    assert_eq!(people("nadia -hello is:read").await, [stone, berg.clone()]);
    assert_eq!(people("nadia budget").await, []);
    assert_eq!(people("is:read").await, []);
    assert_eq!(people("").await, []);
    let one = bench.store.find_people(query("nadia"), 1).await.unwrap();
    assert_eq!(one.len(), 1);

    let senders = bench.store.senders_found(query("hello"), 8).await.unwrap();
    let addresses: Vec<String> = senders.iter().map(|p| p.mailbox.address.key()).collect();
    assert_eq!(addresses, ["nb@example.com", "nadia.stone@example.com"]);
}

#[tokio::test]
async fn folders_of_the_results_come_with_their_numbers() {
    let bench = Bench::new().await;
    let old = add_folder(&bench.store, bench.account, "Old", FolderRole::Regular).await;
    for n in 0..3 {
        let folder = if n == 0 { bench.inbox } else { old };
        let message = mail(&format!("m{n}"), n, "Budget");
        bench
            .change(folder, vec![MessageChange::Upsert(message)])
            .await;
    }
    bench.index().await;
    let found = bench.store.folders_found(query("budget"), 8).await.unwrap();
    let found: Vec<_> = found.iter().map(|f| (f.folder.id, f.messages)).collect();
    assert_eq!(found, [(old, 2), (bench.inbox, 1)]);
    let found = bench.store.folders_found(query("budget"), 1).await.unwrap();
    assert_eq!(found.len(), 1);
}

#[tokio::test]
async fn the_oldest_mail_that_is_searched_is_known() {
    let bench = Bench::new().await;
    assert_eq!(bench.store.oldest_indexed().await.unwrap(), None);
    bench.write(remote_message("no-date", 0)).await;
    bench.write(mail("b", 5, "Later")).await;
    bench.write(mail("a", 0, "First")).await;
    bench.index().await;
    assert_eq!(
        bench.store.oldest_indexed().await.unwrap(),
        Some(Timestamp::from_unix_millis(START * 1000))
    );
}

#[tokio::test]
async fn a_message_from_the_server_is_kept_where_the_server_has_it() {
    let bench = Bench::new().await;
    let known = bench.write(mail("known", 0, "Known")).await;
    let ids = vec!["other".parse().unwrap(), "known".parse().unwrap()];
    assert_eq!(
        bench
            .store
            .stored_messages(bench.account, ids)
            .await
            .unwrap(),
        [None, Some(known)]
    );
    let kept = bench
        .store
        .keep_found_message(
            bench.account,
            "Inbox".parse().unwrap(),
            mail("other", -600_000, "From long ago"),
        )
        .await
        .unwrap()
        .unwrap();
    bench.index().await;
    assert_eq!(bench.found("ago").await, [kept]);
    let again = bench
        .store
        .keep_found_message(
            bench.account,
            "Inbox".parse().unwrap(),
            mail("other", -600_000, "From long ago"),
        )
        .await
        .unwrap();
    assert_eq!(again, Some(kept));
    let nowhere = bench
        .store
        .keep_found_message(
            bench.account,
            "Nowhere".parse().unwrap(),
            mail("lost", 0, "Lost"),
        )
        .await
        .unwrap();
    assert_eq!(nowhere, None);
}

#[tokio::test]
async fn the_last_searches_are_kept_and_forgotten() {
    let bench = Bench::new().await;
    let store = &bench.store;
    assert_eq!(
        store.recent_searches(Searched::Mail).await.unwrap(),
        [] as [String; 0]
    );
    for n in 0..10 {
        store
            .remember_search(Searched::Mail, format!("search {n}"))
            .await
            .unwrap();
    }
    let all = store.recent_searches(Searched::Mail).await.unwrap();
    assert_eq!(all.len(), MAX_RECENT);
    assert_eq!(all[0], "search 9");
    assert_eq!(all[7], "search 2");
    let all = store
        .remember_search(Searched::Mail, "  Search   5 ".to_owned())
        .await
        .unwrap();
    assert_eq!(all[0], "Search 5");
    assert_eq!(all.len(), MAX_RECENT);
    assert!(!all.contains(&"search 5".to_owned()));
    // Nothing, and what was pasted.
    assert_eq!(
        store
            .remember_search(Searched::Mail, "  ".to_owned())
            .await
            .unwrap(),
        all
    );
    assert_eq!(
        store
            .remember_search(Searched::Mail, "x".repeat(257))
            .await
            .unwrap(),
        all
    );
    // What was looked for among the events is another list.
    let events = store.remember_search(Searched::Events, "planning".to_owned());
    assert_eq!(events.await.unwrap(), ["planning"]);
    assert_eq!(store.recent_searches(Searched::Mail).await.unwrap(), all);
    let left = store
        .forget_searches(Searched::Mail, Some("Search 5".to_owned()))
        .await
        .unwrap();
    assert_eq!(left.len(), MAX_RECENT - 1);
    assert_eq!(
        store.forget_searches(Searched::Mail, None).await.unwrap(),
        [] as [String; 0]
    );
    assert_eq!(
        store.recent_searches(Searched::Mail).await.unwrap(),
        [] as [String; 0]
    );
    let events = store.recent_searches(Searched::Events).await.unwrap();
    assert_eq!(events, ["planning"]);
    let left = store.forget_searches(Searched::Events, None).await.unwrap();
    assert_eq!(left, [] as [String; 0]);
}

/// Mail an earlier my-mail stored is indexed after the update.
#[test]
fn the_migration_queues_the_mail_that_is_there() {
    use crate::{schema, testing};
    const BEFORE: usize = 9;
    let mut connection = rusqlite::Connection::open_in_memory().unwrap();
    connection
        .pragma_update(None, "foreign_keys", true)
        .unwrap();
    let path = testing::path();
    schema::migrate(&mut connection, path, &schema::MIGRATIONS[..BEFORE]).unwrap();
    let account = "00000000-0000-4000-8000-000000000001";
    // As that version wrote them: what writes today knows tables and columns that were not there.
    connection
        .execute_batch(&format!(
            "INSERT INTO accounts (id, kind, tenant_id, object_id, address, display_name, added_at, position) \
                VALUES ('{account}', 'work_or_school', '11111111-2222-4333-8444-555555555555', \
                '11111111-2222-4333-8444-555555555556', 'user@example.com', 'User', 0, 0);
             INSERT INTO folders (id, account_id, server_id, name, role, unread_count, total_count, is_hidden) \
                VALUES (1, '{account}', 'inbox', 'Inbox', 'inbox', 0, 2, 0);
             INSERT INTO messages (account_id, folder_id, server_id, subject, subject_key, preview, \
                correspondent_key, received_at, is_read, is_draft, flag, importance, has_attachments, \
                classification, size) VALUES \
                ('{account}', 1, 'a', 'Budget', 'budget', '', '', 0, 1, 0, 0, 1, 0, 0, 1), \
                ('{account}', 1, 'b', 'Lunch', 'lunch', '', '', 1, 1, 0, 0, 1, 0, 0, 1);"
        ))
        .unwrap();
    schema::migrate(&mut connection, path, schema::MIGRATIONS).unwrap();
    let waiting = fill::take(&connection, path).unwrap();
    assert_eq!(waiting.len(), 2);
    fill::write(&mut connection, path, waiting).unwrap();
    let indexed: i64 = connection
        .query_row("SELECT count(*) FROM search_documents", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(indexed, 2);
}

/// It is out of Drafts at once, though the server and the index have it until the time to undo is over.
#[tokio::test]
async fn a_draft_that_was_thrown_away_is_not_found() {
    let bench = Bench::new().await;
    let drafts = add_folder(&bench.store, bench.account, "drafts", FolderRole::Drafts).await;
    let there = MessageChange::Upsert(mail("d1", 3, "harvest plan"));
    let written = bench.change(drafts, vec![there]).await[0];
    let kept = bench.write(mail("m1", 1, "harvest news")).await;
    let draft = NewDraft {
        account: bench.account,
        key: "k".to_owned(),
        fields: "{}".to_owned(),
        body: String::new(),
        server: Some(ServerCopy {
            id: "d1".parse().unwrap(),
            seen_at: None,
            seen: None,
        }),
    };
    let draft = bench.store.add_draft(draft).await.unwrap();
    bench.index().await;
    let marks = || Highlighter::new(&Query::parse("harvest"));
    let shown = async || {
        let ids = vec![written, kept];
        bench
            .store
            .found_messages(ids, marks())
            .await
            .unwrap()
            .len()
    };
    assert_eq!(bench.found("harvest").await, [written, kept]);
    assert_eq!(shown().await, 2);
    bench.store.drop_draft(draft, true).await.unwrap();
    assert_eq!(bench.found("harvest").await, [kept]);
    assert_eq!(shown().await, 1);
    for order in [SearchOrder::Newest, SearchOrder::Best] {
        // It takes no place of those that are asked for.
        let first = bench
            .store
            .find_messages(query("harvest"), order, 1)
            .await
            .unwrap();
        assert_eq!(first, [kept], "{order:?}");
    }
    bench.store.drop_draft(draft, false).await.unwrap();
    assert_eq!(bench.found("harvest").await, [written, kept]);
}

// ----- "Find encrypted mail by its text" -----

/// A word that no other term of the index begins like, and its end: FTS5 writes only the end of a term that begins like the one before.
const INSIDE: &str = "zebrafinch";
const INSIDE_END: &[u8] = b"ebrafinch";
const KEY: [u8; 3] = [1, 2, 3];

impl Bench {
    /// An encrypted message, as it is kept while nobody has opened it.
    async fn seal(&self, id: MessageId, source: &[u8]) {
        let revision = self.store.message_to_read(id).await;
        let revision = revision.unwrap().unwrap().revision;
        let body = Arc::new(body(BodyKind::Text, ""));
        let kept = self
            .store
            .keep_protected_body(id, revision, body, Arc::new(source.to_vec()));
        assert_eq!(kept.await.unwrap(), Keeping::Kept);
    }

    async fn sealed(&self, name: &str, minute: i64) -> MessageId {
        let id = self.write(mail(name, minute, "Offer")).await;
        self.seal(id, name.as_bytes()).await;
        id
    }

    /// Opens it: whether its text is kept.
    async fn open(&self, id: MessageId, key: Option<&[u8]>) -> bool {
        let text = format!("What stands before. The {INSIDE} sings.");
        let key = key.map(<[u8]>::to_vec);
        self.store.keep_opened_text(id, key, text).await.unwrap()
    }

    /// Whether the word, or its end, stands anywhere in the database or its log.
    fn has_words(&self) -> bool {
        ["mail.db", "mail.db-wal"].iter().any(|name| {
            let bytes = std::fs::read(self.directory.path().join(name)).unwrap_or_default();
            bytes
                .windows(INSIDE_END.len())
                .any(|here| here == INSIDE_END)
        })
    }

    async fn texts(&self) -> i64 {
        self.number("SELECT count(*) FROM opened_texts").await
    }

    async fn tidy(&self) {
        while self.store.tidy_index().await.unwrap() {}
    }
}

#[tokio::test]
async fn nothing_of_an_opened_message_is_kept_unless_the_user_wants_it() {
    let bench = Bench::new().await;
    let a = bench.sealed("a", 0).await;
    assert_eq!(
        bench.store.opened_texts().await.unwrap(),
        OpenedTexts::NotKept
    );
    assert!(!bench.open(a, Some(&KEY)).await);
    bench.index().await;
    assert_eq!(bench.found(INSIDE).await, []);
    assert_eq!(bench.found("offer").await, [a]);
    assert_eq!(bench.texts().await, 0);
    assert!(!bench.has_words());
    // Switched off as it is, there is nothing to do.
    bench.store.forget_opened_texts().await.unwrap();
}

#[tokio::test]
async fn opened_messages_are_found_by_their_words_until_it_is_switched_off() {
    let bench = Bench::new().await;
    let a = bench.sealed("a", 0).await;
    let b = bench.sealed("b", 1).await;
    bench.open(a, Some(&KEY)).await;
    bench.store.keep_opened_texts().await.unwrap();
    assert_eq!(bench.store.opened_texts().await.unwrap(), OpenedTexts::Kept);
    bench.index().await;
    // What was opened before isn't found.
    assert_eq!(bench.found(INSIDE).await, []);
    assert!(bench.open(b, Some(&KEY)).await);
    bench.index().await;
    assert_eq!(bench.found(INSIDE).await, [b]);
    let marks = Highlighter::new(&Query::parse(INSIDE));
    let shown = bench.store.found_messages(vec![b], marks).await.unwrap();
    let snippet = shown[0].snippet.as_ref().unwrap();
    assert_eq!(&snippet.text[snippet.matches[0].clone()], INSIDE);
    // The same text again is no news.
    assert!(bench.open(b, Some(&KEY)).await);
    assert_eq!(bench.waiting().await, 0);
    assert!(bench.has_words(), "or the end of this test proves nothing");

    bench.store.forget_opened_texts().await.unwrap();
    assert_eq!(
        bench.store.opened_texts().await.unwrap(),
        OpenedTexts::NotKept
    );
    assert_eq!(bench.texts().await, 0);
    assert!(!bench.has_words());
    assert_eq!(bench.found(INSIDE).await, []);
    let marks = Highlighter::new(&Query::parse(INSIDE));
    let shown = bench.store.found_messages(vec![b], marks).await.unwrap();
    assert_eq!(shown[0].snippet, None);
    bench.index().await;
    assert_eq!(bench.found("offer").await, [b, a]);
    assert_eq!(bench.found(INSIDE).await, []);
    assert!(!bench.has_words());
    assert!(!bench.open(b, Some(&KEY)).await);
}

#[tokio::test]
async fn words_go_with_the_key_that_opened_them() {
    let bench = Bench::new().await;
    bench.store.keep_opened_texts().await.unwrap();
    let a = bench.sealed("a", 0).await;
    let b = bench.sealed("b", 1).await;
    let c = bench.sealed("c", 2).await;
    bench.open(a, Some(&KEY)).await;
    bench.open(b, Some(&[9])).await;
    // Nobody knows which keys opened this one.
    bench.open(c, None).await;
    bench.index().await;
    assert_eq!(bench.found(INSIDE).await, [c, b, a]);
    let forget = |key: &[u8]| bench.store.forget_opened_texts_of(key.to_vec());
    forget(&KEY).await.unwrap();
    // At once, before anything is indexed again.
    assert_eq!(bench.found(INSIDE).await, [b]);
    bench.index().await;
    assert_eq!(bench.found(INSIDE).await, [b]);
    assert_eq!(bench.found("offer").await, [c, b, a]);
    forget(&[9]).await.unwrap();
    bench.index().await;
    bench.tidy().await;
    assert_eq!(bench.texts().await, 0);
    bench
        .store
        .call(|connection, _| {
            assert!(crate::sealed_drafts::wipe(connection));
            Ok(())
        })
        .await
        .unwrap();
    assert!(!bench.has_words());
    // It is still wanted for the other keys.
    assert_eq!(bench.store.opened_texts().await.unwrap(), OpenedTexts::Kept);
}

#[tokio::test]
async fn words_go_with_the_account_and_the_body() {
    let bench = Bench::new().await;
    bench.store.keep_opened_texts().await.unwrap();
    let a = bench.sealed("a", 0).await;
    bench.open(a, Some(&KEY)).await;
    // The same message is written again: its words stay.
    bench.seal(a, b"a").await;
    bench.index().await;
    assert_eq!(bench.found(INSIDE).await, [a]);
    // Another one in its place, which nobody has opened.
    bench.seal(a, b"changed").await;
    bench.index().await;
    assert_eq!(bench.texts().await, 0);
    assert_eq!(bench.found(INSIDE).await, []);

    bench.open(a, Some(&KEY)).await;
    bench.index().await;
    assert_eq!(bench.found(INSIDE).await, [a]);
    bench.store.remove_account(bench.account).await.unwrap();
    assert_eq!(bench.texts().await, 0);
    bench.tidy().await;
    bench
        .store
        .call(|connection, _| {
            assert!(crate::sealed_drafts::wipe(connection));
            Ok(())
        })
        .await
        .unwrap();
    assert!(!bench.has_words());
}

#[tokio::test]
async fn a_message_without_a_body_keeps_no_words() {
    let bench = Bench::new().await;
    bench.store.keep_opened_texts().await.unwrap();
    let a = bench.write(mail("a", 0, "Offer")).await;
    assert!(!bench.open(a, Some(&KEY)).await);
    let gone = MessageId::from_raw(999).unwrap();
    assert!(!bench.open(gone, Some(&KEY)).await);
    assert_eq!(bench.texts().await, 0);
}

#[tokio::test]
async fn two_rows_of_one_message_keep_its_words() {
    let bench = Bench::new().await;
    bench.store.keep_opened_texts().await.unwrap();
    let a = bench.sealed("a", 0).await;
    bench.open(a, Some(&KEY)).await;
    let b = bench.write(mail("b", 1, "Offer")).await;
    bench
        .store
        .call(move |connection, path| {
            crate::bodies::hand_over(crate::db::Db::new(connection, path), a.raw(), b.raw())
        })
        .await
        .unwrap();
    bench.index().await;
    assert_eq!(bench.found(INSIDE).await, [b, a]);
    let of_the_key = "SELECT count(*) FROM opened_texts WHERE key_name = x'010203'";
    assert_eq!(bench.number(of_the_key).await, 2);
}

#[tokio::test]
async fn what_was_cut_off_while_words_were_deleted_goes_on() {
    let bench = Bench::new().await;
    let a = bench.sealed("a", 0).await;
    bench.store.keep_opened_texts().await.unwrap();
    bench.open(a, Some(&KEY)).await;
    bench.index().await;
    // As my-mail was closed after the first step.
    bench
        .sql("UPDATE opened_text_rule SET state = 'leaving'; DELETE FROM opened_texts;")
        .await;
    let Bench {
        store,
        directory,
        account,
        inbox,
    } = bench;
    store.close().await.unwrap();
    let bench = Bench {
        store: Store::open(directory.path()).await.unwrap(),
        directory,
        account,
        inbox,
    };
    let state = bench.store.opened_texts().await.unwrap();
    assert_eq!(state, OpenedTexts::Leaving);
    assert!(!bench.open(a, Some(&KEY)).await, "nothing new comes in");
    bench.index().await;
    bench.store.forget_opened_texts().await.unwrap();
    let state = bench.store.opened_texts().await.unwrap();
    assert_eq!(state, OpenedTexts::NotKept);
    assert!(!bench.has_words());

    // Wanted again before it was over, it is kept again.
    bench.store.keep_opened_texts().await.unwrap();
    bench
        .sql("UPDATE opened_text_rule SET state = 'leaving'")
        .await;
    bench.store.keep_opened_texts().await.unwrap();
    assert_eq!(bench.store.opened_texts().await.unwrap(), OpenedTexts::Kept);
    assert!(bench.open(a, Some(&KEY)).await);
}

/// Somebody reads from the log all the while: the words are in it, so it isn't over.
#[tokio::test]
async fn while_the_log_cant_be_emptied_it_is_not_off() {
    let bench = Bench::new().await;
    let a = bench.sealed("a", 0).await;
    bench.store.keep_opened_texts().await.unwrap();
    bench.open(a, Some(&KEY)).await;
    bench.index().await;
    let other = rusqlite::Connection::open(bench.directory.path().join("mail.db")).unwrap();
    other
        .execute_batch("BEGIN; SELECT count(*) FROM messages;")
        .unwrap();
    let error = bench.store.forget_opened_texts().await.unwrap_err();
    assert!(matches!(error, StoreError::Busy { .. }), "{error:?}");
    assert!(!bench.store.empty_log().await.unwrap());
    assert!(bench.has_words());
    let state = bench.store.opened_texts().await.unwrap();
    assert_eq!(state, OpenedTexts::Leaving);
    // They are not found any more, whatever is in the file.
    assert_eq!(bench.found(INSIDE).await, []);

    other.execute_batch("COMMIT").unwrap();
    bench.store.forget_opened_texts().await.unwrap();
    let state = bench.store.opened_texts().await.unwrap();
    assert_eq!(state, OpenedTexts::NotKept);
    assert!(!bench.has_words());
}

#[tokio::test]
async fn words_that_cant_be_deleted_are_not_said_to_be_gone() {
    let bench = Bench::new().await;
    let a = bench.sealed("a", 0).await;
    bench.store.keep_opened_texts().await.unwrap();
    bench.open(a, Some(&KEY)).await;
    bench.index().await;
    bench
        .sql("CREATE TRIGGER held BEFORE DELETE ON opened_texts BEGIN SELECT RAISE(ABORT, 'held'); END")
        .await;
    assert!(bench.store.forget_opened_texts().await.is_err());
    assert!(
        bench
            .store
            .forget_opened_texts_of(KEY.to_vec())
            .await
            .is_err()
    );
    assert_eq!(bench.store.opened_texts().await.unwrap(), OpenedTexts::Kept);
    assert_eq!(bench.found(INSIDE).await, [a]);
    bench.sql("DROP TRIGGER held").await;
    bench.store.forget_opened_texts().await.unwrap();
    assert!(!bench.has_words());
}
