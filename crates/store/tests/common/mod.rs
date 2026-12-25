//! Helpers shared by the store's integration tests.

// Each test file uses some of the helpers; they may unwrap, a failure is a failing test.
#![allow(dead_code, unreachable_pub, clippy::unwrap_used)]

use std::path::Path;

use my_mail_model::{AppRegistration, DisplayName, IdentityKey, NewAccount, ObjectId};

/// Files, as each system has them.
#[path = "../../src/test_files.rs"]
pub mod test_files;

/// A made-up organisation's directory.
pub const TENANT: &str = "11111111-2222-4333-8444-555555555555";

/// A new work account whose object id ends in `number`.
pub fn new_account(number: u16) -> NewAccount {
    let mut bytes = [0x33; 16];
    bytes[14..].copy_from_slice(&number.to_be_bytes());
    NewAccount::microsoft(
        IdentityKey {
            tenant_id: TENANT.parse().unwrap(),
            object_id: ObjectId::from_bytes(bytes).unwrap(),
        },
        format!("user{number}@example.com").parse().unwrap(),
        DisplayName::new(&format!("User {number}")),
        AppRegistration::MyMail,
    )
}

/// A folder as the server would describe it, named after its server id.
pub fn remote_folder(
    server_id: &str,
    role: my_mail_model::FolderRole,
) -> my_mail_model::RemoteFolder {
    my_mail_model::RemoteFolder {
        server_id: server_id.parse().unwrap(),
        parent: None,
        name: my_mail_model::FolderName::new(server_id),
        role,
        unread: 0,
        total: 0,
        hidden: false,
    }
}

/// A person made up for the tests: `name`, at `<name in lower case>@example.com`.
pub fn person(name: &str) -> my_mail_model::Mailbox {
    my_mail_model::Mailbox {
        name: DisplayName::new(name),
        address: my_mail_model::ClaimedAddress::new(&format!(
            "{}@example.com",
            name.to_lowercase()
        )),
    }
}

/// A read, unflagged, Focused message `server_id` from "Sender" to "Reader", received at
/// `received_at` (milliseconds).
pub fn remote_message(server_id: &str, received_at: i64) -> my_mail_model::RemoteMessage {
    use my_mail_model::{
        Classification, FlagStatus, Importance, Preview, RemoteMessage, Subject, Timestamp,
    };
    RemoteMessage {
        server_id: server_id.parse().unwrap(),
        conversation: None,
        from: Some(person("Sender")),
        sender: None,
        to: vec![person("Reader")],
        cc: Vec::new(),
        subject: Subject::new(&format!("Subject {server_id}")),
        preview: Preview::new("Preview"),
        received_at: Timestamp::from_unix_millis(received_at),
        sent_at: None,
        read: true,
        draft: false,
        flag: FlagStatus::NotFlagged,
        flag_dates: None,
        categories: Vec::new(),
        importance: Importance::Normal,
        has_attachments: false,
        meeting: None,
        classification: Classification::Focused,
        size: None,
        protection: None,
    }
}

/// A delta link made up for the tests.
pub fn link(text: &str) -> my_mail_model::DeltaLink {
    text.parse().unwrap()
}

/// How many rows `table` of the database in `directory` has, read with a connection of its own.
pub fn rows(directory: &Path, table: &str) -> i64 {
    let connection = rusqlite::Connection::open(directory.join("mail.db")).unwrap();
    connection
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}
