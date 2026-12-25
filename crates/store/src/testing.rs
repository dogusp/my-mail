//! Helpers for the store's unit tests: a migrated database in memory, accounts, folders and
//! messages made up for them.

use std::path::Path;

use my_mail_model::{
    Account, AccountId, AppRegistration, ClaimedAddress, Classification, ConversationId,
    DeltaCursor, DisplayName, FlagStatus, FolderId, FolderName, FolderRole, IdentityKey,
    Importance, Mailbox, NewAccount, ObjectId, Preview, RemoteFolder, RemoteMessage, Subject,
    Timestamp,
};
use rusqlite::Connection;

use crate::folders::{self, FolderChange, FolderPage};
use crate::messages::{self, MessageChange, MessagePage};
use crate::{accounts, schema};

/// The path errors name in these tests.
pub(crate) fn path() -> &'static Path {
    Path::new("/data/my-mail/mail.db")
}

/// A migrated database in memory, with foreign keys on as the store sets them.
pub(crate) fn database() -> Connection {
    let mut connection = Connection::open_in_memory().unwrap();
    connection
        .pragma_update(None, "foreign_keys", true)
        .unwrap();
    schema::migrate(&mut connection, path(), schema::MIGRATIONS).unwrap();
    connection
}

/// Adds the work account number `number` (address `user<number>@example.com`).
pub(crate) fn add_account(connection: &mut Connection, number: u8) -> Account {
    let new = new_account(number);
    accounts::add(connection, path(), new, Timestamp::now(), false).unwrap()
}

/// The account `number`, for [`Store::add_account`](crate::Store::add_account).
pub(crate) fn new_account(number: u8) -> NewAccount {
    let mut bytes = [0x44; 16];
    bytes[15] = number;
    NewAccount::microsoft(
        IdentityKey {
            tenant_id: "11111111-2222-4333-8444-555555555555".parse().unwrap(),
            object_id: ObjectId::from_bytes(bytes).unwrap(),
        },
        format!("user{number}@example.com").parse().unwrap(),
        DisplayName::new(&format!("User {number}")),
        AppRegistration::MyMail,
    )
}

/// A folder as the server would describe it.
pub(crate) fn remote_folder(server_id: &str, role: FolderRole) -> RemoteFolder {
    RemoteFolder {
        server_id: server_id.parse().unwrap(),
        parent: None,
        name: FolderName::new(server_id),
        role,
        unread: 0,
        total: 0,
        hidden: false,
    }
}

/// Adds `folders` to `account` (a page that ends a round) and returns their ids in order.
pub(crate) fn add_folders(
    connection: &mut Connection,
    account: AccountId,
    folders: Vec<RemoteFolder>,
) -> Vec<FolderId> {
    let applied = folders::apply(
        connection,
        path(),
        account,
        FolderPage {
            changes: folders.into_iter().map(FolderChange::Upsert).collect(),
            cursor: DeltaCursor::Done("folders-delta".parse().unwrap()),
        },
        Timestamp::from_unix_millis(0),
    )
    .unwrap();
    applied.added
}

/// A person made up for the tests.
pub(crate) fn person(name: &str) -> Mailbox {
    Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(&format!("{}@example.com", name.to_lowercase())),
    }
}

/// A read, unflagged, Focused message `server_id` from `from`, received at `received_at`.
pub(crate) fn remote_message(server_id: &str, received_at: i64) -> RemoteMessage {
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
        sent_at: Some(Timestamp::from_unix_millis(received_at - 1)),
        read: true,
        draft: false,
        flag: FlagStatus::NotFlagged,
        flag_dates: None,
        categories: Vec::new(),
        importance: Importance::Normal,
        has_attachments: false,
        meeting: None,
        classification: Classification::Focused,
        size: Some(1000),
        protection: None,
    }
}

/// `message` in the conversation `conversation`.
pub(crate) fn in_conversation(mut message: RemoteMessage, conversation: &str) -> RemoteMessage {
    message.conversation = Some(conversation.parse::<ConversationId>().unwrap());
    message
}

/// Writes `messages` into `folder` in one page that ends a round.
pub(crate) fn add_messages(
    connection: &mut Connection,
    folder: FolderId,
    messages: Vec<RemoteMessage>,
) -> messages::MessagesApplied {
    messages::apply(
        connection,
        path(),
        folder,
        MessagePage {
            changes: messages.into_iter().map(MessageChange::Upsert).collect(),
            cursor: DeltaCursor::Done("messages-delta".parse().unwrap()),
        },
        Timestamp::from_unix_millis(0),
    )
    .unwrap()
}
