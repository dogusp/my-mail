//! Searching: every message that matches is found, in every folder, and more only where the server cannot tell.

use my_mail_search::{Calendar, Places, Query};

use std::time::Duration;

use proptest::prelude::*;

use super::common::{BARE, EVERYTHING, Folder as Box_, PLAIN, Trick, mail};
use super::*;
use crate::error::ErrorKind;
use crate::reading::{Found, Search, SearchOn};

pub(super) async fn search(
    mailbox: &ImapMailbox,
    text: &str,
    folder: Option<&ServerId>,
) -> Result<Found, ProviderError> {
    search_on(mailbox, text, folder, None).await
}

async fn search_on(
    mailbox: &ImapMailbox,
    text: &str,
    folder: Option<&ServerId>,
    after: Option<&SearchOn>,
) -> Result<Found, ProviderError> {
    let query = Query::parse(text);
    let places = Places {
        accounts: &[],
        folders: &[],
    };
    let now = "2026-03-10T12:00[UTC]".parse().unwrap();
    let calendar = Calendar::at(&now, jiff::civil::Weekday::Monday);
    let search = Search {
        query: &query,
        places: &places,
        calendar: &calendar,
    };
    if !ImapMailbox::can_search(search) {
        // Then it has no answer either.
        let found = mailbox.search(search, folder, after).await?;
        assert_eq!(found, Found::default(), "{text}");
        return Ok(found);
    }
    mailbox.search(search, folder, after).await
}

/// Every page to the end, each with the numbers in it.
async fn pages(mailbox: &ImapMailbox, text: &str, folder: Option<&ServerId>) -> Vec<Vec<u32>> {
    let mut pages = Vec::new();
    let mut after = None;
    loop {
        let found = search_on(mailbox, text, folder, after.as_ref())
            .await
            .unwrap();
        assert!(!found.is_cut);
        pages.push(numbers(&found));
        assert!(pages.len() < 50, "it never ends: {pages:?}");
        let Some(next) = found.next else {
            assert_eq!(found.reached, None);
            return pages;
        };
        after = Some(next);
    }
}

/// A mail with these headers.
fn from(number: u32, headers: &str) -> Vec<u8> {
    format!(
        "Message-ID: <h{number}@example.org>\r\nSubject: Number {number}\r\n{headers}\
         Content-Type: text/plain\r\n\r\nHello\r\n"
    )
    .into_bytes()
}

/// The numbers in the subjects, sorted.
fn numbers(found: &Found) -> Vec<u32> {
    let mut all: Vec<u32> = found
        .messages
        .iter()
        .map(|placed| {
            let subject = placed.message.subject.as_str();
            subject.rsplit(' ').next().unwrap().parse().unwrap()
        })
        .collect();
    all.sort_unstable();
    all
}

#[tokio::test(start_paused = true)]
async fn every_folder_is_searched() {
    for capabilities in [EVERYTHING, PLAIN] {
        let fake = Fake::with_mails(capabilities, 3);
        fake.folder("Archive", |folder| folder.add(&mail(12)));
        fake.folder("Trash", |folder| folder.add(&mail(21)));
        fake.inbox(|inbox| {
            inbox.flag(3, "\\Seen", true);
            inbox.flag(2, "\\Deleted", true);
        });
        let (mailbox, holder, inbox) = ready(&fake).await;
        let all = search(&mailbox, "hello", None).await.unwrap();
        assert_eq!(numbers(&all), [1, 3, 12, 21]);
        assert!(!all.is_cut);
        assert!(
            all.messages[0]
                .message
                .preview
                .as_str()
                .starts_with("Hello")
        );
        let one = search(&mailbox, "subject:12", None).await.unwrap();
        assert_eq!(numbers(&one), [12]);
        assert_eq!(
            one.messages[0].place,
            Some(crate::sync::Whereabouts::Folder(holder.token("Archive")))
        );
        let there = search(&mailbox, "hello is:unread", Some(&inbox))
            .await
            .unwrap();
        assert_eq!(numbers(&there), [1]);
        fake.inbox(|inbox| inbox.flag(1, "\\Flagged", true));
        let there = search(&mailbox, "hello -is:flagged", Some(&inbox))
            .await
            .unwrap();
        assert_eq!(numbers(&there), [3]);
        let without = search(&mailbox, "hello -\"number 1\"", None).await.unwrap();
        assert_eq!(numbers(&without), [3, 12, 21]);
        // Nothing the server can be asked.
        assert_eq!(
            search(&mailbox, "category:Red", None).await.unwrap(),
            Found::default()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn days_at_the_edge_are_found() {
    let fake = Fake::with_mails(EVERYTHING, 5);
    fake.inbox(|inbox| {
        for (mail, day) in inbox.mails.iter_mut().zip([1, 4, 5, 6, 9]) {
            mail.received = format!("{day:02}-Mar-2026 23:30:00 +0000");
        }
    });
    let (mailbox, _, _) = ready(&fake).await;
    let found = search(&mailbox, "on:2026-03-05", None).await.unwrap();
    assert_eq!(numbers(&found), [2, 3, 4]);
    let found = search(&mailbox, "after:2026-03-07", None).await.unwrap();
    assert_eq!(numbers(&found), [3, 4, 5]);
}

#[tokio::test(start_paused = true)]
async fn what_files_a_message_has_is_seen_here() {
    let fake = Fake::with_mails(EVERYTHING, 300);
    let with = |name: &str| {
        format!(
            "((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 5 1 NIL NIL NIL NIL)\
             (\"APPLICATION\" \"PDF\" (\"NAME\" \"{name}\") NIL NIL \"BASE64\" 5 NIL \
             (\"ATTACHMENT\" (\"FILENAME\" \"{name}\")) NIL NIL) \"MIXED\" (\"BOUNDARY\" \"x\") NIL NIL NIL)"
        )
    };
    fake.inbox(|inbox| {
        for (number, name) in [
            (2, "Report Q4.pdf"),
            (150, "=?utf-8?q?B=C3=BCt=C3=A7e?=.pdf"),
        ] {
            inbox.mails[number - 1].parts = Some(super::common::Parts {
                structure: with(name),
                sections: [("1".to_owned(), b"Hello".to_vec())].into(),
            });
        }
    });
    let (mailbox, _, _) = ready(&fake).await;
    let found = async |text: &str| numbers(&search(&mailbox, text, None).await.unwrap());
    assert_eq!(found("has:attachment").await, [2, 150]);
    assert_eq!(found("attachment:q4").await, [2]);
    assert_eq!(found("attachment:b\u{fc}t\u{e7}e hello").await, [150]);
    assert_eq!(found("has:attachment -attachment:q4").await, [150]);
}

#[tokio::test(start_paused = true)]
async fn the_newest_are_given_and_that_there_are_more_is_said() {
    let fake = Fake::with_mails(EVERYTHING, 260);
    let (mailbox, _, inbox) = ready(&fake).await;
    let found = search(&mailbox, "hello", Some(&inbox)).await.unwrap();
    assert!(found.next.is_some() && !found.is_cut);
    assert_eq!(numbers(&found), (61..=260).collect::<Vec<_>>());
    let found = search(&mailbox, "hello", None).await.unwrap();
    assert!(found.next.is_some() && found.reached.is_some());
    assert_eq!(numbers(&found), (211..=260).collect::<Vec<_>>());
    let one = search(&mailbox, "subject:77", None).await.unwrap();
    assert_eq!((one.next, one.is_cut), (None, false));
    // Of many folders, the newest of all.
    for number in 0..5_u32 {
        let name = format!("F{number}");
        fake.state().folders.insert(name.clone(), Box_::new(""));
        fake.folder(&name, |folder| {
            for more in 0..50 {
                folder.add(&mail(1_000 * (number + 1) + more));
            }
            for mail in &mut folder.mails {
                mail.received = format!("0{}-Mar-2026 10:00:00 +0000", number + 2);
            }
        });
    }
    let (mailbox, _, _) = ready(&fake).await;
    let found = search(&mailbox, "hello", None).await.unwrap();
    assert_eq!(found.messages.len(), 200);
    // The four days that are newest, whole; the rest is older.
    let days: std::collections::BTreeSet<u32> = numbers(&found)
        .into_iter()
        .map(|number| number / 1_000)
        .collect();
    assert_eq!(Vec::from_iter(days), [2, 3, 4, 5]);
    let oldest = found.messages.iter().map(|one| one.message.received_at);
    assert!(found.reached.unwrap() < oldest.min().unwrap());
}

/// Each message once, however the pages fall over the folders.
#[tokio::test(start_paused = true)]
async fn a_search_goes_on_to_its_end() {
    for capabilities in [EVERYTHING, PLAIN, BARE] {
        let fake = Fake::with_mails(capabilities, 450);
        fake.folder("Archive", |folder| {
            for number in 1_001..=1_130 {
                let uid = folder.add(&mail(number));
                // Moved there in no order.
                let day = 1 + uid * 7 % 28;
                folder.mails.last_mut().unwrap().received =
                    format!("{day:02}-Feb-2026 10:00:00 +0000");
            }
        });
        let (mailbox, _, inbox) = ready(&fake).await;
        let there = pages(&mailbox, "hello", Some(&inbox)).await;
        assert_eq!(
            there.iter().map(Vec::len).collect::<Vec<_>>(),
            [200, 200, 50]
        );
        assert_eq!(there[1], (51..=250).collect::<Vec<_>>());
        let all = pages(&mailbox, "hello", None).await;
        let mut together = all.concat();
        together.sort_unstable();
        let wanted: Vec<u32> = (1..=450).chain(1_001..=1_130).collect();
        assert_eq!(together, wanted, "{capabilities}");
        // What nobody can be asked for is looked for on every page.
        let odd = pages(&mailbox, "hello -subject:\"number 7\"", None).await;
        assert_eq!(odd.concat().len(), 579);
        assert_eq!(fake.state().violations, Vec::<String>::new());
    }
}

/// A server finds letters anywhere; what is meant are words that begin so.
#[tokio::test(start_paused = true)]
async fn people_are_not_mistaken_for_others() {
    let fake = Fake::new(EVERYTHING);
    fake.inbox(|inbox| {
        for (number, headers) in [
            (1, "From: Ann Lee <lee@example.org>\r\n"),
            (2, "From: Joanna <jo@example.org>\r\nTo: Ann <ann@example.org>\r\n"),
            (
                3,
                "From: Bo <bo@example.org>\r\nSender: Ann <a@example.org>\r\nCc: Joanna <jo@example.org>\r\n",
            ),
            (4, "From: \"Smith J\" <s@example.org>\r\n"),
            (5, "From: \"J Smith\" <s@example.org>\r\n"),
        ] {
            inbox.add(&from(number, headers));
        }
    });
    let (mailbox, _, _) = ready(&fake).await;
    let found = async |text: &str| numbers(&search(&mailbox, text, None).await.unwrap());
    assert_eq!(found("from:ann").await, [1]);
    assert_eq!(found("from:ann from:joanna").await, [1, 2]);
    // Joanna is not Ann; whoever sent it for somebody else counts, as in the search on this computer.
    assert_eq!(found("-from:ann").await, [2, 4, 5]);
    assert_eq!(found("hello -from:joanna -to:ann").await, [1, 3, 4, 5]);
    assert_eq!(found("cc:anna").await, [] as [u32; 0]);
    assert_eq!(found("-cc:joanna").await, [1, 2, 4, 5]);
    assert_eq!(found("from:\"J Smith\"").await, [5]);
    assert_eq!(found("subject:umber").await, [] as [u32; 0]);
    assert_eq!(found("-subject:umber").await, [1, 2, 3, 4, 5]);
    assert_eq!(
        found("subject:num -subject:\"number 3\"").await,
        [1, 2, 4, 5]
    );
}

/// Only the word itself keeps a message out, not its letters in others or in what no reader sees.
#[tokio::test(start_paused = true)]
async fn unwanted_words_are_words() {
    for capabilities in [EVERYTHING, BARE] {
        let fake = Fake::new(capabilities);
        let html = "((\"TEXT\" \"HTML\" (\"CHARSET\" \"utf-8\") NIL NIL \"BASE64\" 60 1 NIL NIL NIL NIL)\
             (\"APPLICATION\" \"PDF\" (\"NAME\" \"Art.pdf\") NIL NIL \"BASE64\" 5 NIL \
             (\"ATTACHMENT\" (\"FILENAME\" \"Art.pdf\")) NIL NIL) \"MIXED\" (\"BOUNDARY\" \"x\") NIL NIL NIL)";
        fake.inbox(|inbox| {
            for (number, subject, words) in [
                (1, "Number", "The budget of the party"),
                (2, "Number", "The budget for art"),
                (3, "Art number", "The budget"),
                (4, "Number", "The budget, plain and simple"),
                (5, "Number", "The budget"),
            ] {
                inbox.add(
                    format!(
                        "Message-ID: <u{number}@example.org>\r\nSubject: {subject} {number}\r\n\
                         From: Bart <bart@example.org>\r\nContent-Type: text/plain\r\n\r\n{words}\r\n"
                    )
                    .as_bytes(),
                );
            }
            // With a file of that name.
            inbox.mails[4].parts = Some(super::common::Parts {
                structure: html.to_owned(),
                sections: [("1".to_owned(), b"VGhlIGJ1ZGdldA==".to_vec())].into(),
            });
            inbox.mails[4].raw.extend_from_slice(b"Art.pdf\r\n");
        });
        let (mailbox, _, _) = ready(&fake).await;
        let found = async |text: &str| {
            let found = search(&mailbox, text, None).await.unwrap();
            assert!(!found.is_cut);
            numbers(&found)
        };
        assert_eq!(found("budget -art").await, [1, 4]);
        assert_eq!(found("budget -plain").await, [1, 2, 3, 5]);
        assert_eq!(found("-party").await, [2, 3, 4, 5]);
        assert_eq!(found("-part").await, [2, 3, 4, 5], "words begin so");
        assert_eq!(found("-\"part\"").await, [1, 2, 3, 4, 5], "this very word");
        assert_eq!(found("budget -bart").await, [] as [u32; 0]);
        assert_eq!(found("budget -\"the budget\" -zebra").await, [] as [u32; 0]);
        assert_eq!(found("budget -zebra -\"plain and\"").await, [1, 2, 3, 5]);
        // More than one question can hold: each message is read.
        let many: Vec<String> = (0..95).map(|number| format!("-zz{number}")).collect();
        assert_eq!(found(&format!("{} -art", many.join(" "))).await, [1, 4]);
        assert_eq!(fake.state().violations, Vec::<String>::new());
    }
}

/// Only what has the letters is read, and what is not given stays.
#[tokio::test(start_paused = true)]
async fn what_has_no_such_letters_is_not_read() {
    let fake = Fake::with_mails(EVERYTHING, 3);
    let (mailbox, _, inbox) = ready(&fake).await;
    let texts = || fake.count("<0.65536>");
    let found = search(&mailbox, "hello -zebra", Some(&inbox))
        .await
        .unwrap();
    assert_eq!((numbers(&found), texts()), (vec![1, 2, 3], 0));
    fake.trick("<0.65536>", Trick::Say("{tag} NO not now\r\n".to_owned()));
    let found = search(&mailbox, "hello -numb", Some(&inbox)).await.unwrap();
    // Their subject says it as well.
    assert_eq!((numbers(&found), texts()), (Vec::new(), 1));
    fake.trick("<0.65536>", Trick::Say("{tag} NO not now\r\n".to_owned()));
    let found = search(&mailbox, "number -hello", Some(&inbox))
        .await
        .unwrap();
    assert_eq!((numbers(&found), texts()), (vec![1, 2, 3], 2));
    let found = search(&mailbox, "number -hello", Some(&inbox))
        .await
        .unwrap();
    assert_eq!((numbers(&found), texts()), (Vec::new(), 3));
}

/// Whether the letters are there is asked of what was found, never of the whole folder: no answer has room for that.
#[tokio::test(start_paused = true)]
async fn unwanted_letters_are_looked_for_in_portions() {
    let fake = Fake::with_mails(EVERYTHING, 260);
    let (mailbox, _, inbox) = ready(&fake).await;
    let before = fake.state().commands.len();
    let found = search(&mailbox, "number -hello", Some(&inbox))
        .await
        .unwrap();
    assert!(numbers(&found).is_empty() && !found.is_cut);
    let asked: Vec<String> = fake.state().commands[before..]
        .iter()
        .filter(|command| command.starts_with("UID SEARCH"))
        .cloned()
        .collect();
    // The messages, and then a hundred of them each time.
    let of = |set: &str| asked.iter().filter(|one| one.contains(set)).count();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert_eq!((of("UID 161:260 "), of("UID 61:160 ")), (1, 1), "{asked:?}");
}

/// A server that does not read a subject before it looks into it finds nothing there.
#[tokio::test(start_paused = true)]
async fn a_word_over_a_message_is_seen_though_the_server_misses_it() {
    let fake = Fake::new(EVERYTHING);
    fake.inbox(|inbox| {
        for (number, subject) in [(1, "=?utf-8?Q?B=C3=BCro_Q4?= 1"), (2, "Q4 2")] {
            let mail = format!(
                "Message-ID: <u{number}@example.org>\r\nSubject: {subject}\r\n\
                 From: =?utf-8?Q?J=C3=B6rg?= <j{number}@example.org>\r\nContent-Type: text/plain\r\n\r\nThe budget\r\n"
            );
            inbox.add(mail.as_bytes());
        }
    });
    let (mailbox, _, inbox) = ready(&fake).await;
    for (text, expected) in [
        ("budget -büro", vec![2]),
        ("budget -\"büro q4\"", vec![2]),
        ("budget -jörg", vec![]),
        ("budget -zebra", vec![1, 2]),
    ] {
        let found = search(&mailbox, text, Some(&inbox)).await.unwrap();
        assert_eq!(numbers(&found), expected, "{text}");
    }
    assert_eq!(fake.count("<0.65536>"), 0);
}

/// The rest can begin as early as the newest that any folder still has.
#[tokio::test(start_paused = true)]
async fn the_date_of_the_rest_is_that_of_its_newest() {
    for (first, second) in [("05", "02"), ("02", "05")] {
        let fake = Fake::with_mails(EVERYTHING, 60);
        fake.folder("Archive", |folder| {
            for number in 1_001..=1_060 {
                folder.add(&mail(number));
            }
            for mail in &mut folder.mails {
                mail.received = format!("{second}-Mar-2026 10:00:00 +0000");
            }
        });
        fake.inbox(|inbox| {
            for mail in &mut inbox.mails {
                mail.received = format!("{first}-Mar-2026 10:00:00 +0000");
            }
        });
        let (mailbox, _, _) = ready(&fake).await;
        let found = search(&mailbox, "hello", None).await.unwrap();
        assert_eq!(found.messages.len(), 100);
        let newest: jiff::Timestamp = "2026-03-05T10:00:00Z".parse().unwrap();
        assert_eq!(
            found.reached.unwrap().unix_millis(),
            newest.as_millisecond()
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_folder_numbered_anew_ends_there_and_says_so() {
    let fake = Fake::with_mails(EVERYTHING, 260);
    fake.folder("Archive", |folder| folder.add(&mail(1_001)));
    let (mailbox, _, _) = ready(&fake).await;
    let first = search(&mailbox, "hello", None).await.unwrap();
    assert!(!first.is_cut);
    fake.inbox(|inbox| inbox.validity += 1);
    let next = search_on(&mailbox, "hello", None, first.next.as_ref())
        .await
        .unwrap();
    assert_eq!((next.messages.len(), next.is_cut), (0, true));
    assert_eq!(next.next, None);
    // One that is gone meanwhile is left out too.
    let first = search(&mailbox, "hello", None).await.unwrap();
    fake.trick(
        "UID SEARCH",
        Trick::Say("{tag} NO [NONEXISTENT] gone\r\n".to_owned()),
    );
    let next = search_on(&mailbox, "hello", None, first.next.as_ref())
        .await
        .unwrap();
    assert_eq!((next.messages.len(), next.is_cut), (0, true));
}

/// What a slow server gave is shown, and the folders after it come with the next page.
#[tokio::test(start_paused = true)]
async fn a_slow_folder_does_not_hold_up_what_was_found() {
    let fake = Fake::with_mails(EVERYTHING, 3);
    fake.folder("Archive", |folder| folder.add(&mail(12)));
    fake.folder("Trash", |folder| folder.add(&mail(21)));
    let (mailbox, _, _) = ready(&fake).await;
    fake.trick("UID SEARCH", Trick::Late(Duration::from_secs(12)));
    let first = search(&mailbox, "hello", None).await.unwrap();
    assert_eq!(numbers(&first), [12]);
    // The rest can be of any date.
    assert_eq!((first.reached, first.is_cut), (None, false));
    let next = search_on(&mailbox, "hello", None, first.next.as_ref())
        .await
        .unwrap();
    assert_eq!(numbers(&next), [1, 2, 3, 21]);
    assert_eq!(next.next, None);
}

/// A folder nobody has a token for yet cannot be named in what is found.
#[tokio::test(start_paused = true)]
async fn a_folder_that_is_not_known_yet_is_told_of() {
    let fake = Fake::with_mails(EVERYTHING, 1);
    let (mailbox, _, _) = ready(&fake).await;
    fake.state().folders.insert("New".to_owned(), Box_::new(""));
    fake.folder("New", |folder| folder.add(&mail(9)));
    let found = search(&mailbox, "hello", None).await.unwrap();
    assert_eq!((numbers(&found), found.is_cut), (vec![1], true));
}

/// Whoever stops searching leaves no connection behind that answers the next question with the last one's answer.
#[tokio::test(start_paused = true)]
async fn a_search_that_is_dropped_disturbs_no_other() {
    let fake = Fake::with_mails(EVERYTHING, 3);
    let (mailbox, _, inbox) = ready(&fake).await;
    for command in ["UID SEARCH", "UID FETCH"] {
        fake.trick(command, Trick::Late(Duration::from_secs(5)));
        let dropped = tokio::time::timeout(
            Duration::from_secs(1),
            search(&mailbox, "hello", Some(&inbox)),
        );
        dropped.await.unwrap_err();
        let found = search(&mailbox, "subject:2", None).await.unwrap();
        assert_eq!(numbers(&found), [2], "{command}");
    }
    assert_eq!(fake.state().violations, Vec::<String>::new());
}

/// Whatever is typed is one text to the server, never a command or another condition.
#[tokio::test(start_paused = true)]
async fn nothing_typed_is_a_command() {
    for capabilities in [EVERYTHING, BARE] {
        let fake = Fake::with_mails(capabilities, 2);
        let (mailbox, _, inbox) = ready(&fake).await;
        for text in [
            "zz\r\nA9 LOGOUT",
            "\"x\\\" ALL\"",
            "zz\\",
            "subject:\"a\\\"\" b\"",
            "{3}",
            "{3+}\r\nabc",
            "\"OR ALL ALL\"",
            "NOT",
            "ALL",
            ") (",
            "\u{0}\u{7f}zz",
            "b\u{fc}t\u{e7}e \u{2028}",
            "from:\"a\\\" OR ALL\"",
        ] {
            let found = search(&mailbox, text, Some(&inbox)).await.unwrap();
            assert_eq!(numbers(&found), [] as [u32; 0], "{text:?}");
        }
        let state = fake.state();
        assert_eq!(state.violations, Vec::<String>::new());
        assert!(
            !state
                .commands
                .iter()
                .any(|given| given.starts_with("LOGOUT"))
        );
    }
}

fn typed() -> impl Strategy<Value = String> {
    "(\\PC{0,4}|[\\x00-\\x20\\x7f]|from:|to:|subject:|attachment:|-|\"|\\\\|\\*|\\(|\\)|\\{4\\+\\}|OR |ALL |NOT |A1 LOGOUT|me| ){0,14}"
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whatever is typed, the server gets commands it can read, and gives an answer.
    #[test]
    fn every_text_can_be_asked_for(text in typed()) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        runtime.block_on(async {
            let fake = Fake::with_mails(BARE, 1);
            let (mailbox, _, inbox) = ready(&fake).await;
            let before = fake.state().commands.len();
            let query = Query::parse(&text);
            let places = Places { accounts: &[], folders: &[] };
            let now = "2026-03-10T12:00[UTC]".parse().unwrap();
            let calendar = Calendar::at(&now, jiff::civil::Weekday::Monday);
            let search = Search { query: &query, places: &places, calendar: &calendar };
            mailbox.search(search, Some(&inbox), None).await.unwrap();
            let state = fake.state();
            assert_eq!(state.violations, Vec::<String>::new());
            for command in &state.commands[before..] {
                let known = ["UID SEARCH ", "UID FETCH ", "SELECT ", "EXAMINE ", "NOOP", "CAPABILITY", "LOGIN ", "AUTHENTICATE ", "CLOSE", "UNSELECT", "ID ", "ENABLE ", "NAMESPACE"];
                assert!(known.iter().any(|name| command.starts_with(name)), "{command:?}");
            }
        });
    }
}

#[tokio::test(start_paused = true)]
async fn a_folder_that_cannot_be_searched_is_told_of() {
    let fake = Fake::with_mails(EVERYTHING, 2);
    fake.folder("Archive", |folder| folder.add(&mail(3)));
    let (mailbox, _, inbox) = ready(&fake).await;
    fake.trick(
        "UID SEARCH",
        Trick::Say("{tag} NO [BADCHARSET (US-ASCII)] not such letters\r\n".to_owned()),
    );
    let found = search(&mailbox, "hello", None).await.unwrap();
    assert!(found.is_cut);
    // The archive comes first.
    assert_eq!(numbers(&found), [1, 2]);
    // The only one there is.
    fake.trick(
        "UID SEARCH",
        Trick::Say("{tag} NO [BADCHARSET (US-ASCII)] not such letters\r\n".to_owned()),
    );
    let error = search(&mailbox, "hello", Some(&inbox)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Other);
    fake.trick("UID SEARCH", Trick::Cut);
    let error = search(&mailbox, "hello", None).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Offline);
}
