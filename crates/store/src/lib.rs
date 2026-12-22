//! my-mail's local database: SQLite, its schema and migrations, behind an async API.
//!
//! This crate owns everything my-mail keeps on disk in its database (`$XDG_DATA_HOME/my-mail/
//! mail.db`): where the file lives, its permissions, the connection's settings, the numbered
//! migrations of its schema, and the queries. Today that is the accounts (milestone M1), and the
//! folders, the message list, where each sync stands and the folder pane's favourites and collapsed
//! rows (M2); the search index joins it later.
//! No secret is ever stored here: refresh tokens belong to the system keyring.
//!
//! [`Store`] is the whole interface: open it, then call its async methods from any task.
//!
//! ```no_run
//! # async fn example(new_account: my_mail_model::NewAccount) -> Result<(), my_mail_store::StoreError> {
//! use my_mail_store::{Store, StoreError};
//!
//! let store = Store::open_default().await?;
//! match store.add_account(new_account).await {
//!     Ok(account) => println!("added {}", account.label()),
//!     Err(StoreError::AlreadyAdded { existing }) => println!("already there as {existing}"),
//!     Err(other) => return Err(other),
//! }
//! store.close().await
//! # }
//! ```

mod accounts;
mod database;
mod error;
mod files;
mod folders;
mod list;
mod messages;
mod missing;
mod pane;
mod paths;
mod schema;
mod store;
mod sync;
#[cfg(test)]
mod testing;

pub use error::{Cause, StoreError};
pub use folders::{FolderChange, FolderPage, FoldersApplied};
pub use list::{
    AccountCounts, ConversationRow, ConversationWindow, FavouriteCounts, FolderCounts, ListRow,
    MAX_WINDOW, RowKey, Window, WindowStart,
};
pub use messages::{MessageChange, MessagePage, MessagesApplied};
pub use missing::MissingMessage;
pub use pane::{Collapsed, PaneRow};
pub use paths::{
    DATA_DIRECTORY_NAME, DATABASE_FILE_NAME, data_directory_from, default_data_directory,
};
pub use schema::{APPLICATION_ID, SCHEMA_VERSION};
pub use store::{PURGE_CHUNK, Store};
pub use sync::SyncState;
