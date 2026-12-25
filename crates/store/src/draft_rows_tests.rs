use my_mail_model::{
    AccountId, AppRegistration, DeltaCursor, DisplayName, FolderId, Grouping, IdentityKey,
    ListFilter, ListScope, ListView, MailAction, MessageSummary, NewAccount, ObjectId,
    RemoteFolder, SafeFileName, SortBy, Timestamp,
};
use my_mail_search::{Calendar, Query, Weekday};
use tempfile::TempDir;

use super::*;
use crate::testing::{in_conversation, person, remote_folder, remote_message};
use crate::{
    Chosen, FolderChange, FolderPage, MailQuery, MessageChange, MessagePage, NewDraft,
    NewDraftFile, OutboxRow, SearchOrder, ServerCopy, WindowStart,
};

struct Bench {
    store: Store,
    root: TempDir,
    account: AccountId,
    drafts: FolderId,
}

async fn add_account(store: &Store, number: u8) -> AccountId {
    let new = NewAccount::microsoft(
        IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: ObjectId::from_bytes([number; 16]).unwrap(),
        },
        format!("user{number}@example.com").parse().unwrap(),
        DisplayName::new("User"),
        AppRegistration::MyMail,
    );
    store.add_account(new).await.unwrap().id
}

async fn add_folders(
    store: &Store,
    account: AccountId,
    folders: Vec<RemoteFolder>,
) -> Vec<FolderId> {
    let page = FolderPage {
        changes: folders.into_iter().map(FolderChange::Upsert).collect(),
        cursor: DeltaCursor::Done("folders".parse().unwrap()),
    };
    store.apply_folder_page(account, page).await.unwrap().added
}

fn text(words: &str) -> DraftListing {
    DraftListing {
        to: vec![person("Ann")],
        cc: vec![person("Carl")],
        subject: Subject::new(words),
        preview: Preview::new(words),
        importance: Importance::Normal,
        answers: None,
    }
}

fn server(id: &str) -> ServerCopy {
    ServerCopy {
        id: id.parse().unwrap(),
        seen_at: None,
        seen: None,
    }
}

impl Bench {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().join("data")).await.unwrap();
        let account = add_account(&store, 1).await;
        let folder = remote_folder("drafts", FolderRole::Drafts);
        let drafts = add_folders(&store, account, vec![folder]).await[0];
        Self {
            store,
            root,
            account,
            drafts,
        }
    }

    /// A draft of `account` whose words are its subject too.
    async fn draft_in(&self, account: AccountId, words: &str) -> DraftId {
        let new = NewDraft {
            account,
            key: format!("key-{words}"),
            fields: words.to_owned(),
            body: format!("<p>{words}</p>"),
            server: None,
        };
        self.store.add_draft(new).await.unwrap()
    }

    async fn draft(&self, words: &str) -> DraftId {
        let id = self.draft_in(self.account, words).await;
        self.list().await;
        id
    }

    /// Lists what waits, as the core does. The fields of these drafts are their subjects.
    async fn list(&self) -> Touched {
        self.list_as(&text).await
    }

    async fn list_as(&self, read: &dyn Fn(&str) -> DraftListing) -> Touched {
        let mut all = Touched::default();
        loop {
            let waiting = self.store.drafts_to_list().await.unwrap();
            if waiting.is_empty() {
                return all;
            }
            let listed = waiting
                .into_iter()
                .map(|one| ListedDraft {
                    draft: one.draft,
                    news: one.news,
                    listing: one.written.map(|(fields, _)| read(&fields)),
                })
                .collect();
            let touched = self.store.list_drafts(listed).await.unwrap();
            all.messages.extend(touched.messages);
            all.removed.extend(touched.removed);
            all.accounts.extend(touched.accounts);
        }
    }

    async fn sync(&self, changes: Vec<MessageChange>) {
        let page = MessagePage {
            changes,
            cursor: DeltaCursor::Done("messages".parse().unwrap()),
        };
        self.store
            .apply_message_page(self.drafts, page)
            .await
            .unwrap();
    }

    async fn rows_of(&self, view: ListView) -> Vec<MessageSummary> {
        let window = self
            .store
            .list_window(view, WindowStart::Offset(0), 100)
            .await
            .unwrap();
        assert_eq!(
            self.store.list_count(view).await.unwrap() as usize,
            window.rows.len()
        );
        window.rows.into_iter().map(|row| row.message).collect()
    }

    async fn rows(&self) -> Vec<MessageSummary> {
        self.rows_of(ListView::new(ListScope::Drafts)).await
    }

    async fn subjects(&self, view: ListView) -> Vec<String> {
        let rows = self.rows_of(view).await;
        rows.iter().map(|row| row.subject.to_string()).collect()
    }

    /// The folder's count and the favourite's.
    async fn totals(&self) -> (u32, u32) {
        let counts = self.store.account_counts(self.account).await.unwrap();
        let folder = counts.folders.iter().find(|one| one.folder == self.drafts);
        let favourites = self.store.favourite_counts().await.unwrap();
        (folder.unwrap().total, favourites.drafts)
    }

    async fn found(&self, words: &str) -> Vec<MessageId> {
        while self.store.index_waiting().await.unwrap() {}
        let query = MailQuery {
            query: Query::parse(words),
            calendar: Calendar::system(Weekday::Monday),
        };
        self.store
            .find_messages(query, SearchOrder::Newest, 50)
            .await
            .unwrap()
    }

    async fn sql(&self, sql: String) {
        self.store
            .call(move |connection, _| {
                connection.execute_batch(&sql).unwrap();
                Ok(())
            })
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_draft_only_here_is_listed_like_the_others_and_says_so() {
    let bench = Bench::new().await;
    let now = Timestamp::now().unix_millis();
    bench
        .sync(vec![
            MessageChange::Upsert(remote_message("old", 1000)),
            MessageChange::Upsert(remote_message("new", now + 60_000)),
        ])
        .await;
    let draft = bench.draft_in(bench.account, "Offsite").await;
    let touched = bench.list().await;
    let rows = bench.rows().await;
    let here: Vec<_> = rows.iter().map(MessageSummary::draft_here).collect();
    assert_eq!(here, [None, Some(draft), None], "in its place by its date");
    let row = &rows[1];
    assert_eq!(
        touched.messages.iter().copied().collect::<Vec<_>>(),
        [row.id]
    );
    assert_eq!(
        touched.accounts.iter().copied().collect::<Vec<_>>(),
        [bench.account]
    );
    assert_eq!(row.subject.as_str(), "Offsite");
    assert_eq!((row.to.as_slice(), row.to_count), (&[person("Ann")][..], 1));
    assert_eq!(
        row.from.as_ref().unwrap().address.as_str(),
        "user1@example.com"
    );
    assert!(row.read && row.draft && !row.has_attachments && row.received_at.unix_millis() >= now);
    assert_eq!(bench.totals().await, (3, 3));
    // Written on: the same row, with the new words.
    bench
        .store
        .write_draft(draft, "Onsite".into(), Some("<p>x</p>".into()))
        .await
        .unwrap();
    bench.list().await;
    let again = bench.rows().await;
    assert_eq!((again[1].id, again[1].subject.as_str()), (row.id, "Onsite"));
    assert!(bench.list().await.is_empty(), "nothing is left to do");
}

#[tokio::test]
async fn filters_and_orders_hold_it() {
    let bench = Bench::new().await;
    let mut other = remote_message("other", 1000);
    other.subject = Subject::new("Middle");
    other.to = vec![person("Bob")];
    bench.sync(vec![MessageChange::Upsert(other)]).await;
    bench.draft("Alpha").await;
    let with_file = bench.draft("Zulu").await;
    let file = NewDraftFile {
        name: SafeFileName::new("plan.txt"),
        media_type: String::new(),
        size: 4,
        content_id: None,
        sealed_for: None,
        copy: None,
        server_id: None,
        origin: None,
        hidden: None,
    };
    let file = bench.store.add_draft_file(with_file, file).await.unwrap();
    bench.list().await;
    let view = ListView::new(ListScope::Folder(bench.drafts));
    let sorted = |sort, reversed| ListView {
        sort,
        reversed,
        ..view
    };
    assert_eq!(
        bench.subjects(sorted(SortBy::Subject, false)).await,
        ["Alpha", "Middle", "Zulu"]
    );
    assert_eq!(
        bench.subjects(sorted(SortBy::Subject, true)).await,
        ["Zulu", "Middle", "Alpha"]
    );
    assert_eq!(
        bench
            .subjects(sorted(SortBy::From, false))
            .await
            .last()
            .unwrap(),
        "Middle"
    );
    let filtered = |filter| ListView { filter, ..view };
    assert_eq!(
        bench.subjects(filtered(ListFilter::HasFiles)).await,
        ["Zulu"]
    );
    assert_eq!(
        bench.subjects(filtered(ListFilter::Unread)).await,
        [] as [&str; 0]
    );
    assert_eq!(
        bench.found("plan").await.len(),
        1,
        "by the name of its file"
    );
    bench.store.drop_draft_file(file.unwrap()).await.unwrap();
    bench.list().await;
    assert_eq!(
        bench.subjects(filtered(ListFilter::HasFiles)).await,
        [] as [&str; 0]
    );
}

#[tokio::test]
async fn it_is_in_the_conversation_it_answers_but_not_in_the_reading_pane() {
    let bench = Bench::new().await;
    let message = in_conversation(remote_message("m", 1000), "c");
    bench.sync(vec![MessageChange::Upsert(message)]).await;
    let answered = bench.rows().await[0].id;
    bench.draft_in(bench.account, "Answer").await;
    let answer = |words: &str| DraftListing {
        answers: Some(answered),
        ..text(words)
    };
    bench.list_as(&answer).await;
    let view = ListView {
        grouping: Grouping::Conversations,
        ..ListView::new(ListScope::Folder(bench.drafts))
    };
    assert_eq!(bench.subjects(view).await, ["Answer"]);
    let window = bench
        .store
        .list_window(view, WindowStart::Offset(0), 10)
        .await
        .unwrap();
    assert_eq!(window.rows[0].conversation.as_ref().unwrap().count, 2);
    let row = &window.rows[0].message;
    let key = my_mail_model::ConversationKey {
        place: bench.drafts.into(),
        conversation: row.conversation.clone().unwrap(),
    };
    let parts = bench.store.conversation_to_read(key).await.unwrap();
    assert_eq!(
        parts.iter().map(|part| part.id).collect::<Vec<_>>(),
        [answered]
    );
    // Nothing asks a server for it.
    assert!(bench.store.message_to_read(row.id).await.unwrap().is_none());
    assert_eq!(bench.store.without_body(vec![row.id]).await.unwrap(), []);
    let ahead = bench.store.to_fetch_ahead(bench.account, None, None, 10);
    assert!(
        ahead
            .await
            .unwrap()
            .iter()
            .all(|(_, one)| one.message() != row.id)
    );
}

#[tokio::test]
async fn the_servers_copy_takes_over_the_same_row() {
    let bench = Bench::new().await;
    let draft = bench.draft("Offsite").await;
    let row = bench.rows().await[0].id;
    bench
        .store
        .draft_saved(draft, server("s"), Some(1))
        .await
        .unwrap();
    // Before anything is listed again there is one row, and it is the server's.
    let rows = bench.rows().await;
    assert_eq!(
        (rows.len(), rows[0].id, rows[0].draft_here()),
        (1, row, None)
    );
    let touched = bench.list().await;
    assert!(
        touched.messages.contains(&row) && touched.removed.is_empty(),
        "it is drawn again"
    );
    // The look at the folder brings the message, and does not double it.
    let mut message = remote_message("s", 5000);
    message.subject = Subject::new("From the server");
    bench.sync(vec![MessageChange::Upsert(message)]).await;
    let rows = bench.rows().await;
    assert_eq!((rows.len(), rows[0].id), (1, row));
    assert_eq!(rows[0].subject.as_str(), "From the server");
    assert_eq!(bench.totals().await, (1, 1));
    // Saved again: no news of the row.
    bench
        .store
        .write_draft(draft, "More".into(), None)
        .await
        .unwrap();
    bench
        .store
        .draft_saved(draft, server("s"), Some(2))
        .await
        .unwrap();
    assert!(bench.list().await.is_empty());
}

#[tokio::test]
async fn a_message_that_came_first_becomes_one_with_the_draft() {
    let bench = Bench::new().await;
    let draft = bench.draft("Offsite").await;
    let row = bench.rows().await[0].id;
    let mut message = in_conversation(remote_message("s", 5000), "c");
    message.categories = vec![my_mail_model::CategoryName::new("Trips").unwrap()];
    bench.sync(vec![MessageChange::Upsert(message)]).await;
    bench
        .store
        .draft_saved(draft, server("s"), Some(1))
        .await
        .unwrap();
    let touched = bench.list().await;
    let rows = bench.rows().await;
    assert_eq!(
        (rows.len(), rows[0].id, rows[0].server_id.as_str()),
        (1, row, "s")
    );
    assert_eq!(rows[0].conversation.as_ref().unwrap().as_str(), "c");
    assert_eq!((rows[0].categories.len(), rows[0].to.len()), (1, 1));
    assert_eq!(
        (touched.removed.len(), touched.messages.contains(&row)),
        (1, true)
    );
    // The next news of it finds it.
    bench
        .sync(vec![MessageChange::Upsert(remote_message("s", 6000))])
        .await;
    assert_eq!(bench.rows().await[0].id, row);
}

#[tokio::test]
async fn what_the_user_did_to_the_message_that_came_first_is_kept() {
    let bench = Bench::new().await;
    let draft = bench.draft("Offsite").await;
    let row = bench.rows().await[0].id;
    bench
        .sync(vec![MessageChange::Upsert(remote_message("s", 5000))])
        .await;
    let other = bench
        .rows()
        .await
        .into_iter()
        .find(|one| one.id != row)
        .unwrap()
        .id;
    let flag = MailAction::Read(false);
    bench
        .store
        .act(Chosen::Messages(vec![other]), flag)
        .await
        .unwrap();
    bench
        .store
        .draft_saved(draft, server("s"), Some(1))
        .await
        .unwrap();
    assert_eq!(bench.list().await.removed, [row]);
    let rows = bench.rows().await;
    assert_eq!((rows.len(), rows[0].id, rows[0].read), (1, other, false));
}

#[tokio::test]
async fn a_pass_over_the_folder_does_not_take_it_away() {
    let bench = Bench::new().await;
    bench
        .sync(vec![MessageChange::Upsert(remote_message("gone", 1))])
        .await;
    bench.draft("Offsite").await;
    bench
        .store
        .restart_message_sync(bench.drafts)
        .await
        .unwrap();
    bench.sync(Vec::new()).await;
    assert_eq!(
        bench.subjects(ListView::new(ListScope::Drafts)).await,
        ["Offsite"]
    );
    // Once it is the server's it goes like any other.
    let draft = bench.rows().await[0].draft_here().unwrap();
    bench
        .store
        .draft_saved(draft, server("s"), Some(1))
        .await
        .unwrap();
    bench
        .store
        .restart_message_sync(bench.drafts)
        .await
        .unwrap();
    bench.sync(Vec::new()).await;
    assert_eq!(bench.rows().await, []);
}

#[tokio::test]
async fn a_discard_hides_it_at_once_and_undo_brings_the_same_row_back() {
    let bench = Bench::new().await;
    let draft = bench.draft("Offsite").await;
    let row = bench.rows().await[0].id;
    let touched = bench.store.drop_draft(draft, true).await.unwrap();
    assert_eq!(touched.removed, [row]);
    assert_eq!(bench.rows().await, []);
    assert_eq!(bench.totals().await, (0, 0));
    bench.list().await;
    let touched = bench.store.drop_draft(draft, false).await.unwrap();
    assert!(touched.messages.contains(&row));
    assert_eq!(bench.rows().await[0].id, row);
    // For good.
    bench.store.drop_draft(draft, true).await.unwrap();
    let touched = bench.store.finish_discard(draft, None).await.unwrap();
    assert_eq!(
        (touched.removed.as_slice(), touched.messages.len()),
        (&[row][..], 0)
    );
    assert_eq!(bench.rows().await, []);
    assert!(bench.store.message(row).await.unwrap().is_none());
}

#[tokio::test]
async fn in_the_outbox_it_is_no_draft_until_it_is_taken_back() {
    let bench = Bench::new().await;
    let draft = bench.draft("Offsite").await;
    let row = bench.rows().await[0].id;
    let outbox = OutboxRow {
        state: "queued".to_owned(),
        attempts: 0,
        counted: 0,
        unanswered: false,
        uploads_pending: false,
        queued_at: Timestamp::from_unix_millis(9),
        agreed: bench.store.draft(draft).await.unwrap().unwrap().as_it_is(),
    };
    bench.store.draft_was_held_back(draft).await.unwrap();
    bench.store.write_outbox(draft, outbox).await.unwrap();
    let there = bench.store.draft(draft).await.unwrap().unwrap();
    assert!(!there.held_back, "it goes now: nothing is left to be said");
    assert_eq!(bench.list().await.removed, [row]);
    assert_eq!(bench.rows().await, []);
    bench.store.leave_outbox(draft).await.unwrap();
    bench.list().await;
    assert_eq!(bench.rows().await[0].draft_here(), Some(draft));
    bench.store.delete_draft(draft).await.unwrap();
    assert_eq!(bench.rows().await, [], "its row goes with it");
}

#[tokio::test]
async fn each_account_has_its_own_and_a_draft_moves_with_its_row() {
    let bench = Bench::new().await;
    let second = add_account(&bench.store, 2).await;
    let draft = bench.draft("Offsite").await;
    let row = bench.rows().await[0].id;
    // The other account's folders are not known yet: there is nowhere to show it.
    bench.draft_in(second, "Theirs").await;
    bench.list().await;
    assert_eq!(bench.rows().await.len(), 1);
    let folder = remote_folder("drafts", FolderRole::Drafts);
    let theirs = add_folders(&bench.store, second, vec![folder]).await[0];
    bench.list().await;
    assert_eq!(
        bench.rows().await.len(),
        2,
        "listed as soon as the folder is known"
    );
    bench
        .store
        .move_draft(draft, second, "k2".into())
        .await
        .unwrap();
    let touched = bench.list().await;
    assert_eq!(touched.accounts.len(), 2, "both counts changed");
    let moved = bench.store.message(row).await.unwrap().unwrap();
    assert_eq!((moved.account, moved.folder), (second, theirs));
    assert_eq!(bench.totals().await, (0, 2));
    bench.store.set_removal_pending(second, true).await.unwrap();
    assert_eq!(bench.rows().await, []);
}

#[tokio::test]
async fn it_is_counted_before_the_folder_was_read_in_full() {
    let bench = Bench::new().await;
    let mut folder = remote_folder("drafts", FolderRole::Drafts);
    folder.total = 7;
    add_folders(&bench.store, bench.account, vec![folder]).await;
    let draft = bench.draft("Offsite").await;
    assert_eq!(bench.totals().await, (8, 8));
    bench.store.drop_draft(draft, true).await.unwrap();
    assert_eq!(bench.totals().await, (7, 7));
}

#[tokio::test]
async fn a_restart_forgets_nothing() {
    let bench = Bench::new().await;
    let draft = bench.draft_in(bench.account, "Offsite").await;
    let Bench {
        store,
        root,
        account,
        drafts,
    } = bench;
    store.close().await.unwrap();
    let store = Store::open(root.path().join("data")).await.unwrap();
    let bench = Bench {
        store,
        root,
        account,
        drafts,
    };
    assert_eq!(bench.rows().await, []);
    bench.list().await;
    assert_eq!(bench.rows().await[0].draft_here(), Some(draft));
}

#[tokio::test]
async fn what_changed_after_it_was_read_is_read_again() {
    let bench = Bench::new().await;
    let draft = bench.draft_in(bench.account, "Old").await;
    let read = bench.store.drafts_to_list().await.unwrap();
    bench
        .store
        .write_draft(draft, "New".into(), None)
        .await
        .unwrap();
    let old = ListedDraft {
        draft,
        news: read[0].news,
        listing: Some(text("Old")),
    };
    assert!(bench.store.list_drafts(vec![old]).await.unwrap().is_empty());
    bench.list().await;
    assert_eq!(bench.rows().await[0].subject.as_str(), "New");
}

#[tokio::test]
async fn it_is_found_by_its_whole_text_as_it_is_now() {
    let bench = Bench::new().await;
    let new = NewDraft {
        account: bench.account,
        key: "k".to_owned(),
        fields: "Subject".to_owned(),
        body: "<p>first <b>zebra</b></p>".to_owned(),
        server: None,
    };
    let draft = bench.store.add_draft(new).await.unwrap();
    bench.list().await;
    let row = bench.rows().await[0].id;
    assert_eq!(bench.found("zebra").await, [row]);
    assert_eq!(bench.found("subject").await, [row]);
    let body = Some("<p>second giraffe</p>".to_owned());
    bench
        .store
        .write_draft(draft, "Subject".into(), body)
        .await
        .unwrap();
    bench.list().await;
    assert_eq!(bench.found("zebra").await, []);
    assert_eq!(bench.found("giraffe").await, [row]);
}

#[tokio::test]
async fn no_action_takes_it_and_the_facts_name_it() {
    let bench = Bench::new().await;
    bench
        .sync(vec![MessageChange::Upsert(remote_message("m", 1000))])
        .await;
    let draft = bench.draft("Offsite").await;
    let rows = bench.rows().await;
    let ids: Vec<_> = rows.iter().map(|row| row.id).collect();
    let view = ListView::new(ListScope::Drafts);
    let all = [
        Chosen::Messages(ids.clone()),
        Chosen::Rows {
            view,
            rows: ids.clone(),
            messages: Vec::new(),
            up_to: None,
        },
        Chosen::AllBut {
            view,
            rows: Vec::new(),
            messages: Vec::new(),
            up_to: None,
        },
    ];
    for chosen in all {
        let facts = bench.store.describe(chosen.clone()).await.unwrap();
        assert_eq!(
            (facts.messages, facts.drafts_here.as_slice()),
            (1, &[draft][..])
        );
        bench
            .store
            .act(chosen, MailAction::Read(false))
            .await
            .unwrap();
        let read: Vec<_> = bench.rows().await.iter().map(|row| row.read).collect();
        assert_eq!(read, [true, false]);
    }
    let only = Chosen::Messages(vec![ids[0]]);
    let facts = bench.store.describe(only.clone()).await.unwrap();
    assert_eq!(
        (facts.messages, facts.subject, facts.drafts_here),
        (0, None, vec![draft])
    );
    for action in [
        MailAction::Delete,
        MailAction::Archive,
        MailAction::DeleteForever,
    ] {
        bench.store.act(only.clone(), action).await.unwrap();
    }
    assert_eq!(bench.rows().await.len(), 2);
}

/// Where the mailbox is followed as a whole, no server names a draft of this computer alone, and nobody is asked about it.
#[tokio::test]
async fn a_pass_over_the_mailbox_does_not_doubt_the_drafts_of_this_computer() {
    let bench = Bench::new().await;
    bench.draft("mine").await;
    for pass in 0..2 {
        let page = crate::MailboxPage {
            changes: vec![],
            cursor: DeltaCursor::Done("mailbox".parse().unwrap()),
        };
        let applied = bench
            .store
            .apply_mailbox_page(bench.account, page)
            .await
            .unwrap();
        assert!(applied.completed_full_pass && !applied.asks, "{pass}");
        let count = |sql: &'static str| {
            bench
                .store
                .call(move |connection, path| Db::new(connection, path).count(sql, []))
        };
        let doubts = count("SELECT count(*) FROM message_shadows").await.unwrap();
        assert_eq!(doubts, 0);
        assert_eq!(count("SELECT count(*) FROM messages").await.unwrap(), 1);
        bench
            .store
            .restart_mailbox_sync(bench.account)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn drafts_from_before_the_queue_get_their_rows() {
    let bench = Bench::new().await;
    bench.draft_in(bench.account, "Offsite").await;
    bench.sql("DROP TABLE drafts_to_list;".to_owned()).await;
    // Dropping a table leaves the triggers of others.
    let drop: String = [
        "drafts_list_added",
        "drafts_list_changed",
        "drafts_list_gone",
        "draft_files_list_added",
        "draft_files_list_changed",
        "draft_files_list_gone",
        "outbox_list_added",
        "outbox_list_gone",
        "folders_list_added",
        "folders_list_changed",
    ]
    .map(|name| format!("DROP TRIGGER {name};"))
    .concat();
    bench.sql(drop + KEEPING).await;
    bench.list().await;
    assert_eq!(bench.rows().await.len(), 1);
}

#[test]
fn nothing_the_user_wrote_is_in_debug() {
    let waiting = DraftToList {
        draft: DraftId::from_raw(1).unwrap(),
        news: 1,
        written: Some(("secret".into(), "secret".into())),
    };
    let listed = ListedDraft {
        draft: waiting.draft,
        news: 1,
        listing: Some(text("secret")),
    };
    let shown = format!("{waiting:?}{listed:?}");
    assert!(
        !shown.contains("secret") && !shown.contains("example.com"),
        "{shown}"
    );
}
