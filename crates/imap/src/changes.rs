//! What changed in a folder since it was last looked at, by the best way the server has.
//!
//! - With `QRESYNC`, opening the folder brings every change and removal.
//! - With `CONDSTORE`, changed flags are asked for by the number of the last change; removals show in
//!   the count, and only then are all UIDs listed.
//! - Without either, arrivals and removals are found in the same way, and flags have to be compared
//!   ([`Connection::flags`]), a portion at a time.
//!
//! Whatever the way, the answer is checked against the number of messages the folder has: when the
//! sum is wrong, or the server did not say everything, the UIDs are listed and compared. That a message is
//! gone is concluded only from a list as long as the folder.

use crate::capability::Feature;
use crate::connection::{Connection, FolderRef, Incoming, OpenFolder, Opened, cut_at};
use crate::error::ImapError;
use crate::mutf7::MailboxName;
use crate::response::{ModSeq, Untagged};
use crate::scan::{FlagSink, MOST_PAGES, MessageFlags};
use crate::uids::{Ranges, Uid, UidSet, UidValidity};

/// The most changes read in one go. After a long absence, or a change to a whole large folder, all
/// flags are compared instead.
const MOST_CHANGES: usize = 100_000;
/// The most answers: every change, and as many removals told one by one.
const MOST_ANSWERS: usize = 1_000_000;

/// What is known of a folder from the last time.
#[derive(Debug, Clone, Copy)]
pub struct KnownFolder<'a> {
    /// Its name.
    pub name: &'a MailboxName,
    /// The generation of its UIDs.
    pub validity: UidValidity,
    /// [`OpenFolder::uid_next`] of the last time.
    pub uid_next: Option<Uid>,
    /// [`FolderChanges::seen_up_to`] of the last time.
    pub modseq: Option<ModSeq>,
    /// Every message known, those marked as deleted too.
    pub uids: &'a UidSet,
}

/// By which means the changes were found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncLevel {
    /// The server told everything.
    QResync,
    /// The server told the changed flags.
    CondStore,
    /// Flags have to be compared.
    Plain,
}

/// What changed.
#[derive(Debug, Clone)]
pub struct FolderChanges {
    /// The folder as it is now.
    pub folder: OpenFolder,
    /// By which means.
    pub level: SyncLevel,
    /// Messages that are new here: read them with [`Connection::messages`].
    pub arrived: UidSet,
    /// Messages that are gone, for certain.
    pub removed: UidSet,
    /// Whether `removed` is everything. If not, the server's list of messages and its count of them
    /// contradict each other: then nothing is said to be gone, while everything else here holds and
    /// can be stored. The next check looks again. With a server that always miscounts, compare the
    /// folder now and then with [`Connection::flags`]: what it calls gone was asked for by its UID.
    pub removed_complete: bool,
    /// Messages whose flags, or at Gmail whose labels, changed, or may have.
    pub flags: Vec<MessageFlags>,
    /// Whether `flags` is everything. If not, the flags of the folder have to be compared.
    pub flags_complete: bool,
    /// The number to keep for the next time, once everything here was stored. `None` when the folder
    /// does not count changes.
    pub seen_up_to: Option<ModSeq>,
}

/// The state of a folder.
#[derive(Debug, Clone)]
pub enum FolderCheck {
    /// The same folder, and what changed in it.
    Changes(Box<FolderChanges>),
    /// The UIDs were given out anew: nothing known fits any more. Read the folder from the start.
    Renumbered(OpenFolder),
}

impl Connection {
    /// Finds out what changed in a folder.
    ///
    /// # Errors
    ///
    /// [`ImapError::NotFound`] when the folder is gone, or the connection's own errors. A server that
    /// contradicts itself about what is in the folder is no error
    /// ([`FolderChanges::removed_complete`]).
    pub async fn check_folder(&mut self, known: KnownFolder<'_>) -> Result<FolderCheck, ImapError> {
        let mut told = Told::new(known.uids);
        let folder = self.open_known(known, &mut told).await?;
        if folder.validity != known.validity {
            return Ok(FolderCheck::Renumbered(folder));
        }
        let at = FolderRef {
            name: known.name,
            validity: known.validity,
        };
        // A number that went back means that the server lost its count (a restored backup): changes
        // since the known number would be a wrong answer.
        let counts = folder.highest_modseq.is_some() && folder.highest_modseq >= known.modseq;
        let level = if told.asked && counts {
            SyncLevel::QResync
        } else if counts && known.modseq.is_some() {
            SyncLevel::CondStore
        } else {
            SyncLevel::Plain
        };
        let unchanged = level != SyncLevel::QResync
            && folder.uid_next.is_some()
            && folder.uid_next == known.uid_next
            && u64::from(folder.exists) == known.uids.len();

        let mut arrived = std::mem::take(&mut told.arrived)
            .into_iter()
            .collect::<UidSet>();
        let vanished = std::mem::take(&mut told.vanished).finish();
        let mut is_doubtful = told.partial || vanished.is_none();
        let mut removed = vanished.unwrap_or_default();
        // A server that told everything is asked again only when UIDs were given out that it said
        // nothing of: a missing arrival and a missing removal would cancel out in the count below.
        let told_all = level == SyncLevel::QResync
            && accounted_for(known, folder.uid_next, &arrived, &removed);
        if !unchanged && !told_all {
            arrived = match known.uid_next.or_else(|| next_after(known.uids)) {
                Some(next) if folder.exists > 0 => {
                    let (found, is_plausible) = self.uids_from(next).await?;
                    is_doubtful |= !is_plausible;
                    arrived.union(&found.uids)
                }
                // Nothing to go by: everything is listed below.
                None if folder.exists > 0 => {
                    is_doubtful = true;
                    arrived
                }
                _ => arrived,
            };
        }
        arrived = arrived.difference(known.uids);
        // A message can arrive and leave again between two looks.
        arrived = arrived.difference(&removed);
        removed = removed.intersection(known.uids);

        let mut removed_complete = true;
        // More may have arrived since the folder was opened.
        let exists = self.open.as_ref().map_or(folder.exists, |open| open.exists);
        if is_doubtful || known.uids.len() + arrived.len() != removed.len() + u64::from(exists) {
            let (all, is_proven) = self.list_or_part(at).await?;
            if is_proven {
                removed = known.uids.difference(&all);
                arrived = all.difference(known.uids);
            } else {
                removed = UidSet::new();
                arrived = arrived.union(&all.difference(known.uids));
                removed_complete = false;
            }
        }

        let mut flags = std::mem::take(&mut told.flags.found);
        let mut flags_complete =
            level != SyncLevel::Plain && !told.flags.overflowed && !told.partial;
        if level == SyncLevel::CondStore && folder.highest_modseq != known.modseq {
            (flags, flags_complete) = self.flags_since(known).await?;
        }
        flags.retain(|changed| !removed.contains(changed.uid));
        tracing::debug!(
            ?level,
            arrived = arrived.len(),
            removed = removed.len(),
            changed = flags.len(),
            "a folder was checked"
        );
        Ok(FolderCheck::Changes(Box::new(FolderChanges {
            seen_up_to: folder.highest_modseq,
            folder,
            level,
            arrived,
            removed,
            removed_complete,
            flags,
            flags_complete,
        })))
    }

    /// Opens the folder, and has the changes told with it where the server can.
    async fn open_known(
        &mut self,
        known: KnownFolder<'_>,
        told: &mut Told<'_>,
    ) -> Result<OpenFolder, ImapError> {
        Ok(match known.modseq.filter(|_| self.qresync) {
            Some(modseq) => {
                // A folder that is open already is not opened again by some servers, only told about;
                // `SELECT` always means again.
                let command = self
                    .command("SELECT")
                    .folder(known.name)?
                    .word(format!(
                        "(QRESYNC ({} {}))",
                        known.validity.get(),
                        modseq.get()
                    ))
                    .expecting(MOST_ANSWERS, 0);
                told.asked = true;
                self.select(known.name, command, &mut |opened| told.take(opened))
                    .await?
                    .clone()
            }
            None => self.open(known.name).await?.clone(),
        })
    }

    /// The flags of known messages changed since the last time.
    async fn flags_since(
        &mut self,
        known: KnownFolder<'_>,
    ) -> Result<(Vec<MessageFlags>, bool), ImapError> {
        let (Some(modseq), Some(first), Some(last)) =
            (known.modseq, known.uids.first(), known.uids.last())
        else {
            return Ok((Vec::new(), true));
        };
        let mut sink = FlagSink::new(known.uids, MOST_CHANGES);
        let mut last = last;
        for _ in 0..MOST_PAGES {
            // One range instead of the known UIDs one by one: the server sends changes only.
            let command = self
                .command("UID FETCH")
                .uids(&UidSet::range(first, last))
                .word(self.flag_items())
                .word(format!("(CHANGEDSINCE {})", modseq.get()))
                .expecting(MOST_ANSWERS, 0);
            let line = self
                .ask(command, &mut |incoming| sink.take(incoming))
                .await?;
            let Some(cut) = cut_at(&line) else {
                return Ok((sink.found, !sink.overflowed));
            };
            // The server looked at the newest only; the changes below come with the next command.
            let Some(lowest) = cut.lowest.filter(|lowest| *lowest <= last) else {
                break;
            };
            match Uid::new(lowest.get() - 1).filter(|next| *next >= first) {
                Some(next) => last = next,
                None => return Ok((sink.found, !sink.overflowed)),
            }
        }
        // It did not say what it left out: all flags have to be compared.
        Ok((sink.found, false))
    }

    /// Whether folders on this connection can be checked by their changes at all.
    #[must_use]
    pub fn sync_level(&self) -> SyncLevel {
        if self.qresync {
            SyncLevel::QResync
        } else if self.can(Feature::CondStore) {
            SyncLevel::CondStore
        } else {
            SyncLevel::Plain
        }
    }
}

fn next_after(uids: &UidSet) -> Option<Uid> {
    uids.last()
        .and_then(|last| Uid::new(last.get().checked_add(1)?))
}

/// Whether every UID given out since the last time was mentioned.
fn accounted_for(
    known: KnownFolder<'_>,
    now: Option<Uid>,
    arrived: &UidSet,
    vanished: &UidSet,
) -> bool {
    let (Some(first), Some(now)) = (known.uid_next.or_else(|| next_after(known.uids)), now) else {
        return false;
    };
    let Some(last) = Uid::new(now.get() - 1).filter(|last| *last >= first) else {
        return true;
    };
    UidSet::range(first, last)
        .difference(arrived)
        .difference(vanished)
        .is_empty()
}

/// What comes with opening a folder.
struct Told<'a> {
    asked: bool,
    known: &'a UidSet,
    flags: FlagSink<'a>,
    arrived: Vec<Uid>,
    vanished: Ranges,
    /// Whether something was left out, by the server or because it was too large.
    partial: bool,
}

impl<'a> Told<'a> {
    fn new(known: &'a UidSet) -> Self {
        Self {
            asked: false,
            known,
            flags: FlagSink::new(known, MOST_CHANGES),
            arrived: Vec::new(),
            vanished: Ranges::default(),
            partial: false,
        }
    }

    fn take(&mut self, opened: Opened) {
        match opened {
            Opened::Reset => {
                *self = Self {
                    asked: self.asked,
                    ..Self::new(self.known)
                };
            }
            Opened::Skipped | Opened::Cut => self.partial = true,
            Opened::Data(Untagged::Vanished { uids, .. }) => self.vanished.add(uids.ranges()),
            Opened::Data(Untagged::Fetch(message)) => {
                if let Some(uid) = message.uid {
                    if self.known.contains(uid) {
                        self.flags.take(Incoming::Data(Untagged::Fetch(message)));
                    } else {
                        self.arrived.push(uid);
                    }
                }
            }
            Opened::Data(_) => {}
        }
    }
}
