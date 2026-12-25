//! Which accounts' contacts are shown, and which the user does not want to be asked about yet. Only this computer knows.

use std::collections::BTreeMap;

use my_mail_model::AccountId;
use rusqlite::params;

use super::{places_of, shown};
use crate::db::Db;
use crate::{Store, StoreError};

/// What the user said about an account's contacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContactAccount {
    /// They are shown and read.
    pub is_shown: bool,
    /// "Not now" was said to the question whether my-mail may read them.
    pub is_asked_later: bool,
}

impl Default for ContactAccount {
    fn default() -> Self {
        Self {
            is_shown: true,
            is_asked_later: false,
        }
    }
}

impl Store {
    /// What the user said about the contacts of each account, where that is not the [default](ContactAccount::default).
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn contact_accounts(
        &self,
    ) -> Result<BTreeMap<AccountId, ContactAccount>, StoreError> {
        self.call(|connection, path| {
            let db = Db::new(connection, path);
            let rows: Vec<(String, ContactAccount)> = db.all(
                "SELECT account_id, is_shown, is_asked_later FROM contact_accounts",
                [],
                |row| {
                    let said = ContactAccount {
                        is_shown: row.get(1)?,
                        is_asked_later: row.get(2)?,
                    };
                    Ok((row.get(0)?, said))
                },
            )?;
            rows.into_iter()
                .map(|(account, said)| {
                    let account = account
                        .parse()
                        .map_err(|_| db.invalid("contact_accounts", "account_id"))?;
                    Ok((account, said))
                })
                .collect()
        })
        .await
    }

    /// Shows the contacts of an account, or shows them nowhere any more. What is here of them stays, and what waits for the server still
    /// goes to it.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn set_contacts_shown(
        &self,
        account: AccountId,
        is_shown: bool,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                "INSERT INTO contact_accounts (account_id, is_shown) VALUES (?1, ?2) \
                 ON CONFLICT (account_id) DO UPDATE SET is_shown = excluded.is_shown",
                params![account.to_string(), is_shown],
            )?;
            shown::look_again(db, &places_of(db, account)?)
        })
        .await
    }

    /// "Not now", to the question whether my-mail may read the contacts of an account; `false` takes it back.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn ask_for_contacts_later(
        &self,
        account: AccountId,
        is_later: bool,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                "INSERT INTO contact_accounts (account_id, is_asked_later) VALUES (?1, ?2) \
                 ON CONFLICT (account_id) DO UPDATE SET is_asked_later = excluded.is_asked_later",
                params![account.to_string(), is_later],
            )?;
            Ok(())
        })
        .await
    }
}
