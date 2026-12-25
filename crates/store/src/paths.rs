//! Where the database lives: `mail.db` in the folder the system has for a program's data, on Linux
//! `$XDG_DATA_HOME/my-mail` by the XDG Base Directory specification ([`my_mail_system::folders`]).

use std::path::PathBuf;

use my_mail_system::ours::{Kind, Ours};

use crate::{StoreError, contents, draft_files, keys, withheld};

/// The name of my-mail's directory inside the user's data directory.
pub const DATA_DIRECTORY_NAME: &str = "my-mail";

/// The name of the database file inside my-mail's data directory.
pub const DATABASE_FILE_NAME: &str = "mail.db";

my_mail_system::ours! {
    /// What the store makes beside the database.
    pub(crate) enum Beside {
        /// The write-ahead log.
        Log = "mail.db-wal", Kind::File;
        /// The memory that is shared about it.
        Shared = "mail.db-shm", Kind::File;
        /// The rollback journal.
        Journal = "mail.db-journal", Kind::File;
        /// The contents of messages and attachments.
        Contents = "bodies", Kind::Folder(contents::is_name);
        /// Copies of the files attached to drafts.
        DraftFiles = "drafts", Kind::Folder(draft_files::is_name);
        /// The orders to send that count no more.
        Withheld = "withheld", Kind::Folder(withheld::is_name);
        /// The user's keys and what is known of others', in a database of its own.
        Keys = "keys", Kind::Precious(keys::is_name, keys::has_own_keys);
    }
}

/// All that the store makes in its directory, but for the database itself ([`DATABASE_FILE_NAME`]).
pub const BESIDE_THE_DATABASE: &[Ours] = Beside::ALL;

/// my-mail's data directory, from this process's environment.
///
/// Inside Flatpak the sandbox sets `XDG_DATA_HOME` to the app's own folder, so the same rule finds
/// it there.
///
/// # Errors
///
/// [`StoreError::NoDataDirectory`] when the environment names no absolute path.
pub fn default_data_directory() -> Result<PathBuf, StoreError> {
    my_mail_system::folders::data().ok_or(StoreError::NoDataDirectory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_is_the_systems_and_has_the_stores_name() {
        match default_data_directory() {
            Ok(found) => {
                assert_eq!(Some(&found), my_mail_system::folders::data().as_ref());
                assert!(found.is_absolute());
                // By this name the store knows that a folder is its own.
                assert!(found.ends_with(DATA_DIRECTORY_NAME));
            }
            Err(error) => assert!(matches!(error, StoreError::NoDataDirectory), "{error:?}"),
        }
    }
}
