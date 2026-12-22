//! Any text in the search box: it is read without a panic, its items stand in order in the text, and
//! written again they say the same.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_search::{DateOrder, Filter, Query, Term, Text};

fn terms(query: &Query) -> Vec<(bool, Term)> {
    let items = query.items().iter();
    items
        .map(|item| (item.is_excluded(), item.term().clone()))
        .collect()
}

fuzz_target!(|input: (u8, bool, &str)| {
    let (cursor, month_first, text) = input;
    let order = if month_first {
        DateOrder::MonthFirst
    } else {
        DateOrder::DayFirst
    };
    let query = Query::parse_with(text, order);
    assert_eq!(query.text(), text);
    let mut at = 0;
    for item in query.items() {
        assert!(text[at..item.range().start].trim().is_empty());
        assert!(text.get(item.value_range()).is_some());
        at = item.range().end;
    }
    assert!(text[at..].trim().is_empty());

    let written: Vec<String> = query.items().iter().map(ToString::to_string).collect();
    // Filters that make sense are written as ISO dates; the others as they were typed.
    let again = Query::parse_with(&written.join(" "), order);
    assert_eq!(terms(&query), terms(&again), "{written:?}");

    if let Some(found) = query.complete(usize::from(cursor)) {
        assert!(text.get(found.range).is_some());
    }
    let _ = query.without(usize::from(cursor));
    let filter = Filter::In(Text::exact("a \"b\""));
    let with = Query::parse_with(&query.with(&filter), order);
    assert_eq!(
        with.items().last().map(|item| item.term()),
        Some(&Term::Filter(filter))
    );
});
