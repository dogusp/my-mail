//! How long the store takes over what a user does to a whole mailbox: an Inbox of 100 000 messages is
//! described, archived, undone, archived again and sent, as the engine sends it (every answer
//! "done"). While one of these runs the store answers nobody else, so each has to be short, or in
//! pieces.
//!
//!   cargo bench -p my-mail-store --bench actions

// A benchmark reports on standard output and may stop at the first thing that fails.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    missing_docs
)]

use std::time::{Duration, Instant};

use my_mail_model::{
    AppRegistration, ClaimedAddress, Classification, DeltaCursor, DisplayName, FlagStatus,
    FolderId, FolderName, FolderRole, IdentityKey, Importance, ListScope, ListView, MailAction,
    Mailbox, NewAccount, ObjectId, Preview, RemoteFolder, RemoteMessage, Subject, Timestamp,
};
use my_mail_store::{
    Chosen, FolderChange, FolderPage, MessageChange, MessagePage, Sent, Store, Work,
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
        flag_dates: None,
        categories: Vec::new(),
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

/// The processor time of this process so far: what is left of a measurement on a busy computer.
fn processor() -> Duration {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    // After the name in brackets: utime and stime are the 12th and 13th, in hundredths of a second.
    let ticks: u64 = stat
        .rsplit(')')
        .next()
        .unwrap()
        .split_whitespace()
        .skip(11)
        .take(2)
        .map(|ticks| ticks.parse::<u64>().unwrap())
        .sum();
    Duration::from_millis(ticks * 10)
}

async fn timed<T>(label: &str, work: impl Future<Output = T>) -> T {
    let (started, used) = (Instant::now(), processor());
    let answer = work.await;
    println!(
        "{label:<24} {:>9.1} ms, {:>9} ms of the processor",
        started.elapsed().as_secs_f64() * 1000.0,
        processor().saturating_sub(used).as_millis()
    );
    answer
}

#[tokio::main]
async fn main() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let account = store.add_account(account(1)).await.unwrap().id;
    let page = FolderPage {
        changes: [
            ("inbox", FolderRole::Inbox),
            ("archive", FolderRole::Archive),
        ]
        .map(|(id, role)| FolderChange::Upsert(folder(id, role)))
        .to_vec(),
        cursor: DeltaCursor::Done("folders".parse().unwrap()),
    };
    let folders = store.apply_folder_page(account, page).await.unwrap().added;
    let me = Mailbox {
        name: DisplayName::new("User 1"),
        address: ClaimedAddress::new("user1@example.com"),
    };
    let took = fill(&store, folders[0], "I", 100_000, &me).await;
    println!(
        "first sync of 100 000 messages: {:.1} s",
        took.as_secs_f64()
    );
    let everything = || Chosen::AllBut {
        view: ListView::new(ListScope::Folder(folders[0])),
        rows: Vec::new(),
        messages: Vec::new(),
        up_to: None,
    };
    let facts = timed("describe all", store.describe(everything()))
        .await
        .unwrap();
    assert_eq!(facts.messages, 100_000);
    let act = store.act(everything(), MailAction::Archive);
    timed("archive all", act).await.unwrap().done.unwrap();
    timed("undo", store.undo(None)).await.unwrap().unwrap();
    let act = store.act(everything(), MailAction::Archive);
    timed("archive all again", act).await.unwrap().done.unwrap();
    let mut slowest = [Duration::ZERO; 2];
    let (started, used) = (Instant::now(), processor());
    let mut pieces = 0_u32;
    loop {
        let asked = Instant::now();
        let work = store.next_work(account, Timestamp::now()).await.unwrap();
        slowest[0] = slowest[0].max(asked.elapsed());
        let Some(Work::Messages(work)) = work else {
            break;
        };
        let report = work
            .into_iter()
            .map(|one| {
                let sent = one.sends.iter().map(|_| Sent::Done).collect();
                (one, sent)
            })
            .collect();
        let told = Instant::now();
        store.messages_sent(report, Timestamp::now()).await.unwrap();
        slowest[1] = slowest[1].max(told.elapsed());
        pieces += 1;
        if pieces.is_multiple_of(100) {
            println!(
                "{pieces} pieces: {:?}, {:?} of the processor",
                started.elapsed(),
                processor().saturating_sub(used)
            );
        }
    }
    println!(
        "sent in {pieces} pieces: {:?}; slowest next {:?}, slowest report {:?}",
        started.elapsed(),
        slowest[0],
        slowest[1]
    );
    let archived = Chosen::AllBut {
        view: ListView::new(ListScope::Folder(folders[1])),
        rows: Vec::new(),
        messages: Vec::new(),
        up_to: None,
    };
    let act = store.act(archived, MailAction::DeleteForever);
    let deletion = timed("ask to delete all", act).await.unwrap().ask.unwrap();
    let done = timed("delete all for good", store.delete_forever(deletion)).await;
    assert_eq!(done.unwrap().touched.removed.len(), 100_000);
    store.close().await.unwrap();
}
