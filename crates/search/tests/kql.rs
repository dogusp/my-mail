//! Queries as Microsoft Graph's `$search` is asked them.

mod common;

use common::{account, calendar};
use my_mail_search::{Kql, MAX_KQL_CHARS, Places, Query, Reason};
use proptest::prelude::*;

fn kql(text: &str) -> Kql {
    let accounts = [
        account(1, "Work", "me@example.com", false),
        account(2, "Home", "home@example.org", false),
        account(3, "Old", "old@example.net", true),
    ];
    let places = Places {
        accounts: &accounts,
        folders: &[],
    };
    Kql::new(&Query::parse(text), &places, &calendar())
}

fn reasons(kql: &Kql) -> Vec<(usize, Reason)> {
    let unexpressed = kql.unexpressed().iter();
    unexpressed.map(|part| (part.item, part.reason)).collect()
}

#[test]
fn what_the_server_can_be_asked_exactly() {
    for (text, expression) in [
        ("budget", "budget*"),
        ("budget plan", "budget* AND plan*"),
        ("\"budget plan\"", "\"budget plan\""),
        ("budget -draft", "budget* NOT draft*"),
        ("a b -c -\"d e\"", "(a* AND b*) NOT (c* OR \"d e\")"),
        ("-draft", "NOT draft*"),
        ("-a -b", "NOT (a* OR b*)"),
        ("from:ann to:bob cc:cy", "to:bob* AND cc:cy* AND from:ann*"),
        ("from:ann from:bob x", "x* AND (from:ann* OR from:bob*)"),
        ("from:\"Ann Lee\"", "from:\"Ann Lee\""),
        (
            "from:me",
            "(from:\"me@example.com\" OR from:\"home@example.org\")",
        ),
        (
            "subject:\"plan a\" has:attachment",
            "subject:\"plan a\" AND hasAttachments:true",
        ),
        ("filename:\"api.md\"", "attachment:\"api.md\""),
        ("larger:5MB", "size:5242881..2147483647"),
        ("smaller:1KB", "size:1..1023"),
        ("smaller:100GB", "size:1..2147483647"),
        ("Öğle 会議", "Öğle* AND 会議*"),
        ("AND x OR", "and* AND x* AND or*"),
        ("\"OR\"", "\"OR\""),
        ("\"a \"\"b\"\" c\\d*\"", "\"a b c d\""),
    ] {
        let kql = kql(text);
        assert_eq!(kql.expression(), Some(expression), "{text}");
        assert_eq!(reasons(&kql), [], "{text}");
    }
}

#[test]
fn what_it_cannot_be_asked_is_said() {
    for (text, expression, reason) in [
        ("", None, None),
        ("from:", None, Some(Reason::Empty)),
        ("...", None, Some(Reason::Empty)),
        ("in:...", None, Some(Reason::Empty)),
        ("in:inbox", None, Some(Reason::AskThere)),
        ("-account:work", None, Some(Reason::AskThere)),
        ("is:unread", None, Some(Reason::FilterResults)),
        ("category:red", None, Some(Reason::FilterResults)),
        ("larger:3GB", None, Some(Reason::FilterResults)),
        ("smaller:0", None, Some(Reason::FilterResults)),
        (
            "from:ann@example.com",
            Some("from:\"ann@example.com\""),
            Some(Reason::WholeWords),
        ),
        ("a-b", Some("\"a-b\""), Some(Reason::WholeWords)),
        ("larger:lots x", Some("x*"), Some(Reason::Empty)),
    ] {
        let kql = kql(text);
        assert_eq!(kql.expression(), expression, "{text}");
        let expected: Vec<_> = reason.into_iter().map(|reason| (0, reason)).collect();
        assert_eq!(reasons(&kql)[..expected.len()], expected, "{text}");
    }
}

#[test]
fn days_are_asked_for_wider_and_excluded_narrower() {
    // The days of Istanbul begin at 21:00 UTC the day before.
    for (text, expression) in [
        ("on:2026-12-15", Some("received:2026-12-13..2026-12-16")),
        ("after:2026-12-15", Some("received>=2026-12-13")),
        ("before:2026-12-15", Some("received<=2026-12-15")),
        ("on:last week", Some("received:2026-12-12..2026-12-21")),
        (
            "on:monday on:2026-01-05",
            Some("(received:2026-12-19..2026-12-22 OR received:2026-01-03..2026-01-06)"),
        ),
        ("-on:2026-12-15", None),
        ("-on:last week", Some("NOT received:2026-12-14..2026-12-19")),
        ("-after:2026-12-15", Some("NOT received>=2026-12-15")),
        ("-before:2026-12-15", Some("NOT received<=2026-12-13")),
    ] {
        let kql = kql(text);
        assert_eq!(kql.expression(), expression, "{text}");
        assert!(
            reasons(&kql)
                .iter()
                .all(|(_, reason)| *reason == Reason::FilterResults)
        );
        assert_ne!(reasons(&kql), []);
    }
}

#[test]
fn the_parameter_is_quoted_and_escaped() {
    assert_eq!(
        kql("subject:\"plan a\" x").search_parameter().as_deref(),
        Some("\"subject:\\\"plan a\\\" AND x*\"")
    );
    assert_eq!(kql("is:read").search_parameter(), None);
    assert!(!format!("{:?}", kql("secret")).contains("secret"));
}

#[test]
fn long_queries_are_cut_and_say_so() {
    let kql = kql(&"word ".repeat(1000));
    assert!(kql.expression().unwrap().len() <= MAX_KQL_CHARS);
    assert_eq!(kql.unexpressed().last().unwrap().reason, Reason::TooMuch);
    assert_eq!(kql.unexpressed().last().unwrap().item, 999);
}

proptest! {
    /// Outside quotes there is nothing but what this crate wrote and words.
    #[test]
    fn nothing_typed_becomes_syntax(text in "(\\PC{0,4}|from:|subject:|-|\"|\\\\|\\*|AND |OR |NOT |\\(|\\)|larger:5mb| ){0,14}") {
        let kql = kql(&text);
        let Some(expression) = kql.expression() else { return Ok(()) };
        prop_assert!(!expression.contains('\\'));
        prop_assert_eq!(expression.matches('"').count() % 2, 0);
        let outside: String = expression.split('"').step_by(2).collect::<Vec<_>>().join("Q");
        prop_assert_eq!(outside.matches('(').count(), outside.matches(')').count());
        for part in outside.split([' ', '(', ')']).filter(|part| !part.is_empty()) {
            let known = ["AND", "OR", "NOT", "Q"].contains(&part)
                || part.starts_with("size:")
                || ["from:", "subject:"].iter().any(|name| part.strip_prefix(name).is_some_and(|rest| rest == "Q" || word(rest)))
                || word(part);
            prop_assert!(known, "{} in {}", part, expression);
        }
        prop_assert!(expression.len() <= MAX_KQL_CHARS);
    }
}

fn word(part: &str) -> bool {
    part.strip_suffix('*').is_some_and(|word| {
        !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || !c.is_ascii())
    })
}
