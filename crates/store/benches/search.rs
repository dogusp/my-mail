//! How fast a large mailbox is indexed and searched through the store: 100 000 messages with their
//! texts, as a sync and the body cache write them. It times the first indexing, what is typed in the
//! search box letter by letter (the ids, and the first rows with the parts that match), people, best
//! match, and the message list while a slow search runs, and prints the median and the slowest of each
//! in milliseconds, with the load of the computer.
//!
//!   cargo bench -p my-mail-store --bench search [-- messages]
//!
//! The target is a first screen of results within 50 ms (ROADMAP, M6). The words are made up and as
//! frequent as words are (Zipf's law). The database is in the temporary directory and is removed at
//! the end.

// A benchmark reports on standard output, may stop at the first thing that fails, and prints
// sizes and rates as approximate decimals.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    missing_docs
)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use my_mail_model::{
    AccountId, AppRegistration, ClaimedAddress, Classification, DeltaCursor, DisplayName,
    FlagStatus, FolderId, FolderName, FolderRole, Grouping, IdentityKey, Importance, ListFilter,
    ListScope, ListView, Mailbox, NewAccount, ObjectId, Preview, RemoteFolder, RemoteMessage,
    SortBy, Subject, Timestamp,
};
use my_mail_search::{Calendar, Highlighter, Query, Weekday};
use my_mail_store::{
    BodyKind, FolderChange, FolderPage, KeptBody, MAX_FOUND, MailQuery, MessageChange, MessagePage,
    SearchOrder, Store, WindowStart,
};
use tokio::task::JoinSet;

const WORDS: usize = 60_000;
const PAGE: u64 = 1000;
const RUNS: usize = 15;
/// What fits on a screen.
const ROWS: usize = 20;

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

    fn unit(&mut self) -> f64 {
        self.below(1 << 32) as f64 / (1_u64 << 32) as f64
    }
}

/// Made-up words, the most frequent first and shortest.
fn vocabulary() -> Vec<String> {
    const STARTS: [&str; 18] = [
        "b", "k", "s", "t", "m", "pr", "l", "d", "st", "r", "n", "g", "f", "v", "h", "tr", "p", "w",
    ];
    const VOWELS: [&str; 7] = ["a", "e", "i", "o", "u", "ei", "a"];
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut seen = std::collections::HashSet::new();
    let mut words = Vec::with_capacity(WORDS);
    while words.len() < WORDS {
        let syllables = 1 + ((words.len() + 1) as f64).log10() as u64 / 2 + random.below(2);
        let mut word = String::new();
        for _ in 0..syllables {
            word.push_str(STARTS[random.below(18) as usize]);
            word.push_str(VOWELS[random.below(7) as usize]);
        }
        word.push_str(["", "n", "r", "s"][random.below(4) as usize]);
        if seen.insert(word.clone()) {
            words.push(word);
        }
    }
    words
}

/// So many words, the n-th about n times as rare as the first.
fn text(words: &[String], random: &mut Random, count: u64) -> String {
    let each = (0..count).map(|_| {
        let rank = (WORDS as f64).powf(random.unit()) as usize;
        words[rank.clamp(1, WORDS) - 1].as_str()
    });
    each.collect::<Vec<_>>().join(" ")
}

fn person(words: &[String], number: u64) -> Mailbox {
    let (first, last) = (
        &words[2000 + number as usize],
        &words[9000 + number as usize],
    );
    Mailbox {
        name: DisplayName::new(&format!("{first} {last}")),
        address: ClaimedAddress::new(&format!("{first}{number}@example.com")),
    }
}

fn message(words: &[String], number: u64) -> (RemoteMessage, KeptBody) {
    let mut random = Random(number * 7919 + 0x1234_5678_9abc);
    for _ in 0..8 {
        random.next();
    }
    let length = (25.0 * (60.0_f64).powf(random.unit())) as u64;
    let content = text(words, &mut random, length);
    let subject = 2 + random.below(7);
    let received = 1_700_000_000_000 + i64::try_from(number).unwrap() * 900_000;
    let remote = RemoteMessage {
        server_id: format!("m{number:08}").parse().unwrap(),
        conversation: Some(format!("c{:08}", number / 3).parse().unwrap()),
        from: Some(person(words, random.below(500))),
        sender: None,
        to: vec![person(words, random.below(500))],
        cc: Vec::new(),
        subject: Subject::new(&text(words, &mut random, subject)),
        preview: Preview::new(&content.chars().take(255).collect::<String>()),
        received_at: Timestamp::from_unix_millis(received),
        sent_at: None,
        read: random.below(10) > 0,
        draft: false,
        flag: FlagStatus::NotFlagged,
        flag_dates: None,
        categories: Vec::new(),
        importance: Importance::Normal,
        has_attachments: false,
        meeting: None,
        classification: Classification::Focused,
        size: None,
    };
    let body = KeptBody {
        kind: BodyKind::Html,
        content: format!("<html><body><p>{content}</p></body></html>"),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        web_link: None,
        attachments: Vec::new(),
        meeting: None,
    };
    (remote, body)
}

fn load() -> String {
    let load = std::fs::read_to_string("/proc/loadavg").unwrap();
    load.split(' ').take(3).collect::<Vec<_>>().join(" ")
}

fn report(what: &str, mut times: Vec<Duration>) {
    times.sort();
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    println!(
        "{what:<44} median {:8.2}   slowest {:8.2}",
        ms(times[times.len() / 2]),
        ms(times[times.len() - 1])
    );
}

fn query(text: &str) -> MailQuery {
    MailQuery {
        query: Query::parse(text),
        calendar: Calendar::system(Weekday::Monday),
    }
}

#[tokio::main]
async fn main() {
    let messages: u64 = std::env::args()
        .skip(1)
        .find_map(|argument| argument.parse().ok())
        .unwrap_or(100_000);
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).await.unwrap();
    let words = vocabulary();
    let account = store
        .add_account(NewAccount {
            identity: IdentityKey {
                tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
                object_id: ObjectId::from_bytes([0x55; 16]).unwrap(),
            },
            address: "me@example.com".parse().unwrap(),
            display_name: DisplayName::new("Me"),
            registration: AppRegistration::MyMail,
        })
        .await
        .unwrap()
        .id;
    let inbox = add_inbox(&store, account).await;

    println!("load {}", load());
    fill(&store, &words, inbox, messages).await;
    index(&store, inbox).await;
    println!("load {}", load());
    type_words(&store, &words).await;
    rank_and_people(&store, &words).await;
    list_during_searches(&store, &words, inbox).await;
    println!("load {}", load());
    store.close().await.unwrap();
}

async fn add_inbox(store: &Store, account: AccountId) -> FolderId {
    let folder = FolderPage {
        changes: vec![FolderChange::Upsert(RemoteFolder {
            server_id: "inbox".parse().unwrap(),
            parent: None,
            name: FolderName::new("Inbox"),
            role: FolderRole::Inbox,
            unread: 0,
            total: 0,
            hidden: false,
        })],
        cursor: DeltaCursor::Done("folders".parse().unwrap()),
    };
    store
        .apply_folder_page(account, folder)
        .await
        .unwrap()
        .added[0]
}

/// Writes the messages as a sync does, and their texts as they are read ahead.
async fn fill(store: &Store, words: &[String], inbox: FolderId, messages: u64) {
    let started = Instant::now();
    for page in 0..messages.div_ceil(PAGE) {
        let first = page * PAGE;
        let (remote, bodies): (Vec<_>, Vec<_>) = (first..(first + PAGE).min(messages))
            .map(|number| message(words, number))
            .unzip();
        let page = MessagePage {
            changes: remote.into_iter().map(MessageChange::Upsert).collect(),
            cursor: DeltaCursor::Next("messages".parse().unwrap()),
        };
        let ids = store.apply_message_page(inbox, page).await.unwrap().added;
        let mut keeping = JoinSet::new();
        for (id, body) in ids.into_iter().zip(bodies) {
            let store = store.clone();
            keeping.spawn(async move {
                let revision = store.message_to_read(id).await.unwrap().unwrap().revision;
                store.keep_body(id, revision, Arc::new(body)).await.unwrap();
            });
        }
        while let Some(kept) = keeping.join_next().await {
            kept.unwrap();
        }
    }
    println!(
        "wrote {messages} messages with texts in {:.1} s",
        started.elapsed().as_secs_f64()
    );
}

/// The inbox as it opens.
const fn view(inbox: FolderId) -> ListView {
    ListView {
        scope: ListScope::Folder(inbox),
        grouping: Grouping::Messages,
        filter: ListFilter::All,
        focus: None,
        sort: SortBy::Date,
        reversed: false,
    }
}

/// As the application does it: the list is read while the mail behind it is indexed.
async fn index(store: &Store, inbox: FolderId) {
    let reading = {
        let store = store.clone();
        tokio::spawn(async move {
            let mut times = Vec::new();
            loop {
                let started = Instant::now();
                store
                    .list_window(view(inbox), WindowStart::Offset(0), 100)
                    .await
                    .unwrap();
                times.push(started.elapsed());
                if store.waiting_to_be_indexed().await.unwrap() == 0 {
                    return times;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
    };
    let started = Instant::now();
    let mut pieces = Vec::new();
    loop {
        let piece = Instant::now();
        let more = store.index_waiting().await.unwrap();
        pieces.push(piece.elapsed());
        if !more {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    println!(
        "indexed them in {:.1} s, {} pieces",
        started.elapsed().as_secs_f64(),
        pieces.len()
    );
    report("a piece", pieces);
    let mut during = reading.await.unwrap();
    during.sort();
    println!(
        "a window of the list meanwhile: 95 of 100 within {:.2} ms",
        during[during.len() * 95 / 100].as_secs_f64() * 1000.0
    );
    report("a window of the list while indexing", during);
    while store.tidy_index().await.unwrap() {}
}

/// The most frequent word, one that is in a few of a hundred messages, and a rare one, as typed.
async fn type_words(store: &Store, words: &[String]) {
    let typed: Vec<String> = [0_usize, 300, 20_000]
        .iter()
        .flat_map(|&rank| {
            let word = &words[rank];
            (1..=word.len().min(6)).map(|letters| word[..letters].to_owned())
        })
        .chain([
            format!("{} {}", words[0], words[40]),
            format!("{} is:unread", words[300]),
            format!("from:{}", words[2010]),
        ])
        .collect();
    let mut all = Vec::new();
    for text in &typed {
        let (mut first, mut whole) = (Vec::new(), Vec::new());
        let mut found = 0;
        for _ in 0..RUNS {
            let started = Instant::now();
            let ids = store
                .find_messages(query(text), SearchOrder::Newest, MAX_FOUND)
                .await
                .unwrap();
            first.push(started.elapsed());
            found = ids.len();
            let marks = Highlighter::new(&Query::parse(text));
            let screen = ids.into_iter().take(ROWS).collect();
            store.found_messages(screen, marks).await.unwrap();
            whole.push(started.elapsed());
        }
        report(&format!("{text:?}: {found} found"), first);
        report("    with the first screen", whole.clone());
        all.extend(whole);
    }
    report("everything typed, with the first screen", all);
}

async fn rank_and_people(store: &Store, words: &[String]) {
    for text in [&words[300], &words[2010]] {
        let mut times = Vec::new();
        for _ in 0..RUNS {
            let started = Instant::now();
            store.find_people(query(text), 8).await.unwrap();
            times.push(started.elapsed());
        }
        report(&format!("people for {text:?}"), times);
    }
    for text in [&words[0], &words[300]] {
        let mut times = Vec::new();
        for _ in 0..RUNS {
            let started = Instant::now();
            store
                .find_messages(query(text), SearchOrder::Best, MAX_FOUND)
                .await
                .unwrap();
            times.push(started.elapsed());
        }
        report(&format!("best match for {text:?}"), times);
    }
}

/// The list goes on while somebody searches.
async fn list_during_searches(store: &Store, words: &[String], inbox: FolderId) {
    let searching = {
        let (store, text) = (store.clone(), words[0].clone());
        tokio::spawn(async move {
            loop {
                store
                    .find_messages(query(&text), SearchOrder::Best, MAX_FOUND)
                    .await
                    .unwrap();
            }
        })
    };
    let mut times = Vec::new();
    for _ in 0..100 {
        let started = Instant::now();
        store
            .list_window(view(inbox), WindowStart::Offset(0), 100)
            .await
            .unwrap();
        times.push(started.elapsed());
    }
    searching.abort();
    report("a window of the list during searches", times);
}
