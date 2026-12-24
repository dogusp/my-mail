//! Whether a message my-mail sent left, when the server's answer was lost, and which copy in Sent is its.
//!
//! These are two questions. The `Message-ID` of a sealed message has 128 bits of chance in it and was on no server before the
//! message was handed over. Whoever can write it has read the message, so any message with it and our own date shows **that it
//! was sent**, also a forged one. It does not show **which one is our copy**: for that there must be exactly one, and its size has to fit.
//! Only such a one is named, so that nobody binds, changes or removes a stranger's.

use my_mail_imap::{MessageRecord, Uid, UidValidity};
use my_mail_model::{InternetId, ServerId, Timestamp};

use super::act::named;
use super::ids::{Mark, message_id};
use super::keep::newest_in;
use super::{ImapMailbox, map, validity_of};
use crate::error::ProviderError;

/// How many bytes a server may add to a message it keeps: lines about its way.
const MOST_ADDED: u64 = 64 * 1024;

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
                SentLook::Copy(message_id(folder, validity, record.uid))
            }
            Some(_) => SentLook::Somewhere,
            None if records.is_empty() && !others => SentLook::Nothing,
            None => SentLook::Unsure,
        })
    }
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
