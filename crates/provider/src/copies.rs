//! What copies of calendars and of contacts have in common: every file of a server, and a name for what has none.

use std::collections::VecDeque;

use my_mail_dav::{Collection, Dav, DavError, Entry, File, Item, Known};
use my_mail_model::RemoteId;
use sha2::{Digest as _, Sha256};

/// How many files are fetched at a time.
const PORTION: usize = 200;
/// So often a file that did not come is asked for before it counts as one that cannot be read.
const TRIES: usize = 3;

/// Every file of a collection, some at a time.
#[derive(Debug, Default)]
pub(crate) struct EveryFile {
    /// Those that are still to come; `None` before the server was asked which there are.
    left: Option<VecDeque<Entry>>,
}

impl EveryFile {
    /// Whether nothing was asked yet.
    pub(crate) const fn is_new(&self) -> bool {
        self.left.is_none()
    }

    /// The next files, and how many could not be read; `None` when there are no more. After an error the same ones come again.
    pub(crate) async fn next<F: File>(
        &mut self,
        client: &Dav,
        at: &Collection,
    ) -> Result<Option<(Vec<Item<F>>, usize)>, DavError> {
        if let Some(left) = &mut self.left {
            if left.is_empty() {
                return Ok(None);
            }
            return portion(client, at, left).await.map(Some);
        }
        let all = client.changes(at, None, &Known::new()).await?;
        let mut left: VecDeque<Entry> = all.changed.into();
        let (items, unreadable) = portion(client, at, &mut left).await?;
        self.left = Some(left);
        Ok(Some((items, unreadable + all.doubtful)))
    }
}

/// Fetches the first of `left`, and takes them out of it.
async fn portion<F: File>(
    client: &Dav,
    at: &Collection,
    left: &mut VecDeque<Entry>,
) -> Result<(Vec<Item<F>>, usize), DavError> {
    let mut named: Vec<Entry> = left.iter().take(PORTION).cloned().collect();
    let count = named.len();
    let (mut items, mut unreadable) = (Vec::with_capacity(count), 0);
    for _ in 0..TRIES {
        if named.is_empty() {
            break;
        }
        let now = jiff::Timestamp::now();
        let fetched = client.fetch(at, &named, &[], now).await?;
        unreadable += fetched.unreadable.len();
        items.extend(fetched.items);
        named = fetched.unknown.into_iter().map(|one| one.entry).collect();
    }
    left.drain(..count);
    Ok((items, unreadable + named.len()))
}

/// A `UID` for something whose server gives none: the same in every copy.
pub(crate) fn made_uid(id: &RemoteId) -> String {
    use std::fmt::Write as _;
    let sum = Sha256::digest(id.as_str().as_bytes());
    let mut uid = String::with_capacity(36);
    for (at, byte) in sum[..16].iter().enumerate() {
        if matches!(at, 4 | 6 | 8 | 10) {
            uid.push('-');
        }
        let _ = write!(uid, "{byte:02x}");
    }
    uid
}
