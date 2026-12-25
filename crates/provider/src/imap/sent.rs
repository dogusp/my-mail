//! Whether a message my-mail sent left, when the server's answer was lost, and which copy in Sent is its.
//!
//! These are two questions. The `Message-ID` of a sealed message has 128 bits of chance in it and was on no server before the
//! message was handed over. Whoever can write it has read the message, so any message with it and our own date shows **that it
//! was sent**, also a forged one. It does not show **which one is our copy**: for that there must be exactly one, and its size has to fit.
//! Only such a one is named, so that nobody binds, changes or removes a stranger's.
//!
//! The same chance makes a second sign of it: a message that names ours, because it answers it or has it attached, comes from somebody
//! who had it ([`ImapMailbox::is_told_of`]). So a report that it could not be delivered shows that it was sent.

use std::collections::HashSet;

use my_mail_imap::{
    Condition, Connection, FolderRef, ImapError, MessageRecord, PartPath, Query, Term, Uid, UidSet,
    UidValidity,
};
use my_mail_mime::{Mime, TransferEncoding};
use my_mail_model::{Day, InternetId, ServerId, Timestamp};

use super::act::{named, read};
use super::ids::{Mark, message_id};
use super::keep::newest_in;
use super::{ImapMailbox, OldDraft, OwnCopy, map, validity_of};
use crate::error::ProviderError;

/// How many bytes a server may add to a message it keeps: lines about its way.
const MOST_ADDED: u64 = 64 * 1024;

/// How many of the newest messages of a folder are looked into for one that names ours, and how many that the server's search finds
/// beside them, which can be behind or not look into what is attached.
const MOST_NEW: u32 = 100;
const MOST_FOUND: u32 = 20;

/// The header of an attached message is within so many bytes.
const HEADER: usize = 64 * 1024;

/// Where a folder stood before a message was handed over. To be stored with the attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderPosition {
    /// The folder's numbering.
    pub validity: u32,
    /// The number the next message was to get, when the server said.
    pub next: Option<u32>,
}

/// A message that was handed over, or may have been.
#[derive(Debug, Clone, Copy)]
pub struct SentMessage<'a> {
    /// Its `Message-ID`, made by my-mail and on no server before the attempt.
    pub internet_id: &'a InternetId,
    /// The date in its header.
    pub written_at: Timestamp,
    /// The size of what was handed over, in bytes.
    pub size: u64,
    /// The size of the copy that was made for Sent, which names Bcc; the same when there is none.
    pub copy_size: u64,
    /// Where the folder stood before the first attempt, when that is known. The server's search can be behind, so all that came
    /// since is looked at one by one.
    pub since: Option<FolderPosition>,
}

/// What a look for a sent message showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SentLook {
    /// None is there, which proves nothing: it may come later, or the server keeps no copies.
    Nothing,
    /// It was sent, and this is the one copy. That its id is another than that of a copy we put there does not make them two: the folder
    /// may have been numbered anew. Of two that are there one is removed with [`ImapMailbox::remove_old`] only.
    Copy(ServerId),
    /// It was sent, and nobody can say which is its copy: there are several, or the size does not fit.
    Somewhere,
    /// One of its name says something else, or the server could not describe what it found. Nothing follows from it.
    Unsure,
}

impl ImapMailbox {
    /// Where this folder stands now.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]. A message can go without it: later looks are less thorough then.
    pub async fn position(&self, folder: &ServerId) -> Result<FolderPosition, ProviderError> {
        let place = self.place(folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let open = connection.open(&place.name).await?;
        Ok(FolderPosition {
            validity: open.validity.get(),
            next: open.uid_next.map(Uid::get),
        })
    }

    /// Looks in this folder, which is Sent or, for a message to oneself, the Inbox, for a message that was handed over.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; then it is as unknown as before.
    pub async fn was_sent(
        &self,
        folder: &ServerId,
        sent: &SentMessage<'_>,
    ) -> Result<SentLook, ProviderError> {
        let place = self.place(folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let validity = validity_of(&mut connection, &place.name).await?;
        let known = sent
            .since
            .and_then(|since| UidValidity::new(since.validity).zip(since.next.and_then(Uid::new)))
            .map(|(validity, next)| Mark::new(validity, next))
            .filter(|mark| mark.in_numbering(validity).is_some());
        let since = match known {
            Some(mark) => Some(mark),
            None => newest_in(&mut connection, &place.name, validity).await?,
        };
        let (validity, records, others) =
            named(&mut connection, &place.name, sent.internet_id, since).await?;
        let mut fitting = records.iter().filter(|record| is_dated(record, sent));
        let first = fitting.next();
        let is_only_one = first.is_some() && records.len() == 1 && !others;
        Ok(match first {
            Some(record) if is_only_one && has_its_size(record, sent) => {
                let id = message_id(folder, validity, record.uid);
                self.held(&mut connection, id)
                    .await?
                    .map_or(SentLook::Somewhere, SentLook::Copy)
            }
            Some(_) => SentLook::Somewhere,
            None if records.is_empty() && !others => SentLook::Nothing,
            None => SentLook::Unsure,
        })
    }

    /// Removes the copy we put into Sent, when the server's own came after it. Only when exactly these two have the name, and each is seen
    /// to be what it is said to be: ours by its number and size, the other by its date and size. In doubt both stay.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; then nothing is known to be removed.
    pub async fn yield_in_sent(
        &self,
        folder: &ServerId,
        sent: &SentMessage<'_>,
        ours: &ServerId,
    ) -> Result<Option<ServerId>, ProviderError> {
        let (records, others) = {
            let place = self.place(folder)?;
            let mut connection = self.connection_for(&place.name).await?;
            let validity = validity_of(&mut connection, &place.name).await?;
            let since = newest_in(&mut connection, &place.name, validity).await?;
            let (validity, records, others) =
                named(&mut connection, &place.name, sent.internet_id, since).await?;
            // No more than two are of use.
            let mut held = Vec::with_capacity(2);
            for record in records.into_iter().take(3) {
                let id = message_id(folder, validity, record.uid);
                let Some(id) = self.held(&mut connection, id).await? else {
                    return Ok(None);
                };
                held.push((id, record));
            }
            (held, others)
        };
        let is_ours = |(id, _): &(ServerId, MessageRecord)| id == ours;
        let (ours, theirs) = match records.as_slice() {
            // The guard is asked for each order.
            [one, other] | [other, one] if !others && is_ours(one) && !is_ours(other) => {
                (one, other)
            }
            _ => return Ok(None),
        };
        // Both say when it was written, and each has a size that a copy of it can have.
        let own = |(id, record): &(ServerId, MessageRecord)| {
            let fits = is_dated(record, sent) && has_its_size(record, sent);
            record.size.filter(|_| fits).map(|size| OwnCopy {
                server_id: id.clone(),
                internet_id: sent.internet_id.clone(),
                size,
            })
        };
        let Some((goes, stays)) = own(ours).zip(own(theirs)) else {
            return Ok(None);
        };
        let said = self.remove_old(&goes, &stays).await?;
        Ok((said == OldDraft::Removed).then_some(stays.server_id))
    }

    /// Whether a message in this folder, which is the Inbox, shows that one was sent: it answers it, or has it attached, as the report
    /// of a server has that could not deliver it. "No" proves nothing.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; then it is as unknown as before.
    pub async fn is_told_of(
        &self,
        folder: &ServerId,
        sent: &SentMessage<'_>,
    ) -> Result<bool, ProviderError> {
        let place = self.place(folder)?;
        let mut connection = self.connection_for(&place.name).await?;
        let validity = validity_of(&mut connection, &place.name).await?;
        let at = FolderRef {
            name: &place.name,
            validity,
        };
        let candidates = candidates(&mut connection, at, sent).await?;
        if candidates.is_empty() {
            return Ok(false);
        }
        let (records, _) = read(&mut connection, at, &candidates).await?;
        if records.iter().any(|record| answers(record, sent)) {
            return Ok(true);
        }
        // By their encodings, as each is asked for together with the others like it.
        let attached: Vec<_> = records.iter().flat_map(attached).collect();
        let encodings: HashSet<_> = attached.iter().map(|(.., encoding)| *encoding).collect();
        for encoding in encodings {
            let alike = attached.iter().filter(|(.., one)| *one == encoding);
            let parts: Vec<_> = alike.map(|(uid, path, _)| (*uid, path.clone())).collect();
            for some in parts.chunks(MOST_PARTS) {
                let beginnings = connection.beginnings(at, some, HEADER).await?;
                if beginnings
                    .iter()
                    .any(|(_, bytes)| is_named(bytes, encoding, sent.internet_id))
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// How many beginnings are asked for at once.
const MOST_PARTS: usize = 50;

/// The messages that may name `sent`: the newest, whenever they came, and what the server finds of those since it was written.
async fn candidates(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    sent: &SentMessage<'_>,
) -> Result<UidSet, ImapError> {
    let newest = connection.newest_uids(folder, MOST_NEW).await?;
    // The day is that of the server's clock and place.
    let since = Day::from_epoch_days(sent.written_at.unix_millis().div_euclid(DAY) - 1);
    let since = since.map(|day| Condition::Is(Term::Since(day)));
    let name = Condition::Is(Term::Anywhere(sent.internet_id.as_str().to_owned()));
    let naming = Query {
        conditions: since.into_iter().chain([name]).collect(),
        newest: Some(MOST_FOUND),
    };
    match connection.search(folder, &naming).await {
        Ok(found) => Ok(newest.union(&found)),
        // A server may be unwilling to look through whole messages, and some names no search can carry.
        Err(ImapError::Refused(_) | ImapError::InvalidInput(_)) => Ok(newest),
        Err(error) => Err(error),
    }
}

/// The milliseconds of a day.
const DAY: i64 = 24 * 3600 * 1000;

/// Whether it says that it answers ours, or stands in a conversation after it.
fn answers(record: &MessageRecord, sent: &SentMessage<'_>) -> bool {
    let nowhere = ServerId::provisional(0);
    UidValidity::new(1).is_some_and(|validity| {
        let placed = map::placed(&nowhere, validity, record, None);
        placed.references.iter().any(|id| id == sent.internet_id)
    })
}

/// The messages attached to this one, or their headers alone, each with how it is encoded.
fn attached(record: &MessageRecord) -> Vec<(Uid, PartPath, TransferEncoding)> {
    let parts = record.structure.as_ref().map_or(&[][..], |all| all.parts());
    let is_message = |media: &str, subtype: &str| {
        matches!(
            (media, subtype),
            ("message", "rfc822" | "global" | "global-headers") | ("text", "rfc822-headers")
        )
    };
    parts
        .iter()
        .filter(|part| is_message(&part.media, &part.subtype))
        .filter_map(|part| {
            let encoding = TransferEncoding::of_label(&part.encoding);
            Some((record.uid, part.path.clone()?, encoding))
        })
        .collect()
}

/// Whether the message that begins with these bytes has this name.
fn is_named(bytes: &[u8], encoding: TransferEncoding, name: &InternetId) -> bool {
    let Ok(mime) = Mime::read(encoding.decode(bytes)) else {
        return false;
    };
    let named = mime.message().message_id();
    named.and_then(|id| InternetId::new(id.as_str())).as_ref() == Some(name)
}

/// Whether the message has the name and the date of ours, to the second, which is all a header has.
fn is_dated(record: &MessageRecord, sent: &SentMessage<'_>) -> bool {
    let nowhere = ServerId::provisional(0);
    let Some(validity) = UidValidity::new(1) else {
        return false;
    };
    let placed = map::placed(&nowhere, validity, record, None);
    let seconds = |time: Timestamp| time.unix_millis().div_euclid(1000);
    placed.internet_id.as_ref() == Some(sent.internet_id)
        && placed.message.sent_at.map(seconds) == Some(seconds(sent.written_at))
}

fn has_its_size(record: &MessageRecord, sent: &SentMessage<'_>) -> bool {
    let least = sent.size.min(sent.copy_size);
    let most = sent.size.max(sent.copy_size).saturating_add(MOST_ADDED);
    record
        .size
        .is_some_and(|size| (least..=most).contains(&size))
}
