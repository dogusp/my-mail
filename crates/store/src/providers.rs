//! What an account has beside its row in `accounts` when it is not at Microsoft, or can do more or less than others
//! reached the same way: its mail servers (`account_servers`), its capabilities (`account_capabilities`) and the permissions it
//! granted (`account_permissions`). Its calendar and contacts servers are in `dav_servers.rs`, the folders the user confirmed in
//! `roles.rs`; the tables of all of them come with migration 19, which is here.
//!
//! An account without a row of capabilities can do what [`Capabilities::of`] says of its access, so those follow the program
//! when it learns something new. The servers of an account that signs in with a password are also who it is
//! ([`Identity::Mailbox`]), so both change together.

use std::num::NonZeroU16;

use my_mail_model::{
    AccountId, Capabilities, DavServers, Encryption, Identity, IdentityProvider, MailAccess,
    MailServer, MailServers, MailboxLogin, Origin, Permissions, Sending, SentCopy, SyncScope, Tags,
};
use rusqlite::{Row, params};

use crate::db::Db;
use crate::{MovedServers, Store, StoreError, dav_servers, entries, mailbox, roles, sent_copies};

/// Migration 19.
///
/// One row of `account_servers` is a whole `MailServers`; who named them is never left out. The columns of
/// `account_capabilities` are the fields of `Capabilities`. An account has no row of `account_dav_servers` for what it has no
/// server for, and none of `account_permissions` when nobody knows what was granted. `confirmed_folders` goes by the
/// server's id, not by ours: the user is asked before the folders are stored.
pub(crate) const SCHEMA: &str = "CREATE TABLE account_servers (
        account_id          TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        origin              TEXT    NOT NULL CHECK (origin IN ('table', 'mail_server', 'dns', 'website', 'guess',
                                        'thunderbird', 'typed')),
        incoming_host       TEXT    NOT NULL CHECK (length(incoming_host) BETWEEN 1 AND 253),
        incoming_port       INTEGER NOT NULL CHECK (incoming_port BETWEEN 1 AND 65535),
        incoming_encryption TEXT    NOT NULL CHECK (incoming_encryption IN ('tls', 'start_tls')),
        incoming_login      TEXT    NOT NULL CHECK (length(incoming_login) BETWEEN 1 AND 320),
        incoming_pinned     BLOB    CHECK (length(incoming_pinned) = 32),
        outgoing_host       TEXT    NOT NULL CHECK (length(outgoing_host) BETWEEN 1 AND 253),
        outgoing_port       INTEGER NOT NULL CHECK (outgoing_port BETWEEN 1 AND 65535),
        outgoing_encryption TEXT    NOT NULL CHECK (outgoing_encryption IN ('tls', 'start_tls')),
        outgoing_login      TEXT    NOT NULL CHECK (length(outgoing_login) BETWEEN 1 AND 320),
        outgoing_pinned     BLOB    CHECK (length(outgoing_pinned) = 32)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE account_capabilities (
        account_id        TEXT    NOT NULL PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
        sync_scope        TEXT    NOT NULL CHECK (sync_scope IN ('folder', 'mailbox')),
        focused           INTEGER NOT NULL CHECK (focused IN (0, 1)),
        automatic_replies INTEGER NOT NULL CHECK (automatic_replies IN (0, 1)),
        flag_dates        INTEGER NOT NULL CHECK (flag_dates IN (0, 1)),
        tags              TEXT    NOT NULL CHECK (tags IN ('categories', 'labels', 'keywords', 'none')),
        delete_forever    INTEGER NOT NULL CHECK (delete_forever IN (0, 1)),
        server_search     INTEGER NOT NULL CHECK (server_search IN (0, 1)),
        sending           TEXT    NOT NULL CHECK (sending IN ('server_draft', 'parcel')),
        sent_copy         TEXT    NOT NULL CHECK (sent_copy IN ('server', 'ours')),
        send_lookup       INTEGER NOT NULL CHECK (send_lookup IN (0, 1)),
        push              INTEGER NOT NULL CHECK (push IN (0, 1)),
        server_rules      INTEGER NOT NULL CHECK (server_rules IN (0, 1)),
        calendar          INTEGER NOT NULL CHECK (calendar IN (0, 1)),
        contacts          INTEGER NOT NULL CHECK (contacts IN (0, 1))
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE account_dav_servers (
        account_id  TEXT    NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        service     TEXT    NOT NULL CHECK (service IN ('calendars', 'contacts')),
        address     TEXT    NOT NULL CHECK (address GLOB 'https://?*' AND length(address) <= 2048
                                AND address NOT GLOB '*[?#]*'),
        login       TEXT    NOT NULL CHECK (length(login) BETWEEN 1 AND 320),
        origin      TEXT    NOT NULL CHECK (origin IN ('known', 'typed', 'mail_server', 'dns', 'website')),
        only_public INTEGER NOT NULL CHECK (only_public IN (0, 1)),
        PRIMARY KEY (account_id, service),
        CONSTRAINT outside_is_public CHECK (only_public = 1 OR origin NOT IN ('dns', 'website'))
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE account_dav_hosts (
        account_id TEXT    NOT NULL,
        service    TEXT    NOT NULL,
        host       TEXT    NOT NULL CHECK (length(host) BETWEEN 1 AND 253),
        port       INTEGER NOT NULL CHECK (port BETWEEN 1 AND 65535),
        PRIMARY KEY (account_id, service, host, port),
        FOREIGN KEY (account_id, service) REFERENCES account_dav_servers(account_id, service) ON DELETE CASCADE
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE account_permissions (
        account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        permission TEXT NOT NULL CHECK (length(permission) BETWEEN 1 AND 256),
        PRIMARY KEY (account_id, permission)
    ) STRICT, WITHOUT ROWID;
    CREATE TABLE confirmed_folders (
        account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
        role       TEXT NOT NULL CHECK (role IN ('drafts', 'sent_items', 'deleted_items', 'junk_email', 'archive')),
        server_id  TEXT NOT NULL CHECK (length(server_id) BETWEEN 1 AND 1024),
        PRIMARY KEY (account_id, role),
        UNIQUE (account_id, server_id)
    ) STRICT, WITHOUT ROWID;";

const SERVERS: &str = "account_servers";
const CAPABILITIES: &str = "account_capabilities";
const PERMISSIONS: &str = "account_permissions";

const SCOPES: [(SyncScope, &str); 2] = [
    (SyncScope::Folder, "folder"),
    (SyncScope::Mailbox, "mailbox"),
];
const TAGS: [(Tags, &str); 4] = [
    (Tags::Categories, "categories"),
    (Tags::Labels, "labels"),
    (Tags::Keywords, "keywords"),
    (Tags::None, "none"),
];
const SENDING: [(Sending, &str); 2] = [
    (Sending::ServerDraft, "server_draft"),
    (Sending::Parcel, "parcel"),
];
const SENT_COPY: [(SentCopy, &str); 2] = [(SentCopy::Server, "server"), (SentCopy::Ours, "ours")];

/// The word for `value`. Every value is in its list, which a test looks after.
fn word<T: PartialEq>(words: &[(T, &'static str)], value: &T) -> &'static str {
    words
        .iter()
        .find(|(one, _)| one == value)
        .map_or("", |(_, word)| word)
}

fn value<T: Copy>(words: &[(T, &'static str)], word: &str) -> Option<T> {
    words
        .iter()
        .find(|(_, one)| *one == word)
        .map(|(value, _)| *value)
}

/// A server as its five columns have it.
struct RawServer {
    host: String,
    port: i64,
    encryption: String,
    login: String,
    pinned: Option<Vec<u8>>,
}

impl RawServer {
    fn read(row: &Row<'_>, first: usize) -> rusqlite::Result<Self> {
        Ok(Self {
            host: row.get(first)?,
            port: row.get(first + 1)?,
            encryption: row.get(first + 2)?,
            login: row.get(first + 3)?,
            pinned: row.get(first + 4)?,
        })
    }

    /// The server, or the column (of the five named) that holds what is never written.
    fn into_server(self, names: [&'static str; 5]) -> Result<MailServer, &'static str> {
        let [host, port, encryption, login, pinned] = names;
        let number = u16::try_from(self.port)
            .ok()
            .and_then(NonZeroU16::new)
            .ok_or(port)?;
        let protection = Encryption::from_name(&self.encryption).ok_or(encryption)?;
        let fingerprint = self
            .pinned
            .map(<[u8; 32]>::try_from)
            .transpose()
            .map_err(|_| pinned)?;
        MailServer::new(&self.host, number, protection, &self.login)
            .map(|server| server.with_pinned(fingerprint))
            .map_err(|error| match error {
                my_mail_model::ParseIdentityError::Login => login,
                _ => host,
            })
    }
}

/// How the mail of `account` is reached.
pub(crate) fn access(db: Db<'_>, account: AccountId) -> Result<MailAccess, StoreError> {
    let word: String = db
        .first(
            "SELECT access FROM accounts WHERE id = ?1",
            [account.to_string()],
            |row| row.get(0),
        )?
        .ok_or(StoreError::NotFound { id: account })?;
    MailAccess::from_name(&word).ok_or_else(|| db.invalid("accounts", "access"))
}

pub(crate) fn servers(db: Db<'_>, account: AccountId) -> Result<Option<MailServers>, StoreError> {
    let found = db.first(
        "SELECT origin, incoming_host, incoming_port, incoming_encryption, incoming_login, incoming_pinned, \
         outgoing_host, outgoing_port, outgoing_encryption, outgoing_login, outgoing_pinned \
         FROM account_servers WHERE account_id = ?1",
        [account.to_string()],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                RawServer::read(row, 1)?,
                RawServer::read(row, 6)?,
            ))
        },
    )?;
    let Some((origin, incoming, outgoing)) = found else {
        // Told apart from an account that is gone.
        access(db, account)?;
        return Ok(None);
    };
    let invalid = |column| db.invalid(SERVERS, column);
    let origin = Origin::from_name(&origin).ok_or_else(|| invalid("origin"))?;
    let incoming = incoming
        .into_server([
            "incoming_host",
            "incoming_port",
            "incoming_encryption",
            "incoming_login",
            "incoming_pinned",
        ])
        .map_err(invalid)?;
    let outgoing = outgoing
        .into_server([
            "outgoing_host",
            "outgoing_port",
            "outgoing_encryption",
            "outgoing_login",
            "outgoing_pinned",
        ])
        .map_err(invalid)?;
    Ok(Some(MailServers::new(incoming, outgoing, origin)))
}

/// Writes the servers of `account`, and who it is by them. In the caller's transaction.
pub(crate) fn write_servers(
    db: Db<'_>,
    account: AccountId,
    servers: &MailServers,
) -> Result<(), StoreError> {
    let id = account.to_string();
    if access(db, account)? != MailAccess::Imap {
        return Err(StoreError::NoMailServers { id: account });
    }
    let (incoming, outgoing) = (servers.incoming(), servers.outgoing());
    let provider: String = db
        .first(
            "SELECT provider FROM accounts WHERE id = ?1",
            [&id],
            |row| row.get(0),
        )?
        .ok_or(StoreError::NotFound { id: account })?;
    if provider == IdentityProvider::MailServer.as_str() {
        // Both were checked when the server was made.
        let identity = MailboxLogin::new(incoming.host(), incoming.login())
            .map(|mailbox| Identity::Mailbox(mailbox).key())
            .map_err(|_| db.invalid(SERVERS, "incoming_host"))?;
        let other: Option<String> = db.first(
            "SELECT id FROM accounts WHERE provider = ?1 AND identity = ?2 AND id <> ?3",
            params![provider, identity, id],
            |row| row.get(0),
        )?;
        if let Some(other) = other {
            let existing = other.parse().map_err(|_| db.invalid("accounts", "id"))?;
            return Err(StoreError::AlreadyAdded { existing });
        }
        db.run(
            "UPDATE accounts SET identity = ?2 WHERE id = ?1 AND identity IS NOT ?2",
            params![id, identity],
        )?;
    }
    db.run(
        "INSERT INTO account_servers (account_id, origin, incoming_host, incoming_port, \
         incoming_encryption, incoming_login, incoming_pinned, outgoing_host, outgoing_port, \
         outgoing_encryption, outgoing_login, outgoing_pinned) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12) \
         ON CONFLICT (account_id) DO UPDATE SET origin = excluded.origin, incoming_host = \
         excluded.incoming_host, incoming_port = excluded.incoming_port, incoming_encryption = \
         excluded.incoming_encryption, incoming_login = excluded.incoming_login, incoming_pinned = \
         excluded.incoming_pinned, outgoing_host = excluded.outgoing_host, outgoing_port = \
         excluded.outgoing_port, outgoing_encryption = excluded.outgoing_encryption, outgoing_login = \
         excluded.outgoing_login, outgoing_pinned = excluded.outgoing_pinned",
        params![
            id,
            servers.origin().as_str(),
            incoming.host(),
            incoming.port(),
            incoming.encryption().as_str(),
            incoming.login(),
            incoming.pinned().map(<[u8; 32]>::as_slice),
            outgoing.host(),
            outgoing.port(),
            outgoing.encryption().as_str(),
            outgoing.login(),
            outgoing.pinned().map(<[u8; 32]>::as_slice),
        ],
    )?;
    Ok(())
}

pub(crate) fn capabilities(db: Db<'_>, account: AccountId) -> Result<Capabilities, StoreError> {
    let invalid = |column| db.invalid(CAPABILITIES, column);
    let access = access(db, account)?;
    let found = db.first(
        "SELECT sync_scope, tags, sending, sent_copy, focused, automatic_replies, flag_dates, delete_forever, \
         server_search, send_lookup, push, server_rules, calendar, contacts \
         FROM account_capabilities WHERE account_id = ?1",
        [account.to_string()],
        |row| {
            let words: [String; 4] = [row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?];
            // The words are looked at below; until then they are the usual ones.
            let rest = Capabilities {
                focused: row.get(4)?,
                automatic_replies: row.get(5)?,
                flag_dates: row.get(6)?,
                delete_forever: row.get(7)?,
                server_search: row.get(8)?,
                send_lookup: row.get(9)?,
                push: row.get(10)?,
                server_rules: row.get(11)?,
                calendar: row.get(12)?,
                contacts: row.get(13)?,
                ..Capabilities::of(access)
            };
            Ok((words, rest))
        },
    )?;
    let known = sent_copies::sent_copies(db, account)?.who();
    let Some(([scope, tags, sending, sent_copy], rest)) = found else {
        let usual = Capabilities::of(access);
        return Ok(Capabilities {
            sent_copy: known.unwrap_or(usual.sent_copy),
            ..usual
        });
    };
    let sent_copy = value(&SENT_COPY, &sent_copy).ok_or_else(|| invalid("sent_copy"))?;
    Ok(Capabilities {
        sync_scope: value(&SCOPES, &scope).ok_or_else(|| invalid("sync_scope"))?,
        tags: value(&TAGS, &tags).ok_or_else(|| invalid("tags"))?,
        sending: value(&SENDING, &sending).ok_or_else(|| invalid("sending"))?,
        // What the mails showed, or the user chose, comes before what the server announced, which is nothing.
        sent_copy: known.unwrap_or(sent_copy),
        ..rest
    })
}

/// Writes what `account` can do. What is usual for its access is no row. In the caller's transaction.
pub(crate) fn write_capabilities(
    db: Db<'_>,
    account: AccountId,
    capabilities: &Capabilities,
) -> Result<(), StoreError> {
    let id = account.to_string();
    if *capabilities == Capabilities::of(access(db, account)?) {
        db.run(
            "DELETE FROM account_capabilities WHERE account_id = ?1",
            [&id],
        )?;
    } else {
        db.run(
            "INSERT OR REPLACE INTO account_capabilities (account_id, sync_scope, tags, sending, sent_copy, \
             focused, automatic_replies, flag_dates, delete_forever, server_search, send_lookup, push, \
             server_rules, calendar, contacts) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                id,
                word(&SCOPES, &capabilities.sync_scope),
                word(&TAGS, &capabilities.tags),
                word(&SENDING, &capabilities.sending),
                word(&SENT_COPY, &capabilities.sent_copy),
                capabilities.focused,
                capabilities.automatic_replies,
                capabilities.flag_dates,
                capabilities.delete_forever,
                capabilities.server_search,
                capabilities.send_lookup,
                capabilities.push,
                capabilities.server_rules,
                capabilities.calendar,
                capabilities.contacts,
            ],
        )?;
    }
    if !capabilities.focused {
        // Nothing sorts its mail, so no list waits for "Other". Where something does, the server says whether.
        db.run(
            "UPDATE accounts SET sorts_focused = 0 WHERE id = ?1 AND sorts_focused = 1",
            [&id],
        )?;
    }
    Ok(())
}

/// Who `account` is: by its provider and its identity there.
pub(crate) fn identity_of(db: Db<'_>, account: AccountId) -> Result<(String, String), StoreError> {
    db.first(
        "SELECT provider, coalesce(identity, '') FROM accounts WHERE id = ?1",
        [account.to_string()],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?
    .ok_or(StoreError::NotFound { id: account })
}

/// Everything that hangs on the servers of `account`. Answers what is somewhere else now. In the caller's transaction.
pub(crate) fn change_servers(
    db: Db<'_>,
    account: AccountId,
    mail: &MailServers,
    dav: &DavServers,
    anyway: bool,
) -> Result<MovedServers, StoreError> {
    let before = identity_of(db, account)?;
    // Servers that cannot be read are no reason to refuse new ones: this is how they are put right.
    let (same_mailbox, same_servers) = match servers(db, account) {
        Ok(Some(before)) => {
            let (old, new) = (before.incoming(), mail.incoming());
            let is_same = old.host() == new.host() && old.login() == new.login();
            let goes_out_alike = before.outgoing().host() == mail.outgoing().host();
            (is_same, is_same && goes_out_alike)
        }
        Ok(None) | Err(StoreError::InvalidRow { .. }) => (false, false),
        Err(error) => return Err(error),
    };
    write_servers(db, account, mail)?;
    // Where the servers are who the account is, that decides, also when the old ones cannot be read.
    let is_other = if before.0 == IdentityProvider::MailServer.as_str() {
        let now = identity_of(db, account)?;
        if now != before {
            // In this step: whenever my-mail is stopped, what is written down is what has to go.
            if let Ok(old) = Identity::from_parts(&before.0, &before.1) {
                entries::note(db, &old)?;
            }
            entries::forget(db, &mail.mailbox().into())?;
        }
        now != before
    } else {
        !same_mailbox
    };
    if is_other || !same_servers {
        // Another server may keep copies where the old one kept none. What the user chose goes with it: it was about that one.
        sent_copies::forget(db, account)?;
    }
    if is_other {
        let also = dav_servers::losses(db, account, dav)?;
        mailbox::leave(db, account, &also, anyway)?;
        roles::forget(db, account)?;
    }
    write_capabilities(db, account, &Capabilities::of(MailAccess::Imap))?;
    // What is lost in both was asked about together.
    let moved = dav_servers::write(db, account, dav, anyway || is_other)?;
    Ok(MovedServers {
        mail: is_other,
        ..moved
    })
}

pub(crate) fn permissions(db: Db<'_>, account: AccountId) -> Result<Permissions, StoreError> {
    let names: Vec<String> = db.all(
        "SELECT permission FROM account_permissions WHERE account_id = ?1",
        [account.to_string()],
        |row| row.get(0),
    )?;
    if names.is_empty() {
        access(db, account)?;
    }
    let known = Permissions::new(&names.join(" "));
    if names.iter().all(|name| known.has(name)) {
        Ok(known)
    } else {
        Err(db.invalid(PERMISSIONS, "permission"))
    }
}

/// Writes what `account` granted, in place of what was known. In the caller's transaction.
pub(crate) fn write_permissions(
    db: Db<'_>,
    account: AccountId,
    permissions: &Permissions,
) -> Result<(), StoreError> {
    access(db, account)?;
    let id = account.to_string();
    db.run(
        "DELETE FROM account_permissions WHERE account_id = ?1",
        [&id],
    )?;
    for permission in permissions.iter() {
        db.run(
            "INSERT INTO account_permissions (account_id, permission) VALUES (?1, ?2)",
            [&id, permission],
        )?;
    }
    Ok(())
}

impl Store {
    /// The mail servers of `account`; `None` for one that has none of its own (Microsoft, the Gmail API).
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account; [`StoreError::InvalidRow`] when who named the servers, or
    /// anything else of them, is not known: then they are not to be used. And the read errors of
    /// [`Store::accounts`].
    pub async fn mail_servers(
        &self,
        account: AccountId,
    ) -> Result<Option<MailServers>, StoreError> {
        self.call(move |connection, path| servers(Db::new(connection, path), account))
            .await
    }

    /// Gives `account` other servers, all at once: `mail`, and those of its calendars and contacts, `dav` (what is `None`
    /// there it has no more). One that signs in with a password is known by its incoming server and login, so its
    /// [`Identity`] changes with them, at the same moment. What the old servers announced is forgotten: the account can do the least
    /// of its kind until the new ones were asked. It is on the disk when this returns.
    ///
    /// **With another incoming server or login it is another mailbox**, which the answer says. Everything that is only a copy of the old one is
    /// gone then (folders, messages, texts, cursors, the calendar, which folder is which), and drafts that were saved there are drafts of this
    /// computer. Every list has to be read again. Another port, encryption, certificate or outgoing server forgets nothing.
    ///
    /// The account's work has to be stopped before, as when it is removed: a page of the old mailbox that is still on its way would be
    /// written into the new one.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`]; [`StoreError::NoMailServers`] for an account that is not reached over IMAP;
    /// [`StoreError::AlreadyAdded`] when another account has this server and login; [`StoreError::MailboxNotDone`] when it is another mailbox
    /// and something would be lost, or it has another calendar server and changes wait in its calendars, unless this is to go on `anyway`; [`StoreError::TrustedTooMuch`] for a calendar server that is let in
    /// where the mail server is not. Nothing is changed then. And the write
    /// errors of [`Store::add_account`].
    pub async fn set_servers(
        &self,
        account: AccountId,
        mail: MailServers,
        dav: DavServers,
        anyway: bool,
    ) -> Result<MovedServers, StoreError> {
        self.durable_step(move |db| change_servers(db, account, &mail, &dav, anyway))
            .await
    }

    /// What `account` can do, known without a connection.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the read errors of [`Store::accounts`].
    pub async fn capabilities(&self, account: AccountId) -> Result<Capabilities, StoreError> {
        self.call(move |connection, path| capabilities(Db::new(connection, path), account))
            .await
    }

    /// Notes what `account` can do: what its server announced, or what the user permitted.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of [`Store::add_account`].
    pub async fn set_capabilities(
        &self,
        account: AccountId,
        capabilities: Capabilities,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| write_capabilities(db, account, &capabilities))
            .await
    }

    /// The permissions `account` granted when it signed in last. None when nobody knows, as for an account from before
    /// they were kept.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the read errors of [`Store::accounts`].
    pub async fn permissions(&self, account: AccountId) -> Result<Permissions, StoreError> {
        self.call(move |connection, path| permissions(Db::new(connection, path), account))
            .await
    }

    /// Notes the permissions `account` granted, in place of those it had. It is on the disk when this returns.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of [`Store::add_account`].
    pub async fn set_permissions(
        &self,
        account: AccountId,
        permissions: Permissions,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| write_permissions(db, account, &permissions))
            .await
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use rusqlite::Connection;

    use super::*;
    use crate::testing::{add_account, database, path};

    /// An account at a mail server, as adding one will write it.
    pub(crate) fn mailbox(
        connection: &Connection,
        number: u8,
        provider: &str,
        access: &str,
    ) -> AccountId {
        let id = format!("00000000-0000-4000-8000-0000000000{number:02}");
        connection
            .execute(
                "INSERT INTO accounts (id, address, display_name, added_at, position, provider, identity, access) \
                 VALUES (?1, 'me@example.com', '', 0, ?2, ?3, ?4, ?5)",
                params![id, number, provider, format!("old{number}"), access],
            )
            .unwrap();
        id.parse().unwrap()
    }

    fn server(host: &str, login: &str, pinned: Option<[u8; 32]>) -> MailServer {
        MailServer::new(host, NonZeroU16::new(993).unwrap(), Encryption::Tls, login)
            .unwrap()
            .with_pinned(pinned)
    }

    pub(crate) fn some_servers(login: &str, origin: Origin) -> MailServers {
        let outgoing = MailServer::new(
            "smtp.example.com",
            NonZeroU16::MAX,
            Encryption::StartTls,
            "other",
        );
        MailServers::new(
            server("imap.example.com", login, Some([7; 32])),
            outgoing.unwrap().with_pinned(Some([8; 32])),
            origin,
        )
    }

    fn identity(connection: &Connection, account: AccountId) -> String {
        connection
            .query_row(
                "SELECT identity FROM accounts WHERE id = ?1",
                [account.to_string()],
                |row| row.get(0),
            )
            .unwrap()
    }

    #[test]
    fn servers_come_back_as_they_were_whoever_named_them() {
        let connection = database();
        let db = Db::new(&connection, path());
        let account = mailbox(&connection, 1, "mail_server", "imap");
        assert_eq!(servers(db, account).unwrap(), None);
        for origin in Origin::ALL {
            let wanted = some_servers("Me/you", origin);
            write_servers(db, account, &wanted).unwrap();
            assert_eq!(servers(db, account).unwrap(), Some(wanted));
        }
        // Who it is went along, and is read as such.
        let key = identity(&connection, account);
        assert_eq!(key, "imap.example.com/Me/you");
        assert!(Identity::from_parts("mail_server", &key).is_ok());
    }

    #[test]
    fn a_mailbox_is_there_once() {
        let mut connection = database();
        let first = mailbox(&connection, 1, "mail_server", "imap");
        let second = mailbox(&connection, 2, "mail_server", "imap");
        let wanted = some_servers("me", Origin::Typed);
        write_servers(Db::new(&connection, path()), first, &wanted).unwrap();
        let error = crate::actions::transaction(&mut connection, path(), |db| {
            write_servers(db, second, &wanted)
        })
        .unwrap_err();
        assert!(matches!(error, StoreError::AlreadyAdded { existing } if existing == first));
        assert_eq!(identity(&connection, second), "old2");
        assert_eq!(servers(Db::new(&connection, path()), second).unwrap(), None);
        // The same again is no conflict with itself.
        write_servers(Db::new(&connection, path()), first, &wanted).unwrap();
    }

    #[test]
    fn a_google_account_over_imap_stays_who_it_is() {
        let connection = database();
        let db = Db::new(&connection, path());
        let account = mailbox(&connection, 1, "google", "imap");
        write_servers(db, account, &some_servers("me", Origin::Table)).unwrap();
        assert_eq!(identity(&connection, account), "old1");
        assert!(servers(db, account).unwrap().is_some());
    }

    #[test]
    fn accounts_behind_an_api_have_no_servers() {
        let mut connection = database();
        let microsoft = add_account(&mut connection, 1).id;
        let gmail = mailbox(&connection, 2, "google", "gmail");
        let db = Db::new(&connection, path());
        for account in [microsoft, gmail] {
            let error = write_servers(db, account, &some_servers("me", Origin::Typed)).unwrap_err();
            assert!(matches!(error, StoreError::NoMailServers { id } if id == account));
            assert_eq!(servers(db, account).unwrap(), None);
        }
        let nobody = AccountId::random();
        let errors = [
            servers(db, nobody).unwrap_err(),
            capabilities(db, nobody).unwrap_err(),
            write_servers(db, nobody, &some_servers("me", Origin::Typed)).unwrap_err(),
            write_capabilities(db, nobody, &Capabilities::IMAP).unwrap_err(),
        ];
        for error in errors {
            assert!(matches!(error, StoreError::NotFound { id } if id == nobody));
        }
    }

    #[test]
    fn a_server_my_mail_never_wrote_is_an_error() {
        for (column, value) in [
            ("origin", "'somebody'"),
            ("incoming_host", "'a host'"),
            ("incoming_port", "0"),
            ("incoming_port", "65536"),
            ("incoming_encryption", "'none'"),
            ("incoming_login", "char(10)"),
            ("incoming_pinned", "x'00'"),
            ("outgoing_host", "''"),
            ("outgoing_port", "-1"),
            ("outgoing_encryption", "''"),
            ("outgoing_login", "''"),
            ("outgoing_pinned", "zeroblob(33)"),
        ] {
            let connection = database();
            let db = Db::new(&connection, path());
            let account = mailbox(&connection, 1, "mail_server", "imap");
            write_servers(db, account, &some_servers("me", Origin::Dns)).unwrap();
            let change = format!("UPDATE account_servers SET {column} = {value}");
            if !matches!(value, "'a host'" | "char(10)") {
                assert!(
                    connection.execute(&change, []).is_err(),
                    "{column}: refused by the table"
                );
            }
            connection
                .execute_batch(&format!("PRAGMA ignore_check_constraints = ON; {change}"))
                .unwrap();
            let error = servers(db, account).unwrap_err();
            assert!(
                matches!(error, StoreError::InvalidRow { table: "account_servers", column: c, .. } if c == column),
                "{column}: {error:?}"
            );
        }
    }

    #[test]
    fn what_is_usual_is_no_row_and_the_rest_comes_back() {
        let mut connection = database();
        let microsoft = add_account(&mut connection, 1).id;
        let gmail = mailbox(&connection, 2, "google", "gmail");
        let imap = mailbox(&connection, 3, "mail_server", "imap");
        let db = Db::new(&connection, path());
        let rows = || {
            db.count("SELECT count(*) FROM account_capabilities", [])
                .unwrap()
        };
        for (account, usual) in [
            (microsoft, Capabilities::MICROSOFT),
            (gmail, Capabilities::GMAIL),
            (imap, Capabilities::IMAP),
        ] {
            assert_eq!(capabilities(db, account).unwrap(), usual);
            write_capabilities(db, account, &usual).unwrap();
            assert_eq!(rows(), 0);
        }
        // Each field by itself, so that no two columns are mixed up.
        let usual = Capabilities::IMAP;
        let mut others = vec![
            Capabilities {
                sync_scope: SyncScope::Mailbox,
                ..usual
            },
            Capabilities {
                focused: true,
                ..usual
            },
            Capabilities {
                automatic_replies: true,
                ..usual
            },
            Capabilities {
                flag_dates: true,
                ..usual
            },
            Capabilities {
                delete_forever: true,
                ..usual
            },
            Capabilities {
                server_search: false,
                ..usual
            },
            Capabilities {
                sending: Sending::ServerDraft,
                ..usual
            },
            Capabilities {
                sent_copy: SentCopy::Server,
                ..usual
            },
            Capabilities {
                send_lookup: true,
                ..usual
            },
            Capabilities {
                push: true,
                ..usual
            },
            Capabilities {
                server_rules: true,
                ..usual
            },
            Capabilities {
                calendar: true,
                ..usual
            },
            Capabilities {
                contacts: true,
                ..usual
            },
        ];
        for tags in [Tags::Categories, Tags::Labels, Tags::Keywords] {
            others.push(Capabilities { tags, ..usual });
        }
        for other in others {
            write_capabilities(db, imap, &other).unwrap();
            assert_eq!(capabilities(db, imap).unwrap(), other);
            assert_eq!(rows(), 1);
        }
        write_capabilities(db, imap, &usual).unwrap();
        assert_eq!(rows(), 0);
    }

    #[test]
    fn a_word_my_mail_never_wrote_is_an_error() {
        for column in ["sync_scope", "tags", "sending", "sent_copy"] {
            let connection = database();
            let db = Db::new(&connection, path());
            let account = mailbox(&connection, 1, "mail_server", "imap");
            let more = Capabilities {
                push: true,
                ..Capabilities::IMAP
            };
            write_capabilities(db, account, &more).unwrap();
            connection
                .execute_batch(&format!(
                    "PRAGMA ignore_check_constraints = ON; UPDATE account_capabilities SET {column} = 'x'"
                ))
                .unwrap();
            let error = capabilities(db, account).unwrap_err();
            assert!(
                matches!(error, StoreError::InvalidRow { table: "account_capabilities", column: c, .. } if c == column),
                "{error:?}"
            );
        }
    }

    #[test]
    fn mail_nothing_sorts_waits_for_no_other_list() {
        let mut connection = database();
        let account = add_account(&mut connection, 1).id;
        let sorts = |connection: &Connection| {
            crate::accounts::sorts_focused(connection, path()).unwrap()[0].1
        };
        let without = Capabilities {
            focused: false,
            ..Capabilities::MICROSOFT
        };
        write_capabilities(Db::new(&connection, path()), account, &without).unwrap();
        assert!(!sorts(&connection));
        // That something could sort it does not say that it does.
        write_capabilities(
            Db::new(&connection, path()),
            account,
            &Capabilities::MICROSOFT,
        )
        .unwrap();
        assert!(!sorts(&connection));
    }

    #[tokio::test]
    async fn other_servers_forget_what_the_old_ones_announced() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let account = store
            .call(|connection, _| Ok(mailbox(connection, 1, "mail_server", "imap")))
            .await
            .unwrap();
        let first = some_servers("me", Origin::Dns);
        store
            .set_servers(account, first.clone(), DavServers::default(), false)
            .await
            .unwrap();
        store.note_folders_guessed(account).await.unwrap();
        store
            .note_sent_copy(account, SentCopy::Server)
            .await
            .unwrap();
        // The same servers once more, by another way: what was learned stays.
        let origin =
            |origin| MailServers::new(first.incoming().clone(), first.outgoing().clone(), origin);
        store
            .set_servers(account, origin(Origin::Typed), DavServers::default(), false)
            .await
            .unwrap();
        let learned = async || {
            let copies = store.sent_copies(account).await.unwrap();
            (
                store.folders_are_guessed(account).await.unwrap(),
                copies.seen,
            )
        };
        assert_eq!(learned().await, (true, Some(SentCopy::Server)));
        store
            .set_servers(account, first.clone(), DavServers::default(), false)
            .await
            .unwrap();
        let more = Capabilities {
            push: true,
            delete_forever: true,
            ..Capabilities::IMAP
        };
        store.set_capabilities(account, more).await.unwrap();
        assert_eq!(
            store.capabilities(account).await.unwrap(),
            Capabilities {
                sent_copy: SentCopy::Server,
                ..more
            }
        );
        assert_eq!(store.mail_servers(account).await.unwrap(), Some(first));
        store
            .set_servers(
                account,
                some_servers("you", Origin::Typed),
                DavServers::default(),
                false,
            )
            .await
            .unwrap();
        assert_eq!(
            store.capabilities(account).await.unwrap(),
            Capabilities::IMAP
        );
        assert_eq!(learned().await, (false, None));
        // Both go with the account.
        store.set_capabilities(account, more).await.unwrap();
        store
            .call(|connection, _| {
                connection.execute("DELETE FROM accounts", []).unwrap();
                for table in [SERVERS, CAPABILITIES] {
                    let left: i64 = connection
                        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                            row.get(0)
                        })
                        .unwrap();
                    assert_eq!(left, 0, "{table}");
                }
                Ok(())
            })
            .await
            .unwrap();
    }

    #[test]
    fn permissions_are_replaced_and_none_is_not_known() {
        let mut connection = database();
        let microsoft = add_account(&mut connection, 1).id;
        let google = mailbox(&connection, 2, "google", "gmail");
        let db = Db::new(&connection, path());
        assert!(permissions(db, microsoft).unwrap().is_empty());
        let first = Permissions::new("openid Mail.ReadWrite Mail.Send");
        let second = Permissions::new("openid Calendars.ReadWrite");
        write_permissions(db, microsoft, &first).unwrap();
        write_permissions(db, google, &second).unwrap();
        assert_eq!(permissions(db, microsoft).unwrap(), first);
        write_permissions(db, microsoft, &second).unwrap();
        assert_eq!(permissions(db, microsoft).unwrap(), second);
        write_permissions(db, microsoft, &Permissions::default()).unwrap();
        assert!(permissions(db, microsoft).unwrap().is_empty());
        assert_eq!(permissions(db, google).unwrap(), second);
        // Two names in one row are none my-mail wrote.
        connection
            .execute(
                "UPDATE account_permissions SET permission = 'a b' WHERE permission = 'openid'",
                [],
            )
            .unwrap();
        assert!(matches!(
            permissions(db, google).unwrap_err(),
            StoreError::InvalidRow {
                table: "account_permissions",
                column: "permission",
                ..
            }
        ));
        let nobody = AccountId::random();
        for error in [
            permissions(db, nobody).unwrap_err(),
            write_permissions(db, nobody, &first).unwrap_err(),
        ] {
            assert!(matches!(error, StoreError::NotFound { id } if id == nobody));
        }
    }

    #[test]
    fn servers_that_cannot_be_read_can_be_replaced() {
        let connection = database();
        let db = Db::new(&connection, path());
        let account = mailbox(&connection, 1, "mail_server", "imap");
        let wanted = some_servers("me", Origin::Typed);
        change_servers(db, account, &wanted, &DavServers::default(), false).unwrap();
        connection
            .execute_batch(
                "PRAGMA ignore_check_constraints = ON; UPDATE account_servers SET origin = 'x'; \
                 PRAGMA ignore_check_constraints = OFF;",
            )
            .unwrap();
        assert!(servers(db, account).is_err());
        change_servers(db, account, &wanted, &DavServers::default(), false).unwrap();
        assert_eq!(servers(db, account).unwrap(), Some(wanted));
    }
}
