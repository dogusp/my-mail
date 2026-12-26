//! What is known of an account's outgoing server (`account_sending`, in the migration of [`crate::parcels`]): what it takes, as it said when
//! the last mail went there ([`PostTakes`]), and who puts the copy of a mail into Sent, which it doesn't say.
//!
//! A mail server announces nothing about it. It is found out from the first mail that goes out there, by a look for its `Message-ID`
//! before a copy of ours is put there, and kept; the user's own choice comes before what was found out.
//! [`Capabilities::sent_copy`](my_mail_model::Capabilities) is what counts in the end, and says so once either is known.

use my_mail_model::{AccountId, SentCopy, Timestamp};

use crate::db::Db;
use crate::{Store, StoreError};

const TABLE: &str = "account_sending";

/// Two mails that agree.
const CERTAIN: i64 = 2;

/// What is known of the copies in Sent of one account. By itself neither is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SentCopies {
    /// What the mails showed that went out there. `None` before the first one was looked for.
    pub seen: Option<SentCopy>,
    /// What the user chose in the account's settings.
    pub chosen: Option<SentCopy>,
}

impl SentCopies {
    /// Who puts it there, as far as anybody knows.
    #[must_use]
    pub fn who(self) -> Option<SentCopy> {
        self.chosen.or(self.seen)
    }
}

/// What an outgoing server takes, as it said itself. It tells the user what doesn't fit while they still write; at the sending the server
/// is asked anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PostTakes {
    /// The largest message in bytes, when it names one.
    pub max_size: Option<u64>,
    /// Text outside ASCII may stay as it is.
    pub eight_bit: bool,
    /// Addresses may have letters outside ASCII before the `@`.
    pub international: bool,
}

/// How often a copy was seen (above 0) or not (below 0), after one more look: the first decides, and what two agreed on takes two to change.
fn after(seen: i64, now: SentCopy) -> i64 {
    match (now, seen) {
        (SentCopy::Server, 0 | -1) => 1,
        (SentCopy::Ours, 0 | 1) => -1,
        (SentCopy::Server, _) => seen.saturating_add(1).min(CERTAIN),
        (SentCopy::Ours, _) => seen.saturating_sub(1).max(-CERTAIN),
    }
}

fn meaning(seen: i64) -> Option<SentCopy> {
    match seen {
        0 => None,
        1.. => Some(SentCopy::Server),
        _ => Some(SentCopy::Ours),
    }
}

fn row(db: Db<'_>, account: AccountId) -> Result<(i64, Option<SentCopy>), StoreError> {
    let found = db.first(
        "SELECT copies_seen, copies_by_hand FROM account_sending WHERE account_id = ?1",
        [account.to_string()],
        |row| Ok((row.get(0)?, row.get::<_, Option<String>>(1)?)),
    )?;
    let Some((seen, chosen)) = found else {
        return Ok((0, None));
    };
    let chosen = match chosen.as_deref() {
        None => None,
        Some("ours") => Some(SentCopy::Ours),
        Some("server") => Some(SentCopy::Server),
        Some(_) => return Err(db.invalid(TABLE, "copies_by_hand")),
    };
    Ok((seen, chosen))
}

/// What is known for `account`; nothing for one that isn't there.
pub(crate) fn sent_copies(db: Db<'_>, account: AccountId) -> Result<SentCopies, StoreError> {
    let (seen, chosen) = row(db, account)?;
    Ok(SentCopies {
        seen: meaning(seen),
        chosen,
    })
}

/// The account's row, for one that has none. What the outgoing server takes is as unknown as before (`asked_at` 0): the careful answers.
fn make_row(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    crate::providers::access(db, account)?;
    db.run(
        "INSERT INTO account_sending (account_id, takes_8bit, takes_international, asked_at) VALUES (?1, 0, 0, 0) \
         ON CONFLICT DO NOTHING",
        [account.to_string()],
    )?;
    Ok(())
}

fn note(db: Db<'_>, account: AccountId, found: SentCopy) -> Result<bool, StoreError> {
    make_row(db, account)?;
    let (seen, _) = row(db, account)?;
    let now = after(seen, found);
    db.run(
        "UPDATE account_sending SET copies_seen = ?2 WHERE account_id = ?1",
        rusqlite::params![account.to_string(), now],
    )?;
    Ok(meaning(now) != meaning(seen))
}

fn choose(db: Db<'_>, account: AccountId, choice: SentCopy) -> Result<(), StoreError> {
    make_row(db, account)?;
    let word = match choice {
        SentCopy::Ours => "ours",
        SentCopy::Server => "server",
    };
    db.run(
        "UPDATE account_sending SET copies_by_hand = ?2 WHERE account_id = ?1",
        [&account.to_string(), word],
    )?;
    Ok(())
}

/// What the outgoing server of `account` takes; `None` until it was asked once.
fn takes(db: Db<'_>, account: AccountId) -> Result<Option<PostTakes>, StoreError> {
    let found = db.first(
        "SELECT max_size, takes_8bit, takes_international FROM account_sending WHERE account_id = ?1 AND asked_at > 0",
        [account.to_string()],
        |row| {
            Ok((
                row.get::<_, Option<i64>>(0)?,
                row.get::<_, bool>(1)?,
                row.get::<_, bool>(2)?,
            ))
        },
    )?;
    let Some((max_size, eight_bit, international)) = found else {
        return Ok(None);
    };
    let max_size = max_size.map(u64::try_from).transpose();
    Ok(Some(PostTakes {
        max_size: max_size.map_err(|_| db.invalid(TABLE, "max_size"))?,
        eight_bit,
        international,
    }))
}

fn note_takes(
    db: Db<'_>,
    account: AccountId,
    said: PostTakes,
    at: Timestamp,
) -> Result<bool, StoreError> {
    if takes(db, account)? == Some(said) {
        return Ok(false);
    }
    make_row(db, account)?;
    // One that names none has none, and one beyond what a number here can hold is none either.
    let max_size = said.max_size.and_then(|size| i64::try_from(size).ok());
    db.run(
        "UPDATE account_sending SET max_size = ?2, takes_8bit = ?3, takes_international = ?4, asked_at = ?5 WHERE account_id = ?1",
        rusqlite::params![
            account.to_string(),
            max_size.filter(|size| *size > 0),
            said.eight_bit,
            said.international,
            at.unix_millis().max(1)
        ],
    )?;
    Ok(true)
}

/// What was learned of a server the account no longer has.
pub(crate) fn forget(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM account_sending WHERE account_id = ?1",
        [account.to_string()],
    )?;
    Ok(())
}

impl Store {
    /// Whether the server of `account` puts a copy of what is sent into Sent, as far as it was found out, and what the user chose.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn sent_copies(&self, account: AccountId) -> Result<SentCopies, StoreError> {
        self.call(move |connection, path| sent_copies(Db::new(connection, path), account))
            .await
    }

    /// Notes what the look for one mail showed that has just gone out: the server's own copy ([`SentCopy::Server`]), or none after
    /// every look was answered ([`SentCopy::Ours`]). To be called once for a mail, and before a copy of ours is put there. A look
    /// without a clear answer is not noted. Whether what is known is another now.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of [`Store::add_account`].
    pub async fn note_sent_copy(
        &self,
        account: AccountId,
        found: SentCopy,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| note(db, account, found)).await
    }

    /// What the outgoing server of `account` takes, as it said the last time; `None` until it was asked once.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn post_takes(&self, account: AccountId) -> Result<Option<PostTakes>, StoreError> {
        self.call(move |connection, path| takes(Db::new(connection, path), account))
            .await
    }

    /// Notes what the outgoing server of `account` said that it takes. Whether that is news.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of [`Store::add_account`].
    pub async fn note_post_takes(
        &self,
        account: AccountId,
        said: PostTakes,
        at: Timestamp,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| note_takes(db, account, said, at))
            .await
    }

    /// Keeps who is to put the copy into Sent as the user chose it. What is found out later doesn't change it.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] when there is no such account, and the write errors of [`Store::add_account`].
    pub async fn choose_sent_copy(
        &self,
        account: AccountId,
        choice: SentCopy,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| choose(db, account, choice))
            .await
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::Capabilities;

    use super::*;
    use crate::providers::tests::mailbox;
    use crate::providers::{capabilities, write_capabilities};
    use crate::testing::{database, path};

    #[test]
    fn the_first_mail_decides_and_what_two_agreed_on_takes_two_to_change() {
        use SentCopy::{Ours, Server};
        let connection = database();
        let account = mailbox(&connection, 1, "mail_server", "imap");
        let db = Db::new(&connection, path());
        assert_eq!(sent_copies(db, account).unwrap(), SentCopies::default());
        for (found, changes, seen) in [
            (Ours, true, Ours),
            (Server, true, Server),
            (Server, false, Server),
            (Server, false, Server),
            (Ours, false, Server),
            (Server, false, Server),
            (Ours, false, Server),
            (Ours, true, Ours),
            (Ours, false, Ours),
            (Ours, false, Ours),
            (Server, false, Ours),
            (Server, true, Server),
        ] {
            assert_eq!(note(db, account, found).unwrap(), changes);
            assert_eq!(sent_copies(db, account).unwrap().seen, Some(seen));
            assert_eq!(capabilities(db, account).unwrap().sent_copy, seen);
        }
    }

    #[test]
    fn the_users_choice_comes_before_what_was_found_out_and_outlives_a_sign_in() {
        let connection = database();
        let account = mailbox(&connection, 1, "mail_server", "imap");
        let db = Db::new(&connection, path());
        choose(db, account, SentCopy::Server).unwrap();
        let known = sent_copies(db, account).unwrap();
        assert_eq!((known.seen, known.who()), (None, Some(SentCopy::Server)));
        assert!(note(db, account, SentCopy::Ours).unwrap());
        assert_eq!(
            sent_copies(db, account).unwrap(),
            SentCopies {
                seen: Some(SentCopy::Ours),
                chosen: Some(SentCopy::Server)
            }
        );
        // Each sign-in writes down what the server announced, which is nothing of this.
        write_capabilities(db, account, &Capabilities::IMAP).unwrap();
        assert_eq!(
            capabilities(db, account).unwrap().sent_copy,
            SentCopy::Server
        );
        choose(db, account, SentCopy::Ours).unwrap();
        assert_eq!(capabilities(db, account).unwrap().sent_copy, SentCopy::Ours);
    }

    #[test]
    fn what_a_server_takes_is_known_once_it_said_so() {
        let connection = database();
        let account = mailbox(&connection, 1, "mail_server", "imap");
        let db = Db::new(&connection, path());
        let at = Timestamp::from_unix_millis(7);
        assert_eq!(takes(db, account).unwrap(), None);
        // A row that is there for another reason says nothing of it.
        note(db, account, SentCopy::Server).unwrap();
        assert_eq!(takes(db, account).unwrap(), None);
        let said = PostTakes {
            max_size: Some(30_000_000),
            eight_bit: true,
            international: false,
        };
        assert!(note_takes(db, account, said, at).unwrap());
        assert!(!note_takes(db, account, said, at).unwrap());
        assert_eq!(takes(db, account).unwrap(), Some(said));
        assert_eq!(
            sent_copies(db, account).unwrap().seen,
            Some(SentCopy::Server)
        );
        let now = PostTakes {
            max_size: None,
            international: true,
            ..said
        };
        assert!(note_takes(db, account, now, at).unwrap());
        assert_eq!(takes(db, account).unwrap(), Some(now));
        // What no number here can hold is no limit anybody meets.
        let endless = PostTakes {
            max_size: Some(u64::MAX),
            ..now
        };
        note_takes(db, account, endless, at).unwrap();
        assert_eq!(takes(db, account).unwrap(), Some(now));
        // Another server is not known yet.
        forget(db, account).unwrap();
        assert_eq!(takes(db, account).unwrap(), None);
        connection
            .execute("DELETE FROM accounts WHERE id = ?1", [account.to_string()])
            .unwrap();
        assert!(matches!(
            note_takes(db, account, now, at),
            Err(StoreError::NotFound { id }) if id == account
        ));
    }

    #[test]
    fn each_account_has_its_own_and_one_that_is_gone_has_none() {
        let connection = database();
        let one = mailbox(&connection, 1, "mail_server", "imap");
        let other = mailbox(&connection, 2, "mail_server", "imap");
        let db = Db::new(&connection, path());
        note(db, one, SentCopy::Server).unwrap();
        assert_eq!(sent_copies(db, other).unwrap(), SentCopies::default());
        connection
            .execute("DELETE FROM accounts WHERE id = ?1", [one.to_string()])
            .unwrap();
        assert_eq!(
            db.count("SELECT count(*) FROM account_sending", [])
                .unwrap(),
            0
        );
        for refused in [
            note(db, one, SentCopy::Server).map(|_| ()),
            choose(db, one, SentCopy::Server),
        ] {
            assert!(matches!(refused, Err(StoreError::NotFound { id }) if id == one));
        }
    }

    #[test]
    fn what_was_learned_of_the_server_otherwise_stays_and_a_foreign_word_is_an_error() {
        let connection = database();
        let account = mailbox(&connection, 1, "mail_server", "imap");
        let db = Db::new(&connection, path());
        connection
            .execute(
                "INSERT INTO account_sending SELECT id, 9, 1, 1, 7, 0, NULL FROM accounts",
                [],
            )
            .unwrap();
        note(db, account, SentCopy::Server).unwrap();
        choose(db, account, SentCopy::Ours).unwrap();
        let kept: (i64, i64, i64, i64) = connection
            .query_row(
                "SELECT max_size, takes_8bit, takes_international, asked_at FROM account_sending",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(kept, (9, 1, 1, 7));
        connection
            .execute_batch(
                "PRAGMA ignore_check_constraints = ON; UPDATE account_sending SET copies_by_hand = 'x'",
            )
            .unwrap();
        assert!(matches!(
            sent_copies(db, account),
            Err(StoreError::InvalidRow {
                table: "account_sending",
                column: "copies_by_hand",
                ..
            })
        ));
    }
}
