//! Old mail from an import: `APPEND` with its own date and flags, and the look afterwards. What is common to all providers is told in
//! [`crate::putting`].
//!
//! - **The date and the flags are part of the command**, so there is no moment in which the message is new and unread.
//! - **Only what the folder says it keeps is asked for**: a keyword it does not take would have the whole message refused.
//! - **A message is found by its name, and known by its bytes.** Name, date and size are a stranger's word: nothing is called ours, and
//!   nothing is removed, that was not read whole and is the same. What a server changed while it kept it is unsure, and stays.
//! - **What can't be asked is looked for**: no search can carry a name with letters beyond ASCII, so the whole folder is gone through.
//! - **At Gmail nothing is deleted, it goes into the bin.** To delete a message there takes one label off, and it stays in All Mail.

use std::collections::{HashMap, HashSet};
use std::io::SeekFrom;

use my_mail_imap::{
    Connection, Feature, Flag, FolderRef, ImapError, Keyword, MailboxName, MessageRecord,
    NewMessage, OpenFolder, Role, Uid, UidSet, UidValidity,
};
use my_mail_mime::Mime;
use my_mail_model::{FolderId, FolderName, InternetId, MessageId, ServerId, Timestamp};
use my_mail_store::{
    DeletionResult, DeletionWork, FolderResult, FolderTask, FolderWork, MessageWork, SeenIn, Send,
    Sent,
};
use tokio::io::AsyncSeekExt as _;

use super::act::named;
use super::folders::{delimiter, is_in};
use super::ids::{MessageAt, message_id};
use super::keep::newest_in;
use super::{ImapMailbox, NAME, Place, map, validity_of};
use crate::changes::FolderSent;
use crate::error::{ErrorKind, ProviderError};
use crate::putting::{
    FolderMade, Found, Hashed, Known, KnownPage, Look, MessageFile, Nowhere, OldMessage,
    Permission, PutEnd, PutFacts, PutFolder, PutLoss, PutRefusal, Removed, missing, same_second,
};
use crate::reading::DownloadError;

/// Google: 500 MB a day by IMAP, and beyond it the account is closed to uploads for a day, those of other programs too. So we stop
/// before it (<https://support.google.com/a/answer/1071518>).
const GMAIL_A_DAY: u64 = 450_000_000;
/// How many messages are read at a time.
const AT_ONCE: usize = 500;
/// The most messages of one name that are read whole to know which is ours.
const MOST_ALIKE: usize = 20;
/// How much more than ours a message can have and still be read to the end: lines a server adds.
const ADDED: u64 = 64 * 1024;

/// The flags a message gets here.
fn flags(message: &OldMessage<'_>, open: &OpenFolder) -> Vec<Flag> {
    let mut flags: Vec<Flag> = [
        (message.read, Flag::Seen),
        (message.flagged, Flag::Flagged),
        (message.answered, Flag::Answered),
    ]
    .into_iter()
    .filter_map(|(is_set, flag)| is_set.then_some(flag))
    .collect();
    let keeps = &open.permanent_flags;
    let keywords = message
        .labels
        .iter()
        .filter_map(|name| Keyword::of_name(name.as_str()))
        .filter(|keyword| keeps.any_keyword || keeps.flags.has(keyword));
    flags.extend(keywords.map(Flag::Keyword));
    flags
}

/// What a refusal is about: this message, or everything.
fn refusal(error: ImapError) -> Result<PutEnd, ProviderError> {
    let why = match &error {
        ImapError::TooLarge(_) | ImapError::OverLimit { .. } => PutRefusal::TooLarge,
        // IMAP cannot carry a NUL, and the client says so.
        ImapError::Refused(_) | ImapError::InvalidInput(_) => PutRefusal::NotTaken,
        // Not "busy", which is said to everybody.
        ImapError::Unavailable(reply) if !reply.means_later() => PutRefusal::Failing,
        _ => return Err(error.into()),
    };
    Ok(PutEnd::Refused(why, Some(error.to_string())))
}

/// Whether a server can be asked for this name.
fn is_searchable(name: &InternetId) -> bool {
    name.as_str().bytes().all(|byte| byte.is_ascii_graphic())
}

/// What is known of a message in a folder before it is read.
#[derive(Clone)]
struct Seen {
    uid: Uid,
    /// Its `Message-ID` as it stands there.
    name: Option<InternetId>,
    date: Option<Timestamp>,
    size: Option<u64>,
}

impl Seen {
    fn of(record: &MessageRecord) -> Self {
        let mime = Mime::read(record.header.0.clone()).ok();
        let name = mime.and_then(|mime| mime.message().header("Message-ID"));
        Self {
            uid: record.uid,
            name: name.as_deref().and_then(InternetId::new),
            date: record.received,
            size: record.size,
        }
    }

    fn is_named(&self, message: &OldMessage<'_>) -> bool {
        self.name.as_ref() == Some(message.internet_id)
    }

    fn is_dated(&self, message: &OldMessage<'_>) -> bool {
        self.date
            .is_some_and(|date| same_second(date, message.date))
    }

    /// Whether it can be this one. Letters beyond ASCII are written in more than one way: with such a name one that has another of the
    /// kind, or none, can be the same.
    fn can_be(&self, message: &OldMessage<'_>) -> bool {
        self.is_named(message)
            || !is_searchable(message.internet_id)
                && !self.name.as_ref().is_some_and(is_searchable)
                && (self.is_dated(message) || self.size == Some(message.size))
    }

    /// Whether it can be this one, changed by the server, though its bytes are others.
    fn can_be_changed(&self, message: &OldMessage<'_>) -> bool {
        self.is_named(message) || self.is_dated(message)
    }
}

/// What the bytes of a message are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Content {
    /// The very same.
    Same,
    Other,
    /// It is not there any more.
    Gone,
}

/// What a message lacks of what it was to have.
fn losses(record: &MessageRecord, message: &OldMessage<'_>) -> Vec<PutLoss> {
    let mut losses = Vec::new();
    if !record
        .received
        .is_some_and(|date| same_second(date, message.date))
    {
        losses.push(PutLoss::Date(record.received));
    }
    if record.flags.seen != message.read {
        losses.push(PutLoss::Read);
    }
    if message.flagged && !record.flags.flagged {
        losses.push(PutLoss::Flag);
    }
    let labels = missing(message.labels, &map::categories(&record.flags.keywords));
    if !labels.is_empty() {
        losses.push(PutLoss::Labels(labels));
    }
    losses
}

/// All these messages; and those the server has and does not describe.
async fn records(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    uids: &UidSet,
) -> Result<(HashMap<Uid, MessageRecord>, UidSet), ImapError> {
    let mut all = HashMap::new();
    let mut unreadable = UidSet::new();
    let mut left = uids.clone();
    while !left.is_empty() {
        let batch = connection.messages(folder, &left).await?;
        if let Some(reply) = batch.busy {
            return Err(ImapError::Unavailable(reply));
        }
        if batch.left.len() >= left.len() {
            return Err(ImapError::Incomplete);
        }
        all.extend(batch.found.into_iter().map(|record| (record.uid, record)));
        unreadable = unreadable.union(&batch.unreadable);
        left = batch.left;
    }
    Ok((all, unreadable))
}

/// A task of the store's queue without the store: its own ids are only handed back.
fn folder_id() -> Result<FolderId, ProviderError> {
    FolderId::from_raw(1).ok_or(ProviderError::Interrupted)
}

impl ImapMailbox {
    /// Where a folder of an import is. The import knows it before the store does, and at Microsoft alone.
    fn put_place(&self, folder: &PutFolder) -> Result<Place, ProviderError> {
        if let Some(path) = &folder.path {
            self.paths.learn(&folder.server_id, path);
        }
        self.place(&folder.server_id)
    }

    pub(crate) async fn may_put(&self, is_second: bool) -> Result<Permission, ProviderError> {
        let tried = async {
            let mut connection = self.connection().await?;
            // A server can sign somebody in and then do nothing for them.
            let inbox = MailboxName::new("INBOX").map_err(ImapError::from)?;
            connection.open(&inbox).await?;
            Ok::<_, ProviderError>(())
        };
        let Err(error) = tried.await else {
            return Ok(Permission::Granted);
        };
        let ProviderError::Imap(cause) = &error else {
            return Err(error);
        };
        let is_shut_out = match cause {
            ImapError::AccessDenied(_) => true,
            // With a token that was just given it is not the token.
            // Everybody has an inbox: one that cannot be opened is not missing.
            ImapError::SignInRefused(_)
            | ImapError::SignInNeeded
            | ImapError::NotFound(_)
            | ImapError::Refused(_) => is_second,
            _ => false,
        };
        if is_shut_out {
            return Ok(Permission::Refused(cause.to_string()));
        }
        Err(error)
    }

    pub(crate) async fn put_facts(
        &self,
        folder: Option<&PutFolder>,
        senders: usize,
    ) -> Result<PutFacts, ProviderError> {
        let name = match folder {
            Some(folder) => self.put_place(folder)?.name,
            None => MailboxName::new("INBOX").map_err(ImapError::from)?,
        };
        let mut connection = self.connection_for(&name).await?;
        let separator = delimiter(&connection.folders().await?);
        let is_gmail = connection.can(Feature::Gmail);
        let keeps_labels = !is_gmail && connection.open(&name).await?.permanent_flags.any_keyword;
        Ok(PutFacts {
            largest: connection.capabilities().append_limit(),
            a_day: is_gmail.then_some(GMAIL_A_DAY),
            separator,
            senders,
            search_lags: false,
            can_delete: !is_gmail && connection.can(Feature::UidPlus),
            keeps_labels,
            date_from_header: false,
        })
    }

    pub(crate) async fn make_put_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> Result<FolderMade, ProviderError> {
        if let Some(parent) = parent {
            self.put_place(parent)?;
        }
        let work = FolderWork {
            folder: folder_id()?,
            task: FolderTask::Create {
                parent: parent.map(|parent| parent.server_id.clone()),
                name: name.clone(),
            },
            unsure: false,
        };
        match self.change_folder(&work).await? {
            FolderSent::At(FolderResult::Made(folder), at) => {
                let path = at.into_iter().next().map(|(_, path)| path);
                if let Some(path) = &path {
                    // The next round of the folder list meets it under the same token.
                    self.paths.learn(&folder.server_id, path);
                }
                Ok(FolderMade::Made(PutFolder {
                    server_id: folder.server_id,
                    path,
                }))
            }
            FolderSent::Taken(details) => Ok(match self.find_put_folder(parent, name).await? {
                Some(folder) => FolderMade::WasThere(folder),
                // The server says it is there and does not list it.
                None => FolderMade::Refused(details),
            }),
            FolderSent::Result(FolderResult::Refused(reason, details)) => {
                if reason == my_mail_model::FailureReason::FolderGone {
                    return Err(ProviderError::Gone(NAME));
                }
                Ok(FolderMade::Refused(details))
            }
            FolderSent::At(..) | FolderSent::Result(_) => Err(ImapError::Incomplete.into()),
        }
    }

    pub(crate) async fn find_put_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> Result<Option<PutFolder>, ProviderError> {
        let parent = parent.map(|parent| self.put_place(parent)).transpose()?;
        let mut connection = self.connection().await?;
        let folders = connection.folders().await?;
        let above = match &parent {
            Some(place) => {
                let above = folders.iter().find(|folder| folder.name == place.name);
                Some(above.ok_or(ProviderError::Gone(NAME))?)
            }
            None => None,
        };
        let wanted = if above.is_none() && name.as_str().eq_ignore_ascii_case("inbox") {
            MailboxName::new("INBOX").map_err(ImapError::from)?
        } else {
            match connection.new_folder_name(above, name.as_str()).await {
                Ok(wanted) => wanted,
                Err(ImapError::InvalidInput(_)) => return Ok(None),
                Err(error) => return Err(error.into()),
            }
        };
        let is_gmail = connection.can(Feature::Gmail);
        Ok(self
            .described_one(folders, is_gmail, &wanted)?
            .map(|(folder, path)| {
                self.paths.learn(&folder.server_id, &path);
                PutFolder {
                    server_id: folder.server_id,
                    path: Some(path),
                }
            }))
    }

    pub(crate) async fn put_old(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        file: &mut dyn MessageFile,
    ) -> Result<PutEnd, ProviderError> {
        let place = self.put_place(folder)?;
        if !place.holds_messages {
            return Err(ProviderError::Gone(NAME));
        }
        file.seek(SeekFrom::Start(0))
            .await
            .map_err(ImapError::Source)?;
        let mut connection = self.connection_for(&place.name).await?;
        let open = connection.open(&place.name).await?;
        if open.read_only {
            return Err(ImapError::ReadOnly.into());
        }
        let flags = flags(&message, open);
        let new = NewMessage {
            source: file,
            size: message.size,
            flags: &flags,
            date: Some(message.date),
        };
        match connection.append(&place.name, new).await {
            Ok(at) => {
                Ok(PutEnd::Put(at.map(|at| {
                    message_id(&folder.server_id, at.validity, at.uid)
                })))
            }
            Err(error) => refusal(error),
        }
    }

    pub(crate) async fn find_old(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        known: &[ServerId],
    ) -> Result<Found, ProviderError> {
        let place = self.put_place(folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let validity = validity_of(&mut connection, &place.name).await?;
        let (validity, seen, unreadable) = if is_searchable(message.internet_id) {
            // The search of a server can be behind. What came last is looked at one by one.
            let since = newest_in(&mut connection, &place.name, validity).await?;
            let (validity, records, unreadable) =
                named(&mut connection, &place.name, message.internet_id, since).await?;
            let seen = records.iter().map(Seen::of).collect();
            (validity, seen, unreadable)
        } else {
            drop(connection);
            let (seen, unreadable) = self.all_in(&place, validity).await?;
            (validity, seen, unreadable)
        };
        let known: HashSet<Uid> = known
            .iter()
            .filter_map(MessageAt::read)
            .filter(|at| at.folder == folder.server_id && at.validity == validity)
            .map(|at| at.uid)
            .collect();
        let seen: Vec<Seen> = seen
            .into_iter()
            .filter(|one| !known.contains(&one.uid))
            .collect();
        self.ours_among(folder, validity, &seen, unreadable, message)
            .await
    }

    /// Every message of a folder, and whether there are others that the server doesn't describe. The connection is free after each part:
    /// it may be the only one there is.
    async fn all_in(
        &self,
        place: &Place,
        validity: UidValidity,
    ) -> Result<(Vec<Seen>, bool), ProviderError> {
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let all = self
            .connection_for(&place.name)
            .await?
            .list_uids(at)
            .await?;
        let all: Vec<Uid> = all.iter().collect();
        let mut seen = Vec::with_capacity(all.len());
        let mut is_unreadable = false;
        for part in all.chunks(AT_ONCE) {
            let uids: UidSet = part.iter().copied().collect();
            let mut connection = self.connection_for(&place.name).await?;
            let (records, unreadable) = records(&mut connection, at, &uids).await?;
            is_unreadable |= !unreadable.is_empty();
            let there = records.values().filter(|record| !record.flags.deleted);
            seen.extend(there.map(Seen::of));
        }
        seen.sort_unstable_by_key(|one| one.uid);
        Ok((seen, is_unreadable))
    }

    /// Which of these messages is ours. Only its bytes say it.
    async fn ours_among(
        &self,
        folder: &PutFolder,
        validity: UidValidity,
        seen: &[Seen],
        unreadable: bool,
        message: OldMessage<'_>,
    ) -> Result<Found, ProviderError> {
        let alike: Vec<&Seen> = seen.iter().filter(|one| one.can_be(&message)).collect();
        if alike.len() > MOST_ALIKE {
            return Ok(Found::Unsure);
        }
        let mut same = Vec::new();
        for one in &alike {
            let id = message_id(&folder.server_id, validity, one.uid);
            if self.content(&id, &message).await? == Content::Same {
                same.push(id);
            }
        }
        Ok(if !same.is_empty() {
            Found::There(same)
        } else if unreadable || alike.iter().any(|one| one.can_be_changed(&message)) {
            Found::Unsure
        } else {
            Found::Nothing
        })
    }

    /// Reads the message with this id and compares it.
    async fn content(
        &self,
        id: &ServerId,
        message: &OldMessage<'_>,
    ) -> Result<Content, ProviderError> {
        let mut nowhere = Nowhere;
        let mut sum = Hashed::new(&mut nowhere);
        let limit = message.size.saturating_add(ADDED);
        match self.download(id, None, &mut sum, limit, |_| {}).await {
            Ok(_) if sum.finish() == *message.sha256 => Ok(Content::Same),
            Err(DownloadError::Provider(error)) if error.kind() == ErrorKind::NotFound => {
                Ok(Content::Gone)
            }
            Err(DownloadError::Provider(error)) => Err(error),
            // Larger, too.
            Ok(_) | Err(_) => Ok(Content::Other),
        }
    }

    pub(crate) async fn look_at_old(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> Result<Vec<Look>, ProviderError> {
        let place = self.put_place(folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let validity = validity_of(&mut connection, &place.name).await?;
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let uid = |id: &ServerId| {
            MessageAt::read(id)
                .filter(|at| at.folder == folder.server_id && at.validity == validity)
                .map(|at| at.uid)
        };
        let mut looks = Vec::with_capacity(messages.len());
        // Those whose names don't compare, as they can be written in more than one way.
        let mut to_read = Vec::new();
        for part in messages.chunks(AT_ONCE) {
            let uids: UidSet = part.iter().filter_map(|(id, _)| uid(id)).collect();
            let (records, unreadable) = records(&mut connection, at, &uids).await?;
            for (id, message) in part {
                let record = uid(id).map(|uid| (uid, records.get(&uid)));
                looks.push(match record {
                    Some((_, Some(record))) if record.flags.deleted => Look::Gone,
                    Some((_, Some(record))) => {
                        let seen = Seen::of(record);
                        if seen.is_named(message) {
                            Look::There(losses(record, message))
                        } else {
                            if seen.can_be(message) {
                                to_read.push((looks.len(), id, message, losses(record, message)));
                            }
                            // Something else lies where the server said it was.
                            Look::CannotTell
                        }
                    }
                    Some((uid, None)) if !unreadable.contains(uid) => Look::Gone,
                    _ => Look::CannotTell,
                });
            }
        }
        drop(connection);
        for (at, id, message, losses) in to_read {
            if self.content(id, message).await? == Content::Same {
                looks[at] = Look::There(losses);
            }
        }
        Ok(looks)
    }

    pub(crate) async fn list_known(
        &self,
        folder: &PutFolder,
        after: Option<&str>,
    ) -> Result<KnownPage, ProviderError> {
        let place = self.put_place(folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let validity = validity_of(&mut connection, &place.name).await?;
        let after = after
            .map(|text| {
                let (numbering, last) = text.split_once('.').ok_or(ImapError::StartOver)?;
                let last: u32 = last.parse().map_err(|_| ImapError::StartOver)?;
                if numbering.parse() == Ok(validity.get()) {
                    Ok(last)
                } else {
                    Err(ImapError::Renumbered { now: validity })
                }
            })
            .transpose()?;
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let all = connection.list_uids(at).await?;
        let mut rest = all
            .iter()
            .filter(|uid| after.is_none_or(|after| uid.get() > after));
        let uids: UidSet = rest.by_ref().take(AT_ONCE).collect();
        let next = rest
            .next()
            .and(uids.last())
            .map(|last| format!("{}.{}", validity.get(), last.get()));
        let (records, unreadable) = records(&mut connection, at, &uids).await?;
        if !unreadable.is_empty() {
            // Nothing can be compared with them; at worst one of them comes in again.
            tracing::debug!(
                messages = unreadable.len(),
                "the server does not describe them"
            );
        }
        let messages = uids
            .iter()
            .filter_map(|uid| records.get(&uid))
            .filter(|record| !record.flags.deleted)
            .map(|record| {
                let placed = map::placed(&folder.server_id, validity, record, None);
                Known {
                    server_id: placed.message.server_id,
                    internet_id: placed.internet_id,
                    date: placed.message.received_at,
                    size: placed.message.size,
                }
            })
            .collect();
        Ok(KnownPage { messages, next })
    }

    pub(crate) async fn count_put(&self, folder: &PutFolder) -> Result<u64, ProviderError> {
        let place = self.put_place(folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let status = connection.folder_status(&place.name).await?;
        let count = status.messages.ok_or(ImapError::Incomplete)?;
        Ok(u64::from(count))
    }

    pub(crate) async fn remove_old_mail(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
        bin: Option<&ServerId>,
    ) -> Result<Vec<Removed>, ProviderError> {
        let place = self.put_place(folder)?;
        let (validity, is_gmail, can_delete) = {
            let mut connection = self.connection_for(&place.name).await?;
            let validity = validity_of(&mut connection, &place.name).await?;
            let is_gmail = connection.can(Feature::Gmail);
            (validity, is_gmail, connection.can(Feature::UidPlus))
        };
        let there = self.numbered(&place, validity, folder, messages).await?;
        let mut all = None;
        let mut now: Vec<Result<ServerId, Removed>> = Vec::with_capacity(messages.len());
        for (id, message) in messages {
            let at = MessageAt::read(id).filter(|at| at.folder == folder.server_id);
            now.push(match at {
                Some(at) if at.validity == validity => match there.get(&at.uid) {
                    Some(true) => match self.content(id, message).await? {
                        Content::Same => Ok(id.clone()),
                        // Somebody else's, or changed by the server: nobody can say.
                        Content::Other => Err(Removed::Left),
                        Content::Gone => Err(Removed::Failed),
                    },
                    Some(false) => Err(Removed::Failed),
                    None => Err(Removed::Gone),
                },
                // The numbers mean nothing any more. The folder is gone through once for all of them.
                Some(_) => {
                    let (seen, unreadable) = match &mut all {
                        Some(all) => all,
                        all => all.insert(self.all_in(&place, validity).await?),
                    };
                    let found = self
                        .ours_among(folder, validity, seen, *unreadable, *message)
                        .await?;
                    match found {
                        Found::There(mut ids) if ids.len() == 1 => ids.pop().ok_or(Removed::Left),
                        Found::Nothing => Err(Removed::Gone),
                        _ => Err(Removed::Left),
                    }
                }
                None => Err(Removed::Left),
            });
        }
        let ids = now.iter().filter_map(|id| id.as_ref().ok()).cloned();
        let bin = match bin {
            None if is_gmail => self.bin().await?,
            bin => bin.cloned(),
        };
        let done = match bin {
            _ if can_delete && !is_gmail => self.delete_put(folder, ids).await,
            Some(bin) if bin != folder.server_id => self.bin_put(ids, &bin).await?,
            _ => ids.map(|id| (id, Removed::Left)).collect(),
        };
        Ok(now
            .into_iter()
            .map(|id| match id {
                Ok(id) => done.get(&id).copied().unwrap_or(Removed::Failed),
                Err(removed) => removed,
            })
            .collect())
    }

    /// Which of the messages with numbers of today are there; `false` for one the server doesn't describe.
    async fn numbered(
        &self,
        place: &Place,
        validity: UidValidity,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> Result<HashMap<Uid, bool>, ProviderError> {
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let uids: Vec<Uid> = messages
            .iter()
            .filter_map(|(id, _)| MessageAt::read(id))
            .filter(|at| at.folder == folder.server_id && at.validity == validity)
            .map(|at| at.uid)
            .collect();
        let mut there = HashMap::with_capacity(uids.len());
        for part in uids.chunks(AT_ONCE) {
            let uids: UidSet = part.iter().copied().collect();
            let mut connection = self.connection_for(&place.name).await?;
            let (records, unreadable) = records(&mut connection, at, &uids).await?;
            there.extend(unreadable.iter().map(|uid| (uid, false)));
            there.extend(records.into_keys().map(|uid| (uid, true)));
        }
        Ok(there)
    }

    /// The account's bin, where the server says which it is.
    async fn bin(&self) -> Result<Option<ServerId>, ProviderError> {
        let folders = self.connection().await?.folders().await?;
        let bin = folders
            .iter()
            .find(|folder| folder.role == Some(Role::Trash) && folder.selectable);
        let Some(name) = bin.map(|bin| bin.name.clone()) else {
            return Ok(None);
        };
        let found = self.described_one(folders, true, &name)?;
        Ok(found.map(|(folder, path)| {
            self.paths.learn(&folder.server_id, &path);
            folder.server_id
        }))
    }

    async fn delete_put(
        &self,
        folder: &PutFolder,
        ids: impl Iterator<Item = ServerId>,
    ) -> HashMap<ServerId, Removed> {
        let work = ids.map(|server_id| DeletionWork {
            server_id,
            folders: vec![SeenIn {
                folder: folder.server_id.clone(),
                bin: None,
            }],
        });
        let deleted = self.delete_forever(work.collect()).await;
        if let Some(error) = &deleted.stopped {
            tracing::debug!(%error, "not all of an import could be removed");
        }
        let said = |result| match result {
            DeletionResult::Gone => Removed::Gone,
            DeletionResult::MovedElsewhere(_) => Removed::Left,
            DeletionResult::Refused(..) | DeletionResult::Failing(_) => Removed::Failed,
        };
        let results = deleted.results.into_iter();
        results.map(|(id, result)| (id, said(result))).collect()
    }

    async fn bin_put(
        &self,
        ids: impl Iterator<Item = ServerId>,
        bin: &ServerId,
    ) -> Result<HashMap<ServerId, Removed>, ProviderError> {
        let to = folder_id()?;
        let message = MessageId::from_raw(1).ok_or(ProviderError::Interrupted)?;
        let work = ids.map(|server_id| MessageWork {
            message,
            server_id,
            sends: vec![Send::Move {
                folder: to,
                server_id: bin.clone(),
            }],
        });
        let sent = self.act(work.collect()).await?;
        let mut done: HashMap<ServerId, Removed> = sent
            .report
            .into_iter()
            .map(|(work, sent)| {
                let is_moved = matches!(sent.as_slice(), [Sent::Moved(_) | Sent::Done]);
                let said = if is_moved {
                    Removed::Gone
                } else {
                    Removed::Failed
                };
                (work.server_id, said)
            })
            .collect();
        done.extend(sent.gone.into_iter().map(|id| (id, Removed::Gone)));
        Ok(done)
    }

    pub(crate) async fn remove_put_folder(
        &self,
        folder: &PutFolder,
    ) -> Result<bool, ProviderError> {
        let name = self.put_place(folder)?.name;
        let mut connection = self.connection().await?;
        let folders = connection.folders().await?;
        let Some(there) = folders.iter().find(|one| one.name == name) else {
            return Ok(true);
        };
        let has_folders = folders
            .iter()
            .any(|one| one.name != name && is_in(&one.name, &name, there.delimiter));
        if name.is_inbox() || has_folders {
            return Ok(false);
        }
        // Asked right before: the server deletes what is in it, too.
        if there.selectable && connection.folder_status(&name).await?.messages != Some(0) {
            return Ok(false);
        }
        connection.delete_folder(&name).await?;
        let folders = connection.folders().await?;
        Ok(!folders.iter().any(|one| one.name == name))
    }
}
