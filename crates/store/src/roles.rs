//! Which folder is which where the user confirmed it (`confirmed_folders`; the table is in `providers.rs`).
//!
//! What the user confirmed stands over what the server or a guess says, for the folder and for the role: another folder said to
//! have that role is a folder like any other. The inbox stays the inbox. When a confirmed folder is gone, the word about it goes too,
//! and the list of folders is read anew, so that the server's own word counts again.

use my_mail_model::{AccountId, ConfirmedFolders, FolderRole, ServerId};
use rusqlite::params;

use crate::db::Db;
use crate::folders::{role_from_column, role_to_column};
use crate::sync::{self, Scope};
use crate::{Store, StoreError, providers};

const TABLE: &str = "confirmed_folders";

pub(crate) fn read(db: Db<'_>, account: AccountId) -> Result<ConfirmedFolders, StoreError> {
    let rows: Vec<(String, String)> = db.all(
        "SELECT role, server_id FROM confirmed_folders WHERE account_id = ?1",
        [account.to_string()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if rows.is_empty() {
        providers::access(db, account)?;
    }
    let mut folders = Vec::new();
    for (role, id) in rows {
        folders.push((
            role_from_column(&role).ok_or_else(|| db.invalid(TABLE, "role"))?,
            id.parse().map_err(|_| db.invalid(TABLE, "server_id"))?,
        ));
    }
    // Neither can be there twice, so only the role can be wrong.
    ConfirmedFolders::new(folders).map_err(|_| db.invalid(TABLE, "role"))
}

/// Writes what the user confirmed for `account`, in place of what was confirmed before, and gives the folders that are
/// stored their roles. In the caller's transaction.
pub(crate) fn write(
    db: Db<'_>,
    account: AccountId,
    confirmed: &ConfirmedFolders,
) -> Result<(), StoreError> {
    let before = read(db, account)?;
    let id = account.to_string();
    for (_, folder) in confirmed.iter() {
        if db.exists(
            "SELECT 1 FROM folders WHERE account_id = ?1 AND server_id = ?2 AND role = 'inbox'",
            [&id, folder.as_str()],
        )? {
            return Err(StoreError::InboxStaysInbox { id: account });
        }
    }
    db.run("DELETE FROM confirmed_folders WHERE account_id = ?1", [&id])?;
    // Somebody has looked, whatever came of it.
    set_guessed(db, account, false)?;
    // First nobody has any of these roles, so that two folders can change places.
    for (role, folder) in confirmed.iter() {
        db.run(
            "INSERT INTO confirmed_folders (account_id, role, server_id) VALUES (?1, ?2, ?3)",
            params![id, role_to_column(role), folder.as_str()],
        )?;
        db.run(
            "UPDATE folders SET role = 'regular' WHERE account_id = ?1 AND (role = ?2 OR server_id = ?3)",
            params![id, role_to_column(role), folder.as_str()],
        )?;
    }
    for (role, folder) in confirmed.iter() {
        db.run(
            "UPDATE folders SET role = ?2 WHERE account_id = ?1 AND server_id = ?3",
            params![id, role_to_column(role), folder.as_str()],
        )?;
    }
    if before
        .iter()
        .any(|(role, folder)| confirmed.folder(role) != Some(folder))
    {
        // What was taken back is the server's to say again.
        sync::restart(db.connection, db.path, Scope::FolderList, &id)?;
    }
    Ok(())
}

/// Forgets what was confirmed for `account`: its folders are others now. In the caller's transaction.
pub(crate) fn forget(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    write(db, account, &ConfirmedFolders::default())
}

/// The role a folder of the account keyed `account` has when the server, or a guess, says `said`.
pub(crate) fn effective(
    db: Db<'_>,
    account: &str,
    folder: &ServerId,
    said: FolderRole,
) -> Result<FolderRole, StoreError> {
    if said == FolderRole::Inbox {
        return Ok(said);
    }
    let own: Option<String> = db.first(
        "SELECT role FROM confirmed_folders WHERE account_id = ?1 AND server_id = ?2",
        [account, folder.as_str()],
        |row| row.get(0),
    )?;
    if let Some(own) = own {
        return role_from_column(&own).ok_or_else(|| db.invalid(TABLE, "role"));
    }
    let is_taken = db.exists(
        "SELECT 1 FROM confirmed_folders WHERE account_id = ?1 AND role = ?2",
        [account, role_to_column(said)],
    )?;
    Ok(if is_taken { FolderRole::Regular } else { said })
}

/// The folder `old` of the account keyed `account` has the id `new` from now on.
pub(crate) fn renamed(db: Db<'_>, account: &str, old: &str, new: &str) -> Result<(), StoreError> {
    db.run(
        "UPDATE confirmed_folders SET server_id = ?3 WHERE account_id = ?1 AND server_id = ?2",
        [account, old, new],
    )?;
    Ok(())
}

/// Once all folders of the account keyed `account` are known: forgets the word about those that are gone, or turned out to be
/// the inbox, and has the list read anew when there was one.
pub(crate) fn drop_gone(db: Db<'_>, account: &str) -> Result<(), StoreError> {
    let gone = db.run(
        "DELETE FROM confirmed_folders WHERE account_id = ?1 AND server_id NOT IN \
         (SELECT server_id FROM folders WHERE account_id = ?1 AND role <> 'inbox')",
        [account],
    )?;
    if gone > 0 {
        sync::restart(db.connection, db.path, Scope::FolderList, &account)?;
    }
    Ok(())
}

/// Whether the server of `account` doesn't say which folder is which, and nobody has looked at my-mail's guesses.
pub(crate) fn are_guessed(db: Db<'_>, account: AccountId) -> Result<bool, StoreError> {
    db.exists(
        "SELECT 1 FROM account_servers WHERE account_id = ?1 AND folders_guessed = 1",
        [account.to_string()],
    )
}

fn set_guessed(db: Db<'_>, account: AccountId, guessed: bool) -> Result<bool, StoreError> {
    let changed = db.run(
        "UPDATE account_servers SET folders_guessed = ?2 WHERE account_id = ?1",
        params![account.to_string(), guessed],
    )?;
    Ok(changed > 0)
}

impl Store {
    /// Whether my-mail guessed which folder of `account` is which, as its server doesn't say, and nobody has looked at it yet.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn folders_are_guessed(&self, account: AccountId) -> Result<bool, StoreError> {
        self.call(move |connection, path| are_guessed(Db::new(connection, path), account))
            .await
    }

    /// Notes that the server of `account` doesn't say which folder is which. [`Store::set_confirmed_folders`] ends it, whatever is
    /// confirmed; so does another mailbox.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account at a mail server, and the write errors of [`Store::add_account`].
    pub async fn note_folders_guessed(&self, account: AccountId) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            if set_guessed(db, account, true)? {
                Ok(())
            } else {
                Err(StoreError::NotFound { id: account })
            }
        })
        .await
    }

    /// The folders of `account` the user confirmed.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the read errors of [`Store::accounts`].
    pub async fn confirmed_folders(
        &self,
        account: AccountId,
    ) -> Result<ConfirmedFolders, StoreError> {
        self.call(move |connection, path| read(Db::new(connection, path), account))
            .await
    }

    /// Notes which folder of `account` is which, in place of what was confirmed before. It counts at once for the folders
    /// that are stored, and for others when they come. What is taken back is the server's to say again: the list of folders
    /// is then read anew. It is on the disk when this returns.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`]; [`StoreError::InboxStaysInbox`] when one of them is the inbox. Nothing is changed then. And
    /// the write errors of [`Store::add_account`].
    pub async fn set_confirmed_folders(
        &self,
        account: AccountId,
        confirmed: ConfirmedFolders,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| write(db, account, &confirmed))
            .await
    }
}

#[cfg(test)]
mod tests {
    use FolderRole::{Archive, DeletedItems, Drafts, Inbox, Regular, SentItems};
    use my_mail_model::{Origin, RemoteFolder, Timestamp};
    use rusqlite::Connection;

    use super::*;
    use crate::folders::{self, FolderChange, FolderPage};
    use crate::providers::tests::{mailbox, some_servers};
    use crate::testing::{add_folders, database, path, remote_folder};

    fn confirmed(folders: &[(FolderRole, &str)]) -> ConfirmedFolders {
        ConfirmedFolders::new(
            folders
                .iter()
                .map(|(role, id)| (*role, id.parse().unwrap())),
        )
        .unwrap()
    }

    fn list() -> Vec<RemoteFolder> {
        [
            ("in", Inbox),
            ("sent", SentItems),
            ("mine", Regular),
            ("bin", DeletedItems),
        ]
        .map(|(id, role)| remote_folder(id, role))
        .into()
    }

    fn role(connection: &Connection, id: &str) -> String {
        connection
            .query_row(
                "SELECT role FROM folders WHERE server_id = ?1",
                [id],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn is_read_anew(connection: &Connection, account: AccountId) -> bool {
        folders::sync_state(connection, path(), account)
            .unwrap()
            .full_pass
    }

    fn page(connection: &mut Connection, account: AccountId, changes: Vec<FolderChange>) {
        let page = FolderPage {
            changes,
            cursor: my_mail_model::DeltaCursor::Done("link".parse().unwrap()),
        };
        folders::apply(
            connection,
            path(),
            account,
            page,
            Timestamp::from_unix_millis(1),
        )
        .unwrap();
    }

    #[test]
    fn the_users_word_counts_at_once_and_at_every_round() {
        let mut connection = database();
        let account = mailbox(&connection, 1, "mail_server", "imap");
        add_folders(&mut connection, account, list());
        let wanted = confirmed(&[(SentItems, "mine")]);
        write(Db::new(&connection, path()), account, &wanted).unwrap();
        assert_eq!(read(Db::new(&connection, path()), account).unwrap(), wanted);
        for _ in 0..2 {
            assert_eq!(role(&connection, "mine"), "sent_items");
            assert_eq!(role(&connection, "sent"), "regular");
            assert_eq!(role(&connection, "bin"), "deleted_items");
            assert_eq!(role(&connection, "in"), "inbox");
            add_folders(&mut connection, account, list());
        }
        // Nothing was taken back, so nothing is asked again.
        assert!(!is_read_anew(&connection, account));
    }

    #[test]
    fn two_folders_can_change_places() {
        let mut connection = database();
        let account = mailbox(&connection, 1, "mail_server", "imap");
        add_folders(&mut connection, account, list());
        let db = Db::new(&connection, path());
        write(
            db,
            account,
            &confirmed(&[(SentItems, "bin"), (DeletedItems, "sent")]),
        )
        .unwrap();
        assert_eq!(role(&connection, "bin"), "sent_items");
        assert_eq!(role(&connection, "sent"), "deleted_items");
    }

    #[test]
    fn it_can_be_said_before_the_folders_come() {
        let mut connection = database();
        let account = mailbox(&connection, 1, "mail_server", "imap");
        let wanted = confirmed(&[(Archive, "mine"), (Drafts, "in")]);
        write(Db::new(&connection, path()), account, &wanted).unwrap();
        add_folders(&mut connection, account, list());
        assert_eq!(role(&connection, "mine"), "archive");
        // The server knows its inbox better, and may say which folder has the drafts.
        assert_eq!(role(&connection, "in"), "inbox");
        let now = read(Db::new(&connection, path()), account).unwrap();
        assert_eq!(now, confirmed(&[(Archive, "mine")]));
        assert!(is_read_anew(&connection, account));
    }

    #[test]
    fn what_is_taken_back_is_the_servers_to_say() {
        let mut connection = database();
        let account = mailbox(&connection, 1, "mail_server", "imap");
        add_folders(&mut connection, account, list());
        let db = Db::new(&connection, path());
        write(db, account, &confirmed(&[(SentItems, "mine")])).unwrap();
        forget(db, account).unwrap();
        assert!(is_read_anew(&connection, account));
        add_folders(&mut connection, account, list());
        assert_eq!(role(&connection, "sent"), "sent_items");
        assert_eq!(role(&connection, "mine"), "regular");
        assert!(!is_read_anew(&connection, account));
    }

    #[test]
    fn a_folder_that_is_gone_takes_the_word_along() {
        for by_page in [true, false] {
            let mut connection = database();
            let account = mailbox(&connection, 1, "mail_server", "imap");
            add_folders(&mut connection, account, list());
            write(
                Db::new(&connection, path()),
                account,
                &confirmed(&[(SentItems, "mine")]),
            )
            .unwrap();
            let mut left = list();
            left.retain(|folder| folder.server_id.as_str() != "mine");
            if by_page {
                page(
                    &mut connection,
                    account,
                    vec![FolderChange::Remove("mine".parse().unwrap())],
                );
            } else {
                folders::restart_sync(&mut connection, path(), account).unwrap();
                add_folders(&mut connection, account, left.clone());
            }
            let now = read(Db::new(&connection, path()), account).unwrap();
            assert_eq!(now, ConfirmedFolders::default(), "{by_page}");
            // The server is heard again, once.
            assert!(is_read_anew(&connection, account));
            add_folders(&mut connection, account, left);
            assert_eq!(role(&connection, "sent"), "sent_items");
            assert!(!is_read_anew(&connection, account));
        }
    }

    #[test]
    fn a_new_id_takes_the_word_along() {
        let connection = database();
        let db = Db::new(&connection, path());
        let account = mailbox(&connection, 1, "mail_server", "imap");
        write(db, account, &confirmed(&[(Archive, "old")])).unwrap();
        renamed(db, &account.to_string(), "old", "new").unwrap();
        assert_eq!(read(db, account).unwrap(), confirmed(&[(Archive, "new")]));
    }

    #[test]
    fn the_inbox_is_nothing_else() {
        let mut connection = database();
        let account = mailbox(&connection, 1, "mail_server", "imap");
        add_folders(&mut connection, account, list());
        let db = Db::new(&connection, path());
        let error = write(db, account, &confirmed(&[(Archive, "in")])).unwrap_err();
        assert!(matches!(error, StoreError::InboxStaysInbox { id } if id == account));
        assert_eq!(role(&connection, "in"), "inbox");
        assert_eq!(read(db, account).unwrap(), ConfirmedFolders::default());
        let nobody = AccountId::random();
        for error in [
            read(db, nobody).unwrap_err(),
            write(db, nobody, &confirmed(&[(Archive, "x")])).unwrap_err(),
        ] {
            assert!(matches!(error, StoreError::NotFound { id } if id == nobody));
        }
    }

    #[test]
    fn a_word_my_mail_never_wrote_is_an_error() {
        for (column, value) in [("role", "inbox"), ("role", "robot"), ("server_id", "a b")] {
            let connection = database();
            let db = Db::new(&connection, path());
            let account = mailbox(&connection, 1, "mail_server", "imap");
            write(db, account, &confirmed(&[(Archive, "a")])).unwrap();
            connection
                .execute_batch(&format!(
                    "PRAGMA ignore_check_constraints = ON; UPDATE confirmed_folders SET {column} = '{value}'"
                ))
                .unwrap();
            let error = read(db, account).unwrap_err();
            assert!(
                matches!(error, StoreError::InvalidRow { table: "confirmed_folders", column: c, .. } if c == column),
                "{value}: {error:?}"
            );
        }
    }

    #[tokio::test]
    async fn another_mailbox_has_other_folders() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let account = store
            .call(|connection, _| Ok(mailbox(connection, 1, "mail_server", "imap")))
            .await
            .unwrap();
        let wanted = confirmed(&[(Archive, "mine")]);
        for (login, kept) in [("me", false), ("me", true), ("you", false)] {
            store
                .set_confirmed_folders(account, wanted.clone())
                .await
                .unwrap();
            store
                .set_servers(
                    account,
                    some_servers(login, Origin::Typed),
                    my_mail_model::DavServers::default(),
                    false,
                )
                .await
                .unwrap();
            let now = store.confirmed_folders(account).await.unwrap();
            assert_eq!(now == wanted, kept, "{login}");
        }
        store.set_confirmed_folders(account, wanted).await.unwrap();
        store
            .call(|connection, path| {
                connection.execute("DELETE FROM accounts", []).unwrap();
                let left = Db::new(connection, path)
                    .count("SELECT count(*) FROM confirmed_folders", [])?;
                assert_eq!(left, 0);
                Ok(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn guesses_are_guesses_until_somebody_has_looked() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let (account, other) = store
            .call(|connection, path| {
                let imap = |number| {
                    crate::providers::tests::mailbox(connection, number, "mail_server", "imap")
                };
                let (account, other) = (imap(1), imap(2));
                let servers =
                    crate::providers::tests::some_servers("me", my_mail_model::Origin::Dns);
                providers::write_servers(Db::new(connection, path), account, &servers)?;
                Ok((account, other))
            })
            .await
            .unwrap();
        assert!(!store.folders_are_guessed(account).await.unwrap());
        store.note_folders_guessed(account).await.unwrap();
        assert!(store.folders_are_guessed(account).await.unwrap());
        assert!(!store.folders_are_guessed(other).await.unwrap());
        // "Looks right", also when no folder has any of the roles.
        store
            .set_confirmed_folders(account, ConfirmedFolders::default())
            .await
            .unwrap();
        assert!(!store.folders_are_guessed(account).await.unwrap());
        // One without servers has nobody who could say.
        assert!(matches!(
            store.note_folders_guessed(other).await,
            Err(StoreError::NotFound { id }) if id == other
        ));
    }
}
