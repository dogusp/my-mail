//! The calendars and contacts among the files of a source ([`items`](crate::items)), told in the same look as the mail beside them.

use std::collections::HashSet;
use std::path::PathBuf;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use my_mail_ical::Address;
use my_mail_model::FolderName;

use crate::account::Ledger;
use crate::archive::{End, Tell};
use crate::error::{OpenError, ReadError};
use crate::found::{Found, GivenItem, ShelfFound};
use crate::items::find::find_again;
use crate::items::{ItemError, Now, Shelf, find};
use crate::record::FileRecord;

/// So many places are told at once.
const PORTION: usize = 1000;

/// Who brings events in, and when.
#[derive(Clone)]
pub struct ItemNow {
    /// All addresses of the account they go to.
    pub addresses: Vec<Address>,
    /// The time.
    pub at: Timestamp,
    /// Where the user is.
    pub zone: TimeZone,
}

impl std::fmt::Debug for ItemNow {
    /// Without the addresses.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ItemNow")
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

impl ItemNow {
    pub(crate) fn as_now(&self) -> Now<'_> {
        Now {
            addresses: &self.addresses,
            at: self.at,
            zone: &self.zone,
        }
    }
}

/// See the module.
pub(crate) struct Shelves {
    files: Vec<FileRecord>,
    open: Vec<Shelf>,
    /// The one that was read last. Only its file is open: there can be more of them than may be.
    last: Option<usize>,
}

impl Shelves {
    /// Those of an import that goes on: `files` are of its record.
    pub(crate) const fn known(files: Vec<FileRecord>) -> Self {
        Self {
            files,
            open: Vec::new(),
            last: None,
        }
    }

    pub(crate) fn files(&self) -> Vec<FileRecord> {
        self.files.clone()
    }

    /// Where the files are, by the number of the place and the way inside: they are no mail.
    pub(crate) fn paths(&self) -> HashSet<(u32, PathBuf)> {
        let files = self.files.iter();
        files
            .filter_map(|file| Some((file.root, file.inside.path()?)))
            .collect()
    }

    /// Finds them and tells what is in them. What else is in them is left out, and named.
    pub(crate) fn look(
        &mut self,
        places: &[PathBuf],
        ledger: &mut Ledger,
        tell: Tell<'_>,
    ) -> Result<(), End> {
        let finds = find(places)?;
        (self.files, self.open, self.last) = (finds.files, finds.shelves, None);
        for (number, shelf) in self.open.iter().enumerate() {
            let number = u32::try_from(number).unwrap_or(u32::MAX);
            let count = shelf.len() as u64;
            ledger.saw(count);
            tell(Found::Shelf(ShelfFound {
                number,
                name: FolderName::new(shelf.name()),
                kind: shelf.kind(),
            }))?;
            let mut at = 0..count;
            loop {
                let some: Vec<u64> = at.by_ref().take(PORTION).collect();
                if some.is_empty() {
                    break;
                }
                ledger.gave(some.len() as u64);
                tell(Found::Items {
                    shelf: number,
                    at: some,
                })?;
            }
            for (what, count) in shelf.left_out() {
                ledger.saw(count.unwrap_or(0));
                ledger.left_out(what, count, None, Some((shelf.name(), None)));
            }
        }
        Ok(())
    }

    /// Opens them again when that was not done yet.
    pub(crate) fn open_again(&mut self, places: &[PathBuf]) -> Result<(), OpenError> {
        if self.open.is_empty() && !self.files.is_empty() {
            (self.open, self.last) = (find_again(places, &self.files)?, None);
        }
        Ok(())
    }

    /// Reads one.
    pub(crate) fn read(
        &mut self,
        places: &[PathBuf],
        number: u32,
        at: u64,
        now: &ItemNow,
    ) -> Result<GivenItem, ReadError> {
        self.open_again(places)?;
        let number = usize::try_from(number).map_err(|_| OpenError::Changed)?;
        if self.last != Some(number) {
            let last = self.last.replace(number);
            if let Some(last) = last.and_then(|last| self.open.get_mut(last)) {
                last.put_away();
            }
        }
        let own = self.open.get_mut(number).ok_or(OpenError::Changed)?;
        let at = usize::try_from(at).map_err(|_| ReadError::Damaged)?;
        let item = own.read(at, &now.as_now());
        // What came out of a file that somebody wrote into is of no use, and neither is its failure.
        if !own.is_untouched().map_err(OpenError::from)? {
            return Err(OpenError::Changed.into());
        }
        Ok(GivenItem::new(item?, Vec::new()))
    }
}

impl From<ItemError> for ReadError {
    fn from(error: ItemError) -> Self {
        match error {
            ItemError::Damaged => Self::Damaged,
            ItemError::TooLarge => Self::TooLarge,
            ItemError::Read(error) => Self::Source(error.into()),
        }
    }
}
