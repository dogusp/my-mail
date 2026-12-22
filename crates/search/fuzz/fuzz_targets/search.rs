//! Any query against any message: SQLite takes the query, a message is found by a phrase of its subject
//! exactly when the phrase is marked in it, and the server's query keeps its quotes in pairs.

#![no_main]

use std::cell::RefCell;

use libfuzzer_sys::fuzz_target;
use my_mail_model::{MessageId, Timestamp};
use my_mail_search::{
    Body, Calendar, Document, Field, Highlighter, Kql, LocalQuery, Places, Query, SCHEMA, Weekday,
    index, search, search_best,
};
use rusqlite::Connection;

thread_local! {
    static DATABASE: RefCell<Connection> = RefCell::new(database());
}

fn database() -> Connection {
    let connection = Connection::open_in_memory().expect("a database");
    connection
        .execute_batch(
            "CREATE TABLE messages (id INTEGER PRIMARY KEY, account_id TEXT, folder_id INTEGER,
                received_at INTEGER, is_read INTEGER, flag INTEGER, has_attachments INTEGER, size INTEGER);
             INSERT INTO messages VALUES (1, 'a', 1, 0, 1, 0, 0, 10);",
        )
        .expect("a table");
    connection.execute_batch(SCHEMA).expect("the index");
    connection
}

fuzz_target!(|input: (&str, &str, &str)| {
    let (typed, subject, html) = input;
    let calendar = Calendar::system(Weekday::Monday);
    let places = Places::default();
    let query = Query::parse(typed);
    let kql = Kql::new(&query, &places, &calendar);
    if let Some(expression) = kql.expression() {
        assert_eq!(expression.matches('"').count() % 2, 0);
    }
    let snippet = Highlighter::new(&query).snippet(Field::Body, html, 80);
    for found in snippet.iter().flat_map(|snippet| &snippet.matches) {
        assert!(
            snippet
                .as_ref()
                .is_some_and(|snippet| snippet.text.get(found.clone()).is_some())
        );
    }
    DATABASE.with_borrow(|connection| {
        let transaction = connection.unchecked_transaction().expect("a transaction");
        let mut document = Document {
            message: MessageId::from_raw(1).expect("an id"),
            received_at: Timestamp::from_unix_millis(0),
            subject,
            from: &[],
            to: &[],
            cc: &[],
            body: Body::Html(html),
            attachments: &[subject],
        };
        index(&transaction, &[document]).expect("indexed");
        let local = LocalQuery::new(&query, &places, &calendar);
        search(&transaction, &local, None, 5).expect("searched");
        search_best(&transaction, &local, 5).expect("searched");

        document.body = Body::Missing;
        document.attachments = &[];
        index(&transaction, &[document]).expect("indexed");
        let phrase = Query::parse(&format!("\"{}\"", typed.replace('"', "")));
        let local = LocalQuery::new(&phrase, &places, &calendar);
        if local.limits_anything() {
            let found = !search(&transaction, &local, None, 5)
                .expect("searched")
                .is_empty();
            let marked = !Highlighter::new(&phrase)
                .matches(Field::Subject, subject)
                .is_empty();
            assert_eq!(found, marked);
        }
        transaction.rollback().expect("rolled back");
    });
});
