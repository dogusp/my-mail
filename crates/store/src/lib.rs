//! my-mail's local database: SQLite, its schema and migrations, behind an async API.
//!
//! This crate owns everything my-mail keeps on disk in its database (`$XDG_DATA_HOME/my-mail/
//! mail.db`): where the file lives, its permissions, the connection's settings, the numbered
//! migrations of its schema, and the queries. Today that is the accounts (milestone M1); folders,
//! messages, the sync state and the search index join it in later milestones. No secret is ever
//! stored here: refresh tokens belong to the system keyring.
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
mod paths;
mod schema;
mod store;

pub use error::{Cause, StoreError};
pub use paths::{
    DATA_DIRECTORY_NAME, DATABASE_FILE_NAME, data_directory_from, default_data_directory,
};
pub use schema::{APPLICATION_ID, SCHEMA_VERSION};
pub use store::Store;
