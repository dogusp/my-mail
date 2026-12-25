//! Changing messages: flags, moving, copying, deleting for good.
//!
//! Messages are named by UID only, in portions. When the connection breaks in the middle, the result
//! says of every message whether it was done, was not, or whether nobody knows.
//!
//! **`OK` proves nothing about a message.** A server says it too when the message left the folder a moment ago and nothing was
//! done, and there are servers that say it and did nothing. What counts as done is what was seen afterwards: the flags after a
//! change, the new number after a move or that the message left, the copy in its folder. One that is not there any more is
//! [`Acted::gone`] or [`Moved::gone`], one that is as it was [`Acted::undone`] or [`Moved::undone`], and neither is done.
//!
//! **A plain `EXPUNGE` or `CLOSE` is never sent.** Either removes every message marked as deleted,
//! also those another program marked. Only `UID EXPUNGE` with the very UIDs is used; a server
//! without it ([`Feature::UidPlus`]) cannot delete for good here.

use std::collections::VecDeque;

use crate::capability::Feature;
use crate::command::Command;
use crate::connection::{Connection, FolderRef, Incoming, cut_at, keep_nothing};
use crate::error::ImapError;
use crate::gmail::GmailLabel;
use crate::mutf7::MailboxName;
use crate::response::{
    Code, FetchedMessage, Flags, GmailData, Keyword, Status, StatusLine, Untagged,
};
use crate::scan::{FlagBatch, MAX_SET, MessageFlags};
use crate::uids::{Uid, UidList, UidSet, UidValidity};

/// A flag that can be set or taken away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flag {
    /// Read.
    Seen,
    /// Answered.
    Answered,
    /// Flagged.
    Flagged,
    /// A draft.
    Draft,
    /// A keyword.
    Keyword(Keyword),
}

impl Flag {
    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Seen => "\\Seen",
            Self::Answered => "\\Answered",
            Self::Flagged => "\\Flagged",
            Self::Draft => "\\Draft",
            Self::Keyword(keyword) => keyword.as_str(),
        }
    }
}

/// Where a message is now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewPlace {
    /// The generation of the folder's UIDs.
    pub validity: UidValidity,
    /// The message's UID there.
    pub uid: Uid,
}

/// How far a change got. Every message is in exactly one of the sets.
#[derive(Debug, Default)]
pub struct Acted {
    /// Done.
    pub done: UidSet,
    /// Not there any more, so nothing was done: another program moved it or deleted it.
    pub gone: UidSet,
    /// The server said that it was done, and it was not. Asked again it may well say so again: count how often.
    pub undone: UidSet,
    /// Nobody knows: look at the messages before doing it again.
    pub unknown: UidSet,
    /// Only for [`Connection::delete_for_good`]: marked as deleted, and still in the folder. The server
    /// would not remove them, or was not asked. Other programs may hide them, and may remove them.
    /// Deleting them again finishes it.
    pub marked: UidSet,
    /// Not done, and nothing about them was changed.
    pub left: UidSet,
    /// Why not everything was done.
    pub error: Option<ImapError>,
}

/// How far a move or a copy got. Every message is in exactly one of the lists.
#[derive(Debug, Default)]
pub struct Moved {
    /// Moved (or copied), and where to. `None`: it left, and the server did not say where to, which
    /// [`Connection::find_message`] looks for; or its copy is there among others just like it.
    pub done: Vec<(Uid, Option<NewPlace>)>,
    /// Not there any more, says the server.
    pub gone: UidSet,
    /// The server said that it was done, and it is not to be seen: the message is still where it was. Of a copy there may be one
    /// all the same that differs, or several. Asked again it may well say so again: count how often.
    pub undone: UidSet,
    /// A copy is in the target, and the original is still here, perhaps marked as deleted already.
    /// [`Connection::finish_move`] removes it. Only for moves on a server without `MOVE`.
    pub copied: Vec<(Uid, Option<NewPlace>)>,
    /// Nobody knows: look before doing it again, or there may be two.
    pub unknown: UidSet,
    /// Not done.
    pub left: UidSet,
    /// Why not everything was done.
    pub error: Option<ImapError>,
}

impl Moved {
    /// Notes messages that are not in the folder any more after a refusal: they went, or were moved before it.
    fn absent(&mut self, uids: &UidSet, nothing_happened: bool) {
        let place = if nothing_happened {
            &mut self.gone
        } else {
            &mut self.unknown
        };
        *place = place.union(uids);
    }
}

/// What is known of a move or a copy that was answered with `OK`.
#[derive(Clone, Copy)]
struct Accepted {
    is_copy: bool,
    /// New numbers were named.
    said: bool,
    /// They were seen just before.
    was_there: bool,
}

/// What a message has to show after a change, and whether it is to have it or not.
#[derive(Clone, Copy)]
pub(crate) enum Proof<'a> {
    /// These flags, as the protocol writes them.
    Flags(&'a str, bool),
    /// These labels, at Gmail.
    Labels(&'a [GmailLabel], bool),
}

impl Proof<'_> {
    fn is_shown(self, flags: Option<&Flags>, gmail: Option<&GmailData>) -> bool {
        match self {
            Self::Flags(words, set) => flags.is_some_and(|flags| shows(flags, words, set)),
            Self::Labels(labels, set) => {
                gmail.and_then(|gmail| gmail.shows(labels, set)) == Some(true)
            }
        }
    }

    /// The message that shows it, if this one does.
    fn of(self, message: &FetchedMessage) -> Option<Uid> {
        let is_shown = self.is_shown(message.flags.as_ref(), message.gmail.as_ref());
        message.uid.filter(|_| is_shown)
    }
}

/// Adds what comes after the UIDs of a command.
type Words<'a> = &'a (dyn Fn(Command) -> Result<Command, ImapError> + Sync);

impl Connection {
    /// Sets flags on messages, or takes them away. Other flags stay as they are.
    ///
    /// # Errors
    ///
    /// Before anything was changed: [`ImapError::Renumbered`], [`ImapError::ReadOnly`],
    /// [`ImapError::NoKeywords`] when the folder does not keep the keyword, or the connection's own
    /// errors. Afterwards the error is in [`Acted::error`].
    pub async fn change_flags(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
        flags: &[Flag],
        set: bool,
    ) -> Result<Acted, ImapError> {
        self.at_for_change(folder).await?;
        if flags.is_empty() {
            return Err(ImapError::InvalidInput("no flags"));
        }
        if set && let Some(open) = &self.open {
            let keeps = |flag: &Flag| match flag {
                Flag::Keyword(keyword) => {
                    open.permanent_flags.any_keyword || open.permanent_flags.flags.has(keyword)
                }
                _ => true,
            };
            if !flags.iter().all(keeps) {
                return Err(ImapError::NoKeywords);
            }
        }
        let words: Vec<&str> = flags.iter().map(Flag::as_str).collect();
        let validity = Some(folder.validity);
        Ok(self.store(validity, uids, &words.join(" "), set).await)
    }

    /// The generation of the open folder.
    fn generation(&self) -> Option<UidValidity> {
        self.open.as_ref().map(|open| open.validity)
    }

    /// Whether the UIDs still mean what they meant. A server may give out new ones at any moment, and
    /// the next command would then hit other messages.
    fn still(&self, validity: Option<UidValidity>) -> Result<(), ImapError> {
        match self.generation() {
            now if now == validity => Ok(()),
            Some(now) => Err(ImapError::Renumbered { now }),
            None => Err(ImapError::Interrupted),
        }
    }

    async fn store(
        &mut self,
        validity: Option<UidValidity>,
        uids: &UidSet,
        flags: &str,
        set: bool,
    ) -> Acted {
        // Not `.SILENT`: that the server shows a message with its new flags is what proves the change.
        let what = if set { "+FLAGS" } else { "-FLAGS" };
        let words = format!("{what} ({flags})");
        let write = |command: Command| Ok(command.word(&words));
        let proof = Some(Proof::Flags(flags, set));
        self.in_portions(validity, uids, "UID STORE", &write, proof)
            .await
    }

    /// Which of these messages are in the folder now. The server may say so from what it knew before another program removed
    /// them, so it is given the chance to tell first. `None` when it does not answer that.
    pub(crate) async fn look(
        &mut self,
        validity: Option<UidValidity>,
        uids: &UidSet,
    ) -> Result<Option<UidSet>, ImapError> {
        self.keep_alive().await?;
        self.still(validity)?;
        self.present(uids).await
    }

    /// Notes what became of messages after an `OK`: those that were shown as they are to be are done, and the rest
    /// is looked at. Whether that could be found out of all.
    async fn prove(
        &mut self,
        validity: Option<UidValidity>,
        portion: &UidSet,
        shown: Vec<Uid>,
        proof: Proof<'_>,
        acted: &mut Acted,
    ) -> bool {
        let shown = shown.into_iter().collect::<UidSet>().intersection(portion);
        let rest = portion.difference(&shown);
        acted.done = acted.done.union(&shown);
        if rest.is_empty() {
            return true;
        }
        let batch = match self.flags_now(validity, &rest).await {
            Ok(batch) => batch,
            Err(error) => {
                acted.unknown = rest;
                acted.error = Some(error);
                return false;
            }
        };
        let (done, undone): (Vec<_>, Vec<_>) = batch
            .found
            .iter()
            .partition(|found| proof.is_shown(Some(&found.flags), found.gmail.as_ref()));
        let uids = |found: Vec<&MessageFlags>| found.iter().map(|one| one.uid).collect();
        acted.done = acted.done.union(&uids(done));
        acted.undone = acted.undone.union(&uids(undone));
        acted.gone = acted.gone.union(&batch.gone);
        acted.unknown = batch.unreadable.union(&batch.left);
        if !acted.unknown.is_empty() {
            acted.error = batch.busy.map(ImapError::Unavailable);
        }
        acted.unknown.is_empty()
    }

    /// The flags as they are now, and not as the server had them before another program came.
    async fn flags_now(
        &mut self,
        validity: Option<UidValidity>,
        uids: &UidSet,
    ) -> Result<FlagBatch, ImapError> {
        self.keep_alive().await?;
        self.still(validity)?;
        let open = self.open.clone().ok_or(ImapError::Interrupted)?;
        let folder = FolderRef {
            name: &open.name,
            validity: open.validity,
        };
        self.flags(folder, uids).await
    }

    /// Runs a command that changes messages, portion by portion, and stops at the first failure.
    /// `validity` is the generation the UIDs belong to. `words` is what comes after the UIDs, and `proof`, for
    /// a change of flags or labels, what the messages have to show then.
    #[allow(clippy::too_many_lines, reason = "one step after the other")]
    pub(crate) async fn in_portions(
        &mut self,
        validity: Option<UidValidity>,
        uids: &UidSet,
        name: &'static str,
        words: Words<'_>,
        proof: Option<Proof<'_>>,
    ) -> Acted {
        let mut acted = Acted::default();
        let slow = self.timeouts().slow;
        let mut portions: VecDeque<UidSet> = uids.portions(self.batch(), MAX_SET).into();
        // The list the server refused may be the older one: once it is sent again though nothing is missing.
        let mut again = true;
        while let Some(portion) = portions.pop_front() {
            if let Err(error) = self.still(validity) {
                acted.left = portion;
                acted.error = Some(error);
                break;
            }
            let command = match words(self.command(name).uids(&portion)) {
                Ok(command) => command,
                Err(error) => {
                    acted.left = portion;
                    acted.error = Some(error);
                    break;
                }
            };
            // Every message may be told about.
            let command = command.expecting(5_000, 0);
            let mut shown = Vec::new();
            let result = self
                .run(command, None, slow, &mut |incoming| {
                    if let Incoming::Data(Untagged::Fetch(message)) = &incoming
                        && let Some(uid) = proof.and_then(|proof| proof.of(message))
                    {
                        shown.push(uid);
                    }
                    keep_nothing(incoming)
                })
                .await;
            let line = match result {
                Ok(line) => line,
                Err(failure) => {
                    if failure.given {
                        acted.unknown = portion;
                    } else {
                        acted.left = portion;
                    }
                    acted.error = Some(failure.of_change());
                    break;
                }
            };
            if let Err(error) = self.still(validity) {
                // Before the command was carried out, or after it.
                acted.unknown = portion;
                acted.error = Some(error);
                break;
            }
            if line.status == Status::Ok && cut_at(&line).is_none() {
                let Some(proof) = proof else {
                    acted.done = acted.done.union(&portion);
                    continue;
                };
                if self
                    .prove(validity, &portion, shown, proof, &mut acted)
                    .await
                {
                    continue;
                }
                break;
            }
            if line.status == Status::Ok {
                // The server's own limit: some of them were done, and their flags say which.
                if let Some(proof) = proof {
                    let before = std::mem::take(&mut acted.undone);
                    self.prove(validity, &portion, shown, proof, &mut acted)
                        .await;
                    // It did not come to these.
                    acted.left = std::mem::replace(&mut acted.undone, before);
                } else {
                    acted.unknown = portion;
                }
                break;
            }
            let error = ImapError::refused(name, &line);
            if is_about_missing(&error) {
                let shown = shown.into_iter().collect::<UidSet>().intersection(&portion);
                let rest = portion.difference(&shown);
                // It sets a state, so whatever was done of it may be done again.
                if let Ok(Some(there)) = self.look(validity, &rest).await
                    && (there.len() < portion.len() || std::mem::take(&mut again))
                {
                    acted.done = acted.done.union(&shown);
                    acted.gone = acted.gone.union(&rest.difference(&there));
                    if !there.is_empty() {
                        portions.push_front(there);
                    }
                    continue;
                }
            }
            // A server that understood and refused may have changed some already (RFC 2180), whatever
            // its reason, unless it is that nobody may change anything.
            let certain = line.status == Status::Bad
                || matches!(error, ImapError::AccessDenied(_) | ImapError::ReadOnly);
            if certain {
                acted.left = portion;
            } else {
                acted.unknown = portion;
            }
            acted.error = Some(error);
            break;
        }
        acted.left = portions
            .into_iter()
            .fold(acted.left, |left, portion| left.union(&portion));
        acted
    }

    /// Moves messages to another folder.
    ///
    /// Without `MOVE` on the server they are copied. The originals of the copies that were seen in the target are marked as
    /// deleted and, where that is possible, removed.
    ///
    /// # Errors
    ///
    /// Before anything was changed, as [`Connection::change_flags`]. Afterwards the error is in
    /// [`Moved::error`].
    pub async fn move_messages(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
        target: &MailboxName,
    ) -> Result<Moved, ImapError> {
        self.at_for_change(folder).await?;
        if target == folder.name {
            return Err(ImapError::InvalidInput("the messages are in that folder"));
        }
        if self.can(Feature::Move) {
            return self.transfer(folder, "UID MOVE", uids, target).await;
        }
        let mut moved = self.copy_and_see(folder, uids, target).await;
        let copied = std::mem::take(&mut moved.done);
        if copied.is_empty() {
            return Ok(moved);
        }
        if let Err(error) = self.at_for_change(folder).await {
            moved.copied = copied;
            moved.error.get_or_insert(error);
            return Ok(moved);
        }
        let originals: UidSet = copied.iter().map(|(uid, _)| *uid).collect();
        let validity = Some(folder.validity);
        let marked = self.store(validity, &originals, "\\Deleted", true).await;
        for entry in copied {
            // One that went meanwhile is where its copy is too: there is no original to take away.
            if marked.done.contains(entry.0) || marked.gone.contains(entry.0) {
                moved.done.push(entry);
            } else {
                moved.copied.push(entry);
            }
        }
        // Marked means gone from the folder already; taking them away is only tidier.
        let expunged = if self.can(Feature::UidPlus) && !marked.done.is_empty() && self.is_usable()
        {
            self.in_portions(validity, &marked.done, "UID EXPUNGE", &Ok, None)
                .await
                .error
        } else {
            None
        };
        moved.error = moved.error.or(marked.error).or(expunged);
        Ok(moved)
    }

    /// Removes the originals of messages whose copies are in their new folder already
    /// ([`Moved::copied`]). It can be repeated. One that is not there any more is [`Acted::gone`].
    ///
    /// # Errors
    ///
    /// As [`Connection::change_flags`].
    pub async fn finish_move(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
    ) -> Result<Acted, ImapError> {
        self.at_for_change(folder).await?;
        let validity = Some(folder.validity);
        let mut marked = self.store(validity, uids, "\\Deleted", true).await;
        if self.can(Feature::UidPlus) && !marked.done.is_empty() && self.is_usable() {
            let expunged = self
                .in_portions(validity, &marked.done, "UID EXPUNGE", &Ok, None)
                .await;
            marked.error = marked.error.or(expunged.error);
        }
        Ok(marked)
    }

    /// Copies messages to another folder. Done are those whose copy was seen there.
    ///
    /// # Errors
    ///
    /// As [`Connection::move_messages`].
    pub async fn copy_messages(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
        target: &MailboxName,
    ) -> Result<Moved, ImapError> {
        self.at(folder).await?;
        Ok(self.copy_and_see(folder, uids, target).await)
    }

    /// The messages to move or copy, and whether they were just seen to be there. A server without `UIDPLUS` never says which ones
    /// it moved, so it is asked before. `None` when that fails; then nothing was done.
    async fn before(
        &mut self,
        validity: Option<UidValidity>,
        portion: UidSet,
        moved: &mut Moved,
    ) -> Option<(UidSet, bool)> {
        let there = match self.still(validity) {
            Ok(()) if self.can(Feature::UidPlus) => Ok(None),
            Ok(()) => self.look(validity, &portion).await,
            Err(error) => Err(error),
        };
        match there {
            Ok(Some(there)) => {
                moved.gone = moved.gone.union(&portion.difference(&there));
                Some((there, true))
            }
            Ok(None) => Some((portion, false)),
            Err(error) => {
                moved.left = portion;
                moved.error = Some(error);
                None
            }
        }
    }

    /// Notes the messages an `OK` said no new number of. `said` is whether it said any; `was_there`, whether they were seen just
    /// before. Whether it could be found out.
    async fn unsaid(
        &mut self,
        validity: Option<UidValidity>,
        rest: UidSet,
        said: bool,
        was_there: bool,
        moved: &mut Moved,
    ) -> bool {
        if rest.is_empty() {
            return true;
        }
        let there = match self.look(validity, &rest).await {
            Ok(Some(there)) => there,
            nobody_knows => {
                moved.unknown = moved.unknown.union(&rest);
                moved.error = nobody_knows.err();
                return false;
            }
        };
        moved.undone = moved.undone.union(&there);
        let away = rest.difference(&there);
        if said {
            moved.gone = moved.gone.union(&away);
        } else if was_there {
            moved.done.extend(away.iter().map(|uid| (uid, None)));
        } else {
            // It was moved and the server keeps the number to itself, or it had gone before.
            moved.unknown = moved.unknown.union(&away);
        }
        true
    }

    /// Notes what became of the messages an `OK` named no new number of. Whether the next portion can follow.
    async fn accepted(
        &mut self,
        validity: Option<UidValidity>,
        rest: UidSet,
        how: Accepted,
        moved: &mut Moved,
    ) -> bool {
        if how.is_copy && !how.said {
            // The caller looks for the copies.
            moved.done.extend(rest.iter().map(|uid| (uid, None)));
            return true;
        }
        self.unsaid(validity, rest, how.said, how.was_there, moved)
            .await
    }

    /// The same after the server stopped at its own limit. It said which were done, or those that are still there were not.
    async fn stopped_short(
        &mut self,
        validity: Option<UidValidity>,
        rest: UidSet,
        how: Accepted,
        moved: &mut Moved,
    ) {
        if how.said {
            moved.left = rest;
        } else if how.is_copy {
            moved.unknown = moved.unknown.union(&rest);
        } else {
            let before = std::mem::take(&mut moved.undone);
            self.unsaid(validity, rest, false, how.was_there, moved)
                .await;
            moved.left = std::mem::replace(&mut moved.undone, before);
        }
    }

    /// The server named new numbers for these. When it did not show as many leave the folder, that is looked at: one that is still
    /// there was not moved.
    async fn have_left(
        &mut self,
        validity: Option<UidValidity>,
        were: u32,
        first: usize,
        moved: &mut Moved,
    ) -> bool {
        let named: UidSet = moved.done[first..].iter().map(|(uid, _)| *uid).collect();
        let are = self.open.as_ref().map_or(were, |open| open.exists);
        if u64::from(were.saturating_sub(are)) >= named.len() {
            return true;
        }
        match self.look(validity, &named).await {
            Ok(Some(there)) => {
                moved.done.retain(|(uid, _)| !there.contains(*uid));
                moved.undone = moved.undone.union(&there);
                true
            }
            nobody_knows => {
                moved.done.truncate(first);
                moved.unknown = moved.unknown.union(&named);
                moved.error = nobody_knows.err();
                false
            }
        }
    }

    /// `UID MOVE` or `UID COPY`, portion by portion. What it says of a copy is only the server's word.
    pub(crate) async fn transfer(
        &mut self,
        folder: FolderRef<'_>,
        name: &'static str,
        uids: &UidSet,
        target: &MailboxName,
    ) -> Result<Moved, ImapError> {
        let mut moved = Moved::default();
        let slow = self.timeouts().slow;
        let validity = Some(folder.validity);
        let mut portions: VecDeque<UidSet> = uids.portions(self.batch(), MAX_SET).into();
        // The list the server refused may be the older one: once it is sent again though nothing is missing.
        let mut again = true;
        while let Some(portion) = portions.pop_front() {
            let Some((portion, was_there)) = self.before(validity, portion, &mut moved).await
            else {
                break;
            };
            if portion.is_empty() {
                continue;
            }
            let command = self
                .command(name)
                .uids(&portion)
                .folder(target)?
                .expecting(5_000, 0);
            let mut told = CopyUids::new(&portion);
            let were = self.open.as_ref().map_or(0, |open| open.exists);
            let first = moved.done.len();
            let result = self
                .run(command, None, slow, &mut |incoming| {
                    if let Incoming::Data(Untagged::Status(line)) = &incoming {
                        told.take(line);
                    }
                    keep_nothing(incoming)
                })
                .await;
            let line = match result {
                Ok(line) => {
                    told.take(&line);
                    line
                }
                Err(failure) => {
                    let rest = told.settle(&mut moved);
                    if failure.given {
                        moved.unknown = moved.unknown.union(&rest);
                    } else {
                        moved.left = rest;
                    }
                    moved.error = Some(failure.of_change());
                    break;
                }
            };
            if let Err(error) = self.still(validity) {
                moved.unknown = moved.unknown.union(&portion);
                moved.error = Some(error);
                break;
            }
            let said = told.said();
            let rest = told.settle(&mut moved);
            if name == "UID MOVE" && !self.have_left(validity, were, first, &mut moved).await {
                moved.unknown = moved.unknown.union(&rest);
                break;
            }
            if line.status == Status::Ok {
                let how = Accepted {
                    is_copy: name == "UID COPY",
                    said,
                    was_there,
                };
                if cut_at(&line).is_some() {
                    self.stopped_short(validity, rest, how, &mut moved).await;
                } else if self.accepted(validity, rest, how, &mut moved).await {
                    continue;
                }
                break;
            }
            // A copy is all or nothing (RFC 3501), a move may stop halfway (RFC 6851) and then says
            // what was moved. Without UIDPLUS it cannot say so.
            let nothing_happened = name == "UID COPY"
                || line.status == Status::Bad
                || self.can(Feature::UidPlus)
                || line.code == Some(Code::TryCreate);
            let error = ImapError::refused(name, &line);
            if is_about_missing(&error)
                && let Ok(Some(there)) = self.look(validity, &rest).await
                && (there.len() < rest.len() || std::mem::take(&mut again))
            {
                moved.absent(&rest.difference(&there), nothing_happened);
                portions.extend((!there.is_empty()).then_some(there));
                continue;
            }
            let place = if nothing_happened {
                &mut moved.left
            } else {
                &mut moved.unknown
            };
            *place = place.union(&rest);
            moved.error = Some(error);
            break;
        }
        moved.left = portions
            .into_iter()
            .fold(moved.left, |left, portion| left.union(&portion));
        Ok(moved)
    }

    /// Deletes messages for good: exactly these, whatever else is marked as deleted in the folder.
    ///
    /// # Errors
    ///
    /// [`ImapError::Unsupported`] when the server can only remove everything that is marked (no
    /// `UIDPLUS`), and as [`Connection::change_flags`].
    pub async fn delete_for_good(
        &mut self,
        folder: FolderRef<'_>,
        uids: &UidSet,
    ) -> Result<Acted, ImapError> {
        if !self.can(Feature::UidPlus) {
            return Err(ImapError::Unsupported(Feature::UidPlus));
        }
        self.at_for_change(folder).await?;
        let validity = Some(folder.validity);
        let marked = self.store(validity, uids, "\\Deleted", true).await;
        if marked.done.is_empty() {
            return Ok(marked);
        }
        let mut deleted = self
            .in_portions(validity, &marked.done, "UID EXPUNGE", &Ok, None)
            .await;
        // Not removed, and yet not as they were.
        deleted.marked = std::mem::take(&mut deleted.left);
        deleted.gone = deleted.gone.union(&marked.gone);
        deleted.undone = marked.undone;
        // Another program may have taken the mark away in between, and then nothing was removed.
        if !deleted.done.is_empty() && self.is_usable() {
            match self.look(validity, &deleted.done).await {
                Ok(Some(there)) => {
                    deleted.done = deleted.done.difference(&there);
                    deleted.marked = deleted.marked.union(&there);
                }
                Ok(None) => deleted.unknown = std::mem::take(&mut deleted.done),
                Err(error) => {
                    deleted.unknown = std::mem::take(&mut deleted.done);
                    deleted.error.get_or_insert(error);
                }
            }
        }
        deleted.unknown = deleted.unknown.union(&marked.unknown);
        deleted.left = marked.left;
        deleted.error = marked.error.or(deleted.error);
        Ok(deleted)
    }
}

/// Whether the server did nothing, or not all of it, because one of the messages is not there any more (RFC 5530). That is no
/// refusal of the others.
fn is_about_missing(error: &ImapError) -> bool {
    matches!(error, ImapError::Refused(reply) if reply.has(&["EXPUNGEISSUED"]))
}

/// Whether a message with these flags has all of `words`, or none of them.
fn shows(flags: &Flags, words: &str, set: bool) -> bool {
    words.split(' ').all(|word| {
        let has = match word {
            "\\Seen" => flags.seen,
            "\\Answered" => flags.answered,
            "\\Flagged" => flags.flagged,
            "\\Draft" => flags.draft,
            "\\Deleted" => flags.deleted,
            word => flags
                .keywords
                .iter()
                .any(|own| own.as_str().eq_ignore_ascii_case(word)),
        };
        has == set
    })
}

/// The new places a server told, as far as they can be believed: only messages that were asked for,
/// each once, and as many new UIDs as old ones. Otherwise a wrong answer would put a snooze or an
/// undo on another mail.
struct CopyUids<'a> {
    asked: &'a UidSet,
    pairs: Vec<(Uid, NewPlace)>,
    from: UidSet,
    lied: bool,
}

impl<'a> CopyUids<'a> {
    fn new(asked: &'a UidSet) -> Self {
        Self {
            asked,
            pairs: Vec::new(),
            from: UidSet::new(),
            lied: false,
        }
    }

    fn take(&mut self, line: &StatusLine) {
        let Some(Code::CopyUid { validity, from, to }) = &line.code else {
            return;
        };
        // Counted before they are listed: a range may stand for four thousand million.
        let fits = from.len() == to.len() && from.len() <= self.asked.len();
        if !fits {
            self.lied = true;
            return;
        }
        let olds = UidList::to_set(from);
        let news = to.to_set();
        self.lied |= olds.len() != from.len()
            || news.len() != to.len()
            || !olds.difference(self.asked).is_empty()
            || !olds.intersection(&self.from).is_empty();
        if self.lied {
            return;
        }
        self.from = self.from.union(&olds);
        self.pairs
            .extend(from.iter().zip(to.iter()).map(|(old, uid)| {
                (
                    old,
                    NewPlace {
                        validity: *validity,
                        uid,
                    },
                )
            }));
    }

    fn said(&self) -> bool {
        !self.lied && !self.pairs.is_empty()
    }

    /// Records what is certain and returns the messages about which nothing was said.
    fn settle(self, moved: &mut Moved) -> UidSet {
        if self.lied {
            tracing::warn!("the server reported new message numbers that cannot be right");
            return self.asked.clone();
        }
        moved
            .done
            .extend(self.pairs.into_iter().map(|(old, new)| (old, Some(new))));
        self.asked.difference(&self.from)
    }
}

#[cfg(test)]
mod tests {
    use my_mail_net::ServerText;

    use super::*;

    fn set(text: &str) -> UidSet {
        UidList::parse(text.as_bytes()).unwrap().to_set()
    }

    fn told(asked: &str, codes: &[(&str, &str)]) -> (Moved, UidSet, bool) {
        let asked = set(asked);
        let mut told = CopyUids::new(&asked);
        for (from, to) in codes {
            told.take(&StatusLine {
                status: Status::Ok,
                code: Some(Code::CopyUid {
                    validity: UidValidity::new(9).unwrap(),
                    from: UidList::parse(from.as_bytes()).unwrap(),
                    to: UidList::parse(to.as_bytes()).unwrap(),
                }),
                text: ServerText::default(),
            });
        }
        let said = told.said();
        let mut moved = Moved::default();
        let rest = told.settle(&mut moved);
        (moved, rest, said)
    }

    #[test]
    fn new_places_are_paired_in_the_servers_order() {
        let (moved, rest, said) = told("1:9", &[("3,1:2", "7:9"), ("5", "20")]);
        assert!(said);
        let pairs: Vec<_> = moved
            .done
            .iter()
            .map(|(old, new)| (old.get(), new.unwrap().uid.get()))
            .collect();
        assert_eq!(pairs, [(3, 7), (1, 8), (2, 9), (5, 20)]);
        assert_eq!(rest, set("4,6:9"));
    }

    #[test]
    fn new_places_that_cannot_be_right_are_not_believed() {
        for codes in [
            &[("1:2", "5")][..],
            &[("10", "5")],
            &[("1,1", "5,6")],
            &[("1:2", "5,5")],
            &[("1", "5"), ("1", "6")],
            &[("1:4294967295", "1:4294967295")],
        ] {
            let (moved, rest, said) = told("1:3", codes);
            assert!(moved.done.is_empty() && !said, "{codes:?}");
            assert_eq!(rest, set("1:3"));
        }
    }
}
