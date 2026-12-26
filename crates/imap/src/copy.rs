//! Copying messages, and seeing that the copies are there.
//!
//! On a server without `MOVE` the original of a copy is removed afterwards. **No original is touched on the server's word
//! alone:** a server that said `OK` and copied nothing would so have deleted the mail. A copy counts when it was seen in the
//! target: it came after the copying began, and has the headers, the size and the date of its original, and there are exactly as
//! many of it as were copied. Where the server names its number, it is looked at there.

use std::collections::VecDeque;

use crate::act::{Moved, NewPlace};
use crate::connection::{Connection, FolderRef};
use crate::error::ImapError;
use crate::mutf7::MailboxName;
use crate::scan::{MAX_SET, MessageBatch, MessageRecord};
use crate::uids::{Uid, UidSet, UidValidity};

/// How many are copied before their copies are looked for.
const AT_ONCE: u64 = 500;
/// The most that may have come into the target meanwhile. With more nobody looks through them.
pub(crate) const MOST_ARRIVALS: u64 = 5_000;

/// Whether one of the two can be a copy of the other: the headers a list shows, `Message-ID` among them, and the size.
fn are_alike(one: &MessageRecord, other: &MessageRecord) -> bool {
    one.size.is_some() && one.size == other.size && one.header == other.header
}

fn are_the_same(one: &MessageRecord, other: &MessageRecord) -> bool {
    one.received == other.received && are_alike(one, other)
}

/// Sorts what the server says it copied into what was seen and what was not.
fn settle(
    claimed: &[(Uid, Option<NewPlace>)],
    originals: &[MessageRecord],
    validity: UidValidity,
    arrivals: &[MessageRecord],
    moved: &mut Moved,
) {
    let of = |uid: Uid| originals.iter().find(|record| record.uid == uid);
    let arrivals = || arrivals.iter().filter(|copy| !copy.flags.deleted);
    let mut done = Vec::with_capacity(claimed.len());
    for (uid, place) in claimed {
        let place = of(*uid).and_then(|original| {
            if let Some(place) = place {
                let is_seen = place.validity == validity
                    && arrivals().any(|copy| copy.uid == place.uid && are_alike(original, copy));
                return is_seen.then_some(Some(*place));
            }
            let mut copies = arrivals().filter(|copy| are_the_same(original, copy));
            let first = copies.next()?;
            let twins = claimed
                .iter()
                .filter(|(uid, _)| of(*uid).is_some_and(|other| are_the_same(original, other)));
            match (copies.count() + 1, twins.count()) {
                (1, 1) => Some(Some(NewPlace {
                    validity,
                    uid: first.uid,
                })),
                // All of them are there. Which is whose, nobody can say.
                (copies, twins) if copies == twins => Some(None),
                _ => None,
            }
        });
        match place {
            Some(place) => done.push((*uid, place)),
            None => moved.undone = moved.undone.union(&UidSet::from(*uid)),
        }
    }
    moved.done = done;
}

impl Connection {
    /// Copies messages. Done are those whose copy was seen; those that were said to be copied and were not seen are
    /// [`Moved::undone`]. Afterwards the target may be the open folder.
    pub(crate) async fn copy_and_see(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
        target: &MailboxName,
    ) -> Moved {
        let mut all = Moved::default();
        let mut portions: VecDeque<UidSet> = uids.portions(AT_ONCE, MAX_SET).into();
        while let Some(portion) = portions.pop_front() {
            let moved = match self.copy_some(folder, &portion, target).await {
                Ok(moved) => moved,
                Err(error) => Moved {
                    left: portion,
                    error: Some(error),
                    ..Moved::default()
                },
            };
            all.done.extend(moved.done);
            all.gone = all.gone.union(&moved.gone);
            all.undone = all.undone.union(&moved.undone);
            all.unknown = all.unknown.union(&moved.unknown);
            all.left = all.left.union(&moved.left);
            all.error = moved.error;
            if all.error.is_some() {
                break;
            }
        }
        all.left = portions
            .into_iter()
            .fold(all.left, |left, portion| left.union(&portion));
        all
    }

    /// An error means that nothing was copied.
    async fn copy_some(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
        target: &MailboxName,
    ) -> Result<Moved, ImapError> {
        // What another program took away is only told now. Until then the server may refuse to describe it.
        self.at(folder).await?;
        self.keep_alive().await?;
        let MessageBatch {
            found: originals,
            gone,
            unreadable,
            left,
            busy,
            // Those are among the unreadable ones, and stay where they are.
            failed: _,
        } = self.every_message(folder, uids).await?;
        if let Some(reply) = busy {
            return Err(ImapError::Unavailable(reply));
        }
        let uids: UidSet = originals.iter().map(|record| record.uid).collect();
        let validity = self.open(target).await?.validity;
        let first = self.next_uid().await?;
        self.at(folder).await?;
        let mut moved = self.transfer(folder, "UID COPY", &uids, target).await?;
        moved.gone = moved.gone.union(&gone);
        // Of what nobody can read nobody could say afterwards that it is there.
        moved.left = moved.left.union(&unreadable).union(&left);
        let claimed = std::mem::take(&mut moved.done);
        if claimed.is_empty() {
            return Ok(moved);
        }
        let there = FolderRef {
            name: target,
            validity,
        };
        match self.arrivals(there, first, &claimed).await {
            Ok(arrivals) => settle(&claimed, &originals, validity, &arrivals, &mut moved),
            Err(error) => {
                let claimed = claimed.iter().map(|(uid, _)| *uid).collect();
                moved.unknown = moved.unknown.union(&claimed);
                moved.error.get_or_insert(error);
            }
        }
        Ok(moved)
    }

    /// What is where the server says it put the copies; where it says nothing, all that came from `first` on.
    async fn arrivals(
        &mut self,
        target: FolderRef<'_>,
        first: Uid,
        claimed: &[(Uid, Option<NewPlace>)],
    ) -> Result<Vec<MessageRecord>, ImapError> {
        let mut uids: UidSet = claimed
            .iter()
            .filter_map(|(_, place)| Some((*place)?.uid))
            .collect();
        if claimed.iter().any(|(_, place)| place.is_none()) {
            uids = uids.union(&self.come_since(target, first).await?);
        }
        Ok(self.every_message(target, &uids).await?.found)
    }

    /// The messages of a folder from `first` on, after it was opened again: only then is everything told that came.
    pub(crate) async fn come_since(
        &mut self,
        folder: FolderRef<'_>,
        first: Uid,
    ) -> Result<UidSet, ImapError> {
        if self.open(folder.name).await?.exists == 0 {
            return Ok(UidSet::new());
        }
        self.at(folder).await?;
        let (listing, _) = self.uids_from(first).await?;
        if !(listing.said && listing.whole) || listing.uids.len() > MOST_ARRIVALS {
            return Err(ImapError::Incomplete);
        }
        Ok(listing.uids)
    }

    /// The number from which on new messages of the open folder are counted.
    pub(crate) async fn next_uid(&mut self) -> Result<Uid, ImapError> {
        let open = self.open.clone().ok_or(ImapError::Interrupted)?;
        if let Some(next) = open.uid_next {
            return Ok(next);
        }
        let folder = FolderRef {
            name: &open.name,
            validity: open.validity,
        };
        let last = self.newest_uids(folder, 1).await?.last();
        Uid::new(last.map_or(1, |last| last.get().saturating_add(1))).ok_or(ImapError::Incomplete)
    }

    /// The records of these messages, however many batches that takes.
    pub(crate) async fn every_message(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
    ) -> Result<MessageBatch, ImapError> {
        let mut all = MessageBatch {
            left: uids.clone(),
            ..MessageBatch::default()
        };
        while !all.left.is_empty() {
            let batch = self.messages(folder, &all.left).await?;
            all.found.extend(batch.found);
            all.gone = all.gone.union(&batch.gone);
            all.unreadable = all.unreadable.union(&batch.unreadable);
            all.busy = all.busy.or(batch.busy);
            let is_stuck = batch.left.len() >= all.left.len();
            all.left = batch.left;
            if is_stuck {
                break;
            }
        }
        Ok(all)
    }
}
