//! What the user did to messages of a Gmail account whose labels are followed ([`super::labelled`]).
//!
//! - **A move is a change of labels.** Into the Inbox, out of it, into the archive: the message stays where it is, in All Mail. Only into Spam and the
//!   bin and out of them it is moved, as there is no other way, and then it has another id ([`Sent::Moved`]).
//! - **A label is put on before another is taken off**, and taken off only where the first is there: whatever happens in between, the message is in a list.
//! - **A message never loses its last place.** Without any label it is in the archive. Nothing is ever expunged in All Mail: what that does is a setting of
//!   the user's at Gmail.
//! - **Deleting for good goes by the bin**, the one way Gmail has: into it, and out of it by number. That it is on its way is written down before it goes
//!   ([`super::moving`]), with its number at Gmail, which no move changes. When it ends between the two, the message lies in the bin, and the next try,
//!   also after a new start, finds it there and goes on. Nothing is said to be gone that was not looked for.
//! - **What a move leaves half done is asked for**, as everywhere: the message is there with other labels than it was to have, and the store sends the rest.

use std::collections::{BTreeSet, HashMap, HashSet};

use my_mail_imap::{Acted, Connection, FolderRef, GmailLabel, ImapError, MailboxName, Uid, UidSet};
use my_mail_model::{FailureReason, Place, Places, ServerId};
use my_mail_store::{Answer, DeletionResult, DeletionWork, Send, Sent};

use super::act::{
    Doomed, Identity, Of, Progress, Verdict, note_fault, read_doomed, settle_deleted, sort_doomed,
    there, verdict,
};
use super::ids::MessageAt;
use super::labelled::{HOLDERS, Holder, Labelled, Target, held_by_number};
use super::moving::Moving;
use super::{ImapMailbox, OldDraft, preview};
use crate::changes::Told;
use crate::error::{ErrorKind, ProviderError};

/// What a move does: which folder the message is in afterwards, and which places are put on it and taken off it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Turn {
    /// `None` for All Mail.
    to: Option<Place>,
    on: Places,
    off: Places,
}

impl Turn {
    fn new((on, off): (Places, Places)) -> Self {
        let to = [Place::Bin, Place::Spam]
            .into_iter()
            .find(|place| on.contains(*place));
        Self { to, on, off }
    }
}

/// The changes of labels of messages in one folder, each command with what it is for.
#[derive(Default)]
pub(super) struct Relabelling {
    labels: Vec<(GmailLabel, bool, Vec<Of>)>,
    moves: Vec<(Turn, Vec<Of>)>,
}

impl Relabelling {
    /// Takes a change that is one of labels. `false` for the others.
    pub(super) fn takes(
        &mut self,
        labelled: &Labelled,
        send: &Send,
        of: Of,
        progress: &mut Progress,
    ) -> bool {
        match send {
            Send::Categories { add, remove, .. } => {
                let mut changes = Vec::new();
                for name in add {
                    let Some(label) = labelled.label_for(name) else {
                        // All of them, or it is not what the user wanted.
                        let no = Sent::Refused(FailureReason::Refused, None);
                        progress.results.insert(of, no);
                        return true;
                    };
                    changes.push((label, true));
                }
                for name in remove {
                    let labels = labelled.labels_named(name).into_iter();
                    changes.extend(labels.map(|label| (label, false)));
                }
                // Until a command says something else.
                progress.results.insert(of, Sent::Done);
                for (label, set) in changes {
                    let same = |(known, to, _): &&mut (GmailLabel, bool, Vec<Of>)| {
                        *known == label && *to == set
                    };
                    match self.labels.iter_mut().find(same) {
                        Some((.., all)) => all.push(of),
                        None => self.labels.push((label, set, vec![of])),
                    }
                }
                true
            }
            Send::Move {
                server_id, places, ..
            } => {
                let Some(Target(target)) = labelled.target(server_id) else {
                    progress.folder_gone = true;
                    let gone = Sent::Refused(FailureReason::FolderGone, None);
                    progress.results.insert(of, gone);
                    return true;
                };
                let turn = Turn::new(match places {
                    Some(places) => Places::of_return(*places),
                    None => Places::of_move(target),
                });
                match self.moves.iter_mut().find(|(known, _)| *known == turn) {
                    Some((_, all)) => all.push(of),
                    None => self.moves.push((turn, vec![of])),
                }
                true
            }
            Send::Read(_) | Send::Flag { .. } | Send::Focus(_) => false,
        }
    }
}

fn uids_of(of: &[Of]) -> UidSet {
    of.iter().map(|(uid, _)| *uid).collect()
}

impl ImapMailbox {
    /// Sends the changes of labels of messages in `folder`, which is one of those that hold them.
    pub(super) async fn relabel(
        &self,
        connection: &mut Connection,
        labelled: &Labelled,
        at: &MessageAt,
        folder: FolderRef<'_>,
        changes: Relabelling,
        progress: &mut Progress,
    ) {
        for (label, set, of) in changes.labels {
            if progress.stopped.is_some() {
                progress.note(&of, &uids_of(&of), &Sent::Unknown);
                continue;
            }
            let uids = uids_of(&of);
            let acted = connection.change_labels(folder, &uids, &[label], set).await;
            progress.acted(&of, acted);
        }
        let here = labelled.holder(&at.folder).and_then(|holder| holder.place);
        for (turn, of) in changes.moves {
            if progress.stopped.is_some() || progress.unwritten.is_some() {
                // What is not reported is not known.
                return;
            }
            if turn.on.contains(Place::Snoozed) && labelled.label_of(Place::Snoozed).is_none() {
                // Without the label the message would only leave the Inbox.
                progress.folder_gone = true;
                let gone = Sent::Refused(FailureReason::FolderGone, None);
                progress.note(&of, &uids_of(&of), &gone);
                continue;
            }
            if turn.to == here {
                put_and_take(connection, labelled, folder, turn, &of, progress).await;
                continue;
            }
            let Some(target) = labelled.holder_of(turn.to) else {
                continue;
            };
            self.move_to(connection, at, folder, &target.token, &of, progress)
                .await;
            // Gmail takes the Inbox off by itself in Spam and in the bin, and in the bin a message keeps its other labels.
            if turn.to.is_none() {
                self.label_moved(connection, labelled, (at, target), turn, &of, progress)
                    .await;
            }
        }
    }

    /// Gives messages that came back into All Mail the labels they are to have. One that did not get them is asked for.
    async fn label_moved(
        &self,
        connection: &mut Connection,
        labelled: &Labelled,
        (from, target): (&MessageAt, &Holder),
        turn: Turn,
        of: &[Of],
        progress: &mut Progress,
    ) {
        let moved = of.iter().filter_map(|key| match progress.results.get(key) {
            Some(Sent::Moved(id)) => Some((*key, MessageAt::read(id)?)),
            _ => None,
        });
        let moved: Vec<(Of, MessageAt)> = moved.collect();
        let Some(validity) = moved.first().map(|(_, at)| at.validity) else {
            return;
        };
        let folder = FolderRef {
            name: &target.name,
            validity,
        };
        let mut labelling = Progress::default();
        let now: Vec<Of> = moved
            .iter()
            .map(|((_, index), at)| (at.uid, *index))
            .collect();
        put_and_take(connection, labelled, folder, turn, &now, &mut labelling).await;
        for ((key, at), now) in moved.iter().zip(&now) {
            if labelling.results.get(now) == Some(&Sent::Done) {
                continue;
            }
            // The question finds it there, and what is missing is sent again.
            progress.results.insert(*key, Sent::Unknown);
            let before = MessageAt {
                uid: key.0,
                ..from.clone()
            };
            self.note_moved(before.id(), target, at);
        }
        if progress.fault.is_none() {
            progress.fault = labelling.fault;
        }
        if progress.stopped.is_none() {
            progress.stopped = labelling.stopped;
        }
    }

    /// Remembers where a message is by now that something is left to be done for.
    fn note_moved(&self, before: ServerId, target: &Holder, now: &MessageAt) {
        let mut moving = Moving::new(target.token.clone(), None, None);
        moving.copied = Some(now.id());
        self.known().moving.insert(before, moving);
    }

    /// Goes on with deletions that an earlier try began, also one before my-mail was started again: what that brought into the bin goes from there.
    /// Gives those that are where they were, or were never begun.
    ///
    /// **A message that is not where it was is only gone when it is not in the bin either.** One that somebody took out of there stays.
    pub(super) async fn delete_begun(
        &self,
        at: &MessageAt,
        work: Vec<(Uid, DeletionWork)>,
        results: &mut Vec<(ServerId, DeletionResult)>,
        fault: &mut Option<ImapError>,
    ) -> Result<Vec<(Uid, DeletionWork)>, ProviderError> {
        self.take_up(work.iter().map(|(_, one)| one.server_id.clone()).collect())
            .await?;
        let mut begun = Vec::new();
        let mut left = Vec::new();
        for (uid, one) in work {
            let moving = self.known().moving.get(&one.server_id).cloned();
            match moving.and_then(|moving| Some((moving.number?, moving.target))) {
                Some((number, bin)) => begun.push((number, bin, uid, one)),
                None => left.push((uid, one)),
            }
        }
        let Some((_, bin, ..)) = begun.first() else {
            return Ok(left);
        };
        let bin = bin.clone();
        let mut connection = self.connection().await?;
        let holders = self
            .holders_now(&mut connection, [&bin, &at.folder])
            .await?;
        let wanted: BTreeSet<u64> = begun.iter().map(|(number, ..)| *number).collect();
        let found = held_by_number(&mut connection, &holders, &wanted).await?;
        let sees_all = holders.len() == HOLDERS;
        let bin = holders.into_iter().find(|holder| holder.token == bin);
        let mut binned = Vec::new();
        for (number, _, uid, one) in begun {
            let now = found.get(&number).and_then(MessageAt::read);
            let result = match now {
                Some(now) if bin.as_ref().is_some_and(|bin| bin.token == now.folder) => {
                    binned.push((one.server_id, now));
                    continue;
                }
                // It never went.
                Some(now) if now.id() == one.server_id => {
                    left.push((uid, one));
                    continue;
                }
                Some(now) => match self.answer_at(&mut connection, &now.id()).await? {
                    Some(Told::Is(there @ Answer::There(..))) => {
                        DeletionResult::MovedElsewhere(there)
                    }
                    _ => DeletionResult::Failing(None),
                },
                None if sees_all => DeletionResult::Gone,
                // The user hides one of these folders from IMAP by now, and it can be there.
                None => DeletionResult::MovedElsewhere(Answer::Gone),
            };
            results.push((one.server_id, result));
        }
        if let Some(bin) = &bin {
            self.delete_binned(&mut connection, bin, binned, results, fault)
                .await?;
        }
        Ok(left)
    }

    /// The folders that hold every message once; where labels are not followed any more, those of `tokens` that are still there.
    async fn holders_now(
        &self,
        connection: &mut Connection,
        tokens: [&ServerId; 2],
    ) -> Result<Vec<Holder>, ProviderError> {
        if let Some(labelled) = self.labelled(connection).await? {
            return Ok(labelled.holders().to_vec());
        }
        let listed = connection.folders().await?;
        let there = tokens.into_iter().filter_map(|token| {
            let name = self.place(token).ok()?.name;
            let folder = listed.iter().find(|folder| folder.name == name)?;
            Some(Holder {
                token: token.clone(),
                name: folder.name.clone(),
                place: None,
            })
        });
        Ok(there.collect())
    }

    /// Messages to be deleted for good that are not where they were: they are looked for by what they are known by. One that is somewhere else
    /// stays. One is only gone when it was looked for and is nowhere; where nobody can tell, the user hears that it was not where they saw it.
    async fn delete_missing(
        &self,
        work: Vec<DeletionWork>,
        results: &mut Vec<(ServerId, DeletionResult)>,
    ) -> Result<(), ProviderError> {
        if work.is_empty() {
            return Ok(());
        }
        let known: HashSet<ServerId> = work
            .iter()
            .filter(|one| one.facts.is_some())
            .map(|one| one.server_id.clone())
            .collect();
        let asked = work
            .into_iter()
            .map(|one| (one.server_id, one.facts.map(Identity::from)));
        for (id, told) in self.ask(asked.collect()).await? {
            let result = match told {
                Told::Is(Answer::Gone) if known.contains(&id) => DeletionResult::Gone,
                Told::Is(there) => DeletionResult::MovedElsewhere(there),
                Told::NotFound => DeletionResult::MovedElsewhere(Answer::Gone),
                Told::Nothing => DeletionResult::Failing(None),
            };
            results.push((id, result));
        }
        Ok(())
    }

    /// Deletes messages for good that are held in one folder, those that are still where the user saw them.
    pub(super) async fn delete_held(
        &self,
        labelled: &Labelled,
        at: &MessageAt,
        work: Vec<(Uid, DeletionWork)>,
        results: &mut Vec<(ServerId, DeletionResult)>,
        fault: &mut Option<ImapError>,
    ) -> Result<(), ProviderError> {
        let Some(holder) = labelled.holder(&at.folder) else {
            // From before the labels were followed: where it is now is no place the user saw it in.
            let work = work.into_iter().map(|(_, one)| one);
            return self.delete_missing(work.collect(), results).await;
        };
        let Some(bin) = labelled.holder_of(Some(Place::Bin)) else {
            return Err(ImapError::NotReady.into());
        };
        let mut connection = self.connection_for(&holder.name).await?;
        let folder = FolderRef {
            name: &holder.name,
            validity: at.validity,
        };
        let read = read_doomed(&mut connection, folder, work, results, fault);
        let Some(Doomed {
            work,
            records,
            mut unreadable,
        }) = read.await?
        else {
            return Ok(());
        };
        let words = preview::of(&mut connection, folder, &records).await?;
        let mut answers = HashMap::new();
        let mut numbers = HashMap::new();
        for record in &records {
            let number = record.gmail.as_ref().and_then(|gmail| gmail.message_id);
            let answer = there(Some(labelled), at, record, words.get(&record.uid));
            if let Some((answer, number)) = answer.zip(number) {
                answers.insert(record.uid, answer);
                numbers.insert(record.uid, number);
            } else {
                // Without its labels nobody knows where it lies, and without its number nobody would find it in the bin.
                unreadable = unreadable.union(&UidSet::from(record.uid));
            }
        }
        let (work, missing): (Vec<_>, Vec<_>) = work
            .into_iter()
            .partition(|(uid, _)| answers.contains_key(uid) || unreadable.contains(*uid));
        let may_go = |seen: &my_mail_store::SeenIn, there: &Answer| {
            let Answer::There(_, place) = there else {
                return false;
            };
            let shown = place.places().and_then(|places| labelled.showing(places));
            shown == Some(&seen.folder) && seen.bin.as_ref().is_none_or(|bin| Some(bin) == shown)
        };
        let ready = sort_doomed(work, &answers, &unreadable, may_go, results);
        if !ready.is_empty() {
            let uids: UidSet = ready.iter().map(|(uid, ..)| *uid).collect();
            if holder.place.is_none() {
                self.delete_through_bin(
                    &mut connection,
                    folder,
                    bin,
                    ready,
                    &numbers,
                    (results, fault),
                )
                .await?;
            } else {
                let deleted = connection.delete_for_good(folder, &uids).await;
                settle_deleted(deleted, uids, ready, results, fault)?;
            }
        }
        drop(connection);
        let missing = missing.into_iter().map(|(_, one)| one);
        self.delete_missing(missing.collect(), results).await
    }

    /// Writes down that these go into the bin now, to be deleted there.
    async fn begin_deletion(
        &self,
        bin: &Holder,
        ready: &[(Uid, DeletionWork, Answer)],
        numbers: &HashMap<Uid, u64>,
    ) -> Result<(), ProviderError> {
        let begun = ready.iter().filter_map(|(uid, one, _)| {
            let moving = Moving::to_delete(bin.token.clone(), *numbers.get(uid)?);
            Some((one.server_id.clone(), moving))
        });
        let begun: Vec<(ServerId, Moving)> = begun.collect();
        let texts = begun
            .iter()
            .map(|(id, moving)| (id.clone(), moving.write(id)));
        self.log.begin(texts.collect()).await?;
        self.known().moving.extend(begun);
        Ok(())
    }

    async fn delete_through_bin(
        &self,
        connection: &mut Connection,
        folder: FolderRef<'_>,
        bin: &Holder,
        ready: Vec<(Uid, DeletionWork, Answer)>,
        numbers: &HashMap<Uid, u64>,
        (results, fault): (&mut Vec<(ServerId, DeletionResult)>, &mut Option<ImapError>),
    ) -> Result<(), ProviderError> {
        self.begin_deletion(bin, &ready, numbers).await?;
        let uids: UidSet = ready.iter().map(|(uid, ..)| *uid).collect();
        let moved = match connection.move_messages(folder, &uids, &bin.name).await {
            Ok(moved) => moved,
            // None was moved.
            Err(error) => return settle_deleted(Err(error), uids, ready, results, fault),
        };
        note_fault(fault, moved.error.as_ref());
        let why = moved.error.map(verdict);
        let mut binned = Vec::new();
        for (uid, one, there) in ready {
            let done = moved.done.iter().find(|(own, _)| *own == uid);
            let result = match done {
                Some((_, Some(place))) => {
                    let now = MessageAt {
                        folder: bin.token.clone(),
                        validity: place.validity,
                        uid: place.uid,
                    };
                    binned.push((one.server_id, now));
                    continue;
                }
                // It is in the bin, and nobody says under which number.
                Some((_, None)) => DeletionResult::Failing(None),
                // Somebody else was faster, by this very moment: where it is now, the next try finds out.
                None if moved.gone.contains(uid) => DeletionResult::Failing(None),
                None => match &why {
                    // Nobody knows; it stays in the queue and is looked at before it is tried again.
                    Some(Verdict::Trouble(_)) => continue,
                    Some(Verdict::Refused(reason, details)) if moved.left.contains(uid) => {
                        DeletionResult::Refused(*reason, details.clone(), there)
                    }
                    _ => DeletionResult::Failing(Some(there)),
                },
            };
            results.push((one.server_id, result));
        }
        self.delete_binned(connection, bin, binned, results, fault)
            .await?;
        match why {
            Some(Verdict::Trouble(error)) => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Deletes messages for good that my-mail put into the bin for that, each named as it was before.
    async fn delete_binned(
        &self,
        connection: &mut Connection,
        bin: &Holder,
        binned: Vec<(ServerId, MessageAt)>,
        results: &mut Vec<(ServerId, DeletionResult)>,
        fault: &mut Option<ImapError>,
    ) -> Result<(), ProviderError> {
        let Some(validity) = binned.first().map(|(_, now)| now.validity) else {
            return Ok(());
        };
        let folder = FolderRef {
            name: &bin.name,
            validity,
        };
        let uids = binned.iter().filter(|(_, now)| now.validity == validity);
        let uids: UidSet = uids.map(|(_, now)| now.uid).collect();
        let (acted, error) = match connection.delete_for_good(folder, &uids).await {
            Ok(mut acted) => {
                let error = acted.error.take();
                (acted, error)
            }
            Err(error) => (Acted::default(), Some(error)),
        };
        note_fault(fault, error.as_ref());
        let why = error.map(verdict);
        for (id, now) in binned {
            if now.validity == validity && acted.done.contains(now.uid) {
                results.push((id, DeletionResult::Gone));
            } else if !matches!(why, Some(Verdict::Trouble(_))) {
                // Also one that somebody took out of the bin this very moment: the next try looks for it.
                results.push((id, DeletionResult::Failing(None)));
            }
        }
        match why {
            Some(Verdict::Trouble(error)) => Err(error.into()),
            _ => Ok(()),
        }
    }

    /// Removes a draft of ours, by the bin. One that stays there is out of the user's way, and Gmail removes it in time.
    pub(super) async fn bin_draft(
        &self,
        connection: &mut Connection,
        labelled: &Labelled,
        name: &MailboxName,
        at: &MessageAt,
    ) -> OldDraft {
        let Some(bin) = labelled.holder_of(Some(Place::Bin)) else {
            return OldDraft::Left;
        };
        let folder = FolderRef {
            name,
            validity: at.validity,
        };
        let one = UidSet::from(at.uid);
        let moved = if at.folder == bin.token {
            Ok(Some(at.clone()))
        } else {
            match connection.move_messages(folder, &one, &bin.name).await {
                Ok(moved) if moved.gone.contains(at.uid) => return OldDraft::Gone,
                Ok(moved) => match moved.done.first() {
                    Some((_, place)) => Ok(place.map(|place| MessageAt {
                        folder: bin.token.clone(),
                        validity: place.validity,
                        uid: place.uid,
                    })),
                    None => return OldDraft::Left,
                },
                Err(error) => Err(error),
            }
        };
        let now = match moved {
            Ok(now) => now,
            Err(error) if ErrorKind::from(error.kind()) == ErrorKind::NotFound => {
                return OldDraft::Gone;
            }
            Err(error) => {
                tracing::debug!(%error, "an old draft is still there");
                return OldDraft::Left;
            }
        };
        if let Some(now) = now {
            let folder = FolderRef {
                name: &bin.name,
                validity: now.validity,
            };
            let deleted = connection
                .delete_for_good(folder, &UidSet::from(now.uid))
                .await;
            let error = deleted.map_or_else(Some, |acted| acted.error);
            if let Some(error) = error {
                tracing::debug!(%error, "an old draft stays in the bin");
            }
        }
        OldDraft::Removed
    }
}

/// Puts the labels of a move on messages in All Mail, or wherever they stay, and then takes the others off those that have them.
async fn put_and_take(
    connection: &mut Connection,
    labelled: &Labelled,
    folder: FolderRef<'_>,
    turn: Turn,
    of: &[Of],
    progress: &mut Progress,
) {
    let mut of = of.to_vec();
    progress.note(&of, &uids_of(&of), &Sent::Done);
    for (places, set) in [(turn.on, true), (turn.off, false)] {
        // What a message is, sent or a draft, no move changes; and the bin and Spam are folders.
        let labels: Vec<GmailLabel> = [Place::Inbox, Place::Snoozed]
            .into_iter()
            .filter(|place| places.contains(*place))
            .filter_map(|place| labelled.label_of(place))
            .collect();
        if labels.is_empty() || of.is_empty() {
            continue;
        }
        let acted = connection
            .change_labels(folder, &uids_of(&of), &labels, set)
            .await;
        progress.acted(&of, acted);
        of.retain(|key| progress.results.get(key) == Some(&Sent::Done));
    }
}
