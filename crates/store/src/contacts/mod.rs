//! Contacts: what every server says of people and their groups, what the user wants of them and no server has yet, and what is
//! shown of both.
//!
//! - **The server's word** is in `contact_texts`, `contact_groups.record` and `contact_group_says`; only news writes it ([`news`],
//!   [`outcomes`]).
//! - **The user's wishes** are in `item_changes`, as those for calendars are (`calendars/changes.rs`); what is particular to
//!   contacts about them is in [`changes`].
//! - **What is shown** (the columns of `contacts` and `contact_groups`, `contact_addresses`, `group_members`, `contact_index`, and who
//!   is one person) is worked out from the two in the transaction that changes either ([`shown`], [`persons`], [`search`]).
//!
//! Only this computer knows the stars of people whose server has none, and whom the user set apart ([`list`], [`twins`]), and
//! which accounts' contacts they want to see ([`accounts`]). What there was with somebody lately comes out of the mail and the calendars
//! ([`lately`]).

mod accounts;
pub(crate) mod changes;
mod lately;
mod list;
mod news;
pub(crate) mod outcomes;
mod persons;
pub(crate) mod places;
pub(crate) mod rows;
mod schema;
mod search;
pub(crate) mod shown;
mod sought;
#[cfg(test)]
mod tests;
mod twins;

pub use accounts::ContactAccount;
pub use lately::{FileFrom, Lately, MessageWith};
pub use list::{
    ContactCounts, ContactOrder, ContactRow, ContactStands, ContactToRead, ContactsOf, OpenContact,
    OpenGroup, ShownGroup,
};
pub use news::ContactPage;
pub use outcomes::{PLACE_GONE, fields_changed_elsewhere};
pub use places::ContactPlace;
pub(crate) use schema::{SCHEMA, SOUGHT};
pub use search::SuggestedContact;
pub(crate) use search::tidy;
pub use twins::{SameBy, Twins};

use my_mail_model::{AccountId, Timestamp};

use crate::StoreError;
use crate::db::Db;

/// So many contacts are deleted at once: a few milliseconds, and then somebody else has the store's thread.
const PIECE: u32 = 25;

/// How many steps of an account in its contacts have not reached the server.
pub(crate) fn waiting_steps(db: Db<'_>, account: &str) -> Result<u32, StoreError> {
    db.count(
        "SELECT count(DISTINCT step) FROM item_changes WHERE kind = 'contact' AND account_id = ?1",
        [account],
    )
}

/// How many stars of an account are only on this computer. Those in an address book that is gone count no more: its contacts are not
/// seen, and are deleted a few at a time.
pub(crate) fn stars_here(db: Db<'_>, account: &str) -> Result<u32, StoreError> {
    db.count(
        "SELECT count(*) FROM contacts AS c WHERE is_star_here = 1 AND missed_since IS NULL AND account_id = ?1 \
           AND EXISTS (SELECT 1 FROM contact_places AS p WHERE p.id = c.place_id AND p.gone_since IS NULL)",
        [account],
    )
}

fn places_of(db: Db<'_>, account: AccountId) -> Result<Vec<i64>, StoreError> {
    db.all(
        "SELECT id FROM contact_places WHERE account_id = ?1",
        [account.to_string()],
        |row| row.get(0),
    )
}

/// An account is about to be removed, or is not after all: nobody of it is seen any more, or everybody again. In the caller's
/// transaction.
pub(crate) fn removal_changed(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    shown::look_again(db, &places_of(db, account)?)
}

/// Deletes at most [`PIECE`] contacts of an account that is about to be removed, after what waited for them
/// (`calendars::purge`). Whether there were any.
pub(crate) fn purge(db: Db<'_>, account: AccountId) -> Result<bool, StoreError> {
    let account = account.to_string();
    let is_going = db.exists(
        "SELECT 1 FROM accounts WHERE id = ?1 AND removal_pending = 1",
        [&account],
    )?;
    Ok(is_going && places::drop_contacts(db, "account_id", &account)? > 0)
}

/// Another server has the account's contacts from now on: what is here of the old one goes, with what waits for it. In the caller's
/// transaction; [`Store::drop_left_places`](crate::Store) deletes the contacts after it.
pub(crate) fn forget(db: Db<'_>, account: AccountId) -> Result<(), StoreError> {
    db.run(
        "DELETE FROM item_changes WHERE kind = 'contact' AND account_id = ?1",
        [account.to_string()],
    )?;
    places::gone(db, &places_of(db, account)?, Timestamp::from_unix_millis(0))
}
