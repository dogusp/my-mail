//! What the index costs and how fast it answers, on 100 000 synthetic messages with bodies: the numbers
//! behind its design (ARCHITECTURE §6).
//!
//!   cargo bench -p my-mail-search --bench index
//!
//! It fills the index as a first sync does (newest first, a thousand at a time) and one message at a
//! time, times searches, and builds the alternatives that were not chosen from the same messages
//! for their size and speed, from a fifth of them. The words are made up and as frequent as words are (Zipf's law).
//! Filling is timed by the processor time it takes, without the disk, so a busy computer does not
//! change the numbers much.
//! The databases are files in the temporary directory and are removed at the end.

// A benchmark reports on standard output, may stop at the first thing that fails, and prints
// sizes and rates as approximate decimals.
#![allow(
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::unchecked_time_subtraction,
    clippy::cast_sign_loss,
    missing_docs
)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use my_mail_model::{Mailbox, MessageId, Timestamp};
use my_mail_search::{
    Body, Document, Field, LocalQuery, Places, count, fold, index, search, search_best, tidy,
};
use rusqlite::{Connection, params};

const BATCH: u64 = 1000;
const WORDS: usize = 60_000;
const RUNS: usize = 25;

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

/// Made-up words, the most frequent first and shortest, a tenth with letters that fold.
fn vocabulary() -> Vec<String> {
    const STARTS: [&str; 20] = [
        "b", "k", "s", "t", "m", "pr", "l", "d", "st", "r", "n", "g", "ç", "ş", "f", "v", "h",
        "tr", "p", "w",
    ];
    const VOWELS: [&str; 10] = ["a", "e", "i", "o", "u", "ı", "ö", "ü", "ei", "a"];
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut seen = std::collections::HashSet::new();
    let mut words = Vec::with_capacity(WORDS);
    while words.len() < WORDS {
        let syllables = 1 + (words.len() as f64).log10() as u64 / 2 + random.below(2);
        let mut word = String::new();
        for _ in 0..syllables {
            word.push_str(STARTS[random.below(20) as usize]);
            word.push_str(VOWELS[random.below(10) as usize]);
        }
        word.push_str(["", "n", "r", "s"][random.below(4) as usize]);
        if seen.insert(fold(&word)) {
            words.push(word);
        }
    }
    words
}

struct Message {
    id: i64,
    received: i64,
    from: Mailbox,
    to: Vec<Mailbox>,
    subject: String,
    body: String,
    attachment: Option<String>,
}

struct Mailbag {
    words: Vec<String>,
    messages: u64,
}

impl Mailbag {
    /// A word, the n-th about n times as rare as the first.
    fn word(&self, random: &mut Random) -> &str {
        let rank = (WORDS as f64).powf(random.unit()) as usize;
        &self.words[rank.min(WORDS) - 1]
    }

    fn text(&self, random: &mut Random, count: u64) -> String {
        let mut text = String::new();
        for index in 0..count {
            text.push_str(if index == 0 {
                ""
            } else if index % 14 == 0 {
                ".\n"
            } else {
                " "
            });
            text.push_str(self.word(random));
        }
        text
    }

    fn person(&self, number: u64) -> Mailbox {
        let first = &self.words[2000 + number as usize];
        let last = &self.words[9000 + number as usize];
        common::person(
            &format!("{first} {last}"),
            &format!("person{number}@example{}.com", number % 40),
        )
    }

    /// Message `number`, 0 the oldest: one every quarter of an hour, 360 words on average (half of
    /// them under 200), 15 % with a file.
    fn message(&self, number: u64) -> Message {
        let mut random = Random(number * 7919 + 0x1234_5678_9abc);
        for _ in 0..8 {
            random.next();
        }
        let length = (25.0 * (60.0_f64).powf(random.unit())) as u64;
        let subject_length = 2 + random.below(7);
        Message {
            id: (self.messages - number) as i64,
            received: 1_700_000_000 + number as i64 * 900,
            from: self.person(random.below(500)),
            to: (0..=random.below(3))
                .map(|_| self.person(random.below(500)))
                .collect(),
            subject: self.text(&mut random, subject_length),
            body: self.text(&mut random, length.min(1500)),
            attachment: (random.below(100) < 15)
                .then(|| format!("{}_{}.pdf", self.word(&mut random), random.below(3000))),
        }
    }
}

struct File(PathBuf);

impl File {
    fn new(name: &str) -> (Self, Connection) {
        let path =
            std::env::temp_dir().join(format!("my-mail-search-{}-{name}.db", std::process::id()));
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")
            .unwrap();
        connection.set_prepared_statement_cache_capacity(256);
        (Self(path), connection)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            // Nothing depends on it: it is in the temporary directory.
            drop(std::fs::remove_file(path));
        }
    }
}

/// Megabytes of the tables of the index.
fn megabytes(connection: &Connection) -> f64 {
    let bytes: i64 = connection
        .query_row(
            "SELECT sum(length(block)) FROM search_index_data",
            [],
            |row| row.get(0),
        )
        .unwrap();
    bytes as f64 / 1e6
}

/// How long this thread has run on a processor.
fn busy() -> Duration {
    let stat = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    Duration::from_nanos(stat.split(' ').next().unwrap().parse().unwrap())
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

/// The median and the slowest of some runs.
fn timed(mut work: impl FnMut()) -> (f64, f64) {
    let mut times: Vec<Duration> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed()
        })
        .collect();
    times.sort();
    (milliseconds(times[RUNS / 2]), milliseconds(times[RUNS - 1]))
}

fn add(connection: &Connection, messages: &[Message]) {
    let mut insert = connection
        .prepare_cached("INSERT INTO messages VALUES (?, 'account', ?, ?, ?, 0, ?, 1000)")
        .unwrap();
    for message in messages {
        insert
            .execute(params![
                message.id,
                message.id % 10,
                message.received * 1000,
                message.id % 10 != 3,
                message.attachment.is_some(),
            ])
            .unwrap();
    }
    let names: Vec<Vec<&str>> = messages
        .iter()
        .map(|message| message.attachment.as_deref().into_iter().collect())
        .collect();
    let documents: Vec<Document<'_>> = messages
        .iter()
        .zip(&names)
        .map(|(message, names)| Document {
            message: MessageId::from_raw(message.id).unwrap(),
            received_at: Timestamp::from_unix_millis(message.received * 1000),
            subject: &message.subject,
            from: std::slice::from_ref(&message.from),
            to: &message.to,
            cc: &[],
            body: Body::Text(&message.body),
            attachments: names,
        })
        .collect();
    index(connection, &documents).unwrap();
}

fn chosen(bag: &Mailbag) {
    let (_file, connection) = File::new("chosen");
    common::create_tables(&connection);
    let mut spent = Duration::ZERO;
    let mut text_bytes = 0;
    let kept = 1000;
    for batch in (kept / BATCH..bag.messages / BATCH).rev() {
        let messages: Vec<Message> = (batch * BATCH..(batch + 1) * BATCH)
            .rev()
            .map(|number| bag.message(number))
            .collect();
        text_bytes += messages
            .iter()
            .map(|m| m.body.len() + m.subject.len())
            .sum::<usize>();
        let start = busy();
        let transaction = connection.unchecked_transaction().unwrap();
        add(&transaction, &messages);
        transaction.commit().unwrap();
        spent += busy() - start;
    }
    let per_second = (bag.messages - kept) as f64 / spent.as_secs_f64();
    println!("text: {:.0} MB", text_bytes as f64 / 1e6);
    println!("first sync, newest first, 1000 a transaction: {per_second:.0} messages a second");
    let last: Vec<Message> = (0..kept).rev().map(|number| bag.message(number)).collect();
    let start = busy();
    for message in &last {
        add(&connection, std::slice::from_ref(message));
    }
    let one = milliseconds(busy() - start) / kept as f64;
    println!("one message a transaction: {one:.2} ms each");
    println!("index: {:.0} MB", megabytes(&connection));
    let start = busy();
    let mut steps = 0;
    while tidy(&connection, 500).unwrap() {
        steps += 1;
    }
    let spent = milliseconds(busy() - start);
    println!(
        "tidied: {:.0} MB in {steps} steps, {spent:.0} ms",
        megabytes(&connection)
    );

    time_searches(bag, &connection);
}

fn time_searches(bag: &Mailbag, connection: &Connection) {
    let places = Places::default();
    let word = |rank: usize| fold(&bag.words[rank]);
    let (common_word, rare) = (word(5), word(40_000));
    println!(
        "\n{:44} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "query", "matches", "first 50", "slowest", "count", "best 50"
    );
    let start_of = |length: usize| rare.chars().take(length).collect::<String>();
    let queries = [
        ("a very common word", format!("\"{common_word}\"")),
        (
            "a word one message in ten has",
            format!("\"{}\"", word(400)),
        ),
        ("a rare word", rare.clone()),
        ("typing it: 1 letter", start_of(1)),
        ("typing it: 2 letters", start_of(2)),
        ("typing it: 3 letters", start_of(3)),
        ("typing it: 4 letters", start_of(4)),
        ("two common words", format!("{} {}", word(5), word(9))),
        (
            "a phrase of common words",
            format!("\"{} {}\"", word(5), word(9)),
        ),
        ("a sender", "from:person77@example37.com".to_owned()),
        (
            "a common word but not another",
            format!("{common_word} -{}", word(9)),
        ),
        ("only an exclusion", format!("-{common_word}")),
        (
            "a common word, unread, in a month",
            format!("{common_word} is:unread on:2025-06"),
        ),
        (
            "a common word and a condition nothing meets",
            format!("{common_word} larger:5mb"),
        ),
        ("no words, unread", "is:unread".to_owned()),
        ("no match", "zzzzzz".to_owned()),
    ];
    for (name, text) in &queries {
        let query: LocalQuery = common::local(text, &places);
        let found = count(connection, &query, u32::MAX).unwrap();
        let (middle, slowest) = timed(|| {
            search(connection, &query, None, 50).unwrap();
        });
        let (counting, _) = timed(|| {
            count(connection, &query, 1000).unwrap();
        });
        let (best, _) = timed(|| {
            search_best(connection, &query, 50).unwrap();
        });
        println!("{name:44} {found:8} {middle:8.2} {slowest:8.2} {counting:8.2} {best:8.2}");
    }
    let highlighter = common::highlighter(&common_word);
    let bodies: Vec<Message> = (5000..5050).map(|number| bag.message(number)).collect();
    let (snippets, _) = timed(|| {
        for message in &bodies {
            std::hint::black_box(highlighter.snippet(Field::Body, &message.body, 120));
        }
    });
    println!("snippets of 50 bodies: {snippets:.2} ms");
}

/// Another way to build the index: its options, whether the text is folded first, and how many bits a
/// row number has below the second.
fn alternative(bag: &Mailbag, name: &str, options: &str, folded: bool, numbering: Option<u32>) {
    let (_file, connection) = File::new("other");
    connection
        .execute_batch(&format!(
            "CREATE VIRTUAL TABLE search_index USING fts5 (
                subject, sender, to_people, cc_people, body, attachments, {options});"
        ))
        .unwrap();
    let text = |raw: &str| if folded { fold(raw) } else { raw.to_owned() };
    let mut spent = Duration::ZERO;
    for batch in 0..bag.messages / BATCH {
        let messages: Vec<Message> = (batch * BATCH..(batch + 1) * BATCH)
            .map(|number| bag.message(number))
            .collect();
        let start = busy();
        let transaction = connection.unchecked_transaction().unwrap();
        for (number, message) in (batch * BATCH..).zip(&messages) {
            let mut people = String::new();
            for to in &message.to {
                people.extend([to.name.as_str(), " ", to.address.as_str(), " "]);
            }
            let from = format!(
                "{} {}",
                message.from.name.as_str(),
                message.from.address.as_str()
            );
            transaction
                .prepare_cached("INSERT INTO search_index (rowid, subject, sender, to_people, cc_people, body, attachments) VALUES (?, ?, ?, ?, '', ?, ?)")
                .unwrap()
                .execute(params![
                    numbering.map_or(number as i64 + 1, |bits| message.received << bits),
                    text(&message.subject),
                    text(&from),
                    text(&people),
                    text(&message.body),
                    text(message.attachment.as_deref().unwrap_or_default()),
                ])
                .unwrap();
        }
        transaction.commit().unwrap();
        spent += busy() - start;
    }
    connection
        .execute(
            "INSERT INTO search_index (search_index) VALUES ('optimize')",
            [],
        )
        .unwrap();
    let mut times = Vec::new();
    let rare = fold(&bag.words[40_000]);
    let common_word = fold(&bag.words[5]);
    for expression in [
        format!("\"{common_word}\""),
        format!("\"{}\" *", rare.chars().take(1).collect::<String>()),
        format!("\"{}\" *", rare.chars().take(2).collect::<String>()),
        format!("\"{}\" *", rare.chars().take(3).collect::<String>()),
        format!("\"{rare}\" *"),
    ] {
        let (middle, _) = timed(|| {
            let mut statement = connection
                .prepare_cached("SELECT rowid FROM search_index WHERE search_index MATCH ? ORDER BY rowid DESC LIMIT 50")
                .unwrap();
            let rows = statement
                .query_map([&expression], |row| row.get::<_, i64>(0))
                .unwrap();
            assert!(rows.count() <= 50);
        });
        times.push(format!("{middle:8.2}"));
    }
    let content: i64 = connection
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name = 'search_index_content'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let content: i64 = if content == 1 {
        let sum = "SELECT sum(length(CAST(c0 || c1 || c2 || c3 || c4 || c5 AS BLOB))) FROM search_index_content";
        connection.query_row(sum, [], |row| row.get(0)).unwrap()
    } else {
        0
    };
    let size = megabytes(&connection) + content as f64 / 1e6;
    let per_second = bag.messages as f64 / spent.as_secs_f64();
    println!("{name:44} {size:6.0} {per_second:8.0} {}", times.join(" "));
}

fn main() {
    let bag = Mailbag {
        words: vocabulary(),
        // A smaller mailbox for a quick look: `-- 20000`.
        messages: std::env::args()
            .find_map(|argument| argument.parse().ok())
            .unwrap_or(100_000),
    };
    chosen(&bag);
    let bag = Mailbag {
        messages: bag.messages / 5,
        ..bag
    };
    println!(
        "\n{:44} {:>6} {:>8} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "alternatives (oldest first, optimized)",
        "MB",
        "a second",
        "common",
        "1 char",
        "2 chars",
        "3 chars",
        "rare"
    );
    let plain = "content = '', contentless_delete = 1, tokenize = 'ascii'";
    let unicode = "tokenize = 'unicode61 remove_diacritics 2', prefix = '1 2'";
    let contentless = "content = '', contentless_delete = 1";
    for (name, options, folded, numbering) in [
        ("chosen", format!("{plain}, prefix = '1 2'"), true, Some(3)),
        (
            "only seconds in the number",
            format!("{plain}, prefix = '1 2'"),
            true,
            Some(0),
        ),
        (
            "20 bits below the second",
            format!("{plain}, prefix = '1 2'"),
            true,
            Some(20),
        ),
        (
            "numbered 1, 2, 3",
            format!("{plain}, prefix = '1 2'"),
            true,
            None,
        ),
        ("no prefix index", plain.to_owned(), true, Some(3)),
        (
            "prefixes of 2",
            format!("{plain}, prefix = '2'"),
            true,
            Some(3),
        ),
        (
            "prefixes of 2 and 3",
            format!("{plain}, prefix = '2 3'"),
            true,
            Some(3),
        ),
        (
            "no positions",
            format!("{plain}, prefix = '1 2', detail = 'column'"),
            true,
            Some(3),
        ),
        (
            "unicode61 without folding first",
            format!("{contentless}, {unicode}"),
            false,
            Some(3),
        ),
        (
            "unicode61 with a copy of the text",
            unicode.to_owned(),
            false,
            Some(3),
        ),
        (
            "trigram",
            format!("{contentless}, tokenize = 'trigram remove_diacritics 1'"),
            false,
            Some(3),
        ),
    ] {
        alternative(&bag, name, &options, folded, numbering);
    }
}
