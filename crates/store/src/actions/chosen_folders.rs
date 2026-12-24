//! Which messages lie in some chosen folders, and in which of them each one is (saving mail to files).
//!
//! In a mailbox that has labels a message can be in several folders, of which one shows it. Whoever chooses the inbox means all that is in
//! it, also what the lists show elsewhere. Each message is there once: in the folder that shows it when that one is chosen, otherwise in the
//! first chosen one of drafts, inbox, snoozed and sent. What is in the bin or in junk mail is nowhere else.

use my_mail_model::{AccountId, FolderId, Place, Places};

use super::labels::Shown;
use crate::db::Db;
use crate::{Store, StoreError};

/// The places that hide all others.
fn hidden() -> u8 {
    Places::from_iter([Place::Bin, Place::Spam]).bits()
}

/// Some folders of one account, as conditions on a row `m` of `messages`. The row's account is not looked at.
pub(crate) struct ChosenFolders {
    /// As a list for SQLite; only numbers.
    folders: String,
    /// The bit of each chosen folder that shows a place, the first place first.
    places: Vec<(u8, i64)>,
}

impl ChosenFolders {
    pub(crate) fn of(
        db: Db<'_>,
        account: AccountId,
        folders: &[FolderId],
    ) -> Result<Self, StoreError> {
        let shown = Shown::of(db, &account.to_string())?;
        let folders: Vec<i64> = folders.iter().map(|folder| folder.raw()).collect();
        let places = Place::ALL
            .iter()
            .filter(|place| !matches!(place, Place::Bin | Place::Spam))
            .filter_map(|place| {
                let places = Places::from_iter([*place]);
                let folder = shown.folder(places)?;
                folders.contains(&folder).then_some((places.bits(), folder))
            })
            .collect();
        let folders: Vec<String> = folders.iter().map(ToString::to_string).collect();
        Ok(Self {
            folders: format!("[{}]", folders.join(",")),
            places,
        })
    }

    fn shows(&self) -> String {
        format!(
            "m.folder_id IN (SELECT value FROM json_each('{}'))",
            self.folders
        )
    }

    /// Whether `m` lies in one of them. A draft that only this computer has is no message yet.
    pub(crate) fn holds(&self) -> String {
        let bits = self.places.iter().fold(0, |all, (bit, _)| all | bit);
        format!(
            "(m.server_id NOT LIKE 'my-mail:draft:%' AND ({} OR (m.places & {bits} <> 0 AND m.places & {} = 0)))",
            self.shows(),
            hidden(),
        )
    }

    /// The one of them that `m` is in, where [`Self::holds`].
    pub(crate) fn folder(&self) -> String {
        let mut cases = vec![format!("CASE WHEN {} THEN m.folder_id", self.shows())];
        for (bit, folder) in &self.places {
            cases.push(format!("WHEN m.places & {bit} <> 0 THEN {folder}"));
        }
        cases.push("END".to_owned());
        cases.join(" ")
    }
}

impl Store {
    /// How many messages of `account` lie in each of `folders`, when these are chosen together: each message counts once, so that the
    /// numbers add up to what is saved. A folder without any is not named.
    ///
    /// # Errors
    ///
    /// When the store cannot be read.
    pub async fn count_in_folders(
        &self,
        account: AccountId,
        folders: Vec<FolderId>,
    ) -> Result<Vec<(FolderId, u64)>, StoreError> {
        self.call(move |connection, path| count(Db::new(connection, path), account, &folders))
            .await
    }
}

pub(super) fn count(
    db: Db<'_>,
    account: AccountId,
    folders: &[FolderId],
) -> Result<Vec<(FolderId, u64)>, StoreError> {
    let chosen = ChosenFolders::of(db, account, folders)?;
    let sql = format!(
        "SELECT {} AS folder, count(*) FROM messages AS m WHERE m.account_id = ?1 AND {} GROUP BY folder ORDER BY folder",
        chosen.folder(),
        chosen.holds(),
    );
    let rows: Vec<(i64, i64)> = db.all(&sql, [account.to_string()], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?;
    rows.into_iter()
        .map(|(folder, count)| {
            let folder =
                FolderId::from_raw(folder).ok_or_else(|| db.invalid("messages", "folder_id"))?;
            Ok((folder, u64::try_from(count).unwrap_or_default()))
        })
        .collect()
}
