//! What the user did to messages, on its way to the server.
//!
//! - **Only what was seen is done.** `OK` alone proves nothing. What the server says it did and did not do counts as a try
//!   ([`Sent::Failing`]), so that it is tried again after a pause, and ends. What nobody answered is [`Sent::Unknown`]; the store has it [asked for](ImapMailbox::ask)
//!   before anything about it is sent again.
//! - **Every change sets a state**, so doing it twice does no harm, but for one: a copy, which a server without `MOVE` makes of a
//!   message that moves. A move whose end nobody told is remembered ([`Moving`]), and the question after it
//!   finishes it: the original goes, and the message is where its copy is.
//!   When my-mail ends between the two, there are two, and never none. So the new folder is looked at before anything is
//!   copied there: a copy that is there already is not made again, and only its original goes.
//! - **A message that is not where it was is looked for by its `Message-ID`**: where it was being moved to, among what arrived
//!   there since. If that is not known any more, in all folders but the one with sent mail, which has a copy of everything
//!   that comes back from a list.
//! - **A `Message-ID` is a stranger's word**: anybody can send a mail with that of another. So the date the server received it
//!   and the size have to be the same as well ([`Identity`]), and only one message may be so. Where one of the name is there and that
//!   does not hold, the answer is that nobody knows, and nothing is changed. Before an original is taken away because its copy was
//!   found, their headers have to be the same too.
//! - **Nothing is deleted for good but by number**, in the folder it was just seen in, by `UID EXPUNGE`.
//! - **At Gmail, where labels are followed**, moves and categories are changes of labels (`relabel`), and a message is only asked for and looked for
//!   in the three folders that hold every message once.

use std::collections::{BTreeMap, HashMap};

use my_mail_imap::{
    Acted, Connection, Feature, Flag, Flags, FolderRef, GmailLabel, ImapError, Keyword,
    MailboxName, MessageRecord, Moved, NewPlace, Role, ServerReply, Uid, UidSet, UidValidity,
};
use my_mail_model::{
    CategoryName, FailureReason, FlagStatus, InternetId, ServerId, Timestamp, Whereabouts,
};
use my_mail_store::{
    Answer, DeletionResult, DeletionWork, MailFacts, MessageWork, SeenIn, Send, Sent,
};

use super::ids::{Mark, MessageAt, message_id};
use super::keep::newest_in;
use super::labelled::Labelled;
use super::moving::{Moving, pass_on};
use super::relabel::Relabelling;
use super::{ImapMailbox, Place, folders, ids, map, preview, validity_of};
use crate::changes::{Deleted, MessagesSent, Told};
use crate::error::{ErrorKind, ProviderError};

/// How many moves are remembered whose end nobody knows.
const MOST_MOVING: usize = 10_000;
/// How many folders are looked through for a message.
const MOST_SEARCHED: usize = 300;

/// By what a message is known again under another number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// Its `Message-ID`, which anybody can give to another message.
    pub internet_id: InternetId,
    /// When the server received it.
    pub received_at: Timestamp,
    /// Its size in bytes.
    pub size: u64,
}

impl Identity {
    /// That of a message; `None` for one without a `Message-ID`, which is never looked for.
    fn of(record: &MessageRecord) -> Option<Self> {
        let nowhere = ServerId::provisional(0);
        let placed = map::placed(&nowhere, UidValidity::new(1)?, record, None);
        Some(Self {
            internet_id: placed.internet_id?,
            received_at: placed.message.received_at,
            size: placed.message.size?,
        })
    }
}

impl From<MailFacts> for Identity {
    fn from(facts: MailFacts) -> Self {
        Self {
            internet_id: facts.internet_id,
            received_at: facts.received_at,
            size: facts.size,
        }
    }
}

/// What was found by an [`Identity`].
#[derive(Default)]
struct Hits {
    /// Those that are the same in everything.
    same: Vec<ServerId>,
    /// There are others that have only the name.
    others: bool,
    /// The server failed to say what is there.
    failed: bool,
}

impl Hits {
    fn add(&mut self, more: Self) {
        self.same.extend(more.same);
        self.others |= more.others;
        self.failed |= more.failed;
    }

    /// The message, or that it is not there, or that nobody can say.
    fn settle(mut self) -> Hit {
        match (self.same.pop(), self.same.is_empty()) {
            (Some(id), true) => Hit::Found(id),
            (None, _) if self.failed => Hit::Failed,
            (None, _) if !self.others => Hit::Nothing,
            _ => Hit::Doubt,
        }
    }
}

enum Hit {
    Found(ServerId),
    Nothing,
    /// Several are the same in everything, or one agrees in the name only.
    Doubt,
    /// The server did not say.
    Failed,
}

/// What a failure means for the change it stopped.
#[derive(Debug)]
pub(super) enum Verdict {
    /// The server says no.
    Refused(FailureReason, Option<String>),
    /// The server failed at this one.
    Failing,
    /// The folder has other numbers by now, or is not there: the message has to be looked for.
    Look,
    /// It is not about this change, or nobody knows what became of it.
    Trouble(ImapError),
}

/// The errors' texts name no one: the server's codes and our own words.
pub(super) fn verdict(error: ImapError) -> Verdict {
    let refused = |reason| Verdict::Refused(reason, Some(error.to_string()));
    match ErrorKind::from(error.kind()) {
        ErrorKind::CursorExpired | ErrorKind::NotFound => Verdict::Look,
        ErrorKind::AccessDenied => refused(FailureReason::NotAllowed),
        ErrorKind::QuotaExceeded => refused(FailureReason::MailboxFull),
        ErrorKind::AlreadyExists => refused(FailureReason::NameTaken),
        ErrorKind::Unsupported | ErrorKind::TooLarge => refused(FailureReason::Refused),
        _ => match error {
            // Busy or away: as with a connection that ends, that is no answer about the change, and no try.
            ImapError::Unavailable(ref reply) if reply.means_later() => Verdict::Trouble(error),
            ImapError::Refused(_) | ImapError::InvalidInput(_) => refused(FailureReason::Refused),
            // An answer that makes no sense, or a failure at this very step: others may well go on.
            ImapError::Unavailable(_) | ImapError::Incomplete | ImapError::Protocol(_) => {
                Verdict::Failing
            }
            error => Verdict::Trouble(error),
        },
    }
}

/// How many different messages the server fails at, and does nothing for any, before the rest are left for later.
const ENOUGH: usize = 20;

/// At what the server failed by a fault of its own, each asked for alone.
#[derive(Default)]
struct Faults {
    messages: Vec<ServerId>,
    error: Option<ImapError>,
    /// It spoke of a bug in itself, which says nothing about the message (RFC 5530), also at a command for several.
    bug: Option<ImapError>,
    /// It did something for a message.
    has_worked: bool,
}

impl Faults {
    fn are_enough(&self) -> bool {
        !self.has_worked && self.messages.len() >= ENOUGH
    }
}

/// Keeps the first failure of the server's own, at a change it did not say it is too busy for.
pub(super) fn note_fault(fault: &mut Option<ImapError>, error: Option<&ImapError>) {
    if let Some(ImapError::Unavailable(reply)) = error
        && !reply.means_later()
        && fault.is_none()
    {
        *fault = Some(ImapError::Unavailable(reply.clone()));
    }
}

/// A change: of which message, and which of its changes.
pub(super) type Of = (Uid, usize);

/// What belongs to messages, by their folder and its generation.
type ByFolder<T> = BTreeMap<(String, u32), (MessageAt, Vec<T>)>;

/// One command and what it is for.
type FlagCommand = (Flag, bool, Vec<Of>);

/// What the changes of messages in one folder have come to.
#[derive(Default)]
pub(super) struct Progress {
    /// By the message and which of its changes.
    pub(super) results: HashMap<Of, Sent>,
    pub(super) folder_gone: bool,
    /// The server failed at a change, and did not say that it is busy.
    pub(super) fault: Option<ImapError>,
    /// The connection or the account is in trouble: no other is begun.
    pub(super) stopped: Option<ImapError>,
    /// What was to be begun could not be written down, and was not begun.
    pub(super) unwritten: Option<ProviderError>,
}

impl Progress {
    /// The first that was not done says what became of a change that takes more than one command.
    pub(super) fn note(&mut self, of: &[Of], uids: &UidSet, sent: &Sent) {
        for key in of.iter().filter(|(uid, _)| uids.contains(*uid)) {
            let known = self.results.entry(*key).or_insert(Sent::Done);
            if *known == Sent::Done {
                *known = sent.clone();
            }
        }
    }

    /// What to say of a change that was not done, or of which nobody knows.
    fn failed(&mut self, error: Option<ImapError>) -> Sent {
        note_fault(&mut self.fault, error.as_ref());
        match error.map(verdict) {
            // As far as the server goes in one command.
            None | Some(Verdict::Look) => Sent::Unknown,
            Some(Verdict::Refused(reason, details)) => Sent::Refused(reason, details),
            Some(Verdict::Failing) => Sent::Failing,
            Some(Verdict::Trouble(error)) => {
                self.stopped.get_or_insert(error);
                Sent::Unknown
            }
        }
    }

    pub(super) fn acted(&mut self, of: &[Of], result: Result<Acted, ImapError>) {
        let acted = match result {
            Ok(acted) => acted,
            Err(error) => {
                let all = of.iter().map(|(uid, _)| *uid).collect();
                let sent = self.failed(Some(error));
                return self.note(of, &all, &sent);
            }
        };
        self.note(of, &acted.done, &Sent::Done);
        // Another program was faster: it is asked for, and what the user did follows it to where it is.
        self.note(of, &acted.gone, &Sent::Unknown);
        let is_none = acted.error.is_none();
        let sent = self.failed(acted.error);
        self.note(of, &acted.undone, &Sent::Failing);
        // A server that does nothing at all of what it is told would be told the same for ever.
        let is_stuck = is_none && acted.done.is_empty() && acted.gone.is_empty();
        // Those after the ones in doubt were not tried.
        let left = if is_stuck {
            &Sent::Failing
        } else if acted.unknown.is_empty() {
            &sent
        } else {
            &Sent::Unknown
        };
        self.note(of, &acted.left, left);
        let unknown = if is_none {
            Sent::Failing
        } else {
            doubtful(sent)
        };
        self.note(of, &acted.unknown, &unknown);
    }
}

/// A refusal of a command that may have done part of it is no refusal: it is asked about, and it counts as a try, so that it
/// ends.
fn doubtful(sent: Sent) -> Sent {
    match sent {
        Sent::Refused(..) => Sent::Failing,
        other => other,
    }
}

/// Changes of flags that are the same command for several messages.
#[derive(Default)]
struct Commands(Vec<FlagCommand>);

impl Commands {
    fn add(&mut self, flag: Flag, set: bool, of: Of) {
        let same = self
            .0
            .iter_mut()
            .find(|(known, to, _)| *known == flag && *to == set);
        match same {
            Some((.., all)) => all.push(of),
            None => self.0.push((flag, set, vec![of])),
        }
    }
}

impl ImapMailbox {
    /// Sends changes of messages. What ended it early is in the answer, beside what was done.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] from before anything was sent.
    pub async fn act(&self, work: Vec<MessageWork>) -> Result<MessagesSent, ProviderError> {
        self.act_by(work, false).await
    }

    /// The same for messages that are named by the folders they lie in, whatever the account is followed by: an import knows them so.
    pub(super) async fn act_in_folders(
        &self,
        work: Vec<MessageWork>,
    ) -> Result<MessagesSent, ProviderError> {
        self.act_by(work, true).await
    }

    async fn act_by(
        &self,
        work: Vec<MessageWork>,
        by_folders: bool,
    ) -> Result<MessagesSent, ProviderError> {
        let mut by_folder: ByFolder<usize> = BTreeMap::new();
        for (index, one) in work.iter().enumerate() {
            // An id of no message of this server is reported as unknown, and then said to be gone.
            if let Some(at) = MessageAt::read(&one.server_id) {
                let key = (at.folder.as_str().to_owned(), at.validity.get());
                let group = by_folder.entry(key).or_insert_with(|| (at, Vec::new()));
                group.1.push(index);
            }
        }
        let mut results: HashMap<usize, Vec<Sent>> = HashMap::new();
        let mut sent = MessagesSent::default();
        let mut faults = Faults::default();
        for (at, indexes) in self.apart(by_folder, |&index| work[index].server_id.clone()) {
            let mut messages = Vec::with_capacity(indexes.len());
            for &index in &indexes {
                if let Some(at) = MessageAt::read(&work[index].server_id) {
                    messages.push((at.uid, &work[index]));
                }
            }
            let progress = match self.act_in(&at, &messages, by_folders).await {
                Ok(progress) => progress,
                // Nothing at all was sent yet, so the store needs to ask nothing.
                Err(error) if results.is_empty() => return Err(error),
                Err(error) => {
                    sent.stopped = Some(error);
                    break;
                }
            };
            let mut failed = Vec::new();
            for (&index, (uid, one)) in indexes.iter().zip(&messages) {
                let of_one: Vec<Sent> = (0..one.sends.len())
                    .map(|change| {
                        let result = progress.results.get(&(*uid, change));
                        result.cloned().unwrap_or(Sent::Unknown)
                    })
                    .collect();
                faults.has_worked |= of_one
                    .iter()
                    .any(|result| matches!(result, Sent::Done | Sent::Moved(_)));
                if of_one.contains(&Sent::Failing) {
                    failed.push(one.server_id.clone());
                }
                results.insert(index, of_one);
            }
            self.sort_out(&mut faults, progress.fault, failed, indexes.len());
            sent.folder_gone |= progress.folder_gone;
            if let Some(error) = progress.stopped.map(Into::into).or(progress.unwritten) {
                sent.stopped = Some(error);
                break;
            }
            if faults.are_enough() {
                break;
            }
        }
        sent.report = work
            .into_iter()
            .enumerate()
            .map(|(index, one)| {
                let unsent = vec![Sent::Unknown; one.sends.len()];
                (one, results.remove(&index).unwrap_or(unsent))
            })
            .collect();
        if let Some(error) = self.outage(faults) {
            for (_, results) in &mut sent.report {
                for result in results.iter_mut().filter(|one| **one == Sent::Failing) {
                    *result = Sent::Unknown;
                }
            }
            sent.stopped.get_or_insert_with(|| error.into());
        }
        Ok(sent)
    }

    /// The groups, but each of the messages that have to go alone in one of its own, after the others.
    fn apart<T>(
        &self,
        groups: ByFolder<T>,
        id: impl Fn(&T) -> ServerId,
    ) -> Vec<(MessageAt, Vec<T>)> {
        let known = self.known();
        let mut together = Vec::new();
        let mut alone = Vec::new();
        for (at, all) in groups.into_values() {
            let (ones, rest): (Vec<T>, Vec<T>) = all
                .into_iter()
                .partition(|one| known.alone.contains(&id(one)));
            alone.extend(ones.into_iter().map(|one| (at.clone(), vec![one])));
            if !rest.is_empty() {
                together.push((at, rest));
            }
        }
        together.extend(alone);
        together
    }

    /// Notes what the server failed at. A command for several says nothing about any one of them.
    fn sort_out(
        &self,
        faults: &mut Faults,
        fault: Option<ImapError>,
        failed: Vec<ServerId>,
        of: usize,
    ) {
        let Some(error) = fault else {
            return;
        };
        if let ImapError::Unavailable(reply) = &error
            && reply.code() == Some("SERVERBUG")
        {
            faults.bug = Some(ImapError::Unavailable(reply.clone()));
        }
        if of == 1 {
            faults.messages.extend(failed);
            faults.error.get_or_insert(error);
            return;
        }
        let mut known = self.known();
        if known.alone.len() + failed.len() > MOST_MOVING {
            known.alone.clear();
        }
        known.alone.extend(failed);
    }

    /// What is wrong with the server, when its failures are its own trouble and not that of the messages: it did nothing for any message,
    /// and failed at different ones one after another, this time and the time before, or spoke of a bug in itself. A limit or damaged data
    /// can be about one message for good, so that one alone is the reason itself.
    fn outage(&self, faults: Faults) -> Option<ImapError> {
        let mut known = self.known();
        if faults.has_worked {
            known.failed_at = None;
            return None;
        }
        let Some(first) = faults.messages.first() else {
            return faults.bug;
        };
        let last = known.failed_at.replace(first.clone());
        // One and the same under another number is not another one.
        let is_other = |one: &ServerId| {
            let both = MessageAt::read(first).zip(MessageAt::read(one));
            both.is_some_and(|(first, one)| first.is(&one) == Some(false))
        };
        let is_outage = faults.messages.iter().any(is_other) || last.as_ref().is_some_and(is_other);
        faults.bug.or(faults.error.filter(|_| is_outage))
    }

    /// The changes of messages in one folder: everything but the moves first.
    async fn act_in(
        &self,
        at: &MessageAt,
        messages: &[(Uid, &MessageWork)],
        by_folders: bool,
    ) -> Result<Progress, ProviderError> {
        let mut progress = Progress::default();
        let labelled = if by_folders {
            None
        } else {
            self.labelled_now().await?
        };
        let labelled = labelled.as_deref();
        if labelled.is_some_and(|labelled| labelled.holder(&at.folder).is_none()) {
            // From before the labels were followed. Nothing is reported, so it is asked for, and has its id of now afterwards.
            return Ok(progress);
        }
        let place = self.place(&at.folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let folder = FolderRef {
            name: &place.name,
            validity: at.validity,
        };
        let mut commands = Commands::default();
        let mut categories: Vec<(Uid, usize, &[CategoryName])> = Vec::new();
        let mut moves: Vec<(&ServerId, Vec<Of>)> = Vec::new();
        let mut relabelling = Relabelling::default();
        for (uid, work) in messages {
            for (index, send) in work.sends.iter().enumerate() {
                let of = (*uid, index);
                if let Some(labelled) = labelled
                    && relabelling.takes(labelled, send, of, &mut progress)
                {
                    continue;
                }
                match send {
                    Send::Read(read) => commands.add(Flag::Seen, *read, of),
                    // There is no "done" and there are no days at such a server.
                    Send::Flag { status, .. } => {
                        commands.add(Flag::Flagged, *status == FlagStatus::Flagged, of);
                    }
                    Send::Focus(_) => {
                        let no = Sent::Refused(FailureReason::Refused, None);
                        progress.results.insert(of, no);
                    }
                    Send::Categories { all, .. } => categories.push((*uid, index, all)),
                    Send::Move { server_id, .. } => {
                        match moves.iter_mut().find(|(target, _)| *target == server_id) {
                            Some((_, all)) => all.push(of),
                            None => moves.push((server_id, vec![of])),
                        }
                    }
                }
            }
        }
        if !categories.is_empty() {
            keywords(
                &mut connection,
                folder,
                &categories,
                &mut commands,
                &mut progress,
            )
            .await;
        }
        for (flag, set, of) in commands.0 {
            let uids = of.iter().map(|(uid, _)| *uid).collect();
            if progress.stopped.is_some() {
                progress.note(&of, &uids, &Sent::Unknown);
                continue;
            }
            let acted = connection.change_flags(folder, &uids, &[flag], set).await;
            progress.acted(&of, acted);
        }
        if let Some(labelled) = labelled {
            self.relabel(
                &mut connection,
                labelled,
                at,
                folder,
                relabelling,
                &mut progress,
            )
            .await;
        }
        for (target, of) in moves {
            if progress.stopped.is_some() || progress.unwritten.is_some() {
                return Ok(progress);
            }
            self.move_to(&mut connection, at, folder, target, &of, &mut progress)
                .await;
        }
        Ok(progress)
    }

    /// Moves messages of one folder to one other.
    pub(super) async fn move_to(
        &self,
        connection: &mut Connection,
        at: &MessageAt,
        folder: FolderRef<'_>,
        target: &ServerId,
        of: &[Of],
        progress: &mut Progress,
    ) {
        let uids: UidSet = of.iter().map(|(uid, _)| *uid).collect();
        if *target == at.folder {
            return put_away(connection, folder, of, &uids, progress).await;
        }
        let Ok(to) = self.place(target) else {
            // It was made or renamed a moment ago, and the paths come with the next round.
            return progress.note(of, &uids, &Sent::Failing);
        };
        let going = Going {
            at,
            folder,
            target,
            to: &to.name,
            of,
        };
        let (uids, flags) = match self
            .look_first(connection, &going, uids.clone(), progress)
            .await
        {
            Ok((rest, _))
                if rest.is_empty()
                    || progress.stopped.is_some()
                    || progress.unwritten.is_some() =>
            {
                return progress.note(of, &rest, &Sent::Unknown);
            }
            Ok(rest) => rest,
            Err(error) => return not_moved(connection, &going, &uids, error, progress).await,
        };
        let (since, names) = match begin(connection, folder, &to.name, &uids).await {
            Ok(begun) => begun,
            Err(error) => {
                return not_moved(connection, &going, &uids, error, progress).await;
            }
        };
        self.remember(&going, &uids, since, &flags);
        if !connection.can(Feature::Move)
            && let Err(error) = self.write_down(&going, &uids).await
        {
            for uid in uids.iter() {
                self.known().moving.remove(&going.id(uid));
            }
            progress.unwritten = Some(error);
            return progress.note(of, &uids, &Sent::Unknown);
        }
        match connection.move_messages(folder, &uids, &to.name).await {
            Ok(moved) => {
                self.moved(connection, &going, moved, since, &names, progress)
                    .await;
            }
            Err(error) => not_moved(connection, &going, &uids, error, progress).await,
        }
    }

    /// Before messages are copied: an earlier try may have copied them, of which nothing is remembered after a new start. A copy
    /// that is there is not made again; its original goes. Gives those that are still to be copied, and how they are marked.
    async fn look_first(
        &self,
        connection: &mut Connection,
        going: &Going<'_>,
        uids: UidSet,
        progress: &mut Progress,
    ) -> Result<(UidSet, HashMap<Uid, Flags>), ImapError> {
        if connection.can(Feature::Move) {
            return Ok((uids, HashMap::new()));
        }
        let ids: Vec<ServerId> = uids.iter().map(|uid| going.id(uid)).collect();
        if let Err(error) = self.take_up(ids).await {
            progress.unwritten = Some(error);
            return Ok((uids, HashMap::new()));
        }
        let (records, _) = read(connection, going.folder, &uids).await?;
        let mut halves = HashMap::new();
        let mut doubts = UidSet::new();
        for record in &records {
            let id = going.id(record.uid);
            // Somebody asked what became of it: then it is certain that an earlier try may have left a copy.
            let was_asked = self.known().asked.contains(&id);
            let begun = self.known().moving.get(&id).cloned();
            let begun = begun.filter(|begun| begun.target == *going.target);
            let since = begun.as_ref().and_then(|begun| begun.since);
            let hit = match copy_of(connection, going.target, going.to, record, since).await {
                Ok(hits) => hits.settle(),
                Err(error) if was_asked => return Err(error),
                // The move itself says what is wrong with the folder.
                Err(_) => continue,
            };
            match hit {
                Hit::Found(copy) => {
                    let then = begun.as_ref().and_then(|begun| begun.flags.as_ref());
                    if pass_on(connection, going.to, &copy, &record.flags, then).await? {
                        halves.insert(record.uid, copy);
                    } else {
                        doubts = doubts.union(&UidSet::from(record.uid));
                    }
                }
                // Both stay, and it counts as a try, so that it ends.
                Hit::Doubt | Hit::Failed if was_asked => {
                    doubts = doubts.union(&UidSet::from(record.uid));
                }
                Hit::Doubt | Hit::Failed | Hit::Nothing => {
                    self.known().asked.remove(&id);
                }
            }
        }
        progress.note(going.of, &doubts, &Sent::Failing);
        let found: UidSet = halves.keys().copied().collect();
        if !halves.is_empty() {
            {
                let mut known = self.known();
                for (uid, copy) in &halves {
                    let id = going.id(*uid);
                    known.asked.remove(&id);
                    let moving = known.moving.entry(id);
                    let new = || Moving::new(going.target.clone(), None, None);
                    let moving = moving.or_insert_with(new);
                    if moving.target != *going.target {
                        *moving = new();
                    }
                    moving.copied = Some(copy.clone());
                }
            }
            self.finish(connection, going, &halves, progress).await;
        }
        let flags = records.into_iter().map(|record| (record.uid, record.flags));
        Ok((uids.difference(&doubts).difference(&found), flags.collect()))
    }

    fn remember(
        &self,
        going: &Going<'_>,
        uids: &UidSet,
        since: Option<Mark>,
        flags: &HashMap<Uid, Flags>,
    ) {
        let mut known = self.known();
        if known.moving.len() + going.of.len() > MOST_MOVING {
            known.moving.clear();
        }
        for uid in uids.iter() {
            let moving = Moving::new(going.target.clone(), since, flags.get(&uid).cloned());
            known.moving.insert(going.id(uid), moving);
        }
    }

    /// Writes down what [`Self::remember`] keeps of these, before anything is copied.
    async fn write_down(&self, going: &Going<'_>, uids: &UidSet) -> Result<(), ProviderError> {
        let moves = {
            let known = self.known();
            let moves = uids.iter().filter_map(|uid| {
                let id = going.id(uid);
                let text = known.moving.get(&id)?.write(&id);
                Some((id, text))
            });
            moves.collect()
        };
        self.log.begin(moves).await
    }

    /// Takes up again what an earlier start of my-mail wrote down of these messages.
    pub(super) async fn take_up(&self, ids: Vec<ServerId>) -> Result<(), ProviderError> {
        let mut unknown = ids;
        unknown.retain(|id| !self.known().moving.contains_key(id));
        let begun = self.log.begun(unknown).await?;
        let mut known = self.known();
        for (id, moving) in begun {
            known.moving.entry(id).or_insert(moving);
        }
        Ok(())
    }

    /// Notes what a move did, and finishes what it left half done.
    async fn moved(
        &self,
        connection: &mut Connection,
        going: &Going<'_>,
        moved: Moved,
        since: Option<Mark>,
        names: &HashMap<Uid, Identity>,
        progress: &mut Progress,
    ) {
        let of = going.of;
        let mut unnamed = UidSet::new();
        for &(uid, place) in &moved.done {
            if let Some(place) = place {
                self.known().moving.remove(&going.id(uid));
                let new = Sent::Moved(going.new_id(place));
                progress.note(of, &UidSet::from(uid), &new);
            } else {
                unnamed = unnamed.union(&UidSet::from(uid));
            }
        }
        // Not there any more: moved by somebody else, or by a request nobody answered. It is asked for.
        progress.note(of, &moved.gone, &Sent::Unknown);
        // They are where they were. Of a copy there may be one all the same: then no other is made.
        progress.note(of, &moved.undone, &Sent::Failing);
        for uid in moved.undone.iter() {
            let id = going.id(uid);
            let mut known = self.known();
            if connection.can(Feature::Move) {
                known.moving.remove(&id);
            } else {
                known.asked.insert(id);
            }
        }
        let is_stuck = moved.done.is_empty() && moved.copied.is_empty() && moved.gone.is_empty();
        let mut halves = HashMap::new();
        for (uid, place) in moved.copied {
            let new = place.map(|place| going.new_id(place));
            if let Some(moving) = self.known().moving.get_mut(&going.id(uid)) {
                moving.copied.clone_from(&new);
            }
            match new {
                Some(new) => {
                    halves.insert(uid, new);
                }
                // The question finds the copy.
                None => progress.note(of, &UidSet::from(uid), &Sent::Failing),
            }
        }
        let undone = moved.left.union(&moved.unknown);
        match moved.error {
            Some(error) if !undone.is_empty() => {
                progress.note(of, &moved.unknown, &doubtful_of(&error));
                not_moved(connection, going, &moved.left, error, progress).await;
            }
            // It is about the originals of copies, which are tried once more below.
            Some(error) => {
                progress.failed(Some(error));
            }
            None if is_stuck => progress.note(of, &moved.left, &Sent::Failing),
            None => progress.note(of, &moved.left, &Sent::Unknown),
        }
        progress.note(of, &moved.unknown, &Sent::Unknown);
        if progress.stopped.is_some() {
            progress.note(of, &halves.keys().copied().collect(), &Sent::Unknown);
            return progress.note(of, &unnamed, &Sent::Unknown);
        }
        if !halves.is_empty() {
            self.finish(connection, going, &halves, progress).await;
        }
        for uid in unnamed.iter() {
            let sent = match names.get(&uid) {
                Some(who) => {
                    let hits = find(connection, going.target, going.to, who, since).await;
                    match hits.map(Hits::settle) {
                        Ok(Hit::Found(new)) => Sent::Moved(new),
                        // It is there among others like it; the sync brings it as a new message.
                        Ok(Hit::Doubt) => Sent::Done,
                        // `OK` proves nothing, and it did not arrive: it is asked for.
                        Ok(Hit::Nothing | Hit::Failed) => Sent::Unknown,
                        Err(error) => {
                            // Nobody looked, so nobody knows; what kept us from looking may end the sending.
                            progress.failed(Some(error));
                            Sent::Unknown
                        }
                    }
                }
                // It was there a moment ago, and nothing would find it again.
                None => Sent::Done,
            };
            if sent != Sent::Unknown {
                self.known().moving.remove(&going.id(uid));
            }
            progress.note(of, &UidSet::from(uid), &sent);
        }
    }

    /// Takes away the originals of messages whose copies are in their new folder.
    async fn finish(
        &self,
        connection: &mut Connection,
        going: &Going<'_>,
        halves: &HashMap<Uid, ServerId>,
        progress: &mut Progress,
    ) {
        let uids: UidSet = halves.keys().copied().collect();
        let acted = match connection.finish_move(going.folder, &uids).await {
            Ok(acted) => acted,
            Err(error) => Acted {
                left: uids.clone(),
                error: Some(error),
                ..Acted::default()
            },
        };
        // One that is not there any more needs no removal.
        let finished = acted.done.union(&acted.gone);
        for (uid, copy) in halves.iter().filter(|(uid, _)| finished.contains(**uid)) {
            self.known().moving.remove(&going.id(*uid));
            let new = Sent::Moved(copy.clone());
            progress.note(going.of, &UidSet::from(*uid), &new);
        }
        let rest = uids.difference(&finished);
        if !rest.is_empty() {
            // The copy is there, so this is never a move that was refused. The question finishes it.
            let sent = match acted.error {
                None => Sent::Failing,
                error => doubtful(progress.failed(error)),
            };
            progress.note(going.of, &rest, &sent);
        }
    }

    /// How the server has these messages now, each with what is known of it: one that is not where it was is looked for by that.
    /// [`Told::NotFound`] for one that cannot be told from another, [`Told::Nothing`] for one the server fails to describe.
    ///
    /// A message that was being moved by a copy, of which the copy is there, is where the copy is: its original is taken away.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] that is about more than one message.
    pub async fn ask(
        &self,
        ids: Vec<(ServerId, Option<Identity>)>,
    ) -> Result<Vec<(ServerId, Told)>, ProviderError> {
        self.take_up(ids.iter().map(|(id, _)| id.clone()).collect())
            .await?;
        let mut answers: HashMap<ServerId, Told> = HashMap::new();
        let mut groups: ByFolder<Asked> = BTreeMap::new();
        for (id, who) in &ids {
            let Some(at) = MessageAt::read(id) else {
                answers.insert(id.clone(), Told::Is(Answer::Gone));
                continue;
            };
            let key = (at.folder.as_str().to_owned(), at.validity.get());
            let asked = Asked {
                id: id.clone(),
                uid: at.uid,
                who: who.clone(),
                was_renumbered: false,
                marked: None,
            };
            let group = groups.entry(key).or_insert_with(|| (at, Vec::new()));
            group.1.push(asked);
        }
        let labelled = self.labelled_now().await?;
        let labelled = labelled.as_deref();
        let mut lost = Vec::new();
        for (at, asked) in groups.into_values() {
            if let Some(labelled) = labelled
                && labelled.holder(&at.folder).is_none()
            {
                lost.extend(
                    self.ask_by_number(labelled, &at, asked, &mut answers)
                        .await?,
                );
                continue;
            }
            let place = self.place(&at.folder)?;
            let mut connection = self.connection_for(&place.name).await?;
            lost.extend(
                self.ask_there(&mut connection, &at, &place, asked, &mut answers)
                    .await?,
            );
        }
        if !lost.is_empty() {
            let mut connection = self.connection().await?;
            self.look_for(&mut connection, lost, &mut answers).await?;
        }
        Ok(ids
            .into_iter()
            .map(|(id, _)| {
                let answer = answers.remove(&id).unwrap_or(Told::Nothing);
                (id, answer)
            })
            .collect())
    }

    /// Asks for messages by ids from before the labels were followed: by the folder of a label. Gmail has the same number for a message in every
    /// folder, so nothing is compared, and the answer has the id of now. Gives those that are not there.
    async fn ask_by_number(
        &self,
        labelled: &Labelled,
        at: &MessageAt,
        mut asked: Vec<Asked>,
        answers: &mut HashMap<ServerId, Told>,
    ) -> Result<Vec<Asked>, ProviderError> {
        // The folder of a label is in no list of ours any more, and its messages are found by what they are.
        let Some(place) = self
            .place(&at.folder)
            .ok()
            .filter(|place| place.holds_messages)
        else {
            return Ok(asked);
        };
        let folder = FolderRef {
            name: &place.name,
            validity: at.validity,
        };
        let uids: UidSet = asked.iter().map(|one| one.uid).collect();
        let mut connection = self.connection_for(&place.name).await?;
        let called = self.called(&mut connection, labelled, folder, &uids);
        let called = match called.await {
            Ok(called) => called,
            Err(ImapError::Renumbered { .. }) => {
                for one in &mut asked {
                    one.was_renumbered = true;
                }
                return Ok(asked);
            }
            Err(ImapError::NotFound(_)) => return Ok(asked),
            Err(error) => return Err(error.into()),
        };
        let mut lost = Vec::new();
        let mut by_holder: ByFolder<(ServerId, Asked)> = BTreeMap::new();
        for one in asked {
            let Some(now) = called.get(&one.uid) else {
                lost.push(one);
                continue;
            };
            let Some((now, at)) = now
                .as_ref()
                .and_then(|now| Some((now, MessageAt::read(now)?)))
            else {
                // It is there. Where, is asked again.
                answers.insert(one.id, Told::Nothing);
                continue;
            };
            let key = (at.folder.as_str().to_owned(), at.validity.get());
            let renamed = Asked {
                id: now.clone(),
                uid: at.uid,
                ..one
            };
            let group = by_holder.entry(key).or_insert_with(|| (at, Vec::new()));
            group.1.push((one.id, renamed));
        }
        for (at, asked) in by_holder.into_values() {
            let place = self.place(&at.folder)?;
            let (before, asked): (Vec<_>, Vec<_>) = asked
                .into_iter()
                .map(|(before, one)| ((before, one.id.clone()), one))
                .unzip();
            let mut told = HashMap::new();
            // One that went this very moment is asked for again.
            self.ask_there(&mut connection, &at, &place, asked, &mut told)
                .await?;
            for (before, now) in before {
                let answer = told.get(&now).cloned().unwrap_or(Told::Nothing);
                answers.insert(before, answer);
            }
        }
        Ok(lost)
    }

    /// Asks for messages where they were. Gives those that are not there.
    async fn ask_there(
        &self,
        connection: &mut Connection,
        at: &MessageAt,
        place: &Place,
        mut asked: Vec<Asked>,
        answers: &mut HashMap<ServerId, Told>,
    ) -> Result<Vec<Asked>, ProviderError> {
        let folder = FolderRef {
            name: &place.name,
            validity: at.validity,
        };
        let uids: UidSet = asked.iter().map(|one| one.uid).collect();
        let (records, unreadable) = match read(connection, folder, &uids).await {
            Ok(found) => found,
            Err(ImapError::Renumbered { .. }) => {
                for one in &mut asked {
                    one.was_renumbered = true;
                }
                return Ok(asked);
            }
            // The folder went, and its messages with it or not.
            Err(ImapError::NotFound(_)) => return Ok(asked),
            Err(error) => return Err(error.into()),
        };
        let mut lost = Vec::new();
        let mut here = Vec::new();
        for one in asked {
            let record = records.iter().find(|record| record.uid == one.uid);
            match record {
                None if unreadable.contains(one.uid) => {
                    answers.insert(one.id, Told::Nothing);
                }
                None => lost.push(one),
                Some(record) => match self.finish_copy(connection, folder, &one, record).await? {
                    Copy::There(copy) => {
                        // Numbered anew just now: the next question finds it by what it is.
                        let answer = self.answer_at(connection, &copy).await?;
                        answers.insert(one.id, answer.unwrap_or(Told::Nothing));
                    }
                    Copy::Unsure(told) => {
                        answers.insert(one.id, told);
                    }
                    Copy::None if record.flags.deleted => lost.push(Asked {
                        marked: Some(Box::new(record.clone())),
                        ..one
                    }),
                    Copy::None => here.push((one.id, record)),
                },
            }
        }
        let shown: Vec<MessageRecord> = here.iter().map(|(_, record)| (*record).clone()).collect();
        let words = preview::of(connection, folder, &shown).await?;
        let labelled = self.labelled(connection).await?;
        for (id, record) in here {
            let words = words.get(&record.uid);
            let Some(answer) = there(labelled.as_deref(), at, record, words) else {
                answers.insert(id, Told::Nothing);
                continue;
            };
            if !connection.can(Feature::Move) {
                let mut known = self.known();
                if known.asked.len() >= MOST_MOVING {
                    known.asked.clear();
                }
                known.asked.insert(id.clone());
            }
            answers.insert(id, Told::Is(answer));
        }
        Ok(lost)
    }

    /// A message is where it was, though it was being moved: at a server that copies, the copy can be there. Then the move is
    /// finished.
    async fn finish_copy(
        &self,
        connection: &mut Connection,
        folder: FolderRef<'_>,
        asked: &Asked,
        record: &MessageRecord,
    ) -> Result<Copy, ProviderError> {
        if self.is_labelled() {
            // Gmail moves in one step, and nothing is ever removed from All Mail.
            self.known().moving.remove(&asked.id);
            return Ok(Copy::None);
        }
        let Some(moving) = self.known().moving.get(&asked.id).cloned() else {
            return Ok(Copy::None);
        };
        let seen = match &moving.copied {
            Some(copy) => match self.answer_at(connection, copy).await {
                Ok(seen) => seen.map(|told| (copy, told)),
                // Its folder is not there any more.
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    Some((copy, Told::Is(Answer::Gone)))
                }
                Err(error) => return Err(error),
            },
            None => None,
        };
        let copy = match seen {
            // The server said so, and it is still there.
            Some((copy, Told::Is(Answer::There(..)))) => Some(copy.clone()),
            // Somebody took it away meanwhile: the original is the only one.
            Some((_, Told::Is(Answer::Gone))) => None,
            Some(_) => return Ok(Copy::Unsure(Told::Nothing)),
            // Nothing was said, or it has another number by now: it is looked for by what it is.
            // It was not moved, and a move is all there is.
            None if connection.can(Feature::Move) => None,
            None => match self.place(&moving.target) {
                // The only "copy" there would be the message itself.
                Ok(to) if to.name == *folder.name => None,
                Ok(to) => {
                    let target = &moving.target;
                    let hits = copy_of(connection, target, &to.name, record, moving.since).await;
                    match found_in(hits)?.settle() {
                        Hit::Found(copy) => Some(copy),
                        Hit::Nothing => None,
                        Hit::Doubt => return Ok(Copy::Unsure(Told::NotFound)),
                        Hit::Failed => return Ok(Copy::Unsure(Told::Nothing)),
                    }
                }
                Err(_) => None,
            },
        };
        let Some(copy) = copy else {
            self.known().moving.remove(&asked.id);
            return Ok(Copy::None);
        };
        if let Some(moving) = self.known().moving.get_mut(&asked.id) {
            moving.copied = Some(copy.clone());
        }
        let to = self.place(&moving.target)?;
        let then = moving.flags.as_ref();
        if !pass_on(connection, &to.name, &copy, &record.flags, then).await? {
            return Ok(Copy::Unsure(Told::Nothing));
        }
        let acted = connection
            .finish_move(folder, &UidSet::from(asked.uid))
            .await?;
        if acted.done.contains(asked.uid) || acted.gone.contains(asked.uid) {
            self.known().moving.remove(&asked.id);
            return Ok(Copy::There(copy));
        }
        match acted.error.map(verdict) {
            Some(Verdict::Trouble(error)) => Err(error.into()),
            _ => Ok(Copy::Unsure(Told::Nothing)),
        }
    }

    /// Looks for messages that are not where they were.
    async fn look_for(
        &self,
        connection: &mut Connection,
        lost: Vec<Asked>,
        answers: &mut HashMap<ServerId, Told>,
    ) -> Result<(), ProviderError> {
        let mut anywhere: Vec<(Asked, Identity, Hits)> = Vec::new();
        for one in lost {
            let moving = self.known().moving.get(&one.id).cloned();
            if moving.is_some() && one.was_renumbered && !connection.can(Feature::Move) {
                // A move by a copy, whose original can still be there under another number.
                let original = self.original_of(connection, &one, moving.as_ref()).await?;
                if let Some(told) = original {
                    self.answered(answers, one.id, told);
                    continue;
                }
            }
            if let Some(copy) = moving.as_ref().and_then(|moving| moving.copied.clone())
                && let Some(answer) = self.answer_at(connection, &copy).await?
            {
                self.answered(answers, one.id, answer);
                continue;
            }
            let Some(who) = one.who.clone() else {
                // Nothing to know it by. It is gone from there; if it is somewhere else, the sync brings it.
                self.answered(answers, one.id, Told::Is(Answer::Gone));
                continue;
            };
            if let Some(moving) = moving
                && let Ok(to) = self.place(&moving.target)
            {
                let target = &moving.target;
                let hits = found_in(find(connection, target, &to.name, &who, moving.since).await)?;
                match hits.settle() {
                    Hit::Found(new) => {
                        let answer = self.answer_at(connection, &new).await?;
                        let answer = answer.unwrap_or(Told::Nothing);
                        self.answered(answers, one.id, answer);
                        continue;
                    }
                    // What is known of the move is kept for the next time.
                    Hit::Doubt => {
                        answers.insert(one.id, Told::NotFound);
                        continue;
                    }
                    Hit::Failed => {
                        answers.insert(one.id, Told::Nothing);
                        continue;
                    }
                    Hit::Nothing => {}
                }
            }
            anywhere.push((one, who, Hits::default()));
        }
        if anywhere.is_empty() {
            return Ok(());
        }
        for (token, name, is_sent) in self.places_to_look(connection).await? {
            for (asked, who, hits) in &mut anywhere {
                let was_here = MessageAt::read(&asked.id).is_some_and(|at| at.folder == token);
                let skips = if was_here {
                    !asked.was_renumbered
                } else {
                    is_sent
                };
                if skips {
                    continue;
                }
                let more = match &asked.marked {
                    // The message itself is at hand, which says more than what is known of it.
                    Some(record) => copy_of(connection, &token, &name, record, None).await,
                    None => find(connection, &token, &name, who, None).await,
                };
                hits.add(found_in(more)?);
            }
        }
        for (asked, _, hits) in anywhere {
            let answer = match hits.settle() {
                Hit::Found(id) => {
                    let answer = self.answer_at(connection, &id).await?;
                    let answer = answer.unwrap_or(Told::Nothing);
                    if asked.marked.is_some() && matches!(answer, Told::Is(Answer::There(..))) {
                        self.clear_away(connection, &asked).await?;
                    }
                    answer
                }
                Hit::Nothing => Told::Is(Answer::Gone),
                Hit::Doubt => Told::NotFound,
                Hit::Failed => Told::Nothing,
            };
            self.answered(answers, asked.id, answer);
        }
        Ok(())
    }

    /// The folders a message can have come into, and whether it is that of sent mail: every one that has mail of its own, or, where labels are
    /// followed, those that hold every message once.
    async fn places_to_look(
        &self,
        connection: &mut Connection,
    ) -> Result<Vec<(ServerId, MailboxName, bool)>, ProviderError> {
        if let Some(labelled) = self.labelled(connection).await? {
            let holders = labelled.holders().iter();
            return Ok(holders
                .map(|holder| (holder.token.clone(), holder.name.clone(), false))
                .collect());
        }
        let mut folders = connection.folders().await?;
        // Those with a role first, should there be more than can be looked through.
        folders.sort_by_key(|folder| !(folder.name.is_inbox() || folder.role.is_some()));
        let below_inbox = folders::is_inbox_the_top(connection, &folders).await?;
        let sent = folders::sent_folder(&folders, below_inbox);
        Ok(folders
            .iter()
            .take(MOST_SEARCHED)
            .filter(|folder| folder.selectable && !folders::is_view(folder))
            .filter_map(|folder| {
                let token = self.paths.token(&ids::path_of(folder)?)?;
                let is_sent = sent.as_ref() == Some(&folder.name);
                Some((token, folder.name.clone(), is_sent))
            })
            .collect())
    }

    /// The original of a message that was being copied away, in its folder that was numbered anew; `None` when it is not there, or
    /// not to be told from others. A copy of it that was made ends the move, as if the folder were numbered as before: the user may
    /// want it back where it was by now, and then nobody would look for the copy again.
    async fn original_of(
        &self,
        connection: &mut Connection,
        asked: &Asked,
        moving: Option<&Moving>,
    ) -> Result<Option<Told>, ProviderError> {
        let (Some(at), Some(who)) = (MessageAt::read(&asked.id), &asked.who) else {
            return Ok(None);
        };
        let place = self.place(&at.folder)?;
        let hits = found_in(find(connection, &at.folder, &place.name, who, None).await)?;
        let id = match hits.settle() {
            Hit::Found(id) => id,
            Hit::Failed => return Ok(Some(Told::Nothing)),
            Hit::Nothing | Hit::Doubt => return Ok(None),
        };
        let Some(at) = MessageAt::read(&id) else {
            return Ok(None);
        };
        if let Some(moving) = moving {
            self.known().moving.insert(id.clone(), moving.clone());
        }
        let one = Asked {
            id: id.clone(),
            uid: at.uid,
            who: asked.who.clone(),
            was_renumbered: false,
            marked: None,
        };
        let mut answers = HashMap::new();
        self.ask_there(connection, &at, &place, vec![one], &mut answers)
            .await?;
        // Gone or numbered anew just now: the next question says so.
        Ok(Some(answers.remove(&id).unwrap_or(Told::Nothing)))
    }

    /// Finishes a move that ended between the mark and the removal: its original goes, where the server can remove one alone.
    async fn clear_away(
        &self,
        connection: &mut Connection,
        asked: &Asked,
    ) -> Result<(), ProviderError> {
        let is_possible = connection.can(Feature::UidPlus) && !self.is_labelled();
        let Some(at) = MessageAt::read(&asked.id).filter(|_| is_possible) else {
            return Ok(());
        };
        let place = self.place(&at.folder)?;
        let folder = FolderRef {
            name: &place.name,
            validity: at.validity,
        };
        let acted = connection.finish_move(folder, &UidSet::from(at.uid)).await;
        match acted.map(|acted| acted.error) {
            Ok(None) => Ok(()),
            // It stays marked, which no list shows, and the message is where its copy is.
            Ok(Some(error)) | Err(error) => match verdict(error) {
                Verdict::Trouble(error) => Err(error.into()),
                _ => Ok(()),
            },
        }
    }

    /// Takes an answer, after which nothing has to be remembered of the move.
    fn answered(&self, answers: &mut HashMap<ServerId, Told>, id: ServerId, answer: Told) {
        if matches!(answer, Told::Is(_)) {
            self.known().moving.remove(&id);
        }
        answers.insert(id, answer);
    }

    /// The message with this id, as an answer; `None` when its folder was numbered anew, so that the id says nothing.
    pub(super) async fn answer_at(
        &self,
        connection: &mut Connection,
        id: &ServerId,
    ) -> Result<Option<Told>, ProviderError> {
        let Some(at) = MessageAt::read(id) else {
            return Ok(Some(Told::Is(Answer::Gone)));
        };
        let place = self.place(&at.folder)?;
        let folder = FolderRef {
            name: &place.name,
            validity: at.validity,
        };
        let (records, unreadable) = match read(connection, folder, &UidSet::from(at.uid)).await {
            Ok(found) => found,
            Err(ImapError::Renumbered { .. }) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let Some(record) = records.first().filter(|record| !record.flags.deleted) else {
            return Ok(Some(if unreadable.contains(at.uid) {
                Told::Nothing
            } else {
                Told::Is(Answer::Gone)
            }));
        };
        let words = preview::of(connection, folder, &records).await?;
        let labelled = self.labelled(connection).await?;
        let answer = there(labelled.as_deref(), &at, record, words.get(&at.uid));
        Ok(Some(answer.map_or(Told::Nothing, Told::Is)))
    }

    /// Deletes messages for good, those that are still where the user saw them.
    pub async fn delete_forever(&self, work: Vec<DeletionWork>) -> Deleted {
        let mut deleted = Deleted::default();
        let mut groups: ByFolder<(Uid, DeletionWork)> = BTreeMap::new();
        let mut faults = Faults::default();
        for one in work {
            let Some(at) = MessageAt::read(&one.server_id) else {
                deleted.results.push((one.server_id, DeletionResult::Gone));
                continue;
            };
            let key = (at.folder.as_str().to_owned(), at.validity.get());
            let uid = at.uid;
            let group = groups.entry(key).or_insert_with(|| (at, Vec::new()));
            group.1.push((uid, one));
        }
        for (at, work) in self.apart(groups, |(_, one)| one.server_id.clone()) {
            let (of, before) = (work.len(), deleted.results.len());
            let mut fault = None;
            let done = self
                .delete_in(&at, work, &mut deleted.results, &mut fault)
                .await;
            let mut failed = Vec::new();
            for (id, result) in &deleted.results[before..] {
                if !matches!(result, DeletionResult::Failing(_)) {
                    // It is over, and what was written down goes with it in the store.
                    self.known().moving.remove(id);
                }
                match result {
                    DeletionResult::Failing(_) => failed.push(id.clone()),
                    DeletionResult::Gone => faults.has_worked = true,
                    _ => {}
                }
            }
            self.sort_out(&mut faults, fault, failed, of);
            if let Err(error) = done {
                deleted.stopped = Some(error);
                break;
            }
            if faults.are_enough() {
                break;
            }
        }
        if let Some(error) = self.outage(faults) {
            deleted
                .results
                .retain(|(_, result)| !matches!(result, DeletionResult::Failing(_)));
            deleted.stopped.get_or_insert_with(|| error.into());
        }
        deleted
    }

    async fn delete_in(
        &self,
        at: &MessageAt,
        work: Vec<(Uid, DeletionWork)>,
        results: &mut Vec<(ServerId, DeletionResult)>,
        fault: &mut Option<ImapError>,
    ) -> Result<(), ProviderError> {
        let work = self.delete_begun(at, work, results, fault).await?;
        if work.is_empty() {
            return Ok(());
        }
        if let Some(labelled) = self.labelled_now().await? {
            return self.delete_held(&labelled, at, work, results, fault).await;
        }
        let place = self.place(&at.folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        // Where it is opened below is where it lies: a folder's name says what it is in.
        let folders = connection.folders().await?;
        let is_there = |name: &MailboxName| folders.iter().any(|folder| folder.name == *name);
        let may_go = |seen: &SeenIn| {
            seen.folder == at.folder
                && seen.bin.as_ref().is_none_or(|bin| {
                    self.place(bin).is_ok_and(|bin| {
                        is_there(&bin.name)
                            && folders::is_in(&place.name, &bin.name, folders::delimiter(&folders))
                    })
                })
        };
        let folder = FolderRef {
            name: &place.name,
            validity: at.validity,
        };
        let read = read_doomed(&mut connection, folder, work, results, fault);
        let Some(Doomed {
            work,
            records,
            unreadable,
        }) = read.await?
        else {
            return Ok(());
        };
        let words = preview::of(&mut connection, folder, &records).await?;
        let answers = records.iter().filter_map(|record| {
            let answer = there(None, at, record, words.get(&record.uid))?;
            Some((record.uid, answer))
        });
        let answers: HashMap<Uid, Answer> = answers.collect();
        let ready = sort_doomed(work, &answers, &unreadable, |seen, _| may_go(seen), results);
        if ready.is_empty() {
            return Ok(());
        }
        let uids = ready.iter().map(|(uid, ..)| *uid).collect();
        let deleted = connection.delete_for_good(folder, &uids).await;
        settle_deleted(deleted, uids, ready, results, fault)
    }
}

/// Messages that are to be deleted for good, as they were just read.
pub(super) struct Doomed {
    pub(super) work: Vec<(Uid, DeletionWork)>,
    pub(super) records: Vec<MessageRecord>,
    /// Those the server has and does not describe.
    pub(super) unreadable: UidSet,
}

/// Reads messages that are to be deleted for good; `None` when the server failed to give them, which is reported.
pub(super) async fn read_doomed(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    work: Vec<(Uid, DeletionWork)>,
    results: &mut Vec<(ServerId, DeletionResult)>,
    fault: &mut Option<ImapError>,
) -> Result<Option<Doomed>, ProviderError> {
    let uids: UidSet = work.iter().map(|(uid, _)| *uid).collect();
    match read_all(connection, folder, &uids).await {
        Ok((records, unreadable, failed)) => {
            note_fault(fault, failed.map(ImapError::Unavailable).as_ref());
            Ok(Some(Doomed {
                work,
                records,
                unreadable,
            }))
        }
        Err(error) => {
            note_fault(fault, Some(&error));
            if let Verdict::Trouble(error) = verdict(error) {
                return Err(error.into());
            }
            // The next round of the folders and of this one says where they are.
            let failing = work
                .into_iter()
                .map(|(_, one)| (one.server_id, DeletionResult::Failing(None)));
            results.extend(failing);
            Ok(None)
        }
    }
}

/// Those that can go, as `answers` has them; of the others it is reported why not.
pub(super) fn sort_doomed(
    work: Vec<(Uid, DeletionWork)>,
    answers: &HashMap<Uid, Answer>,
    unreadable: &UidSet,
    may_go: impl Fn(&SeenIn, &Answer) -> bool,
    results: &mut Vec<(ServerId, DeletionResult)>,
) -> Vec<(Uid, DeletionWork, Answer)> {
    let mut ready = Vec::new();
    for (uid, one) in work {
        match answers.get(&uid).cloned() {
            None if unreadable.contains(uid) => {
                results.push((one.server_id, DeletionResult::Failing(None)));
            }
            None => results.push((one.server_id, DeletionResult::Gone)),
            Some(there) if one.folders.iter().any(|seen| may_go(seen, &there)) => {
                ready.push((uid, one, there));
            }
            Some(there) => {
                results.push((one.server_id, DeletionResult::MovedElsewhere(there)));
            }
        }
    }
    ready
}

/// Reports what became of messages that were to be deleted for good, each of which was just seen as `ready` says.
pub(super) fn settle_deleted(
    deleted: Result<Acted, ImapError>,
    uids: UidSet,
    ready: Vec<(Uid, DeletionWork, Answer)>,
    results: &mut Vec<(ServerId, DeletionResult)>,
    fault: &mut Option<ImapError>,
) -> Result<(), ProviderError> {
    let (acted, error) = match deleted {
        Ok(mut acted) => {
            let error = acted.error.take();
            (acted, error)
        }
        Err(error) => {
            let nothing = Acted {
                left: uids,
                ..Acted::default()
            };
            (nothing, Some(error))
        }
    };
    note_fault(fault, error.as_ref());
    let why = error.map(verdict);
    for (uid, one, there) in ready {
        let result = if acted.done.contains(uid) || acted.gone.contains(uid) {
            DeletionResult::Gone
        } else {
            match &why {
                // Nobody knows; it stays in the queue and is looked at before it is tried again.
                Some(Verdict::Trouble(_)) => continue,
                Some(Verdict::Refused(reason, details)) if acted.left.contains(uid) => {
                    DeletionResult::Refused(*reason, details.clone(), there)
                }
                _ => DeletionResult::Failing(Some(there)),
            }
        };
        results.push((one.server_id, result));
    }
    match why {
        Some(Verdict::Trouble(error)) => Err(error.into()),
        _ => Ok(()),
    }
}

/// A message that is there, as an answer; `None` when Gmail did not say its labels, as then nobody knows where it is.
pub(super) fn there(
    labelled: Option<&Labelled>,
    at: &MessageAt,
    record: &MessageRecord,
    words: Option<&my_mail_model::Preview>,
) -> Option<Answer> {
    let placed = map::placed_by(labelled, &at.folder, at.validity, record, words)?;
    let there = placed
        .place
        .unwrap_or_else(|| Whereabouts::Folder(at.folder.clone()));
    Some(Answer::There(Box::new(placed.message), there))
}

/// Says of these messages that they were not moved, and whether the folder they were to go to is there at all.
async fn not_moved(
    connection: &mut Connection,
    going: &Going<'_>,
    uids: &UidSet,
    error: ImapError,
    progress: &mut Progress,
) {
    // Many servers say no and nothing else when the folder is gone, and "not found" can be about the folder they are in.
    let asks = matches!(error, ImapError::NotFound(_) | ImapError::Refused(_));
    if asks
        && let Ok(folders) = connection.folders().await
        && !folders.iter().any(|folder| folder.name == *going.to)
    {
        progress.folder_gone = true;
        let sent = Sent::Refused(FailureReason::FolderGone, None);
        return progress.note(going.of, uids, &sent);
    }
    let sent = progress.failed(Some(error));
    progress.note(going.of, uids, &sent);
}

/// Messages of one folder on their way to one other.
struct Going<'a> {
    at: &'a MessageAt,
    folder: FolderRef<'a>,
    target: &'a ServerId,
    to: &'a MailboxName,
    of: &'a [Of],
}

impl Going<'_> {
    fn id(&self, uid: Uid) -> ServerId {
        message_id(&self.at.folder, self.at.validity, uid)
    }

    fn new_id(&self, place: NewPlace) -> ServerId {
        message_id(self.target, place.validity, place.uid)
    }
}

/// What came of a move that copies.
enum Copy {
    /// The message is there, and its original is gone.
    There(ServerId),
    None,
    /// Something is there that may be it, or the original would not go.
    Unsure(Told),
}

/// A message somebody asks for.
#[derive(Debug)]
struct Asked {
    id: ServerId,
    uid: Uid,
    who: Option<Identity>,
    was_renumbered: bool,
    /// It is still where it was, and marked as deleted.
    marked: Option<Box<MessageRecord>>,
}

fn doubtful_of(error: &ImapError) -> Sent {
    if matches!(error, ImapError::Unavailable(reply) if reply.means_later()) {
        return Sent::Unknown;
    }
    match ErrorKind::from(error.kind()) {
        ErrorKind::Offline | ErrorKind::OutcomeUnknown | ErrorKind::CursorExpired => Sent::Unknown,
        _ => Sent::Failing,
    }
}

/// These messages; and those the server has and does not describe. When it was busy for one of them it is an error: nothing is known
/// then, and it is not that message's fault.
pub(super) async fn read(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    uids: &UidSet,
) -> Result<(Vec<MessageRecord>, UidSet), ImapError> {
    let (records, unreadable, _) = read_all(connection, folder, uids).await?;
    Ok((records, unreadable))
}

/// The same, and what the server said when it failed at one of them.
async fn read_all(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    uids: &UidSet,
) -> Result<(Vec<MessageRecord>, UidSet, Option<ServerReply>), ImapError> {
    let batch = connection.messages(folder, uids).await?;
    if let Some(reply) = batch.busy {
        return Err(ImapError::Unavailable(reply));
    }
    // What it did not come to is not said to be gone.
    let unreadable = batch.unreadable.union(&batch.left);
    Ok((batch.found, unreadable, batch.failed))
}

/// The messages of a folder with this `Message-ID`, of those from `since` on, but for those marked as deleted; and whether there are
/// others nobody can read. When the folder was numbered anew after `since`, or `since` only says from where on each is looked at
/// ([`Mark::looked_from`]), all of its messages count.
pub(super) async fn named(
    connection: &mut Connection,
    folder: &MailboxName,
    name: &InternetId,
    since: Option<Mark>,
) -> Result<(UidValidity, Vec<MessageRecord>, bool), ImapError> {
    let validity = validity_of(connection, folder).await?;
    let at = FolderRef {
        name: folder,
        validity,
    };
    let text = format!("<{}>", name.as_str());
    let first = since.and_then(|mark| mark.in_numbering(validity));
    let bound = since.and_then(|mark| mark.bound_in(validity));
    // The mark is of another numbering, so what came since can be anywhere. The search can be behind for the newest.
    let looks_from = match since {
        Some(_) if first.is_none() => {
            let newest = newest_in(connection, folder, validity).await?;
            newest.and_then(|mark| mark.in_numbering(validity))
        }
        _ => first,
    };
    let found = match connection.find_message(at, &text, looks_from).await {
        // Letters no search can carry. What can't be asked is not "nothing is there".
        Err(ImapError::InvalidInput(_)) => return Ok((validity, Vec::new(), true)),
        found => found?,
    };
    let found: UidSet = found
        .iter()
        .filter(|uid| bound.is_none_or(|bound| *uid >= bound))
        .collect();
    if found.is_empty() {
        return Ok((validity, Vec::new(), false));
    }
    let (mut records, unreadable) = read(connection, at, &found).await?;
    records.retain(|record| !record.flags.deleted);
    Ok((validity, records, !unreadable.is_empty()))
}

/// The messages of a folder, whose token is `token`, that may be this one, of those from `since` on.
async fn find(
    connection: &mut Connection,
    token: &ServerId,
    folder: &MailboxName,
    who: &Identity,
    since: Option<Mark>,
) -> Result<Hits, ImapError> {
    let (validity, records, unreadable) =
        named(connection, folder, &who.internet_id, since).await?;
    let mut hits = Hits {
        failed: unreadable,
        ..Hits::default()
    };
    for record in records {
        if Identity::of(&record).as_ref() == Some(who) {
            let id = message_id(token, validity, record.uid);
            hits.same.push(id);
        } else {
            hits.others = true;
        }
    }
    Ok(hits)
}

/// Messages are to go where they are. That is done, but in Gmail's All Mail: every message is there, and one that is to be put away can still be
/// in the Inbox. It was said while the account was followed by its labels, which it is not any more; as there, the Inbox is taken off.
async fn put_away(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    of: &[Of],
    uids: &UidSet,
    progress: &mut Progress,
) {
    if !connection.can(Feature::Gmail) {
        return progress.note(of, uids, &Sent::Done);
    }
    let folders = match connection.folders().await {
        Ok(folders) => folders,
        Err(error) => {
            let sent = progress.failed(Some(error));
            return progress.note(of, uids, &sent);
        }
    };
    let has_all = folders
        .iter()
        .any(|one| one.role == Some(Role::All) && one.name == *folder.name);
    if !has_all {
        return progress.note(of, uids, &Sent::Done);
    }
    let acted = connection
        .change_labels(folder, uids, &[GmailLabel::Inbox], false)
        .await;
    progress.acted(of, acted);
}

/// The copies of a message in another folder, of those from `since` on. Here the message itself is at hand, so the headers are
/// compared too: a stranger's twin with other headers or another size is no copy, and no reason to doubt. One that differs in
/// nothing but the date is: a server may not have kept that.
async fn copy_of(
    connection: &mut Connection,
    token: &ServerId,
    folder: &MailboxName,
    record: &MessageRecord,
    since: Option<Mark>,
) -> Result<Hits, ImapError> {
    let Some(who) = Identity::of(record) else {
        return Ok(Hits::default());
    };
    let (validity, twins, unreadable) = named(connection, folder, &who.internet_id, since).await?;
    let mut hits = Hits {
        failed: unreadable,
        ..Hits::default()
    };
    for twin in twins {
        if twin.size != record.size || twin.header.0 != record.header.0 {
            continue;
        }
        if Identity::of(&twin).as_ref() == Some(&who) {
            hits.same.push(message_id(token, validity, twin.uid));
        } else {
            hits.others = true;
        }
    }
    Ok(hits)
}

/// A folder that this user cannot open, or that went a moment ago, has nothing of his. Of one that is only busy nobody knows.
fn found_in(found: Result<Hits, ImapError>) -> Result<Hits, ImapError> {
    match found {
        Err(ImapError::NotFound(_) | ImapError::AccessDenied(_) | ImapError::NoUids) => {
            Ok(Hits::default())
        }
        Err(ImapError::Refused(_) | ImapError::Unavailable(_)) => Ok(Hits {
            failed: true,
            ..Hits::default()
        }),
        found => found,
    }
}

/// Before a move: the number the next message of the target gets; and, where the server will not say the new numbers, by what
/// the messages can be found again.
async fn begin(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    target: &MailboxName,
    uids: &UidSet,
) -> Result<(Option<Mark>, HashMap<Uid, Identity>), ImapError> {
    let open = connection.open_folder();
    // The counts of an open folder are not asked for.
    if open.is_none_or(|open| open.name != *folder.name) {
        connection.open(folder.name).await?;
    }
    let status = connection.folder_status(target).await?;
    let since = status.uid_validity.zip(status.uid_next);
    let since = since.map(|(validity, next)| Mark::new(validity, next));
    if connection.can(Feature::UidPlus) {
        return Ok((since, HashMap::new()));
    }
    let (records, _) = read(connection, folder, uids).await?;
    let names = records
        .iter()
        .filter_map(|record| Some((record.uid, Identity::of(record)?)));
    Ok((since, names.collect()))
}

/// What has to be set and taken away so that messages have exactly these categories.
async fn keywords(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    wanted: &[(Uid, usize, &[CategoryName])],
    commands: &mut Commands,
    progress: &mut Progress,
) {
    let of: Vec<Of> = wanted
        .iter()
        .map(|(uid, index, _)| (*uid, *index))
        .collect();
    let uids: UidSet = of.iter().map(|(uid, _)| *uid).collect();
    let batch = match connection.flags(folder, &uids).await {
        Ok(batch) => batch,
        Err(error) => {
            let sent = progress.failed(Some(error));
            return progress.note(&of, &uids, &sent);
        }
    };
    for (uid, index, names) in wanted {
        let Some(found) = batch.found.iter().find(|one| one.uid == *uid) else {
            progress.results.insert((*uid, *index), Sent::Unknown);
            continue;
        };
        let has = |keywords: &[Keyword], name: &CategoryName| {
            map::categories(keywords)
                .iter()
                .any(|known| known.key() == name.key())
        };
        let missing = names
            .iter()
            .filter(|name| !has(&found.flags.keywords, name))
            .map(|name| Some((Keyword::of_name(name.as_str())?, true)));
        // All of them, or it is not what the user wanted.
        let Some(mut words) = missing.collect::<Option<Vec<_>>>() else {
            let no = Sent::Refused(FailureReason::Refused, None);
            progress.results.insert((*uid, *index), no);
            continue;
        };
        for word in &found.flags.keywords {
            let is_wanted =
                |shown: &CategoryName| names.iter().any(|name| name.key() == shown.key());
            let shown = map::categories(std::slice::from_ref(word));
            if shown.first().is_some_and(|shown| !is_wanted(shown)) {
                words.push((word.clone(), false));
            }
        }
        if words.is_empty() {
            progress.results.insert((*uid, *index), Sent::Done);
        }
        for (word, set) in words {
            commands.add(Flag::Keyword(word), set, (*uid, *index));
        }
    }
}
