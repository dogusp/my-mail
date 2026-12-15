//! How fast the message list is read from a large mailbox: 100 000 messages in one Inbox, 50 000
//! in an Archive, and a second account's Inbox of 20 000, written the way a first sync writes
//! them (pages of 1000). It times the first sync, counting, windows of 100 rows from the top,
//! scrolling through the whole Inbox a window at a time, jumps deep into it, the folder pane's
//! counts and removing the account, and prints the median, the 95th percentile and the slowest
//! of each, in milliseconds.
//!
//!   cargo bench -p my-mail-store --bench list
//!
//! The numbers are this computer's; the targets (ARCHITECTURE §1) are a list that scrolls at the
//! display's refresh rate, so a window must come back well inside one frame (16 ms at 60 Hz).

// A benchmark reports on standard output, may stop at the first thing that fails, and prints
// sizes and rates as approximate decimals.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::cast_precision_loss,
    missing_docs
)]

use std::time::{Duration, Instant};

use my_mail_model::{
    AppRegistration, ClaimedAddress, Classification, DeltaCursor, DisplayName, FlagStatus,
    FolderId, FolderName, FolderRole, Grouping, IdentityKey, Importance, ListFilter, ListScope,
    ListView, Mailbox, NewAccount, ObjectId, Preview, RemoteFolder, RemoteMessage, SortBy, Subject,
    Timestamp,
};
use my_mail_store::{
    FolderChange, FolderPage, MessageChange, MessagePage, Store, Window, WindowStart,
};

/// A small, fixed pseudo-random sequence (xorshift), so every run writes the same mailbox.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

fn account(number: u8) -> NewAccount {
    let mut bytes = [0x55; 16];
    bytes[15] = number;
    NewAccount {
        identity: IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: ObjectId::from_bytes(bytes).unwrap(),
        },
        address: format!("user{number}@example.com").parse().unwrap(),
        display_name: DisplayName::new(&format!("User {number}")),
        registration: AppRegistration::MyMail,
    }
}

fn person(number: u64) -> Mailbox {
    Mailbox {
        name: DisplayName::new(&format!("Person {number:03}")),
        address: ClaimedAddress::new(&format!("person{number}@example.com")),
    }
}

/// Message `number` of a mailbox: about 2.5 messages a conversation, 10 % unread, 2 % flagged,
/// 30 % Other, 15 % with attachments, 40 % with the account on the To line.
fn message(random: &mut Random, prefix: &str, number: u64, me: &Mailbox) -> RemoteMessage {
    let conversation = number - random.below(3).min(number);
    let mut to = vec![person(random.below(500))];
    if random.chance(40) {
        to.push(me.clone());
    }
    RemoteMessage {
        server_id: format!("AAMkAGI2{prefix}{number:08}AAA=").parse().unwrap(),
        conversation: Some(format!("AAQk{prefix}{conversation:08}=").parse().unwrap()),
        from: Some(person(random.below(500))),
        sender: None,
        to,
        cc: Vec::new(),
        subject: Subject::new(&format!(
            "{}Subject {}",
            if random.chance(30) { "Re: " } else { "" },
            random.below(5000)
        )),
        preview: Preview::new(
            "The first lines of the message, as the server cuts them for a preview.",
        ),
        // About a message every 5 minutes, in order, with some at the same millisecond.
        received_at: Timestamp::from_unix_millis(
            1_700_000_000_000 + i64::try_from(number).unwrap() * 300_000
                - i64::try_from(random.below(2)).unwrap(),
        ),
        sent_at: None,
        read: !random.chance(10),
        draft: false,
        flag: if random.chance(2) {
            FlagStatus::Flagged
        } else {
            FlagStatus::NotFlagged
        },
        importance: if random.chance(3) {
            Importance::High
        } else {
            Importance::Normal
        },
        has_attachments: random.chance(15),
        meeting: None,
        classification: if random.chance(30) {
            Classification::Other
        } else {
            Classification::Focused
        },
        size: Some(1000 + random.below(5_000_000)),
    }
}

fn folder(server_id: &str, role: FolderRole) -> RemoteFolder {
    RemoteFolder {
        server_id: server_id.parse().unwrap(),
        parent: None,
        name: FolderName::new(server_id),
        role,
        unread: 0,
        total: 0,
        hidden: false,
    }
}

/// Writes `count` messages into `folder` in pages of 1000, and returns the time it took.
async fn fill(store: &Store, folder: FolderId, prefix: &str, count: u64, me: &Mailbox) -> Duration {
    let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ count);
    let started = Instant::now();
    let pages = count.div_ceil(1000);
    for page in 0..pages {
        let changes = (page * 1000..((page + 1) * 1000).min(count))
            .map(|number| MessageChange::Upsert(message(&mut random, prefix, number, me)))
            .collect();
        let cursor = if page + 1 == pages {
            DeltaCursor::Done("https://graph.example/delta?token=done".parse().unwrap())
        } else {
            DeltaCursor::Next(
                format!("https://graph.example/delta?token={page}")
                    .parse()
                    .unwrap(),
            )
        };
        store
            .apply_message_page(folder, MessagePage { changes, cursor })
            .await
            .unwrap();
    }
    started.elapsed()
}

/// Times `work` `runs` times and prints the median, 95th percentile and slowest, in ms.
async fn time<T, F, Fut>(label: &str, runs: usize, mut work: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = T>,
{
    let mut times = Vec::with_capacity(runs);
    let mut last = None;
    for _ in 0..runs {
        let started = Instant::now();
        last = Some(work().await);
        times.push(started.elapsed());
    }
    report(label, &mut times);
    last.unwrap()
}

fn report(label: &str, times: &mut [Duration]) {
    times.sort_unstable();
    let ms = |duration: Duration| duration.as_secs_f64() * 1000.0;
    let at = |fraction: f64| {
        // The index of a percentile of at most a few thousand samples.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let index = ((times.len() - 1) as f64 * fraction).round() as usize;
        times[index]
    };
    println!(
        "{label:<52} median {:>8.3}  p95 {:>8.3}  max {:>8.3}  (n={})",
        ms(at(0.5)),
        ms(at(0.95)),
        ms(times[times.len() - 1]),
        times.len()
    );
}

fn view(scope: ListScope) -> ListView {
    ListView::new(scope)
}

fn flat(scope: ListScope) -> ListView {
    ListView {
        grouping: Grouping::Messages,
        ..ListView::new(scope)
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let one = store.add_account(account(1)).await.unwrap();
    let two = store.add_account(account(2)).await.unwrap();
    let me = Mailbox {
        name: DisplayName::new("User 1"),
        address: ClaimedAddress::new("user1@example.com"),
    };
    let mut ids = Vec::new();
    for (id, folders) in [
        (
            one.id,
            vec![
                folder("inbox", FolderRole::Inbox),
                folder("archive", FolderRole::Archive),
                folder("drafts", FolderRole::Drafts),
            ],
        ),
        (two.id, vec![folder("inbox", FolderRole::Inbox)]),
    ] {
        let page = FolderPage {
            changes: folders.into_iter().map(FolderChange::Upsert).collect(),
            cursor: DeltaCursor::Done("https://graph.example/folders".parse().unwrap()),
        };
        ids.extend(store.apply_folder_page(id, page).await.unwrap().added);
    }
    let (inbox, archive, drafts, other_inbox) = (ids[0], ids[1], ids[2], ids[3]);

    println!("my-mail store benchmark: windows of 100 rows, times in ms");
    let took = fill(&store, inbox, "I", 100_000, &me).await;
    println!(
        "{:<52} {:>8.0} ms  ({:.0} messages/s)",
        "first sync of the Inbox, 100 000 messages",
        took.as_secs_f64() * 1000.0,
        100_000.0 / took.as_secs_f64()
    );
    fill(&store, archive, "A", 50_000, &me).await;
    fill(&store, other_inbox, "O", 20_000, &me).await;
    fill(&store, drafts, "D", 50, &me).await;
    let size =
        std::fs::metadata(directory.path().join("mail.db")).map_or(0, |metadata| metadata.len());
    println!("database: 170 050 messages, {:.0} MB", size as f64 / 1e6);
    println!();
    measure_counts(&store, inbox).await;
    measure_windows(&store, inbox).await;
    measure_scrolling(&store, inbox).await;
    measure_jumps(&store, inbox).await;
    time("folder pane: the account's counts", 30, || {
        store.account_counts(one.id)
    })
    .await
    .unwrap();
    time("folder pane: the favourites' counts", 30, || {
        store.favourite_counts()
    })
    .await
    .unwrap();
    println!();

    let started = Instant::now();
    store.remove_account(one.id).await.unwrap();
    println!(
        "{:<52} {:>8.0} ms",
        "remove the account with 150 050 messages",
        started.elapsed().as_secs_f64() * 1000.0
    );
    store.close().await.unwrap();
}

/// Counts of whole lists.
async fn measure_counts(store: &Store, inbox: FolderId) {
    let inbox_scope = ListScope::Folder(inbox);
    for (label, list) in [
        ("count: Inbox, messages", flat(inbox_scope)),
        ("count: Inbox, conversations", view(inbox_scope)),
        (
            "count: Inbox, Other, unread (\"Other · 3\")",
            ListView {
                focus: Some(Classification::Other),
                filter: ListFilter::Unread,
                ..flat(inbox_scope)
            },
        ),
        (
            "count: All inboxes, conversations",
            view(ListScope::AllInboxes),
        ),
    ] {
        let count = time(label, 30, || store.list_count(list)).await.unwrap();
        println!("{:<52} {count} rows", "");
    }
    println!();
}

/// The first window of each kind of list.
async fn measure_windows(store: &Store, inbox: FolderId) {
    let inbox_scope = ListScope::Folder(inbox);
    for (label, list) in [
        ("top window: Inbox by date, messages", flat(inbox_scope)),
        (
            "top window: Inbox by date, conversations",
            view(inbox_scope),
        ),
        (
            "top window: Inbox, Focused, conversations",
            ListView {
                focus: Some(Classification::Focused),
                ..view(inbox_scope)
            },
        ),
        (
            "top window: Inbox, Unread, conversations",
            ListView {
                filter: ListFilter::Unread,
                ..view(inbox_scope)
            },
        ),
        (
            "top window: Inbox, To me, conversations",
            ListView {
                filter: ListFilter::ToMe,
                ..view(inbox_scope)
            },
        ),
        (
            "top window: Inbox, Has files, conversations",
            ListView {
                filter: ListFilter::HasFiles,
                ..view(inbox_scope)
            },
        ),
        (
            "top window: Inbox by sender",
            ListView {
                sort: SortBy::From,
                ..view(inbox_scope)
            },
        ),
        (
            "top window: Inbox by subject",
            ListView {
                sort: SortBy::Subject,
                ..view(inbox_scope)
            },
        ),
        (
            "top window: Inbox by size",
            ListView {
                sort: SortBy::Size,
                ..view(inbox_scope)
            },
        ),
        (
            "top window: All inboxes, conversations",
            view(ListScope::AllInboxes),
        ),
        ("top window: Flagged", view(ListScope::Flagged)),
        ("top window: Drafts", view(ListScope::Drafts)),
    ] {
        let window = time(label, 30, || {
            store.list_window(list, WindowStart::Offset(0), 100)
        })
        .await
        .unwrap();
        assert_eq!(window.rows.len(), 100.min(window.rows.len()));
    }
    println!();
}

/// Scrolling a whole list a window at a time, by key.
async fn measure_scrolling(store: &Store, inbox: FolderId) {
    let inbox_scope = ListScope::Folder(inbox);
    for (label, list) in [
        ("scroll the whole Inbox, conversations", view(inbox_scope)),
        ("scroll the whole Inbox, messages", flat(inbox_scope)),
        (
            "scroll the whole Inbox by sender",
            ListView {
                sort: SortBy::From,
                ..view(inbox_scope)
            },
        ),
        (
            "scroll All inboxes, conversations",
            view(ListScope::AllInboxes),
        ),
    ] {
        let mut times = Vec::new();
        let mut rows = 0;
        let started = Instant::now();
        let mut window: Window = store
            .list_window(list, WindowStart::Offset(0), 100)
            .await
            .unwrap();
        loop {
            rows += window.rows.len();
            if !window.more_after {
                break;
            }
            let key = window.rows.last().unwrap().key.clone();
            let at = Instant::now();
            window = store
                .list_window(list, WindowStart::After(key), 100)
                .await
                .unwrap();
            times.push(at.elapsed());
        }
        report(&format!("{label}, each window"), &mut times);
        println!(
            "{:<52} {rows} rows in {:.0} ms",
            "",
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
    println!();
}

/// Jumps by offset, from the top and from the end.
async fn measure_jumps(store: &Store, inbox: FolderId) {
    let inbox_scope = ListScope::Folder(inbox);
    let conversations = view(inbox_scope);
    let total = store.list_count(conversations).await.unwrap();
    for (label, start) in [
        ("jump: 10 000 rows down", WindowStart::Offset(10_000)),
        ("jump: to the middle", WindowStart::Offset(total / 2)),
        (
            "jump: 10 000 rows from the end",
            WindowStart::OffsetFromEnd(10_000),
        ),
        ("jump: to the end (End)", WindowStart::OffsetFromEnd(0)),
    ] {
        let window = time(&format!("{label}, conversations"), 20, || {
            store.list_window(conversations, start.clone(), 100)
        })
        .await
        .unwrap();
        assert_eq!(window.rows.len(), 100);
    }
    let messages = flat(inbox_scope);
    let window = time("jump: to the middle, messages", 20, || {
        store.list_window(messages, WindowStart::Offset(50_000), 100)
    })
    .await
    .unwrap();
    assert_eq!(window.rows.len(), 100);
    println!();
}
