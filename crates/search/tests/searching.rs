//! Messages put into the index and found again.

mod common;

use common::{Mail, account, database, document, fill, folder, found, insert, local, person, time};
use my_mail_model::{FolderRole, MessageId, Timestamp};
use my_mail_search::{
    Body, Document, Field, Indexed, Places, Reason, SearchError, Unexpressed, count, index,
    indexed, missing, remove, search, search_best, set_categories, tidy,
};
use proptest::prelude::*;
use rusqlite::Connection;

const NOWHERE: Places<'static> = Places {
    accounts: &[],
    folders: &[],
};

fn subjects(subjects: &[&'static str]) -> Connection {
    let connection = database();
    let mails: Vec<Mail> = subjects
        .iter()
        .map(|subject| Mail {
            subject,
            from: Vec::new(),
            to: Vec::new(),
            ..Mail::default()
        })
        .collect();
    fill(&connection, &mails);
    connection
}

#[test]
fn words_phrases_and_exclusions() {
    let connection = subjects(&[
        "Budget 2026",        // 1
        "The budgets, final", // 2
        "Final budget plan",  // 3
        "Holiday plan",       // 4
    ]);
    for (query, expected) in [
        ("budget", &[3, 2, 1][..]),
        ("BUDG", &[3, 2, 1]),
        ("\"budget\"", &[3, 1]),
        ("plan budget", &[3]),
        ("\"budget plan\"", &[3]),
        ("\"plan budget\"", &[]),
        ("\"budget pl", &[3]),
        ("budget -final", &[1]),
        ("-budget", &[4]),
        ("-budget -holiday", &[]),
        ("NOT \"budget plan\"", &[4, 2, 1]),
        ("nothing", &[]),
        ("final OR", &[]),
        ("budget*", &[3, 2, 1]),
        ("...", &[4, 3, 2, 1]),
        ("", &[4, 3, 2, 1]),
    ] {
        assert_eq!(found(&connection, query, &NOWHERE), expected, "{query}");
    }
}

#[test]
fn what_looks_like_syntax_is_only_text() {
    let connection = subjects(&[
        "near and or not \"quoted\" {subject} col*",
        "'; DROP TABLE messages; --",
    ]);
    for query in [
        "\"near\" and or",
        "\"\"\"quoted\"\"\"",
        "{subject}",
        "subject:{subject}",
        "col*",
        "^near",
        "near(and or)",
        "near+and",
    ] {
        assert_eq!(found(&connection, query, &NOWHERE), [1], "{query}");
    }
    assert_eq!(
        found(&connection, "'; DROP TABLE messages; --", &NOWHERE),
        [2]
    );
    assert_eq!(
        found(&connection, "category:' in:' from:'", &NOWHERE),
        [2, 1]
    );
}

#[test]
fn languages() {
    let connection = subjects(&[
        "ISPARTA'da toplantı",     // 1
        "ısparta İzmir",           // 2
        "Müller, Hauptstraße 5",   // 3
        "明日の会議室について",    // 4
        "اجتماع مُهِمّ",              // 5
        "회의에서 논의",           // 6
        "ประชุมพรุ่งนี้",               // 7
        "Re\u{301}sume\u{301} 🎉", // 8
    ]);
    for (query, expected) in [
        ("isparta", &[2, 1][..]),
        ("Isparta", &[2, 1]),
        ("ıspartA", &[2, 1]),
        ("izmir", &[2]),
        ("TOPLANTI", &[1]),
        ("toplanti", &[1]),
        ("muller", &[3]),
        ("HAUPTSTRASSE", &[3]),
        ("会議", &[4]),
        ("議会", &[]),
        ("会議室", &[4]),
        ("مهم", &[5]),
        ("회의", &[6]),
        ("ประชุม", &[7]),
        ("resume", &[8]),
        ("résumé", &[8]),
        ("🎉", &[8]),
    ] {
        assert_eq!(found(&connection, query, &NOWHERE), expected, "{query}");
    }
}

/// Six messages over two accounts and a third that is being removed.
fn mailbox() -> (
    Connection,
    Vec<my_mail_model::Account>,
    Vec<my_mail_model::Folder>,
) {
    let accounts = vec![
        account(1, "Work", "me@example.com", false),
        account(2, "Home", "home@example.org", false),
        account(3, "Old", "old@example.net", true),
    ];
    let folders = vec![
        folder(1, &accounts[0], "Posteingang", FolderRole::Inbox),
        folder(2, &accounts[0], "Projects", FolderRole::Regular),
        folder(3, &accounts[1], "Inbox", FolderRole::Inbox),
        folder(4, &accounts[1], "Project Pläne", FolderRole::Regular),
        folder(5, &accounts[2], "Inbox", FolderRole::Inbox),
    ];
    let connection = database();
    fill(
        &connection,
        &[
            // 1: this month, unread
            Mail {
                subject: "Plan for Bob",
                read: false,
                body: "Ann wrote this",
                ..Mail::default()
            },
            // 2: last week, with a file
            Mail {
                folder: 2,
                at: (2026, 12, 15, 0),
                from: vec![person("Bob Stone", "bob@example.com")],
                cc: vec![person("Ann Lee", "ann@example.com")],
                subject: "Report",
                attachments: &["Invoice2026_final.pdf"],
                size: 6 << 20,
                ..Mail::default()
            },
            // 3: this week, flagged, in a category
            Mail {
                account: 2,
                folder: 3,
                at: (2026, 12, 21, 0),
                to: vec![person("", "home@example.org")],
                subject: "Tickets",
                categories: &["Red category", "Reise"],
                flag: 1,
                ..Mail::default()
            },
            // 4: last year, its size not known, flag complete
            Mail {
                account: 2,
                folder: 4,
                at: (2025, 12, 31, 23),
                from: vec![person("Me", "me@example.com")],
                to: vec![person("Bob Stone", "bob@example.com")],
                subject: "Year end",
                flag: 2,
                size: -1,
                ..Mail::default()
            },
            // 5: in the account that is being removed
            Mail {
                account: 3,
                folder: 5,
                at: (2026, 12, 20, 23),
                subject: "Plan",
                ..Mail::default()
            },
        ],
    );
    (connection, accounts, folders)
}

#[test]
fn filters() {
    let (connection, accounts, folders) = mailbox();
    let places = Places {
        accounts: &accounts,
        folders: &folders,
    };
    for (query, expected) in [
        ("", &[3, 2, 1, 4][..]),
        ("from:ann", &[3, 1]),
        ("from:ann@example.com", &[3, 1]),
        ("from:bob from:ann", &[3, 2, 1]),
        ("from:me", &[4]),
        ("from:\"me\"", &[4]),
        ("-from:me -from:bob", &[3, 1]),
        ("to:me", &[3, 2, 1]),
        ("to:me to:bob", &[]),
        ("cc:ann", &[2]),
        ("subject:ann", &[]),
        ("subject:plan", &[1]),
        ("ann", &[3, 2, 1]),
        ("attachment:invoice", &[2]),
        ("filename:2026", &[2]),
        ("filename:final.pdf", &[2]),
        ("has:attachment", &[2]),
        ("-has:attachment", &[3, 1, 4]),
        ("is:unread", &[1]),
        ("-is:unread", &[3, 2, 4]),
        ("is:read is:unread", &[]),
        ("is:flagged", &[3]),
        ("in:inbox", &[3, 1]),
        ("in:posteingang", &[1]),
        ("in:projects", &[2]),
        ("in:proj", &[2, 4]),
        ("in:plane in:inbox", &[3, 1, 4]),
        ("in:nowhere", &[]),
        ("-in:nowhere", &[3, 2, 1, 4]),
        ("-in:inbox", &[2, 4]),
        ("account:work", &[2, 1]),
        ("account:home@example.org", &[3, 4]),
        ("account:old", &[]),
        ("-account:work", &[3, 4]),
        ("category:red", &[3]),
        ("category:\"red\"", &[3]),
        ("category:\"re\"", &[]),
        ("category:re", &[3]),
        ("category:\"red category\"", &[3]),
        ("category:cat", &[3]),
        ("-category:reise", &[2, 1, 4]),
        ("larger:5mb", &[2]),
        ("smaller:5mb", &[3, 1]),
        ("-larger:5mb", &[3, 1, 4]),
        ("on:last week", &[2]),
        ("on:this week", &[3]),
        ("after:this week", &[3]),
        ("before:this week", &[2, 1, 4]),
        ("before:2026", &[4]),
        ("-after:2026", &[4]),
        ("after:2026-12-15", &[3, 2]),
        ("after:2026-12-02 before:2026-12-21", &[2]),
        ("on:2026-12-15 on:monday", &[3, 2]),
        ("-on:this month", &[4]),
        ("after:2027", &[]),
        ("before:2026 after:2026", &[]),
        ("plan in:inbox is:unread from:ann after:2026", &[1]),
        ("is:banana from:", &[3, 2, 1, 4]),
    ] {
        assert_eq!(found(&connection, query, &places), expected, "{query}");
    }
}

#[test]
fn what_does_not_count_is_said() {
    let places = NOWHERE;
    assert!(!local("", &places).limits_anything());
    let query = local("from: ... is:x a", &places);
    let empty = |item| Unexpressed {
        item,
        reason: Reason::Empty,
    };
    assert_eq!(query.unexpressed(), [empty(0), empty(1)]);
    assert!(query.limits_anything());
    for nothing in ["in:...", "account:-", "category:.", "-\"?\"", "from:@"] {
        let query = local(nothing, &places);
        assert_eq!(query.unexpressed(), [empty(0)], "{nothing}");
        assert!(!query.limits_anything());
    }
    assert!(local("in:nowhere", &places).limits_anything());
}

#[test]
fn a_page_pasted_into_the_search_box_is_searched_for_its_start() {
    let connection = subjects(&["word"]);
    let query = local(&"word ".repeat(5000), &NOWHERE);
    assert_eq!(query.unexpressed().len(), 5000 - 256);
    assert_eq!(query.unexpressed()[0].reason, Reason::TooMuch);
    assert_eq!(search(&connection, &query, None, 10).unwrap().len(), 1);
    let excluded = local(&"-other ".repeat(256), &NOWHERE);
    assert_eq!(search(&connection, &excluded, None, 10).unwrap().len(), 1);
    let phrase = format!("\"{}\"", "word ".repeat(256));
    assert_eq!(
        search(&connection, &local(&phrase, &NOWHERE), None, 10).unwrap(),
        []
    );
}

#[test]
fn windows_continue_where_the_last_one_ended() {
    let connection = subjects(&["a one", "a two", "b", "a three", "a four"]);
    for text in ["a", "", "-b"] {
        let query = local(text, &NOWHERE);
        let all = search(&connection, &query, None, 100).unwrap();
        let mut windows = Vec::new();
        let mut after = None;
        loop {
            let window = search(&connection, &query, after, 2).unwrap();
            let Some(last) = window.last() else { break };
            after = Some(last.position);
            windows.extend(window);
        }
        assert_eq!(windows, all, "{text}");
        assert_eq!(count(&connection, &query, 2).unwrap(), 2);
        assert_eq!(search(&connection, &query, None, 0).unwrap(), []);
    }
}

#[test]
fn the_best_matches_are_those_the_message_is_about() {
    let connection = database();
    let body = "A long text that is about other things and mentions the harbour once in passing.";
    fill(
        &connection,
        &[
            Mail {
                subject: "Harbour",
                ..Mail::default()
            },
            Mail {
                subject: "Other",
                body,
                at: (2026, 12, 9, 1),
                ..Mail::default()
            },
            Mail {
                subject: "Harbour",
                at: (2026, 12, 3, 1),
                ..Mail::default()
            },
        ],
    );
    let ids = |text| -> Vec<i64> {
        let hits = search_best(&connection, &local(text, &NOWHERE), 10).unwrap();
        hits.iter().map(|hit| hit.message.raw()).collect()
    };
    assert_eq!(ids("harbour"), [3, 1, 2]);
    assert_eq!(ids("harbour -passing"), [3, 1]);
    assert_eq!(ids("is:read"), [2, 3, 1]);
}

#[test]
fn html_is_indexed_as_the_text_it_shows() {
    let connection = database();
    let mail = Mail::default();
    let id = insert(&connection, &mail);
    let html = "<style>.hidden{}</style><p>Quarterly re<b>port</b></p><a href=https://tracker.example>x</a>";
    let mut entry = document(id, &mail);
    entry.body = Body::Html(html);
    index(&connection, &[entry]).unwrap();
    assert_eq!(found(&connection, "\"quarterly report\"", &NOWHERE), [1]);
    for absent in ["hidden", "tracker", "href"] {
        assert_eq!(found(&connection, absent, &NOWHERE), [0_i64; 0], "{absent}");
    }
}

#[test]
fn a_huge_body_is_indexed_up_to_a_limit() {
    let connection = database();
    let mail = Mail::default();
    let id = insert(&connection, &mail);
    let body = format!(
        "start {} end",
        "é ".repeat(my_mail_search::MAX_BODY_BYTES / 4)
    );
    let mut entry = document(id, &mail);
    entry.body = Body::Text(&body);
    index(&connection, &[entry]).unwrap();
    assert_eq!(found(&connection, "end", &NOWHERE), [1]);
    let body = format!("start {} end", "é ".repeat(my_mail_search::MAX_BODY_BYTES));
    entry.body = Body::Text(&body);
    index(&connection, &[entry]).unwrap();
    assert_eq!(found(&connection, "start", &NOWHERE), [1]);
    assert_eq!(found(&connection, "end", &NOWHERE), [0_i64; 0]);
}

#[test]
fn a_message_is_replaced_and_moves_in_time() {
    let connection = database();
    fill(
        &connection,
        &[
            Mail {
                subject: "first",
                ..Mail::default()
            },
            Mail {
                subject: "second",
                ..Mail::default()
            },
        ],
    );
    let id = MessageId::from_raw(1).unwrap();
    let mail = Mail {
        subject: "changed",
        at: (2026, 12, 5, 1),
        ..Mail::default()
    };
    let mut entry = document(id, &mail);
    entry.body = Body::Missing;
    assert_eq!(indexed(&connection, id).unwrap(), Indexed::Fully);
    index(&connection, &[entry]).unwrap();
    assert_eq!(indexed(&connection, id).unwrap(), Indexed::WithoutBody);
    assert_eq!(found(&connection, "first", &NOWHERE), [0_i64; 0]);
    assert_eq!(found(&connection, "", &NOWHERE), [1, 2]);
    assert_eq!(found(&connection, "changed", &NOWHERE), [1]);
}

#[test]
fn deleted_messages_leave_the_index() {
    let connection = subjects(&["one same", "two same", "three same"]);
    let id = |raw| MessageId::from_raw(raw).unwrap();
    set_categories(&connection, id(1), &["Red"]).unwrap();
    connection
        .execute("DELETE FROM messages WHERE id = 1", [])
        .unwrap();
    assert_eq!(found(&connection, "same", &NOWHERE), [3, 2]);
    assert_eq!(indexed(&connection, id(1)).unwrap(), Indexed::No);
    let left: i64 = connection
        .query_row("SELECT count(*) FROM search_categories", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(left, 0);

    set_categories(&connection, id(2), &["Red", "red", "...", "Blue"]).unwrap();
    assert_eq!(found(&connection, "category:red", &NOWHERE), [2]);
    set_categories(&connection, id(2), &["Blue"]).unwrap();
    assert_eq!(found(&connection, "category:red", &NOWHERE), [0_i64; 0]);

    remove(&connection, &[id(2), id(99)]).unwrap();
    assert_eq!(found(&connection, "same", &NOWHERE), [3]);
    assert_eq!(found(&connection, "category:blue", &NOWHERE), [0_i64; 0]);
    assert_eq!(missing(&connection, 10).unwrap(), [id(2)]);
    assert_eq!(missing(&connection, 0).unwrap(), []);
}

#[test]
fn tidying_ends_and_changes_no_result() {
    let connection = database();
    for round in 0..40 {
        fill(
            &connection,
            &[Mail {
                subject: "same words",
                ..Mail::default()
            }],
        );
        if round % 3 == 0 {
            connection
                .execute("DELETE FROM messages WHERE id = ?", [round + 1])
                .unwrap();
        }
    }
    let before = found(&connection, "same", &NOWHERE);
    assert_eq!(before.len(), 26);
    let rounds = (0..1000)
        .take_while(|_| tidy(&connection, 16).unwrap())
        .count();
    assert!(rounds < 1000);
    assert_eq!(found(&connection, "same", &NOWHERE), before);
    connection
        .execute(
            "INSERT INTO search_index (search_index) VALUES ('integrity-check')",
            [],
        )
        .unwrap();
}

#[test]
fn changes_belong_to_the_callers_transaction() {
    let connection = subjects(&["kept"]);
    let mail = Mail {
        subject: "gone",
        ..Mail::default()
    };
    let transaction = connection.unchecked_transaction().unwrap();
    let id = insert(&transaction, &mail);
    index(&transaction, &[document(id, &mail)]).unwrap();
    assert_eq!(found(&transaction, "gone", &NOWHERE), [2]);
    transaction.rollback().unwrap();
    assert_eq!(found(&connection, "gone", &NOWHERE), [0_i64; 0]);
    assert_eq!(found(&connection, "kept", &NOWHERE), [1]);
}

#[test]
fn a_batch_with_an_unknown_message_changes_nothing() {
    let connection = database();
    let mail = Mail {
        subject: "known",
        ..Mail::default()
    };
    let id = insert(&connection, &mail);
    let unknown = document(MessageId::from_raw(77).unwrap(), &mail);
    let error = index(&connection, &[document(id, &mail), unknown]).unwrap_err();
    assert!(matches!(error, SearchError::Sqlite(_)));
    assert_eq!(error.to_string(), "the search index could not be used");
    assert_eq!(found(&connection, "known", &NOWHERE), [0_i64; 0]);
    assert!(set_categories(&connection, unknown.message, &["Red"]).is_err());
}

/// A server that moved a mailbox can give thousands of messages the same time.
#[test]
fn many_messages_of_one_second_all_have_a_place() {
    let connection = database();
    let at = |day, hour| Mail {
        at: (2026, 12, day, hour),
        ..Mail::default()
    };
    // The last second of the day, so that the numbers run into the next one.
    let last_second = Timestamp::from_unix_millis(time((2026, 12, 2, 0)).unix_millis() - 1);
    let mail = at(1, 23);
    let ids: Vec<_> = (0..500).map(|_| insert(&connection, &mail)).collect();
    let documents: Vec<_> = ids
        .iter()
        .map(|id| Document {
            received_at: last_second,
            ..document(*id, &mail)
        })
        .collect();
    index(&connection, &documents).unwrap();
    fill(&connection, &[at(2, 0), at(1, 12)]);
    let all: Vec<i64> = (1..=500).rev().collect();
    let day = found(&connection, "ann on:2026-12-01", &NOWHERE);
    assert_eq!(day[..500], all);
    assert_eq!(day[500..], [502]);
    assert_eq!(found(&connection, "after:2026-12-02", &NOWHERE), [501]);
    assert_eq!(
        found(
            &connection,
            "before:2026-12-02 on:2026-12-01 on:2025",
            &NOWHERE
        )
        .len(),
        501
    );
}

#[test]
fn any_time_can_be_indexed() {
    let connection = database();
    let mail = Mail::default();
    let times = [i64::MIN, -1, 0, i64::MAX];
    for millis in times {
        let id = insert(&connection, &mail);
        let entry = Document {
            received_at: Timestamp::from_unix_millis(millis),
            ..document(id, &mail)
        };
        index(&connection, &[entry]).unwrap();
    }
    assert_eq!(found(&connection, "ann", &NOWHERE), [4, 3, 2, 1]);
    assert_eq!(found(&connection, "before:1971", &NOWHERE), [3, 2, 1]);
}

/// Words that fold alike, and some that do not.
const WORDS: [&str; 12] = [
    "plan", "Plans", "ısı", "ISI", "isi", "Straße", "strasse", "会議", "会", "a", "é", "x1",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// The index finds exactly the messages in which the same words are marked.
    #[test]
    fn what_is_found_is_what_is_marked(
        texts in proptest::collection::vec(proptest::collection::vec(0..WORDS.len(), 0..6), 1..6),
        wanted in proptest::collection::vec(0..WORDS.len(), 1..3),
        exact in any::<bool>(),
    ) {
        let connection = database();
        let texts: Vec<String> = texts
            .iter()
            .map(|words| words.iter().map(|&word| WORDS[word]).collect::<Vec<_>>().join(" "))
            .collect();
        let mail = Mail { from: Vec::new(), to: Vec::new(), ..Mail::default() };
        for text in &texts {
            let id = insert(&connection, &mail);
            let entry = Document { subject: text, ..document(id, &mail) };
            index(&connection, &[entry]).unwrap();
        }
        let words = wanted.iter().map(|&word| WORDS[word]).collect::<Vec<_>>().join(" ");
        let query = format!("\"{words}{}", if exact { "\"" } else { "" });
        let highlighter = common::highlighter(&query);
        let mut marked: Vec<i64> = texts
            .iter()
            .zip(1..)
            .filter(|(text, _)| !highlighter.matches(Field::Subject, text).is_empty())
            .map(|(_, id)| id)
            .collect();
        marked.reverse();
        prop_assert_eq!(found(&connection, &query, &NOWHERE), marked, "{}", query);
    }

    #[test]
    fn any_query_runs(text in "(\\PC{0,3}|from:|to:|-|\"|NOT |is:unread|on:last week|in:x| ){0,12}") {
        let (connection, accounts, folders) = mailbox();
        let places = Places { accounts: &accounts, folders: &folders };
        let query = local(&text, &places);
        search(&connection, &query, None, 5).unwrap();
        search_best(&connection, &query, 5).unwrap();
        count(&connection, &query, 5).unwrap();
    }
}
