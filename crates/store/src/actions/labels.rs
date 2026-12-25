//! The places of a message in a mailbox that has labels (Gmail), where one message can be in several at once.
//!
//! The set is what the server says and what is kept (`messages.places`, `message_shadows.places`); the folder that shows the message
//! follows from it. A message anywhere else has no set, only its folder.
//!
//! What the user wants stays a folder ("into the archive"), and what that does to the set is [`Places::moved_into`]: an archived mail that
//! was sent is shown in Sent afterwards, and to find out later that it was archived the set is needed.

use my_mail_model::{FolderRole, Place, Places, Timestamp};

use rusqlite::params;

use super::{organise, snooze};
use crate::StoreError;
use crate::actions::Touched;
use crate::db::Db;
use crate::folders::role_from_column;

/// The number of folders that show a place, with the archive.
const FOLDERS: usize = Place::ALL.len() + 1;

/// The folders of one account that show each place, in the order of [`Place::ALL`], and the archive as the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shown([Option<i64>; FOLDERS]);

fn index(place: Option<Place>) -> usize {
    place
        .and_then(|place| Place::ALL.iter().position(|one| *one == place))
        .unwrap_or(FOLDERS - 1)
}

impl Shown {
    pub(crate) fn of(db: Db<'_>, account: &str) -> Result<Self, StoreError> {
        let mut all = [None; FOLDERS];
        let rows = db.all(
            "SELECT id, role FROM folders WHERE account_id = ?1 AND role <> 'regular'",
            [account],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )?;
        for (id, role) in rows {
            let place = match role_from_column(&role) {
                Some(FolderRole::Inbox) => Some(Place::Inbox),
                Some(FolderRole::Drafts) => Some(Place::Drafts),
                Some(FolderRole::SentItems) => Some(Place::Sent),
                Some(FolderRole::DeletedItems) => Some(Place::Bin),
                Some(FolderRole::JunkEmail) => Some(Place::Spam),
                Some(FolderRole::Archive) => None,
                Some(FolderRole::Regular) | None => continue,
            };
            all[index(place)] = Some(id);
        }
        all[index(Some(Place::Snoozed))] = organise::snoozed_place(db, account)?;
        Ok(Self(all))
    }

    /// The folder that shows a message in `places`, when it is known here.
    pub(crate) fn folder(&self, places: Places) -> Option<i64> {
        self.0[index(places.shown_in())]
    }

    /// What `folder` shows; `None` when it is none of these.
    pub(crate) fn by(&self, folder: i64) -> Option<Showing> {
        let at = self.0.iter().position(|one| *one == Some(folder))?;
        Some(Showing(Place::ALL.get(at).copied()))
    }

    /// The SQL for the folder that shows the places `bits`, an expression; `folder` where that one is not known here.
    pub(crate) fn sql(&self, bits: &str, folder: i64) -> String {
        let mut cases = vec!["CASE".to_owned()];
        for (place, id) in Place::ALL.iter().zip(self.0) {
            let bit = Places::from_iter([*place]).bits();
            cases.push(format!(
                "WHEN {bits} & {bit} <> 0 THEN {}",
                id.unwrap_or(folder)
            ));
        }
        let archive = self.0[FOLDERS - 1].unwrap_or(folder);
        cases.push(format!("ELSE {archive} END"));
        cases.join(" ")
    }
}

/// `folder` is about to be deleted here: its label is gone from a mailbox that has labels, or was never made. **The label went, and its messages did
/// not**, so they are not deleted with it. Only the label of snoozed messages has any: every other folder a mailbox with labels shows is its own, and
/// what becomes of one that is not concerns nobody who sleeps.
///
/// Those that sleep are woken by a step like any other, which puts them into the Inbox at the server too: there they had left it, and without the
/// label nothing would bring them back.
pub(crate) fn keep_messages(
    db: Db<'_>,
    folder: i64,
    now: Timestamp,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let account: Option<String> = db.first(
        "SELECT account_id FROM folders WHERE id = ?1",
        [folder],
        |row| row.get(0),
    )?;
    let Some(account) = account else {
        return Ok(());
    };
    if organise::snoozed_place(db, &account)? != Some(folder) {
        return Ok(());
    }
    let gone = Places::from_iter([Place::Snoozed]);
    let asleep = db.all(
        "SELECT id FROM messages WHERE folder_id = ?1 AND places IS NOT NULL ORDER BY id",
        [folder],
        |row| row.get::<_, i64>(0),
    )?;
    snooze::wake_all(db, &account, &asleep, now, touched)?;
    // Those in the bin have the label too, and are shown there; so is, where its other places say, what could not be woken.
    let with_it = db.all(
        "SELECT id, places FROM messages WHERE account_id = ?1 AND places & ?2 <> 0",
        params![account, gone.bits()],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<u8>>(1)?)),
    )?;
    for (id, bits) in with_it {
        let Some(labels) = Labels::read(db, "messages", &account, bits)? else {
            continue;
        };
        let left = Labels {
            places: labels.places.without(gone),
            ..labels
        };
        let Some(into) = left.folder().filter(|into| *into != folder) else {
            continue;
        };
        db.run(
            "UPDATE messages SET folder_id = ?2, places = ?3 WHERE id = ?1",
            params![id, into, left.places.bits()],
        )?;
        snooze::write(db, id, None, None)?;
        touched.message(db, id)?;
    }
    db.run(
        "UPDATE message_shadows SET places = places & ~?2 WHERE places IS NOT NULL \
         AND message_id IN (SELECT id FROM messages WHERE account_id = ?1)",
        params![account, gone.bits()],
    )?;
    Ok(())
}

/// What a folder shows: what is in this place, or in none (the archive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Showing(pub(crate) Option<Place>);

/// The places of a message, and the folders that show them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Labels {
    pub(crate) places: Places,
    shown: Shown,
}

impl Labels {
    /// `places` of a message of `account`; `None` when it has none, being in a mailbox with folders.
    pub(crate) fn of(
        db: Db<'_>,
        account: &str,
        places: Option<Places>,
    ) -> Result<Option<Self>, StoreError> {
        let Some(places) = places else {
            return Ok(None);
        };
        Ok(Some(Self {
            places,
            shown: Shown::of(db, account)?,
        }))
    }

    /// As [`Self::of`], from the column `places` of `table`.
    pub(crate) fn read(
        db: Db<'_>,
        table: &'static str,
        account: &str,
        bits: Option<u8>,
    ) -> Result<Option<Self>, StoreError> {
        let places = bits
            .map(|bits| Places::from_bits(bits).ok_or_else(|| db.invalid(table, "places")))
            .transpose()?;
        Self::of(db, account, places)
    }

    /// The folder that shows them.
    pub(crate) fn folder(&self) -> Option<i64> {
        self.shown.folder(self.places)
    }

    /// These after a move into `folder`; `None` when that is no place of the mailbox.
    pub(crate) fn moved_into(&self, folder: i64) -> Option<Self> {
        let Showing(place) = self.shown.by(folder)?;
        Some(Self {
            places: self.places.moved_into(place),
            ..*self
        })
    }

    /// As [`Self::moved_into`], but back into exactly `places` where they are said.
    pub(crate) fn placed(&self, folder: i64, places: Option<u8>) -> Option<Self> {
        let Some(places) = places.and_then(Places::from_bits) else {
            return self.moved_into(folder);
        };
        let (on, off) = Places::of_return(places);
        Some(Self {
            places: self.places.without(off).with(on),
            ..*self
        })
    }

    /// Whether a move can bring the message into `folder`: what was not sent does not get into Sent, and what is no draft not into Drafts.
    pub(crate) fn can_be_in(&self, folder: i64) -> bool {
        match self.shown.by(folder) {
            Some(Showing(Some(place @ (Place::Sent | Place::Drafts)))) => {
                self.places.contains(place)
            }
            _ => true,
        }
    }
}
