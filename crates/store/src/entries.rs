//! What the keyring still has to lose (`entries_to_remove`).
//!
//! The keyring and the database can't be written in one step, so an entry of the keyring can be left behind when an account gets
//! other servers, and with them another entry. Which one that is, is written down here: before a new entry is made that no account has
//! yet, and, for the old one, in the very step that gives the account its new servers. Whoever clears up deletes only what is written down.
//! **Nothing is guessed from what the keyring holds**: a database that was put aside, and another computer with the same keyring, have
//! accounts this one doesn't know.
//!
//! A row goes when the keyring has said that the entry is gone, and when an account comes to use it. An account that is removed isn't here:
//! its own hidden row says it.

use my_mail_model::{AccountId, Identity};
use tracing::warn;

use crate::db::Db;
use crate::{Store, StoreError, accounts};

/// Migration 24. `provider` and `key` are an [`Identity`]'s. There is no reference to an account: a row can outlive the one that left it.
pub(crate) const SCHEMA: &str = "CREATE TABLE entries_to_remove (
        provider TEXT NOT NULL,
        key      TEXT NOT NULL CHECK (length(key) BETWEEN 1 AND 1024),
        PRIMARY KEY (provider, key)
    ) STRICT, WITHOUT ROWID;";

/// The account that has this entry, hidden or not.
fn user(db: Db<'_>, identity: &Identity) -> Result<Option<AccountId>, StoreError> {
    let all = accounts::list(db.connection, db.path)?;
    let user = all.iter().find(|account| account.identity == *identity);
    Ok(user.map(|account| account.id))
}

/// In the caller's transaction, which is the one that makes the entry of no use.
pub(crate) fn note(db: Db<'_>, identity: &Identity) -> Result<(), StoreError> {
    db.run(
        "INSERT OR IGNORE INTO entries_to_remove (provider, key) VALUES (?1, ?2)",
        [identity.provider().as_str(), &identity.key()],
    )?;
    Ok(())
}

/// In the caller's transaction, which is the one that gives the entry to an account.
pub(crate) fn forget(db: Db<'_>, identity: &Identity) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM entries_to_remove WHERE provider = ?1 AND key = ?2",
        [identity.provider().as_str(), &identity.key()],
    )?;
    Ok(())
}

fn note_unused(db: Db<'_>, identity: &Identity) -> Result<(), StoreError> {
    if let Some(existing) = user(db, identity)? {
        return Err(StoreError::AlreadyAdded { existing });
    }
    note(db, identity)
}

/// All that no account uses. One this version can't read stays where it is.
fn unused(db: Db<'_>) -> Result<Vec<Identity>, StoreError> {
    let rows: Vec<(String, String)> = db.all(
        "SELECT provider, key FROM entries_to_remove ORDER BY provider, key",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let accounts = accounts::list(db.connection, db.path)?;
    let mut entries = Vec::new();
    for (provider, key) in rows {
        match Identity::from_parts(&provider, &key) {
            Ok(entry) if accounts.iter().any(|one| one.identity == entry) => {}
            Ok(entry) => entries.push(entry),
            Err(_) => warn!("an entry of a kind this version does not know is left in the keyring"),
        }
    }
    Ok(entries)
}

impl Store {
    /// Writes down that the keyring's entry of `identity` has to go, before it is made: my-mail can be stopped before an account has it.
    /// It is on the disk when this returns. Giving the entry to an account ([`Store::set_servers`], adding one) takes the note away.
    ///
    /// # Errors
    ///
    /// [`StoreError::AlreadyAdded`] when an account has this entry, also one that is hidden, and the write errors of
    /// [`Store::add_account`].
    pub async fn note_entry_to_remove(&self, identity: Identity) -> Result<(), StoreError> {
        self.durable_step(move |db| note_unused(db, &identity))
            .await
    }

    /// The entries of the keyring that have to go, without those an account uses. To be asked again right before each is deleted,
    /// under the lock that adding an account takes too.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`]; nothing is to be deleted then.
    pub async fn entries_to_remove(&self) -> Result<Vec<Identity>, StoreError> {
        self.call(|connection, path| unused(Db::new(connection, path)))
            .await
    }

    /// The keyring has said that the entry of `identity` is gone, or that there was none.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn entry_removed(&self, identity: Identity) -> Result<(), StoreError> {
        self.durable_step(move |db| forget(db, &identity)).await
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::{DavServers, Origin};
    use rusqlite::Connection;

    use super::*;
    use crate::providers::change_servers;
    use crate::providers::tests::{mailbox, some_servers};
    use crate::testing::{add_account, database, path};

    fn entry(key: &str) -> Identity {
        Identity::from_parts("mail_server", key).unwrap()
    }

    const NONE: [Identity; 0] = [];

    fn noted(connection: &Connection) -> i64 {
        let sql = "SELECT count(*) FROM entries_to_remove";
        connection.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    #[test]
    fn what_was_noted_is_told_until_it_is_gone() {
        let connection = database();
        let db = Db::new(&connection, path());
        assert_eq!(unused(db).unwrap(), NONE);
        let (one, two) = (entry("imap.example.com/a"), entry("imap.example.com/b"));
        for entry in [&two, &one, &one] {
            note_unused(db, entry).unwrap();
        }
        assert_eq!(unused(db).unwrap(), [one.clone(), two.clone()]);
        forget(db, &one).unwrap();
        forget(db, &one).unwrap();
        assert_eq!(unused(db).unwrap(), [two]);
    }

    #[test]
    fn what_an_account_uses_is_neither_noted_nor_told() {
        let mut connection = database();
        let account = add_account(&mut connection, 1);
        for hidden in [false, true] {
            connection
                .execute("UPDATE accounts SET removal_pending = ?1", [hidden])
                .unwrap();
            let db = Db::new(&connection, path());
            let refused = note_unused(db, &account.identity).unwrap_err();
            assert!(
                matches!(refused, StoreError::AlreadyAdded { existing } if existing == account.id)
            );
            assert_eq!(noted(&connection), 0);
            // However it came there.
            note(db, &account.identity).unwrap();
            assert_eq!(unused(db).unwrap(), NONE);
            forget(db, &account.identity).unwrap();
        }
    }

    #[test]
    fn an_account_that_is_added_takes_its_entry_back_and_leaves_no_note_when_it_goes() {
        let mut connection = database();
        let account = add_account(&mut connection, 1);
        accounts::remove(&mut connection, path(), account.id).unwrap();
        let other = entry("imap.example.com/a");
        for entry in [&account.identity, &other] {
            note_unused(Db::new(&connection, path()), entry).unwrap();
        }
        let again = add_account(&mut connection, 1);
        assert_eq!(again.identity, account.identity);
        assert_eq!(noted(&connection), 1);
        accounts::remove(&mut connection, path(), again.id).unwrap();
        assert_eq!(unused(Db::new(&connection, path())).unwrap(), [other]);
    }

    #[test]
    fn one_nobody_can_read_stays_and_holds_nothing_up() {
        let connection = database();
        connection
            .execute_batch(
                "INSERT INTO entries_to_remove VALUES ('pigeon', 'x'), ('mail_server', 'no server');",
            )
            .unwrap();
        let db = Db::new(&connection, path());
        let good = entry("imap.example.com/a");
        note_unused(db, &good).unwrap();
        assert_eq!(unused(db).unwrap(), [good]);
        assert_eq!(noted(&connection), 3);
    }

    /// The note is written in the step that changes the servers: there is no moment at which it would be missing.
    #[tokio::test]
    async fn other_servers_note_the_old_entry_and_take_the_new_one_back() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let account = store
            .call(|connection, _| Ok(mailbox(connection, 1, "mail_server", "imap")))
            .await
            .unwrap();
        let give = async |login: &str| {
            let servers = some_servers(login, Origin::Typed);
            let identity = Identity::from(servers.mailbox());
            store.note_entry_to_remove(identity.clone()).await.unwrap();
            store
                .set_servers(account, servers, DavServers::default(), false)
                .await
                .unwrap();
            identity
        };
        let first = give("me").await;
        let made_up = store.entries_to_remove().await.unwrap();
        // The one the account was made with is no server's, so nobody can look for it.
        assert_eq!(made_up, NONE);
        let second = give("you").await;
        assert_eq!(
            store.entries_to_remove().await.unwrap(),
            std::slice::from_ref(&first)
        );
        // Back again, before the keyring was cleared up.
        assert_eq!(give("me").await, first);
        assert_eq!(
            store.entries_to_remove().await.unwrap(),
            std::slice::from_ref(&second)
        );
        // The same mailbox at another port, and a change that is refused, note nothing.
        let servers = some_servers("me", Origin::Dns);
        store
            .set_servers(account, servers, DavServers::default(), false)
            .await
            .unwrap();
        let nobody = AccountId::random();
        let refused = store
            .set_servers(
                nobody,
                some_servers("them", Origin::Typed),
                DavServers::default(),
                false,
            )
            .await;
        assert!(matches!(refused, Err(StoreError::NotFound { .. })));
        store.close().await.unwrap();
        // It outlives my-mail and the account.
        let store = Store::open(directory.path()).await.unwrap();
        store.remove_account(account).await.unwrap();
        assert_eq!(
            store.entries_to_remove().await.unwrap(),
            std::slice::from_ref(&second)
        );
        store.entry_removed(second).await.unwrap();
        assert_eq!(store.entries_to_remove().await.unwrap(), NONE);
    }

    #[tokio::test]
    async fn a_change_that_is_undone_leaves_no_note() {
        let mut connection = database();
        let first = mailbox(&connection, 1, "mail_server", "imap");
        let second = mailbox(&connection, 2, "mail_server", "imap");
        let mut change = |account, login: &str| {
            let transaction = connection.transaction().unwrap();
            let db = Db::new(&transaction, path());
            let servers = some_servers(login, Origin::Typed);
            let changed = change_servers(db, account, &servers, &DavServers::default(), false);
            if changed.is_ok() {
                transaction.commit().unwrap();
            }
            changed
        };
        change(first, "me").unwrap();
        change(second, "you").unwrap();
        assert!(
            matches!(change(second, "me"), Err(StoreError::AlreadyAdded { existing }) if existing == first)
        );
        assert_eq!(noted(&connection), 0);
    }
}
