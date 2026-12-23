//! Orders to send that count no more, for the case that the database cannot be told.
//!
//! A message in the outbox is sent at the next start, whatever ends my-mail. When the user agreed to
//! something else meanwhile ("send it without the files") and the database refuses to write that down, its row
//! still says "send it". So this is said in a second place, which needs no room on the disk: `withheld/` beside
//! the database (ARCHITECTURE §6) has **one file, and its name is the list**. It is made before the first order,
//! while there is room, and renamed when an order counts no more: `none`, or `12.attachment,15.refused`, each a
//! draft and the reason, in the core's words. A draft may be there more than once: also with what of it is not to go.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use my_mail_model::DraftId;

use crate::contents::{is_directory, private_directory};
use crate::files::{DataDirectory, FILE_MODE};
use crate::{Store, StoreError};

/// The directory's name, next to the database.
const DIRECTORY_NAME: &str = "withheld";

/// The name of the file while every order counts.
const NONE: &str = "none";

/// A name may have 255 bytes, and an entry has at most 20 for the number, 20 for the word and two more. More
/// than these take another file.
const IN_A_NAME: usize = 6;
const LONGEST_WORD: usize = 20;

/// Which orders count no more.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Withheld {
    /// The drafts, each with a word of the core's.
    pub orders: Vec<(DraftId, String)>,
    /// Whether the file is there, so that a change needs no room.
    pub is_prepared: bool,
}

fn is_word(word: &str) -> bool {
    (1..=LONGEST_WORD).contains(&word.len())
        && word
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// The orders a file with this name stands for; `None` for a file that is not ours.
fn read(name: &str) -> Option<Vec<(DraftId, String)>> {
    if name == NONE {
        return Some(Vec::new());
    }
    name.split(',')
        .map(|entry| {
            let (id, word) = entry.split_once('.').filter(|(_, word)| is_word(word))?;
            Some((DraftId::from_raw(id.parse().ok()?)?, word.to_owned()))
        })
        .collect()
}

/// The names that stand for `orders`.
fn names(orders: &[(DraftId, String)]) -> Vec<String> {
    if orders.is_empty() {
        return vec![NONE.to_owned()];
    }
    let entry = |(id, word): &(DraftId, String)| format!("{}.{word}", id.raw());
    orders
        .chunks(IN_A_NAME)
        .map(|some| some.iter().map(entry).collect::<Vec<_>>().join(","))
        .collect()
}

/// The directory, with errors by the names the user knows.
struct Place {
    data: DataDirectory,
    directory: PathBuf,
}

impl Place {
    fn new(data: &DataDirectory) -> Self {
        Self {
            directory: data.join(DIRECTORY_NAME),
            data: data.clone(),
        }
    }

    fn failed(&self, path: &Path, error: io::Error) -> StoreError {
        self.data.name(StoreError::from_io(path, error))
    }

    /// The names of our files that are there.
    fn there(&self) -> Result<Vec<String>, StoreError> {
        if !is_directory(&self.directory).map_err(|error| self.data.name(error))? {
            return Ok(Vec::new());
        }
        let failed = |error| self.failed(&self.directory, error);
        let mut there = Vec::new();
        for entry in fs::read_dir(&self.directory).map_err(failed)? {
            if let Ok(name) = entry.map_err(failed)?.file_name().into_string()
                && read(&name).is_some()
            {
                there.push(name);
            }
        }
        there.sort_unstable();
        Ok(there)
    }

    fn write(&self, orders: &[(DraftId, String)]) -> Result<(), StoreError> {
        private_directory(&self.directory).map_err(|error| self.data.name(error))?;
        let (there, wanted) = (self.there()?, names(orders));
        let old: Vec<_> = there.iter().filter(|name| !wanted.contains(name)).collect();
        let new: Vec<_> = wanted.iter().filter(|name| !there.contains(name)).collect();
        if old.is_empty() && new.is_empty() {
            return Ok(());
        }
        if let ([old], [new]) = (old.as_slice(), new.as_slice()) {
            let new = self.directory.join(new);
            fs::rename(self.directory.join(old), &new).map_err(|error| self.failed(&new, error))?;
        } else {
            // Whatever ends this half way, no order counts again by it.
            for name in new {
                let path = self.directory.join(name);
                OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(FILE_MODE)
                    .open(&path)
                    .map_err(|error| self.failed(&path, error))?;
            }
            self.flush()?;
            for name in old {
                let path = self.directory.join(name);
                fs::remove_file(&path).map_err(|error| self.failed(&path, error))?;
            }
        }
        self.flush()
    }

    fn flush(&self) -> Result<(), StoreError> {
        File::open(&self.directory)
            .and_then(|directory| directory.sync_all())
            .map_err(|error| self.failed(&self.directory, error))
    }
}

impl Store {
    /// The orders to send that count no more, though the outbox says that they do.
    ///
    /// # Errors
    ///
    /// [`StoreError::Io`] and its like when that cannot be found out: then nothing may be sent.
    pub async fn withheld(&self) -> Result<Withheld, StoreError> {
        let place = Place::new(self.data());
        self.call(move |_, _| {
            let there = place.there()?;
            let mut orders: Vec<_> = there
                .iter()
                .filter_map(|name| read(name))
                .flatten()
                .collect();
            orders.sort_unstable();
            orders.dedup();
            Ok(Withheld {
                orders,
                is_prepared: !there.is_empty(),
            })
        })
        .await
    }

    /// Notes that exactly these orders count no more, each with a word (small letters, digits and `_`, at most 20). It is on the disk when this returns. Once it was called, with none, it needs no room for a
    /// few orders.
    ///
    /// # Errors
    ///
    /// [`StoreError::DiskFull`], [`StoreError::ReadOnly`] or [`StoreError::Io`]; what was noted before
    /// stays.
    pub async fn withhold(&self, orders: Vec<(DraftId, String)>) -> Result<(), StoreError> {
        debug_assert!(orders.iter().all(|(_, word)| is_word(word)));
        let place = Place::new(self.data());
        self.call(move |_, _| place.write(&orders)).await
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    fn order(id: i64, word: &str) -> (DraftId, String) {
        (DraftId::from_raw(id).unwrap(), word.to_owned())
    }

    async fn store() -> (tempfile::TempDir, Store, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).await.unwrap();
        let place = dir.path().join("data").join(DIRECTORY_NAME);
        (dir, store, place)
    }

    fn listed(place: &Path) -> Vec<String> {
        let entries = fs::read_dir(place).unwrap();
        let mut names: Vec<_> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[tokio::test]
    async fn what_is_withheld_is_known_after_a_restart() {
        let (dir, store, place) = store().await;
        assert_eq!(store.withheld().await.unwrap(), Withheld::default());
        store.withhold(Vec::new()).await.unwrap();
        assert_eq!(listed(&place), ["none"]);
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&place), mode(&place.join("none"))), (0o700, 0o600));
        let all = vec![
            order(3, "attachment"),
            order(3, "f7"),
            order(12, "sent_elsewhere"),
        ];
        store.withhold(all[..1].to_vec()).await.unwrap();
        store.withhold(all.clone()).await.unwrap();
        store.withhold(all.clone()).await.unwrap();
        assert_eq!(listed(&place), ["3.attachment,3.f7,12.sent_elsewhere"]);
        drop(store);
        let store = Store::open(dir.path().join("data")).await.unwrap();
        let withheld = Withheld {
            orders: all,
            is_prepared: true,
        };
        assert_eq!(store.withheld().await.unwrap(), withheld);
        store.withhold(Vec::new()).await.unwrap();
        assert_eq!(store.withheld().await.unwrap().orders, []);
        assert_eq!(listed(&place), ["none"]);
    }

    /// More than a name can hold, with the longest numbers and words there are.
    #[tokio::test]
    async fn many_take_more_than_one_file() {
        let (_dir, store, place) = store().await;
        let many: Vec<_> = (0..20)
            .map(|n| order(i64::MAX - 20 + n, &"w".repeat(LONGEST_WORD)))
            .collect();
        store.withhold(Vec::new()).await.unwrap();
        store.withhold(many.clone()).await.unwrap();
        assert_eq!(listed(&place).len(), 4);
        assert_eq!(store.withheld().await.unwrap().orders, many);
        store.withhold(many[..7].to_vec()).await.unwrap();
        assert_eq!(store.withheld().await.unwrap().orders, many[..7]);
        store.withhold(Vec::new()).await.unwrap();
        assert_eq!(listed(&place), ["none"]);
    }

    #[tokio::test]
    async fn a_file_of_somebody_else_stays_and_says_nothing() {
        let (_dir, store, place) = store().await;
        store.withhold(vec![order(3, "refused")]).await.unwrap();
        let strange = [
            "",
            ".",
            "notes.txt",
            "0.refused",
            "-1.refused",
            "4.",
            "4.Bad",
            "4",
        ];
        for name in &strange[2..] {
            fs::write(place.join(name), "").unwrap();
        }
        assert!(strange.iter().all(|name| read(name).is_none()));
        let withheld = store.withheld().await.unwrap();
        assert_eq!(withheld.orders, [order(3, "refused")]);
        store.withhold(Vec::new()).await.unwrap();
        assert_eq!(listed(&place).len(), strange.len() - 1);
    }

    /// A link is not followed: nobody knows then what counts, which is an error and not "all of them".
    #[tokio::test]
    async fn a_directory_that_is_a_link_is_refused() {
        let (dir, store, place) = store().await;
        let other = dir.path().join("other");
        fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, &place).unwrap();
        store.withheld().await.unwrap_err();
        store.withhold(Vec::new()).await.unwrap_err();
        assert_eq!(listed(&other), [] as [String; 0]);
    }
}
