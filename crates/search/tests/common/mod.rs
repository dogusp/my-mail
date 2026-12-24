//! A database with the part of my-mail-store's schema that searching reads, and messages in it.

#![allow(dead_code, reason = "each test file uses a part of it")]
#![allow(
    clippy::unwrap_used,
    reason = "helpers of tests are not recognised as tests"
)]

use jiff::civil::date;
use my_mail_model::{
    Account, AppRegistration, ClaimedAddress, DisplayName, Folder, FolderId, FolderName,
    FolderRole, IdentityKey, Mailbox, MessageId, ObjectId, Timestamp,
};
use my_mail_search::{
    Body, Calendar, Document, Highlighter, LocalQuery, Places, Query, SCHEMA, Weekday,
};
use rusqlite::{Connection, params};

/// Tuesday, 22 December 2026, 15:30 in Istanbul (UTC+3, no clock changes).
pub(crate) fn calendar() -> Calendar {
    let now = date(2026, 12, 22).at(15, 30, 0, 0);
    Calendar::at(&now.in_tz("Europe/Istanbul").unwrap(), Weekday::Monday)
}

pub(crate) fn database() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    create_tables(&connection);
    connection
}

/// With the settings my-mail-store gives its connection that matter to the index.
pub(crate) fn create_tables(connection: &Connection) {
    connection
        .execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA trusted_schema = OFF;
             CREATE TABLE messages (
                id              INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id      TEXT    NOT NULL,
                folder_id       INTEGER NOT NULL,
                received_at     INTEGER NOT NULL,
                is_read         INTEGER NOT NULL,
                flag            INTEGER NOT NULL,
                has_attachments INTEGER NOT NULL,
                size            INTEGER NOT NULL
             ) STRICT;",
        )
        .unwrap();
    connection
        .set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true)
        .unwrap();
    connection.execute_batch(SCHEMA).unwrap();
}

pub(crate) fn account(number: u8, name: &str, address: &str, removal_pending: bool) -> Account {
    let mut object = [0x55; 16];
    object[15] = number;
    Account {
        id: format!("00000000-0000-4000-8000-0000000000{number:02}")
            .parse()
            .unwrap(),
        identity: IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: ObjectId::from_bytes(object).unwrap(),
        }
        .into(),
        address: address.parse().unwrap(),
        display_name: DisplayName::new(name),
        registration: AppRegistration::MyMail,
        access: my_mail_model::MailAccess::Graph,
        added_at: Timestamp::from_unix_millis(0),
        position: u32::from(number),
        removal_pending,
    }
}

pub(crate) fn folder(id: i64, account: &Account, name: &str, role: FolderRole) -> Folder {
    Folder {
        id: FolderId::from_raw(id).unwrap(),
        account: account.id,
        server_id: format!("folder{id}").parse().unwrap(),
        parent: None,
        name: FolderName::new(name),
        role,
        unread: 0,
        total: 0,
        hidden: false,
    }
}

pub(crate) fn person(name: &str, address: &str) -> Mailbox {
    Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    }
}

/// A message as a test writes it down.
pub(crate) struct Mail {
    pub(crate) account: u8,
    pub(crate) folder: i64,
    /// Local time in the [`calendar`]'s zone: year, month, day, hour.
    pub(crate) at: (i16, i8, i8, i8),
    pub(crate) from: Vec<Mailbox>,
    pub(crate) to: Vec<Mailbox>,
    pub(crate) cc: Vec<Mailbox>,
    pub(crate) subject: &'static str,
    pub(crate) body: &'static str,
    pub(crate) attachments: &'static [&'static str],
    pub(crate) categories: &'static [&'static str],
    pub(crate) read: bool,
    pub(crate) flag: i64,
    pub(crate) size: i64,
}

impl Default for Mail {
    fn default() -> Self {
        Self {
            account: 1,
            folder: 1,
            at: (2026, 12, 1, 12),
            from: vec![person("Ann Lee", "ann@example.com")],
            to: vec![person("Me", "me@example.com")],
            cc: Vec::new(),
            subject: "",
            body: "",
            attachments: &[],
            categories: &[],
            read: true,
            flag: 0,
            size: 1000,
        }
    }
}

pub(crate) fn time((year, month, day, hour): (i16, i8, i8, i8)) -> Timestamp {
    let time = date(year, month, day)
        .at(hour, 0, 0, 0)
        .in_tz("Europe/Istanbul");
    Timestamp::from_unix_millis(time.unwrap().timestamp().as_millisecond())
}

/// Writes the row of a message and gives its id.
pub(crate) fn insert(connection: &Connection, mail: &Mail) -> MessageId {
    connection
        .execute(
            "INSERT INTO messages (account_id, folder_id, received_at, is_read, flag,
                                   has_attachments, size) VALUES (?, ?, ?, ?, ?, ?, ?)",
            params![
                format!("00000000-0000-4000-8000-0000000000{:02}", mail.account),
                mail.folder,
                time(mail.at).unix_millis(),
                mail.read,
                mail.flag,
                !mail.attachments.is_empty(),
                mail.size
            ],
        )
        .unwrap();
    MessageId::from_raw(connection.last_insert_rowid()).unwrap()
}

pub(crate) fn document(message: MessageId, mail: &Mail) -> Document<'_> {
    Document {
        message,
        received_at: time(mail.at),
        subject: mail.subject,
        from: &mail.from,
        to: &mail.to,
        cc: &mail.cc,
        body: Body::Text(mail.body),
        attachments: mail.attachments,
    }
}

/// Writes and indexes messages; their ids are 1, 2, 3 and on.
pub(crate) fn fill(connection: &Connection, mails: &[Mail]) {
    let ids: Vec<_> = mails.iter().map(|mail| insert(connection, mail)).collect();
    let documents: Vec<_> = ids
        .iter()
        .zip(mails)
        .map(|(id, mail)| document(*id, mail))
        .collect();
    my_mail_search::index(connection, &documents).unwrap();
    for (id, mail) in ids.iter().zip(mails) {
        my_mail_search::set_categories(connection, *id, mail.categories).unwrap();
    }
}

pub(crate) fn local(text: &str, places: &Places<'_>) -> LocalQuery {
    LocalQuery::new(&Query::parse(text), places, &calendar())
}

/// The ids found, newest first.
pub(crate) fn found(connection: &Connection, text: &str, places: &Places<'_>) -> Vec<i64> {
    let query = local(text, places);
    let hits = my_mail_search::search(connection, &query, None, 1000).unwrap();
    let count = my_mail_search::count(connection, &query, 1000).unwrap();
    assert_eq!(usize::try_from(count).unwrap(), hits.len(), "{text}");
    hits.iter().map(|hit| hit.message.raw()).collect()
}

pub(crate) fn highlighter(text: &str) -> Highlighter {
    Highlighter::new(&Query::parse(text))
}
