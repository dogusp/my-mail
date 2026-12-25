//! The servers of an account's calendars and contacts, for accounts with mail servers (`account_dav_servers`), and the further
//! hosts the user agreed to send the password to (`account_dav_hosts`). Their tables are in `providers.rs`.
//!
//! Whether an account has a calendar or contacts is among its capabilities, and follows from these.

use std::num::NonZeroU16;

use my_mail_model::{
    AccountId, Capabilities, DavOrigin, DavServer, DavServers, MailAccess, ParseIdentityError,
};
use rusqlite::params;

use crate::db::Db;
use crate::{Losses, Store, StoreError, calendars, contacts, providers};

const TABLE: &str = "account_dav_servers";
const HOSTS: &str = "account_dav_hosts";
const CALENDARS: &str = "calendars";
const CONTACTS: &str = "contacts";

/// The further hosts of one service.
fn others(
    db: Db<'_>,
    account: &str,
    service: &str,
) -> Result<Vec<(String, NonZeroU16)>, StoreError> {
    db.all(
        "SELECT host, port FROM account_dav_hosts WHERE account_id = ?1 AND service = ?2",
        [account, service],
        |row| Ok((row.get(0)?, row.get::<_, i64>(1)?)),
    )?
    .into_iter()
    .map(|(host, port): (String, i64)| {
        u16::try_from(port)
            .ok()
            .and_then(NonZeroU16::new)
            .map(|port| (host, port))
            .ok_or_else(|| db.invalid(HOSTS, "port"))
    })
    .collect()
}

fn server(db: Db<'_>, account: &str, service: &str) -> Result<Option<DavServer>, StoreError> {
    let found: Option<(String, String, String, bool, bool)> = db.first(
        "SELECT address, login, origin, only_public, own_sign_in FROM account_dav_servers \
         WHERE account_id = ?1 AND service = ?2",
        [account, service],
        |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        },
    )?;
    let Some((address, login, origin, only_public, own_password)) = found else {
        return Ok(None);
    };
    let origin = DavOrigin::from_name(&origin).ok_or_else(|| db.invalid(TABLE, "origin"))?;
    DavServer::new(&address, &login, origin)
        .map_err(|error| match error {
            ParseIdentityError::Login => db.invalid(TABLE, "login"),
            _ => db.invalid(TABLE, "address"),
        })?
        .with_only_public(only_public)
        .with_own_password(own_password)
        .with_others(others(db, account, service)?)
        .map(Some)
        .map_err(|_| db.invalid(HOSTS, "host"))
}

/// Whether `servers` has one that is the mail server and is let into the user's own network, though somebody on the network named
/// that mail server, or nobody knows who did: a domain could lead my-mail there with its word.
fn is_trusted_too_much(
    db: Db<'_>,
    account: AccountId,
    servers: &DavServers,
) -> Result<bool, StoreError> {
    let by_mail_server =
        |server: &DavServer| server.origin() == DavOrigin::MailServer && !server.only_public();
    if ![&servers.calendars, &servers.contacts]
        .into_iter()
        .flatten()
        .any(by_mail_server)
    {
        return Ok(false);
    }
    Ok(providers::servers(db, account)?.is_none_or(|mail| mail.origin().is_outside()))
}

pub(crate) fn read(db: Db<'_>, account: AccountId) -> Result<DavServers, StoreError> {
    let id = account.to_string();
    let found = DavServers {
        calendars: server(db, &id, CALENDARS)?,
        contacts: server(db, &id, CONTACTS)?,
    };
    if is_trusted_too_much(db, account, &found)? {
        return Err(db.invalid(TABLE, "only_public"));
    }
    if found == DavServers::default() {
        // Told apart from an account that is gone.
        providers::access(db, account)?;
    }
    Ok(found)
}

/// What is somewhere else from now on, or nowhere, so that everything of it has to be read again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MovedServers {
    /// The mail: it is another mailbox.
    pub mail: bool,
    /// The calendars.
    pub calendars: bool,
    /// The contacts.
    pub contacts: bool,
}

/// Whether the calendars or contacts (`service`) are somewhere else, or nowhere, at `server`. Only its address and the login
/// decide. A row nobody can use says nothing of the kind: it is compared as it stands.
fn has_moved(
    db: Db<'_>,
    account: AccountId,
    service: &str,
    server: Option<&DavServer>,
) -> Result<bool, StoreError> {
    let before: Option<(String, String)> = db.first(
        "SELECT address, login FROM account_dav_servers WHERE account_id = ?1 AND service = ?2",
        [account.to_string().as_str(), service],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let now = server.map(|server| (server.address().to_owned(), server.login().to_owned()));
    Ok(before != now)
}

/// What of its calendars and contacts would be lost with these servers.
pub(crate) fn losses(
    db: Db<'_>,
    account: AccountId,
    servers: &DavServers,
) -> Result<Losses, StoreError> {
    let id = account.to_string();
    let mut losses = Losses::default();
    if has_moved(db, account, CALENDARS, servers.calendars.as_ref())? {
        losses.changes = calendars::waiting_steps(db, &id)?;
    }
    if has_moved(db, account, CONTACTS, servers.contacts.as_ref())? {
        let changes = contacts::waiting_steps(db, &id)?;
        losses.changes = losses.changes.saturating_add(changes);
        losses.stars = contacts::stars_here(db, &id)?;
    }
    Ok(losses)
}

/// Writes where the calendars and contacts of `account` are, in place of what was there, and that it has them. In the
/// caller's transaction, after its mail servers were written.
///
/// **With another server or login for one of the two** everything that is only a copy of the old one goes; refused while changes wait in it,
/// unless `anyway`. Another address of the same server counts as another one, as an id is an address there: reading again is slow,
/// mixing two is wrong.
pub(crate) fn write(
    db: Db<'_>,
    account: AccountId,
    servers: &DavServers,
    anyway: bool,
) -> Result<MovedServers, StoreError> {
    if providers::access(db, account)? != MailAccess::Imap {
        return Err(StoreError::NoMailServers { id: account });
    }
    if is_trusted_too_much(db, account, servers)? {
        return Err(StoreError::TrustedTooMuch { id: account });
    }
    let losses = losses(db, account, servers)?;
    if losses.has_to_be_asked() && !anyway {
        return Err(StoreError::MailboxNotDone {
            id: account,
            losses,
        });
    }
    let moved = MovedServers {
        mail: false,
        calendars: has_moved(db, account, CALENDARS, servers.calendars.as_ref())?,
        contacts: has_moved(db, account, CONTACTS, servers.contacts.as_ref())?,
    };
    if moved.calendars {
        calendars::forget(db, account)?;
    }
    if moved.contacts {
        contacts::forget(db, account)?;
    }
    let id = account.to_string();
    // Their hosts go with them.
    db.run(
        "DELETE FROM account_dav_servers WHERE account_id = ?1",
        [&id],
    )?;
    for (service, server) in [
        (CALENDARS, &servers.calendars),
        (CONTACTS, &servers.contacts),
    ] {
        let Some(server) = server else { continue };
        decline(db, &id, service, false)?;
        db.run(
            "INSERT INTO account_dav_servers (account_id, service, address, login, origin, only_public, own_sign_in) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                service,
                server.address(),
                server.login(),
                server.origin().as_str(),
                server.only_public(),
                server.own_password()
            ],
        )?;
        for (host, port) in server.others() {
            db.run(
                "INSERT INTO account_dav_hosts (account_id, service, host, port) VALUES (?1, ?2, ?3, ?4)",
                params![id, service, host, port.get()],
            )?;
        }
    }
    let can = Capabilities {
        calendar: servers.calendars.is_some(),
        contacts: servers.contacts.is_some(),
        ..providers::capabilities(db, account)?
    };
    providers::write_capabilities(db, account, &can)?;
    Ok(moved)
}

/// Which of the two the user wants none of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DavDeclined {
    /// The calendars.
    pub calendars: bool,
    /// The contacts.
    pub contacts: bool,
}

fn decline(db: Db<'_>, account: &str, service: &str, declined: bool) -> Result<(), StoreError> {
    let sql = if declined {
        "INSERT INTO account_dav_declined (account_id, service) VALUES (?1, ?2) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM account_dav_declined WHERE account_id = ?1 AND service = ?2"
    };
    db.run(sql, [account, service])?;
    Ok(())
}

pub(crate) fn declined(db: Db<'_>, account: AccountId) -> Result<DavDeclined, StoreError> {
    let id = account.to_string();
    let is_declined = |service: &str| {
        db.exists(
            "SELECT 1 FROM account_dav_declined WHERE account_id = ?1 AND service = ?2",
            [&*id, service],
        )
    };
    Ok(DavDeclined {
        calendars: is_declined(CALENDARS)?,
        contacts: is_declined(CONTACTS)?,
    })
}

/// The user's word: none of these. One that has a server keeps it.
fn set_declined(db: Db<'_>, account: AccountId, wanted: DavDeclined) -> Result<(), StoreError> {
    let has = read(db, account)?;
    let id = account.to_string();
    decline(
        db,
        &id,
        CALENDARS,
        wanted.calendars && has.calendars.is_none(),
    )?;
    decline(db, &id, CONTACTS, wanted.contacts && has.contacts.is_none())
}

impl Store {
    /// Whether the user wants no calendar or no contacts beside the mail of `account` ("You chose to have none here").
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn dav_declined(&self, account: AccountId) -> Result<DavDeclined, StoreError> {
        self.call(move |connection, path| declined(Db::new(connection, path), account))
            .await
    }

    /// Keeps which of them the user wants none of. Giving the account a server for one ends it for that one.
    ///
    /// # Errors
    ///
    /// Those of [`Store::set_dav_servers`].
    pub async fn set_dav_declined(
        &self,
        account: AccountId,
        declined: DavDeclined,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| set_declined(db, account, declined))
            .await
    }

    /// Where the calendars and contacts of `account` are, when they have servers of their own. An account behind an API of
    /// Microsoft or Google has none here.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account; [`StoreError::InvalidRow`] when who named a server, or
    /// anything else of it, is not known: then it is not to be used. And the read errors of [`Store::accounts`].
    pub async fn dav_servers(&self, account: AccountId) -> Result<DavServers, StoreError> {
        self.call(move |connection, path| read(Db::new(connection, path), account))
            .await
    }

    /// Gives `account` other servers for its calendars and contacts, and leaves its mail as it is; [`Store::set_servers`]
    /// changes all of them. With another calendar server or login the calendars have to
    /// be read anew, which the answer says; events that are being written stay. Whether it has a calendar and contacts ([`Store::capabilities`]) follows. It is on the disk when this returns.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`]; [`StoreError::NoMailServers`] for an account that is not reached over IMAP;
    /// [`StoreError::TrustedTooMuch`] for a server that is let in where the mail server is not; [`StoreError::MailboxNotDone`] when it is
    /// another calendar server and changes wait in its calendars, unless this is to go on `anyway`. Nothing is changed then. And the write errors of [`Store::add_account`].
    pub async fn set_dav_servers(
        &self,
        account: AccountId,
        servers: DavServers,
        anyway: bool,
    ) -> Result<MovedServers, StoreError> {
        self.durable_step(move |db| write(db, account, &servers, anyway))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::tests::{mailbox, some_servers};
    use crate::testing::{add_account, database, path};
    use my_mail_model::Origin;

    fn dav(address: &str, login: &str, origin: DavOrigin) -> DavServer {
        DavServer::new(address, login, origin).unwrap()
    }

    fn both() -> DavServers {
        let port = NonZeroU16::new(8443).unwrap();
        DavServers {
            calendars: Some(
                dav("https://cal.example.com/dav/", "me", DavOrigin::Website)
                    .with_others(["b", "a"].map(|host| (format!("{host}.example.com"), port)))
                    .unwrap(),
            ),
            contacts: Some(
                dav("https://card.example.com/", "other", DavOrigin::MailServer)
                    .with_only_public(true)
                    .with_own_password(true),
            ),
        }
    }

    #[test]
    fn what_the_user_wants_none_of_is_kept_until_there_is_a_server() {
        let connection = database();
        let db = Db::new(&connection, path());
        let account = mailbox(&connection, 1, "mail_server", "imap");
        assert_eq!(declined(db, account).unwrap(), DavDeclined::default());
        let neither = DavDeclined {
            calendars: true,
            contacts: true,
        };
        for _ in 0..2 {
            set_declined(db, account, neither).unwrap();
            assert_eq!(declined(db, account).unwrap(), neither);
        }
        let only_contacts = DavServers {
            calendars: None,
            ..both()
        };
        write(db, account, &only_contacts, false).unwrap();
        let calendars = DavDeclined {
            contacts: false,
            ..neither
        };
        assert_eq!(declined(db, account).unwrap(), calendars);
        // What is there can't be unwanted at the same time.
        set_declined(db, account, neither).unwrap();
        assert_eq!(declined(db, account).unwrap(), calendars);
        set_declined(db, account, DavDeclined::default()).unwrap();
        assert_eq!(declined(db, account).unwrap(), DavDeclined::default());
        assert!(matches!(
            set_declined(db, AccountId::random(), neither),
            Err(StoreError::NotFound { .. })
        ));
    }

    #[test]
    fn each_server_comes_back_as_it_was() {
        let connection = database();
        let db = Db::new(&connection, path());
        let account = mailbox(&connection, 1, "mail_server", "imap");
        assert_eq!(read(db, account).unwrap(), DavServers::default());
        let all = both();
        for wanted in [
            all.clone(),
            DavServers {
                calendars: None,
                ..all.clone()
            },
            DavServers {
                contacts: None,
                ..all
            },
            DavServers::default(),
        ] {
            write(db, account, &wanted, false).unwrap();
            assert_eq!(read(db, account).unwrap(), wanted);
            let can = providers::capabilities(db, account).unwrap();
            assert_eq!(can.calendar, wanted.calendars.is_some());
            assert_eq!(can.contacts, wanted.contacts.is_some());
        }
        providers::write_servers(db, account, &some_servers("me", Origin::Typed)).unwrap();
        for origin in DavOrigin::ALL {
            let wanted = DavServers {
                calendars: Some(dav("https://example.com/", "me", origin)),
                contacts: None,
            };
            write(db, account, &wanted, false).unwrap();
            assert_eq!(read(db, account).unwrap(), wanted);
        }
        assert_eq!(
            db.count("SELECT count(*) FROM account_dav_hosts", [])
                .unwrap(),
            0
        );
    }

    /// The calendar server is the mail server, so its name can be trusted as far as that one's, and no further.
    #[test]
    fn a_calendar_server_is_never_trusted_more_than_the_mail_server() {
        for origin in Origin::ALL {
            let connection = database();
            let db = Db::new(&connection, path());
            let account = mailbox(&connection, 1, "mail_server", "imap");
            let one = |only_public| {
                Some(
                    dav("https://example.com/", "me", DavOrigin::MailServer)
                        .with_only_public(only_public),
                )
            };
            let refused = |servers: DavServers| matches!(write(db, account, &servers, false), Err(StoreError::TrustedTooMuch { id }) if id == account);
            let all = |only_public| {
                [
                    DavServers {
                        calendars: one(only_public),
                        contacts: None,
                    },
                    DavServers {
                        calendars: one(true),
                        contacts: one(only_public),
                    },
                ]
            };
            // Without a mail server nobody named it.
            assert!(all(false).into_iter().all(refused));
            providers::write_servers(db, account, &some_servers("me", origin)).unwrap();
            for servers in all(true) {
                assert!(!refused(servers), "{origin:?}");
            }
            for servers in all(false) {
                assert_eq!(refused(servers), origin.is_outside(), "{origin:?}");
            }
            // One that was written so by somebody else is not used.
            write(db, account, &all(true)[0], false).unwrap();
            connection
                .execute("UPDATE account_dav_servers SET only_public = 0", [])
                .unwrap();
            let is_error = matches!(
                read(db, account),
                Err(StoreError::InvalidRow {
                    table: TABLE,
                    column: "only_public",
                    ..
                })
            );
            assert_eq!(is_error, origin.is_outside(), "{origin:?}");
        }
    }

    #[test]
    fn what_else_the_account_can_do_stays() {
        let connection = database();
        let db = Db::new(&connection, path());
        let account = mailbox(&connection, 1, "mail_server", "imap");
        let more = Capabilities {
            push: true,
            ..Capabilities::IMAP
        };
        providers::write_capabilities(db, account, &more).unwrap();
        write(db, account, &both(), false).unwrap();
        let can = providers::capabilities(db, account).unwrap();
        assert!(can.push && can.calendar && can.contacts);
    }

    #[test]
    fn accounts_behind_an_api_have_none() {
        let mut connection = database();
        let microsoft = add_account(&mut connection, 1).id;
        let gmail = mailbox(&connection, 2, "google", "gmail");
        let db = Db::new(&connection, path());
        for account in [microsoft, gmail] {
            let error = write(db, account, &both(), false).unwrap_err();
            assert!(matches!(error, StoreError::NoMailServers { id } if id == account));
            assert_eq!(read(db, account).unwrap(), DavServers::default());
        }
        let nobody = AccountId::random();
        for error in [
            read(db, nobody).unwrap_err(),
            write(db, nobody, &both(), false).unwrap_err(),
        ] {
            assert!(matches!(error, StoreError::NotFound { id } if id == nobody));
        }
    }

    #[test]
    fn a_server_my_mail_never_wrote_is_an_error() {
        for (table, column, value, by_table) in [
            (TABLE, "address", "'http://cal.example.com/'", true),
            (TABLE, "address", "'https://cal.example.com/?key=1'", true),
            (TABLE, "address", "'https://me:x@cal.example.com/'", false),
            (TABLE, "login", "''", true),
            (TABLE, "login", "char(10)", false),
            (TABLE, "origin", "'somebody'", true),
            (HOSTS, "host", "'a b'", false),
            (HOSTS, "port", "0", true),
        ] {
            let connection = database();
            let db = Db::new(&connection, path());
            let account = mailbox(&connection, 1, "mail_server", "imap");
            let mut one = both();
            one.calendars = one.calendars.map(|server| {
                let first = server.others()[0].clone();
                server.with_others([first]).unwrap()
            });
            write(db, account, &one, false).unwrap();
            let change =
                format!("UPDATE {table} SET {column} = {value} WHERE service = 'calendars'");
            if by_table {
                assert!(connection.execute(&change, []).is_err(), "{change}");
            }
            connection
                .execute_batch(&format!("PRAGMA ignore_check_constraints = ON; {change}"))
                .unwrap();
            let error = read(db, account).unwrap_err();
            assert!(
                matches!(error, StoreError::InvalidRow { table: t, column: c, .. } if t == table && c == column),
                "{change}: {error:?}"
            );
        }
        // One that a stranger named can never be let into the user's own network.
        let connection = database();
        let db = Db::new(&connection, path());
        let account = mailbox(&connection, 1, "mail_server", "imap");
        write(db, account, &both(), false).unwrap();
        let change = "UPDATE account_dav_servers SET only_public = 0 WHERE origin = 'website'";
        let error = connection.execute(change, []).unwrap_err().to_string();
        assert!(error.contains("outside_is_public"), "{error}");
        connection
            .execute_batch(&format!("PRAGMA ignore_check_constraints = ON; {change}"))
            .unwrap();
        assert!(read(db, account).unwrap().calendars.unwrap().only_public());
    }

    #[tokio::test]
    async fn all_servers_change_at_once_or_not_at_all() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let [first, second] = store
            .call(|connection, _| {
                Ok([1, 2].map(|number| mailbox(connection, number, "mail_server", "imap")))
            })
            .await
            .unwrap();
        let mail = some_servers("me", Origin::Typed);
        store
            .set_servers(first, mail.clone(), both(), false)
            .await
            .unwrap();
        assert_eq!(store.dav_servers(first).await.unwrap(), both());
        assert!(store.capabilities(first).await.unwrap().calendar);
        // The other account cannot be the same mailbox, and gets nothing of it.
        let error = store.set_servers(second, mail.clone(), both(), false).await;
        assert!(
            matches!(error, Err(StoreError::AlreadyAdded { existing }) if existing == first),
            "{error:?}"
        );
        assert_eq!(store.mail_servers(second).await.unwrap(), None);
        assert_eq!(
            store.dav_servers(second).await.unwrap(),
            DavServers::default()
        );
        // By themselves they leave the mail alone.
        store
            .set_dav_servers(first, DavServers::default(), false)
            .await
            .unwrap();
        assert_eq!(store.mail_servers(first).await.unwrap(), Some(mail));
        assert!(!store.capabilities(first).await.unwrap().calendar);
        // They go with the account.
        store.set_dav_servers(first, both(), false).await.unwrap();
        store
            .call(|connection, path| {
                connection.execute("DELETE FROM accounts", []).unwrap();
                let db = Db::new(connection, path);
                assert_eq!(db.count("SELECT count(*) FROM account_dav_servers", [])?, 0);
                assert_eq!(db.count("SELECT count(*) FROM account_dav_hosts", [])?, 0);
                Ok(())
            })
            .await
            .unwrap();
    }

    /// Another address or login is another server; who named it, and which further hosts it has, is not.
    #[tokio::test]
    async fn only_the_address_and_the_login_make_another_server() {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(directory.path()).await.unwrap();
        let account = store
            .call(|connection, _| Ok(mailbox(connection, 1, "mail_server", "imap")))
            .await
            .unwrap();
        let at = |address: &str, login: &str, origin| Some(dav(address, login, origin));
        let (typed, website) = (DavOrigin::Typed, DavOrigin::Website);
        let (cal, card) = ("https://cal.example.com/", "https://card.example.com/");
        for (calendars, contacts, moved) in [
            (at(cal, "me", typed), None, (true, false)),
            (at(cal, "me", website), None, (false, false)),
            (at(cal, "me", typed), at(card, "me", typed), (false, true)),
            (
                at(cal, "you", typed),
                at(card, "me", website),
                (true, false),
            ),
            (at(card, "you", typed), at(cal, "me", typed), (true, true)),
            (None, None, (true, true)),
            (None, None, (false, false)),
        ] {
            let servers = DavServers {
                calendars,
                contacts,
            };
            let answer = store.set_dav_servers(account, servers.clone(), false).await;
            let (calendars, contacts) = moved;
            let moved = MovedServers {
                mail: false,
                calendars,
                contacts,
            };
            assert_eq!(answer.unwrap(), moved, "{servers:?}");
        }
        // A login nobody can have: whatever was there, it was another one.
        store.set_dav_servers(account, both(), false).await.unwrap();
        store
            .step(|db| {
                db.run(
                    "UPDATE account_dav_servers SET login = 'a' || char(10) || 'b'",
                    [],
                )
            })
            .await
            .unwrap();
        assert!(store.dav_servers(account).await.is_err());
        let moved = store.set_dav_servers(account, both(), false).await.unwrap();
        assert!(moved.calendars && moved.contacts);
    }
}
