//! Looking through files, in a task of its own: what it finds goes into the store in portions, and what it means for the user
//! is reported to the hub.

use std::collections::HashMap;
use std::fs::File;
use std::future::Future;
use std::path::PathBuf;

use my_mail_import::items::ItemKind;
use my_mail_import::{
    Account, Found, Given, GivenItem, ItemNow, Key, Kind, Losses, OpenError, Options, Overview,
    ReadError, Record, Source, Step, What,
};
use my_mail_model::Timestamp;
use my_mail_store::{ImportId, ImportKind, ImportShelf, ItemToAdd, LossToAdd, Store, StoreError};
use secrecy::ExposeSecret;
use tokio::sync::mpsc;

use super::losses;
use super::view::{ImportReason, ImportRefusal};
use crate::accounts::TypedPassword;

/// So many bytes may come out of a small Outlook file. A larger one may give twenty times its size: that is more than any
/// compression in it can do, and a file made to fill a disk is stopped.
pub(super) const LEAST_TOTAL: u64 = 10 * 1024 * 1024 * 1024;
const TIMES: u64 = 20;

/// What opens the files. A trait, as the tests cannot start the program that reads Outlook files.
pub(crate) trait Files: Clone + Send + Sync + 'static {
    /// Files that are open.
    type Open: Opened;

    /// Opens what the user chose.
    fn open(
        &self,
        paths: Vec<PathBuf>,
        options: Options,
    ) -> impl Future<Output = Result<Self::Open, OpenError>> + Send;

    /// Opens the files of an import again.
    fn resume(
        &self,
        record: Record,
        options: Options,
    ) -> impl Future<Output = Result<Self::Open, OpenError>> + Send;
}

/// Files that are open.
pub(crate) trait Opened: Send + 'static {
    /// What they are.
    fn kind(&self) -> Kind;

    /// Whether they want a password first.
    fn has_password(&self) -> bool;

    /// Tries a password.
    fn unlock(
        &mut self,
        password: &TypedPassword,
    ) -> impl Future<Output = Result<bool, OpenError>> + Send;

    /// Writes a message to a new file, as it is to be sent.
    fn read(
        &mut self,
        key: Key,
        out: &File,
    ) -> impl Future<Output = Result<Given, ReadError>> + Send;

    /// Reads an event or a contact.
    fn read_item(
        &mut self,
        number: u32,
        at: u64,
        now: &ItemNow,
    ) -> impl Future<Output = Result<GivenItem, ReadError>> + Send;

    /// Goes through everything once and hands over what it finds.
    fn look(
        &mut self,
        found: mpsc::Sender<Found>,
    ) -> impl Future<Output = Result<(Record, Losses), OpenError>> + Send;
}

/// The files on the disk.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OnDisk;

impl Files for OnDisk {
    type Open = Source;

    async fn open(&self, paths: Vec<PathBuf>, options: Options) -> Result<Source, OpenError> {
        Source::open(paths, options).await
    }

    async fn resume(&self, record: Record, options: Options) -> Result<Source, OpenError> {
        Source::resume(record, options).await
    }
}

impl Opened for Source {
    fn kind(&self) -> Kind {
        Self::kind(self)
    }

    fn has_password(&self) -> bool {
        Self::has_password(self)
    }

    async fn unlock(&mut self, password: &TypedPassword) -> Result<bool, OpenError> {
        let secret = password.clone().into_secret();
        Self::unlock(self, secret.expose_secret()).await
    }

    async fn read(&mut self, key: Key, out: &File) -> Result<Given, ReadError> {
        Self::read(self, key, out).await
    }

    async fn read_item(
        &mut self,
        number: u32,
        at: u64,
        now: &ItemNow,
    ) -> Result<GivenItem, ReadError> {
        Self::read_item(self, number, at, now).await
    }

    async fn look(&mut self, found: mpsc::Sender<Found>) -> Result<(Record, Losses), OpenError> {
        let mut look = Self::look(self);
        loop {
            match look.next().await? {
                // Nobody listens any more: the task is about to end.
                Step::Found(next) => found.send(next).await.map_err(|_| OpenError::Over)?,
                Step::End(ended) => return Ok(ended.take()),
            }
        }
    }
}

/// Why a look ended without a result.
#[derive(Debug)]
pub(super) enum Failure {
    Files(OpenError),
    Store(StoreError),
    /// The user gave it up.
    GivenUp,
}

impl From<OpenError> for Failure {
    fn from(error: OpenError) -> Self {
        Self::Files(error)
    }
}

impl From<StoreError> for Failure {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl Failure {
    /// What the user is told, and the technical words for it; `None` when there is nobody to tell.
    pub(super) fn told(&self) -> Option<(ImportRefusal, Option<String>)> {
        Some(match self {
            Self::GivenUp => return None,
            Self::Store(error @ StoreError::DiskFull { .. }) => {
                (ImportRefusal::NoRoom, Some(error.to_string()))
            }
            Self::Store(error) => (ImportRefusal::Data, Some(error.to_string())),
            Self::Files(error) => (refusal(error), details(error)),
        })
    }
}

fn refusal(error: &OpenError) -> ImportRefusal {
    match error {
        OpenError::Unknown => ImportRefusal::Unknown,
        OpenError::Packed => ImportRefusal::Packed,
        OpenError::WorkingCopy => ImportRefusal::WorkingCopy,
        OpenError::Protected => ImportRefusal::Protected,
        OpenError::OnlyAlone => ImportRefusal::OnlyAlone,
        OpenError::InUse => ImportRefusal::InUse,
        OpenError::Missing => ImportRefusal::Missing,
        OpenError::Changed => ImportRefusal::Changed,
        OpenError::Damaged => ImportRefusal::Damaged,
        OpenError::NotHere(_) => ImportRefusal::NotHere,
        _ => ImportRefusal::Unreadable,
    }
}

/// What the system said, where it did. It names no file.
fn details(error: &OpenError) -> Option<String> {
    match error {
        OpenError::Read(source) => Some(source.kind().to_string()),
        OpenError::NotHere(source) => Some(source.to_string()),
        _ => None,
    }
}

/// Why an import that has begun waits when its files cannot be opened again.
pub(super) fn reason(error: &OpenError) -> ImportReason {
    match error {
        OpenError::Missing => ImportReason::FileMissing,
        OpenError::Changed | OpenError::Unknown => ImportReason::FileChanged,
        OpenError::InUse => ImportReason::FileInUse,
        OpenError::PasswordNeeded => ImportReason::Password,
        OpenError::NotHere(_) => ImportReason::NoReader,
        _ => ImportReason::FileUnreadable,
    }
}

/// What a look tells on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum News {
    /// A password is wanted; the last one was wrong.
    Password { was_wrong: bool },
    /// So much of so much.
    Progress { done: u64, of: u64 },
}

/// What a look found.
#[derive(Debug)]
pub(super) struct Seen {
    pub(super) kind: Kind,
    pub(super) overview: Overview,
    pub(super) record: Record,
    pub(super) losses: Losses,
    /// What of it is told at the end.
    pub(super) rows: Vec<LossToAdd>,
    /// The largest message of each folder.
    pub(super) largest: HashMap<u32, u64>,
    /// The password that opened it.
    pub(super) password: Option<TypedPassword>,
}

/// The most that may come out of these files.
pub(super) fn total(paths: &[PathBuf]) -> u64 {
    // A folder is none of Outlook's files, and only they can hold more than they are large.
    let size = paths.iter().filter_map(|path| std::fs::metadata(path).ok());
    let size = size.fold(0_u64, |sum, file| sum.saturating_add(file.len()));
    size.saturating_mul(TIMES).max(LEAST_TOTAL)
}

/// Looks through the files `paths` into the new import `import`.
pub(super) async fn run<F: Files>(
    files: F,
    store: Store,
    import: ImportId,
    paths: Vec<PathBuf>,
    labels: my_mail_import::Labels,
    mut passwords: mpsc::Receiver<TypedPassword>,
    tell: impl Fn(News),
) -> Result<Seen, Failure> {
    let of = paths.clone();
    let total = tokio::task::spawn_blocking(move || total(&of)).await;
    let options = Options {
        total: total.unwrap_or(LEAST_TOTAL),
        labels,
        ..Options::default()
    };
    let mut source = files.open(paths, options).await?;
    let mut password = None;
    if source.has_password() {
        let mut was_wrong = false;
        loop {
            tell(News::Password { was_wrong });
            let Some(typed) = passwords.recv().await else {
                return Err(Failure::GivenUp);
            };
            if source.unlock(&typed).await? {
                password = Some(typed);
                break;
            }
            was_wrong = true;
        }
    }
    let kind = source.kind();
    let mut overview = Overview::default();
    let mut largest: HashMap<u32, u64> = HashMap::new();
    let mut added = 0_u64;
    let (found, next) = mpsc::channel(4);
    // When this ends early its end of the channel goes with it: the look finds nobody to tell and ends as well.
    let keep = async {
        let mut next = next;
        while let Some(found) = next.recv().await {
            overview.add(&found);
            match found {
                Found::Progress { done, of } => tell(News::Progress { done, of }),
                Found::Folder(_) => {}
                Found::Shelf(shelf) => {
                    let shelf = ImportShelf {
                        shelf: shelf.number,
                        kind: kind_of(shelf.kind),
                        name: shelf.name,
                        // That is chosen when it begins.
                        is_wanted: false,
                    };
                    if !store.add_import_shelf(import, shelf).await? {
                        return Err(Failure::GivenUp);
                    }
                }
                Found::Items { shelf, at } => {
                    added += at.len() as u64;
                    if !store.add_import_things(import, shelf, at).await? {
                        return Err(Failure::GivenUp);
                    }
                }
                Found::Messages(entries) => {
                    let items: Vec<_> = entries
                        .iter()
                        .map(|entry| ItemToAdd {
                            folder: entry.folder.0,
                            file: entry.key.file,
                            at: entry.key.at,
                            date: entry.date,
                            size: entry.size,
                        })
                        .collect();
                    for item in &items {
                        let largest = largest.entry(item.folder).or_default();
                        *largest = item.size.max(*largest);
                    }
                    added += items.len() as u64;
                    if !store.add_import_items(import, items).await? {
                        return Err(Failure::GivenUp);
                    }
                }
            }
        }
        Ok::<_, Failure>(())
    };
    let (looked, kept) = tokio::join!(source.look(found), keep);
    kept?;
    let (record, losses) = looked?;
    // The first of three sums (`import-core.md` §3): what is there was handed over, stored, or is told.
    let uncounted = uncounted(losses.account, added);
    if let Some(missing) = uncounted {
        tracing::error!(missing, "the numbers of a source do not add up");
    }
    let rows = losses::of_source(&losses.left_out, &record, uncounted);
    Ok(Seen {
        kind,
        overview,
        record,
        losses,
        rows,
        largest,
        password,
    })
}

/// Of how many things nobody can say what became of them, when `added` were stored; `None` when it adds up. The numbers can be a stranger's,
/// however large.
fn uncounted(account: Account, added: u64) -> Option<u64> {
    let told = account.given.saturating_add(account.left_out);
    let missing = account.given.abs_diff(added);
    let missing = missing.max(account.seen.abs_diff(told));
    (missing > 0).then_some(missing)
}

/// What a calendar or an address book of a source holds, as the store calls it.
pub(super) const fn kind_of(kind: ItemKind) -> ImportKind {
    match kind {
        ItemKind::Calendar => ImportKind::Calendar,
        ItemKind::Contacts => ImportKind::Contacts,
    }
}

/// Makes the row a look puts its messages into.
pub(super) async fn begin(
    store: &Store,
    name: my_mail_store::FileText,
) -> Result<ImportId, StoreError> {
    store
        .new_import(ImportKind::Mail, name, Timestamp::now())
        .await
}

/// What is not brought in, by its kind, for the first step.
pub(super) fn left_out(losses: &Losses) -> Vec<(What, Option<u64>)> {
    let mut sums: Vec<(What, Option<u64>)> = Vec::new();
    for own in losses
        .left_out
        .iter()
        .filter(|own| losses::is_missing(own.what))
    {
        match sums.iter_mut().find(|(what, _)| *what == own.what) {
            // Unknown and something is unknown.
            Some((_, sum)) => {
                *sum = sum
                    .zip(own.count)
                    .map(|(sum, count)| sum.saturating_add(count));
            }
            None => sums.push((own.what, own.count)),
        }
    }
    sums
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_became_of_everything_adds_up_however_large_it_is() {
        for (seen, given, left_out, added, expected) in [
            (5, 3, 2, 3, None),
            (5, 3, 2, 1, Some(2)),
            (9, 3, 2, 3, Some(4)),
            (0, 0, 0, 0, None),
            (u64::MAX, 1, u64::MAX, 1, None),
            (u64::MAX, u64::MAX, u64::MAX, 0, Some(u64::MAX)),
        ] {
            let account = Account {
                seen,
                given,
                left_out,
            };
            assert_eq!(uncounted(account, added), expected, "{account:?} {added}");
        }
    }
}
