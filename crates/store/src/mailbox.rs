//! An account that is another mailbox from now on: its incoming server or its login changed.
//!
//! What is here of the old mailbox is only a copy of what a server has, and mixed with the new one's it would be wrong everywhere: a cursor
//! of the old one skips mail of the new, and an id can mean another message. So all of it goes, in the transaction that changes the
//! servers, and the new mailbox is read from the start. **What only this computer has stays**: the drafts, the Outbox, the signatures, the
//! rules that run here and the settings. A draft with a copy at the old server becomes one of this computer, and is saved to the new one. A sealed mail
//! goes as it is; only what was noted of the old server with it is forgotten.
//!
//! What would be lost is counted first, and nothing is changed until somebody said to go on. Folders that were only collapsed are named with
//! the rest, and nobody is asked about them alone.

use my_mail_model::{AccountId, DraftId, Timestamp};

use crate::db::Db;
use crate::{StoreError, calendars, contacts, imports, losses, parcels, rules, writing};

/// The tables with nothing but copies from the server, and with what the user did to them that is not there yet, which is counted
/// first. What hangs on their rows goes with them. A test knows the tables that stay, and fails for one that is in neither list.
const COPIES: [&str; 20] = [
    // What the user didn't want was beside the old mailbox.
    "account_dav_declined",
    // What was learned about the outgoing server is asked again.
    "account_sending",
    "agenda_series",
    "agendas",
    "automatic_replies",
    "categories",
    "draft_copies",
    "folder_list_sync",
    "folders",
    "labels",
    "mailbox_missing",
    "mailbox_sync",
    "meeting_answers",
    "meetings_by_mail",
    "message_deletions",
    "sender_rules",
    "sending_pace",
    "snoozes",
    "thread_ids",
    "step_changes",
];

/// What of the old mailbox would be lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Losses {
    /// How many things the user did have not reached the server, as in [`NotOnServer::changes`](crate::NotOnServer::changes); a draft that
    /// was thrown away and is still to be deleted there is one of them.
    pub changes: u32,
    /// How many mails in the Outbox may have left already. They stay there, but the new server can't tell whether they did.
    pub maybe_sent: u32,
    /// How many messages would stay in the Snoozed folder of the old mailbox.
    pub snoozed: u32,
    /// How many files of drafts are only at the old server. The drafts stay, and can't be sent with these.
    pub files: u32,
    /// How many of its folders are among the favourites. The new mailbox can have folders of the same names, and they are others.
    pub favourites: u32,
    /// How many of its folders are collapsed in the folder pane. This alone is nothing to ask about.
    pub collapsed: u32,
    /// How many people have a star that is only on this computer, when the contacts are at another server.
    pub stars: u32,
}

impl Losses {
    /// Whether the user has to say yes before this is lost.
    #[must_use]
    pub fn has_to_be_asked(&self) -> bool {
        let Self {
            changes,
            maybe_sent,
            snoozed,
            files,
            favourites,
            collapsed: _,
            stars,
        } = *self;
        [changes, maybe_sent, snoozed, files, favourites, stars]
            .iter()
            .any(|count| *count > 0)
    }
}

/// What would be lost if `account` were another mailbox.
pub(crate) fn losses(db: Db<'_>, account: &str) -> Result<Losses, StoreError> {
    let not_there = losses::of(db, account)?;
    // Calendars and contacts have servers of their own, and stay.
    let elsewhere = calendars::waiting_steps(db, account)?
        .saturating_add(contacts::waiting_steps(db, account)?);
    let thrown_away = db.count(
        &format!(
            "SELECT count(*) FROM drafts AS d WHERE account_id = ?1 AND dropped = 1 \
             AND (server_id IS NOT NULL OR asked = 1 OR {})",
            crate::draft_copies::HAS_ANY
        ),
        [account],
    )?;
    Ok(Losses {
        changes: not_there
            .changes
            .saturating_sub(elsewhere)
            .saturating_add(thrown_away),
        // What is known not to have left is named; every other state, one nobody can read among them, may have.
        maybe_sent: db.count(
            "SELECT count(*) FROM outbox AS o JOIN drafts AS d ON d.id = o.draft_id \
             WHERE d.account_id = ?1 AND o.state <> 'sent' AND (o.unanswered = 1 OR NOT (o.state = 'queued' \
               OR o.state = 'taken_back' OR o.state GLOB 'queued:*' OR o.state GLOB 'held:*' OR o.state GLOB 'failed:*'))",
            [account],
        )?,
        snoozed: not_there.snoozed,
        // The draft can be another account's: a forwarded file of this one.
        files: db.count(
            "SELECT count(*) FROM draft_files AS f JOIN drafts AS d ON d.id = f.draft_id \
             WHERE f.dropped = 0 AND d.dropped = 0 AND f.stored IS NULL \
             AND CASE WHEN f.origin_account IS NOT NULL THEN f.origin_account = ?1 \
               ELSE d.account_id = ?1 AND f.server_id IS NOT NULL END",
            [account],
        )?,
        favourites: folders_in(db, "favourite_folders", account)?,
        collapsed: folders_in(db, "collapsed_folders", account)?,
        stars: 0,
    })
}

/// How many folders of `account` are in `table`.
fn folders_in(db: Db<'_>, table: &str, account: &str) -> Result<u32, StoreError> {
    db.count(
        &format!(
            "SELECT count(*) FROM {table} AS t JOIN folders AS f ON f.id = t.folder_id WHERE f.account_id = ?1"
        ),
        [account],
    )
}

/// `account` is another mailbox now: forgets the old one. Refused while something would be lost, unless `anyway`; `also` is
/// what would be lost of calendars and contacts beside it, so that all of it is asked about at once. In the caller's transaction.
pub(crate) fn leave(
    db: Db<'_>,
    account: AccountId,
    also: &Losses,
    anyway: bool,
) -> Result<(), StoreError> {
    let key = account.to_string();
    let mut losses = losses(db, &key)?;
    losses.changes = losses.changes.saturating_add(also.changes);
    losses.stars = also.stars;
    if !anyway && losses.has_to_be_asked() {
        return Err(StoreError::MailboxNotDone {
            id: account,
            losses,
        });
    }
    let drafts: Vec<i64> = db.all(
        "SELECT id FROM drafts WHERE account_id = ?1 AND (server_id IS NOT NULL OR asked = 1)",
        [&key],
        |row| row.get(0),
    )?;
    for draft in drafts {
        let draft = DraftId::from_raw(draft).ok_or_else(|| db.invalid("drafts", "id"))?;
        writing::part_with_new_key(db, draft)?;
    }
    parcels::of_another_mailbox(db, &key)?;
    rules::of_another_mailbox(db, &key, Timestamp::now())?;
    for table in COPIES {
        db.run(
            &format!("DELETE FROM {table} WHERE account_id = ?1"),
            [&key],
        )?;
    }
    imports::leave(db, &key, Timestamp::now())?;
    // The other names of the old mailbox. Its own address is what the user typed.
    db.run(
        "DELETE FROM account_addresses WHERE account_id = ?1 \
         AND address_key(address_key) <> (SELECT address_key(address) FROM accounts WHERE id = ?1)",
        [&key],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "mailbox_tests.rs"]
mod tests;
