//! Calendars and contacts that are saved as files, beside the mail of an export (`exports.rs`): a *shelf* is one file, and here is how far it
//! is and what is not in it.
//!
//! - **A shelf is ready when its whole file is on the disk**, and [`Whole`](ExportShelfState::Whole) when that file has its name. In between
//!   my-mail can end: the file is there, whole, and only its name is missing.
//! - One that was not ready is begun again from its start: nothing is kept of half a calendar.

use my_mail_model::CalendarId;
use rusqlite::params;

use crate::db::Db;
use crate::exports::ExportId;
use crate::imports::{FileText, signed, unsigned, words};
use crate::{Store, StoreError};

/// So many losses of a shelf are named. All of them are counted.
pub const MAX_SHELF_LOSSES: usize = 10_000;

words! {
    /// How far a shelf is.
    ExportShelfState {
        /// Its turn has not come, or it is being written.
        Waiting = "waiting",
        /// Its file is whole and on the disk, and has not its name yet.
        Ready = "ready",
        /// Its file is there.
        Whole = "whole",
        /// There is no file of it.
        Failed = "failed",
    }
}

/// A calendar that is saved as a file, or the contacts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportShelf {
    /// Its number in the export.
    pub id: i64,
    /// The calendar, which may be gone; `None` for the account's contacts.
    pub calendar: Option<CalendarId>,
    /// What it was called when it was chosen; empty for contacts.
    pub name: FileText,
    /// How far it is.
    pub state: ExportShelfState,
    /// Why there is no file, as a word of the core's.
    pub problem: Option<String>,
    /// The size of its file.
    pub bytes: u64,
    /// How many events or contacts are in it.
    pub items: u64,
    /// How many could not be read, and are not in it.
    pub unreadable: u64,
    /// How many losses there are, also those that are not named.
    pub losses: u64,
}

/// Something that is not in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShelfLoss {
    /// The event or the contact, by its title or name; `None` for one of the whole shelf.
    pub title: Option<FileText>,
    /// What, as a word of the core's.
    pub what: String,
    /// Its name.
    pub name: Option<FileText>,
    /// How many.
    pub count: Option<u64>,
}

/// A loss, with where it belongs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportShelfLoss {
    /// Its number in the export, to go on from.
    pub id: i64,
    /// The shelf.
    pub shelf: i64,
    /// What it is.
    pub loss: ShelfLoss,
}

/// What a whole file has in it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedShelf {
    /// Its size.
    pub bytes: u64,
    /// How many events or contacts.
    pub items: u64,
    /// How many more could not be read.
    pub unreadable: u64,
    /// How many losses there are.
    pub losses: u64,
    /// Those that are named; no more than [`MAX_SHELF_LOSSES`] are kept.
    pub named: Vec<ShelfLoss>,
}

/// Only an export that goes on can change; a run that is cut off late says nothing about one that has ended.
const GOES_ON: &str = "EXISTS (SELECT 1 FROM exports WHERE id = ?1 AND state IN ('queued', 'running', 'waiting', 'paused'))";

fn ready(db: Db<'_>, export: ExportId, shelf: i64, saved: &SavedShelf) -> Result<bool, StoreError> {
    let changed = db.run(
        &format!(
            "UPDATE export_shelves SET state = ?7, bytes = ?3, items = ?4, unreadable = ?5, losses = ?6 \
             WHERE export_id = ?1 AND id = ?2 AND state = 'waiting' AND {GOES_ON}"
        ),
        params![
            export.raw(),
            shelf,
            signed(saved.bytes),
            signed(saved.items),
            signed(saved.unreadable),
            signed(saved.losses),
            ExportShelfState::Ready.word(),
        ],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    let last: Option<i64> = db.first(
        "SELECT coalesce(max(id), 0) FROM export_losses WHERE export_id = ?1",
        [export.raw()],
        |row| row.get(0),
    )?;
    for (id, loss) in (last.unwrap_or(0) + 1..).zip(saved.named.iter().take(MAX_SHELF_LOSSES)) {
        db.run(
            "INSERT INTO export_losses (export_id, id, shelf, title, what, name, count) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                export.raw(),
                id,
                shelf,
                loss.title.as_ref().map(FileText::as_str),
                loss.what,
                loss.name.as_ref().map(FileText::as_str),
                loss.count.map(signed),
            ],
        )?;
    }
    Ok(true)
}

impl Store {
    /// These calendars, and contacts where there is none, are to be saved with a new export; before [`Store::begin_export`]. `false` when it
    /// is no new one any more.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn add_export_shelves(
        &self,
        export: ExportId,
        shelves: Vec<(Option<CalendarId>, FileText)>,
    ) -> Result<bool, StoreError> {
        self.step(move |db| {
            let is_new = db.exists(
                "SELECT 1 FROM exports WHERE id = ?1 AND state = 'new'",
                [export.raw()],
            )?;
            for (id, (calendar, name)) in (1_i64..).zip(shelves.iter().filter(|_| is_new)) {
                db.run(
                    "INSERT INTO export_shelves (export_id, id, calendar, name) VALUES (?1, ?2, ?3, ?4)",
                    params![export.raw(), id, calendar.map(CalendarId::raw), name.as_str()],
                )?;
            }
            Ok(is_new)
        })
        .await
    }

    /// The calendars and contacts of an export, in the order they are saved.
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn export_shelves(&self, export: ExportId) -> Result<Vec<ExportShelf>, StoreError> {
        self.call(move |connection, path| {
            let db = Db::new(connection, path);
            let rows = db.all(
                "SELECT id, calendar, name, state, problem, bytes, items, unreadable, losses FROM export_shelves \
                 WHERE export_id = ?1 ORDER BY id",
                [export.raw()],
                |row| {
                    let state: String = row.get(3)?;
                    let calendar: Option<i64> = row.get(1)?;
                    let own = ExportShelf {
                        id: row.get(0)?,
                        calendar: calendar.and_then(CalendarId::from_raw),
                        name: FileText::new(row.get(2)?),
                        state: ExportShelfState::Waiting,
                        problem: row.get(4)?,
                        bytes: unsigned(row.get(5)?),
                        items: unsigned(row.get(6)?),
                        unreadable: unsigned(row.get(7)?),
                        losses: unsigned(row.get(8)?),
                    };
                    Ok((own, ExportShelfState::from_word(&state)))
                },
            )?;
            rows.into_iter()
                .map(|(own, state)| {
                    let state = state.ok_or_else(|| db.invalid("export_shelves", "state"))?;
                    Ok(ExportShelf { state, ..own })
                })
                .collect()
        })
        .await
    }

    /// The file of a shelf is whole and on the disk, under a name of my-mail's own. `false`, and nothing changed, when it did not wait for that
    /// or the export has ended.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn export_shelf_ready(
        &self,
        export: ExportId,
        number: i64,
        saved: SavedShelf,
    ) -> Result<bool, StoreError> {
        self.durable_step(move |db| ready(db, export, number, &saved))
            .await
    }

    /// The file of a shelf that is ready has its name.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn export_shelf_whole(
        &self,
        export: ExportId,
        number: i64,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                "UPDATE export_shelves SET state = 'whole' WHERE export_id = ?1 AND id = ?2 AND state = 'ready'",
                params![export.raw(), number],
            )?;
            Ok(())
        })
        .await
    }

    /// The file of a shelf that is ready was taken away by somebody: it is written again.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`].
    pub async fn redo_export_shelf(&self, export: ExportId, number: i64) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            let again = db.run(
                "UPDATE export_shelves SET state = 'waiting', bytes = 0, items = 0, unreadable = 0, losses = 0 \
                 WHERE export_id = ?1 AND id = ?2 AND state = 'ready'",
                params![export.raw(), number],
            )?;
            if again > 0 {
                db.run(
                    "DELETE FROM export_losses WHERE export_id = ?1 AND shelf = ?2",
                    params![export.raw(), number],
                )?;
            }
            Ok(())
        })
        .await
    }

    /// There will be no file of a shelf, for this word of the core's.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]; a `problem` that is empty or longer than 40 letters is refused by the database.
    pub async fn export_shelf_failed(
        &self,
        export: ExportId,
        number: i64,
        problem: String,
    ) -> Result<(), StoreError> {
        self.durable_step(move |db| {
            db.run(
                &format!(
                    "UPDATE export_shelves SET state = 'failed', problem = ?3 \
                     WHERE export_id = ?1 AND id = ?2 AND state = 'waiting' AND {GOES_ON}"
                ),
                params![export.raw(), number, problem],
            )?;
            Ok(())
        })
        .await
    }

    /// What is not in the files of an export's calendars and contacts, after the loss with the number `after` (0 at first).
    ///
    /// # Errors
    ///
    /// The read errors of [`Store::accounts`].
    pub async fn export_shelf_losses(
        &self,
        export: ExportId,
        after: i64,
        limit: u32,
    ) -> Result<Vec<ExportShelfLoss>, StoreError> {
        self.call(move |connection, path| {
            Db::new(connection, path).all(
                "SELECT id, shelf, title, what, name, count FROM export_losses WHERE export_id = ?1 AND id > ?2 ORDER BY id LIMIT ?3",
                params![export.raw(), after, limit],
                |row| {
                    Ok(ExportShelfLoss {
                        id: row.get(0)?,
                        shelf: row.get(1)?,
                        loss: ShelfLoss {
                            title: row.get::<_, Option<String>>(2)?.map(FileText::new),
                            what: row.get(3)?,
                            name: row.get::<_, Option<String>>(4)?.map(FileText::new),
                            count: row.get::<_, Option<i64>>(5)?.map(unsigned),
                        },
                    })
                },
            )
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use my_mail_model::{AccountId, Timestamp};

    use super::*;
    use crate::testing::add_account;
    use crate::{ExportChoice, ExportKind, ExportPlace, ExportState};

    const NOW: Timestamp = Timestamp::from_unix_millis(1_000);

    async fn bench() -> (tempfile::TempDir, Store, AccountId) {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path().join("data")).await.unwrap();
        let account = store.call(|connection, _| Ok(add_account(connection, 1)));
        let account = account.await.unwrap().id;
        (root, store, account)
    }

    fn text(text: &str) -> FileText {
        FileText::new(text.to_owned())
    }

    async fn new(store: &Store, account: AccountId) -> ExportId {
        let place = ExportPlace::new(Path::new("/tmp/x")).unwrap();
        let choice = ExportChoice {
            folders: Vec::new(),
            from: None,
            until: None,
        };
        let id = store.new_export(account, ExportKind::Mbox, place, choice, NOW);
        let id = id.await.unwrap();
        let shelves = vec![(CalendarId::from_raw(7), text("Work")), (None, text(""))];
        assert!(store.add_export_shelves(id, shelves).await.unwrap());
        assert!(store.begin_export(id).await.unwrap());
        id
    }

    fn saved(losses: usize) -> SavedShelf {
        let loss = |at: usize| ShelfLoss {
            title: Some(text("Race")),
            what: "file".to_owned(),
            name: Some(text(&format!("{at}.pdf"))),
            count: None,
        };
        SavedShelf {
            bytes: 90,
            items: 4,
            unreadable: 1,
            losses: losses as u64,
            named: (0..losses).map(loss).collect(),
        }
    }

    async fn states(store: &Store, id: ExportId) -> Vec<ExportShelfState> {
        let shelves = store.export_shelves(id).await.unwrap();
        shelves.into_iter().map(|own| own.state).collect()
    }

    #[tokio::test]
    async fn an_export_is_done_when_every_shelf_has_its_file_or_none() {
        use ExportShelfState::{Failed, Ready, Waiting, Whole};
        let (_root, store, account) = bench().await;
        let id = new(&store, account).await;
        let shelves = store.export_shelves(id).await.unwrap();
        assert_eq!(shelves[0].calendar, CalendarId::from_raw(7));
        assert_eq!((shelves[1].calendar, shelves[1].name.as_str()), (None, ""));
        // Nothing comes to one that has begun.
        let late = vec![(None, text(""))];
        assert!(!store.add_export_shelves(id, late).await.unwrap());
        let done = async || {
            let set = store.set_export_state(id, ExportState::Done, None, NOW);
            set.await.unwrap()
        };
        assert!(!done().await);
        assert!(store.export_shelf_ready(id, 1, saved(2)).await.unwrap());
        assert!(!store.export_shelf_ready(id, 1, saved(2)).await.unwrap());
        store
            .export_shelf_failed(id, 1, "gone".to_owned())
            .await
            .unwrap();
        store
            .export_shelf_failed(id, 2, "gone".to_owned())
            .await
            .unwrap();
        assert_eq!(states(&store, id).await, [Ready, Failed]);
        assert!(!done().await);
        let losses = store.export_shelf_losses(id, 1, 9).await.unwrap();
        assert_eq!((losses.len(), losses[0].id, losses[0].shelf), (1, 2, 1));
        assert_eq!(losses[0].loss, saved(2).named[1]);

        // Its file is gone.
        store.redo_export_shelf(id, 1).await.unwrap();
        assert_eq!(states(&store, id).await, [Waiting, Failed]);
        assert_eq!(store.export_shelf_losses(id, 0, 9).await.unwrap(), []);
        store.export_shelf_whole(id, 1).await.unwrap();
        assert_eq!(states(&store, id).await, [Waiting, Failed]);
        store.export_shelf_ready(id, 1, saved(1)).await.unwrap();
        store.export_shelf_whole(id, 1).await.unwrap();
        store.redo_export_shelf(id, 1).await.unwrap();
        assert_eq!(states(&store, id).await, [Whole, Failed]);
        let own = store.export_shelves(id).await.unwrap().remove(0);
        assert_eq!(
            (own.bytes, own.items, own.unreadable, own.losses),
            (90, 4, 1, 1)
        );
        assert!(done().await);
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn one_that_has_ended_changes_no_more() {
        let (_root, store, account) = bench().await;
        let id = new(&store, account).await;
        let stopped = store.set_export_state(id, ExportState::Stopped, None, NOW);
        assert!(stopped.await.unwrap());
        assert!(!store.export_shelf_ready(id, 1, saved(0)).await.unwrap());
        store
            .export_shelf_failed(id, 1, "gone".to_owned())
            .await
            .unwrap();
        assert_eq!(states(&store, id).await, [ExportShelfState::Waiting; 2]);
        store.close().await.unwrap();
    }

    #[tokio::test]
    async fn more_losses_than_anybody_reads_are_counted() {
        let (_root, store, account) = bench().await;
        let id = new(&store, account).await;
        let many = saved(MAX_SHELF_LOSSES + 5);
        assert!(store.export_shelf_ready(id, 1, many).await.unwrap());
        let last = i64::try_from(MAX_SHELF_LOSSES).unwrap() - 1;
        let losses = store.export_shelf_losses(id, last, 9).await.unwrap();
        assert_eq!(losses.len(), 1);
        let own = store.export_shelves(id).await.unwrap().remove(0);
        assert_eq!(own.losses, MAX_SHELF_LOSSES as u64 + 5);
        store.close().await.unwrap();
    }
}
