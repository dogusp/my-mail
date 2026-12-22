//! Tests of reading, writing and completing queries.

use proptest::prelude::*;

use super::*;
use crate::dates::Unit;

/// The items as short text: `!` for excluded, then what it is.
fn read(text: &str) -> Vec<String> {
    Query::parse(text).items().iter().map(describe).collect()
}

fn describe(item: &Item) -> String {
    let excluded = if item.is_excluded() { "!" } else { "" };
    let text = |text: &Text| {
        let star = if text.is_exact() { "" } else { "*" };
        format!("{}{star}", text.as_str())
    };
    let term = match item.term() {
        Term::Word(word) => format!("word {}", text(word)),
        Term::Phrase(phrase) => format!("phrase {}", text(phrase)),
        Term::Unfinished(unfinished) => format!(
            "{} {}",
            if unfinished.can_be_finished() {
                "unfinished"
            } else {
                "wrong"
            },
            unfinished.key().name()
        ),
        Term::Filter(filter) => match filter {
            Filter::From(value) => format!("from {}", text(value)),
            Filter::To(value) => format!("to {}", text(value)),
            Filter::Cc(value) => format!("cc {}", text(value)),
            Filter::Subject(value) => format!("subject {}", text(value)),
            Filter::Attachment(value) => format!("attachment {}", text(value)),
            Filter::In(value) => format!("in {}", text(value)),
            Filter::Account(value) => format!("account {}", text(value)),
            Filter::Category(value) => format!("category {}", text(value)),
            other => other.to_string(),
        },
    };
    format!("{excluded}{term}")
}

#[test]
fn words_phrases_and_exclusion() {
    for (text, items) in [
        ("", &[] as &[&str]),
        ("  \t ", &[]),
        ("budget 2026", &["word budget*", "word 2026*"]),
        (
            "\"quarterly report\" x",
            &["phrase quarterly report", "word x*"],
        ),
        (
            "“smart” „deutsch“ ”odd”",
            &["phrase smart", "phrase deutsch", "phrase odd"],
        ),
        (
            "-draft -\"old plan\"",
            &["!word draft*", "!phrase old plan"],
        ),
        ("NOT draft", &["!word draft*"]),
        ("a NOT", &["word a*", "word NOT*"]),
        ("not NOT NOT a", &["word not*", "word NOT*", "!word a*"]),
        ("NOT -a", &["word NOT*", "!word a*"]),
        ("- a --b", &["word -*", "word a*", "!word -b*"]),
        ("\"typing on", &["phrase typing on*"]),
        ("\"", &["phrase *"]),
        ("\"\" a", &["phrase ", "word a*"]),
        ("\"say \"\"hi\"\" now\"", &["phrase say \"hi\" now"]),
        ("\"a\"b", &["phrase a", "word b*"]),
        (
            "http://example.com Re: 12:30 foo:bar",
            &[
                "word http://example.com*",
                "word Re:*",
                "word 12:30*",
                "word foo:bar*",
            ],
        ),
        ("it's a\"b c\"", &["word it's*", "word a\"b*", "word c\"*"]),
    ] {
        assert_eq!(read(text), items, "{text}");
    }
}

#[test]
fn filters() {
    for (text, items) in [
        (
            "from:ann TO:bob Cc:\"Ann Lee\"",
            &["from ann*", "to bob*", "cc Ann Lee"] as &[&str],
        ),
        (
            "subject:plan filename:a.pdf",
            &["subject plan*", "attachment a.pdf*"],
        ),
        (
            "has:attachment has:files hasattachments:yes",
            &["has:attachment"; 3],
        ),
        (
            "is:unread is:READ is:starred",
            &["is:unread", "is:read", "is:flagged"],
        ),
        ("-is:read", &["!is:read"]),
        (
            "in:inbox folder:\"Sent Items\"",
            &["in inbox*", "in Sent Items"],
        ),
        (
            "account:work label:red",
            &["account work*", "category red*"],
        ),
        ("before:2026-12-01 a", &["before:2026-12-01", "word a*"]),
        (
            "after:last week budget",
            &["after:\"last week\"", "word budget*"],
        ),
        ("on:\"last week\"", &["on:\"last week\""]),
        ("since:may 2025 x", &["after:2025-05", "word x*"]),
        ("on:may budget", &["on:\"may\"", "word budget*"]),
        (
            "older_than:7d newer:7 days ago",
            &["before:\"7 days ago\"", "after:\"7 days ago\""],
        ),
        ("larger:5MB smaller:10k", &["larger:5MB", "smaller:10KB"]),
        (
            "size:>1mb size:<=2mb size:3mb",
            &["larger:1MB", "smaller:2MB", "larger:3MB"],
        ),
        ("from: ann b", &["from ann*", "word b*"]),
        ("on: last week b", &["on:\"last week\"", "word b*"]),
        ("from:\"ann le", &["from ann le*"]),
        ("NOT from:ann", &["!from ann*"]),
    ] {
        assert_eq!(read(text), items, "{text}");
    }
}

#[test]
fn half_typed_filters_limit_nothing() {
    for (text, items) in [
        ("from:", &["unfinished from"] as &[&str]),
        ("from: ", &["unfinished from"]),
        ("from:\"\"", &["unfinished from"]),
        ("from: is:read", &["unfinished from", "is:read"]),
        ("from: -a", &["unfinished from", "!word a*"]),
        ("from: NOT a", &["unfinished from", "!word a*"]),
        ("is:unr", &["unfinished is"]),
        ("is:banana", &["wrong is"]),
        ("is: banana", &["unfinished is", "word banana*"]),
        ("has:att", &["unfinished has"]),
        ("has:cats", &["wrong has"]),
        ("before:20", &["unfinished before"]),
        ("before:2026-13", &["unfinished before"]),
        ("before:soon", &["wrong before"]),
        ("on:last", &["unfinished on"]),
        ("on:last mo", &["unfinished on"]),
        ("on:last 7 da", &["unfinished on"]),
        (
            "on:last budget x",
            &["unfinished on", "word budget*", "word x*"],
        ),
        ("before: budget", &["unfinished before", "word budget*"]),
        ("larger:", &["unfinished larger"]),
        ("larger:1.", &["unfinished larger"]),
        ("larger:>", &["unfinished larger"]),
        ("larger:lots", &["wrong larger"]),
    ] {
        assert_eq!(read(text), items, "{text}");
    }
}

#[test]
fn positions_are_those_in_the_text() {
    let text = "é -from:\"ann lee\"  NOT is:read on:last week x";
    let query = Query::parse(text);
    let parts: Vec<_> = query
        .items()
        .iter()
        .map(|item| (&text[item.range()], &text[item.value_range()]))
        .collect();
    assert_eq!(
        parts,
        [
            ("é", "é"),
            ("-from:\"ann lee\"", "\"ann lee\""),
            ("NOT is:read", "read"),
            ("on:last week", "last week"),
            ("x", "x"),
        ]
    );
    assert_eq!(query.text(), text);
    assert_eq!(query.to_string(), text);
}

#[test]
fn chips_are_removed_and_added() {
    let query = Query::parse(" a  from:bob   b ");
    assert_eq!(query.without(1), " a b ");
    assert_eq!(query.without(0), "from:bob   b ");
    assert_eq!(query.without(2), " a  from:bob");
    assert_eq!(query.without(9), query.text());

    let ann = Filter::From(Text::exact("Ann \"A\" Lee"));
    assert_eq!(
        query.with(&ann),
        " a  from:bob   b from:\"Ann \"\"A\"\" Lee\""
    );
    assert_eq!(
        Query::parse("").with(&Filter::HasAttachment),
        "has:attachment"
    );
    for open in ["\"a b", "x from:\"a b", "\"a\"\"", "\"", "\"a \"\" "] {
        let text = Query::parse(open).with(&ann);
        let items = Query::parse(&text);
        assert_eq!(
            items.items().last().unwrap().term(),
            &Term::Filter(ann.clone()),
            "{text}"
        );
    }
}

#[test]
fn dates_follow_the_order_asked_for() {
    let query = Query::parse_with("on:5/6/2026", DateOrder::MonthFirst);
    assert_eq!(query.items()[0].to_string(), "on:2026-05-06");
    assert_eq!(read("on:5/6/2026"), ["on:2026-06-05"]);
    let Term::Filter(Filter::On(when)) = Query::parse("on:this month").items()[0].term().clone()
    else {
        panic!("a date");
    };
    assert_eq!(when, When::This(Unit::Month));
}

fn offered(text: &str) -> Option<(CompletionKind, String, String, Vec<String>)> {
    let cursor = text.find('|').unwrap();
    let text = text.replace('|', "");
    let found = Query::parse(&text).complete(cursor)?;
    Some((
        found.kind,
        text[found.range].to_owned(),
        found.typed,
        found.choices,
    ))
}

#[test]
fn completing_names() {
    let name = |text| {
        offered(text).map(|(kind, range, _, choices)| {
            assert_eq!(kind, CompletionKind::Name);
            (range, choices.join(" "))
        })
    };
    let found = |range: &str, choices: &str| Some((range.to_owned(), choices.to_owned()));
    assert_eq!(name("x fr|"), found("fr", "from:"));
    assert_eq!(name("-S|"), found("S", "subject: smaller:"));
    assert_eq!(name("NOT s|u"), found("su", "subject: smaller:"));
    assert_eq!(name("-fr|om:ann"), found("from:", "from:"));
    for nothing in ["|", "x |", "budget|", "\"fr|", "|from", "x |fr"] {
        assert_eq!(name(nothing), None, "{nothing}");
    }
}

#[test]
fn completing_values() {
    let value = |text| {
        offered(text).map(|(kind, range, typed, choices)| {
            let CompletionKind::Value(key) = kind else {
                panic!("a value: {text}")
            };
            (key, range, typed, choices.join(" "))
        })
    };
    let found = |key, range: &str, typed: &str, choices: &str| {
        Some((key, range.to_owned(), typed.to_owned(), choices.to_owned()))
    };
    assert_eq!(
        value("is:|"),
        found(FilterKey::Is, "", "", "unread read flagged")
    );
    assert_eq!(value("is:un|"), found(FilterKey::Is, "un", "un", "unread"));
    assert_eq!(
        value("is: |"),
        found(FilterKey::Is, "", "", "unread read flagged")
    );
    assert_eq!(value("has:|"), found(FilterKey::Has, "", "", "attachment"));
    assert_eq!(
        value("on:la|"),
        found(
            FilterKey::On,
            "la",
            "la",
            "\"last week\" \"last month\" \"last year\""
        )
    );
    assert_eq!(
        value("on:last w|"),
        found(FilterKey::On, "last w", "last w", "\"last week\"")
    );
    assert_eq!(
        value("from:\"Ann L|"),
        found(FilterKey::From, "\"Ann L", "Ann L", "")
    );
    assert_eq!(value("from:a|nn b"), found(FilterKey::From, "ann", "a", ""));
    assert_eq!(Query::parse("é").complete(1), None);
    assert_eq!(Query::parse("a").complete(99), None);
}

#[test]
fn debug_output_says_nothing_of_what_was_typed() {
    let query = Query::parse("secret \"secret\" from:secret is:secret before:secret");
    let shown = format!("{query:?} {:?}", query.complete(48));
    assert!(!shown.contains("secret"), "{shown}");
}

/// Text made of what matters to the parser.
fn typed() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just(" ".to_owned()),
        Just("\"".to_owned()),
        Just("-".to_owned()),
        Just("NOT ".to_owned()),
        "(from|is|on|before|larger|in|has|foo): ?",
        "(unread|last|week|7|days|ago|may|2025|2026-12-01|attachment|5mb)",
        "[“”„a-zé:. ]{0,4}",
        any::<char>().prop_map(String::from),
    ];
    proptest::collection::vec(piece, 0..12).prop_map(|pieces| pieces.concat())
}

proptest! {
    #[test]
    fn any_text_is_a_query_that_reads_the_same_when_written(text in typed()) {
        let query = Query::parse(&text);
        prop_assert_eq!(query.text(), &text);
        let written: Vec<_> = query.items().iter().map(ToString::to_string).collect();
        let written = written.join(" ");
        let again = Query::parse(&written);
        let parts = |query: &Query| -> Vec<(bool, Term)> {
            query.items().iter().map(|item| (item.is_excluded(), item.term().clone())).collect()
        };
        prop_assert_eq!(parts(&query), parts(&again), "{}", written);
    }

    #[test]
    fn items_cover_everything_but_white_space(text in typed()) {
        let query = Query::parse(&text);
        let mut at = 0;
        for item in query.items() {
            prop_assert!(text[at..item.range().start].trim().is_empty());
            prop_assert!(item.range().start < item.range().end);
            let value = item.value_range();
            prop_assert!(item.range().start <= value.start && value.end <= item.range().end);
            prop_assert!(text.get(value).is_some());
            at = item.range().end;
        }
        prop_assert!(text[at..].trim().is_empty());
    }

    #[test]
    fn completing_and_editing_never_fail(text in typed(), cursor in 0..80_usize) {
        let query = Query::parse(&text);
        if let Some(found) = query.complete(cursor) {
            prop_assert!(text.get(found.range).is_some());
        }
        let _ = query.without(cursor);
        let filter = Filter::Subject(Text::exact(&text));
        let with = Query::parse(&query.with(&filter));
        if !text.trim().is_empty() {
            prop_assert_eq!(with.items().last().map(Item::term), Some(&Term::Filter(filter)));
        }
    }
}
