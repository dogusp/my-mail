//! Adding a message to a folder: a draft, or the copy of a sent mail.

use my_mail_model::Timestamp;
use tokio::io::AsyncRead;

use crate::act::{Flag, NewPlace};
use crate::capability::Feature;
use crate::command::Command;
use crate::connection::{Connection, Failure, FolderRef, keep_nothing};
use crate::error::ImapError;
use crate::mutf7::MailboxName;
use crate::response::{Code, Status, StatusLine, write_date};
use crate::uids::{Uid, UidSet};

/// A message to add. It is read from `source` as it is sent, so it can be a file.
pub struct NewMessage<'a> {
    /// The message, with CRLF at the end of its lines and no NUL.
    pub source: &'a mut (dyn AsyncRead + Send + Unpin),
    /// Its exact size in bytes.
    pub size: u64,
    /// The flags it gets.
    pub flags: &'a [Flag],
    /// When it arrived or was sent; `None` for now.
    pub date: Option<Timestamp>,
}

/// What became of the draft another one was to replace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldMessage {
    /// It went, or is at least marked as deleted.
    Removed,
    /// It wasn't there any more, so nothing was replaced: another program moved it, removed it, or put a version of its own in its place.
    Gone,
    /// It is still there. [`Replaced::error`] says why, or else the new one was not to be seen and the old one was left alone.
    Left,
}

/// What became of a draft that was to replace another.
#[derive(Debug)]
pub struct Replaced {
    /// Where the new one is, when the server said so.
    pub place: Option<NewPlace>,
    /// What became of the old one.
    pub old: OldMessage,
    /// Why the old one is still there.
    pub error: Option<ImapError>,
}

impl Connection {
    fn check_size(&self, size: u64) -> Result<(), ImapError> {
        match self.capabilities().append_limit() {
            Some(limit) if size > limit => Err(ImapError::OverLimit { size, limit }),
            _ => Ok(()),
        }
    }

    fn with_message(command: Command, message: &NewMessage<'_>) -> Command {
        let words: Vec<&str> = message.flags.iter().map(Flag::as_str).collect();
        let mut command = command;
        if !words.is_empty() {
            command = command.word(format!("({})", words.join(" ")));
        }
        if let Some(date) = message.date.and_then(write_date) {
            command = command.word(format!("\"{date}\""));
        }
        command.upload(message.size)
    }

    async fn upload(
        &mut self,
        command: Command,
        message: NewMessage<'_>,
    ) -> Result<StatusLine, ImapError> {
        let name = command.name();
        let slow = self.timeouts().slow;
        let mut place = None;
        let mut line = self
            .run(command, Some(message.source), slow, &mut |incoming| {
                // `REPLACE` tells the new place before its result.
                if let crate::connection::Incoming::Data(crate::response::Untagged::Status(line)) =
                    &incoming
                    && matches!(line.code, Some(Code::AppendUid { .. }))
                {
                    place.clone_from(&line.code);
                }
                keep_nothing(incoming)
            })
            .await
            .map_err(Failure::of_change)?;
        if line.status != Status::Ok {
            return Err(ImapError::refused(name, &line));
        }
        if !matches!(line.code, Some(Code::AppendUid { .. })) {
            line.code = place;
        }
        Ok(line)
    }

    /// Adds a message to a folder and says where it is, if the server does.
    ///
    /// # Errors
    ///
    /// [`ImapError::OutcomeUnknown`] when the whole message was sent and no result came: look for it
    /// ([`Connection::find_message`]) before adding it again. If the connection broke earlier, the
    /// message is certainly not there. [`ImapError::OverLimit`] or [`ImapError::TooLarge`],
    /// [`ImapError::NotFound`] when there is no such folder, [`ImapError::QuotaExceeded`],
    /// [`ImapError::Source`] when `source` failed or was not `size` bytes long.
    pub async fn append(
        &mut self,
        folder: &MailboxName,
        message: NewMessage<'_>,
    ) -> Result<Option<NewPlace>, ImapError> {
        self.check_size(message.size)?;
        let command = Self::with_message(self.command("APPEND").folder(folder)?, &message);
        let line = self.upload(command, message).await?;
        Ok(new_place(&line))
    }

    /// Saves a new version of a draft and removes the old one, in one step where the server can. The new
    /// one is safe before the old one is touched.
    ///
    /// # Errors
    ///
    /// As [`Connection::append`], and [`ImapError::Renumbered`]; the old draft is then still
    /// there, unless the outcome is unknown. A failure to remove the old one is in
    /// [`Replaced::error`].
    pub async fn replace_message(
        &mut self,
        folder: FolderRef<'_>,
        old: Uid,
        message: NewMessage<'_>,
    ) -> Result<Replaced, ImapError> {
        self.check_size(message.size)?;
        self.at_for_change(folder).await?;
        if self.can(Feature::Replace) {
            // A server says `OK` also when there was nothing to replace, so that is looked at right before. In the moment between the two
            // nobody can know.
            let there = self.look(Some(folder.validity), &UidSet::from(old)).await?;
            if there.is_some_and(|there| there.is_empty()) {
                return Ok(Replaced {
                    place: self.append(folder.name, message).await?,
                    old: OldMessage::Gone,
                    error: None,
                });
            }
            let command = self
                .command("UID REPLACE")
                .word(old.to_string())
                .folder(folder.name)?;
            let line = self
                .upload(Self::with_message(command, &message), message)
                .await?;
            // `OK` is no proof that the old one went.
            let still = self.look(Some(folder.validity), &UidSet::from(old)).await;
            return Ok(Replaced {
                place: new_place(&line),
                old: match &still {
                    Ok(Some(there)) if there.is_empty() => OldMessage::Removed,
                    _ => OldMessage::Left,
                },
                error: still.err(),
            });
        }
        let first = self.next_uid().await?;
        let size = message.size;
        let place = self.append(folder.name, message).await?;
        let is_seen = self.is_added(folder, place, first, size).await;
        if !matches!(is_seen, Ok(true)) {
            return Ok(Replaced {
                place,
                old: OldMessage::Left,
                error: is_seen.err(),
            });
        }
        Ok(match self.finish_move(folder, &UidSet::from(old)).await {
            Ok(acted) => Replaced {
                place,
                old: if !acted.done.is_empty() {
                    OldMessage::Removed
                } else if !acted.gone.is_empty() {
                    OldMessage::Gone
                } else {
                    OldMessage::Left
                },
                error: acted.error,
            },
            Err(error) => Replaced {
                place,
                old: OldMessage::Left,
                error: Some(error),
            },
        })
    }
}

impl Connection {
    /// Whether a message that was just added is there: where the server says, or else as the only one of its size that came.
    async fn is_added(
        &mut self,
        folder: FolderRef<'_>,
        place: Option<NewPlace>,
        first: Uid,
        size: u64,
    ) -> Result<bool, ImapError> {
        let mut uids = self.come_since(folder, first).await?;
        if let Some(place) = place {
            // An older one is another message, the old draft among them.
            if place.validity != folder.validity || !uids.contains(place.uid) {
                return Ok(false);
            }
            uids = UidSet::from(place.uid);
        }
        let found = self.every_message(folder, &uids).await?;
        let same = found
            .found
            .iter()
            .filter(|record| record.size == Some(size) && !record.flags.deleted);
        Ok(same.count() == 1)
    }
}

fn new_place(line: &StatusLine) -> Option<NewPlace> {
    match &line.code {
        Some(Code::AppendUid { validity, uids }) if uids.len() == 1 => {
            uids.iter().next().map(|uid| NewPlace {
                validity: *validity,
                uid,
            })
        }
        _ => None,
    }
}
