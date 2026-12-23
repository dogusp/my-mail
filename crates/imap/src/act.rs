//! Changing messages: flags, moving, copying, deleting for good.
//!
//! Messages are named by UID only, in portions. When the connection breaks in the middle, the result
//! says of every message whether it was done, was not, or whether nobody knows.
//!
//! **A plain `EXPUNGE` or `CLOSE` is never sent.** Either removes every message marked as deleted,
//! also those another program marked. Only `UID EXPUNGE` with the very UIDs is used; a server
//! without it ([`Feature::UidPlus`]) cannot delete for good here.

use crate::capability::Feature;
use crate::connection::{Connection, FolderRef, Incoming, cut_at, keep_nothing};
use crate::error::ImapError;
use crate::mutf7::MailboxName;
use crate::response::{Code, Keyword, Status, StatusLine, Untagged};
use crate::scan::MAX_SET;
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
    /// Done. A message that was not there any more counts as done.
    pub done: UidSet,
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
    /// Moved (or copied), and where to. `None`: the server did not say;
    /// [`Connection::find_message`] looks for it.
    pub done: Vec<(Uid, Option<NewPlace>)>,
    /// Not there any more, says the server.
    pub gone: UidSet,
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
        let what = if set {
            "+FLAGS.SILENT"
        } else {
            "-FLAGS.SILENT"
        };
        let words = format!("{what} ({flags})");
        self.in_portions(validity, uids, "UID STORE", &words).await
    }

    /// Runs a command that changes messages, portion by portion, and stops at the first failure.
    /// `validity` is the generation the UIDs belong to.
    async fn in_portions(
        &mut self,
        validity: Option<UidValidity>,
        uids: &UidSet,
        name: &'static str,
        words: &str,
    ) -> Acted {
        let mut acted = Acted::default();
        let slow = self.timeouts().slow;
        let mut portions = uids.portions(self.batch(), MAX_SET).into_iter();
        for portion in portions.by_ref() {
            if let Err(error) = self.still(validity) {
                acted.left = portion;
                acted.error = Some(error);
                break;
            }
            let mut command = self.command(name).uids(&portion);
            if !words.is_empty() {
                command = command.word(words);
            }
            // Every message may be told about.
            let command = command.expecting(5_000, 0);
            let line = match self.run(command, None, slow, &mut keep_nothing).await {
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
                acted.done = acted.done.union(&portion);
                continue;
            }
            if line.status == Status::Ok {
                // The server's own limit: some of them were done, and it does not hurt to do it again,
                // but which they were is not known.
                acted.unknown = portion;
                break;
            }
            let error = ImapError::refused(name, &line);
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
        acted.left = portions.fold(acted.left, |left, portion| left.union(&portion));
        acted
    }

    /// Moves messages to another folder.
    ///
    /// Without `MOVE` on the server they are copied, and the originals are marked as deleted and, where
    /// that is possible, removed.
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
        let mut moved = self.transfer(folder, "UID COPY", uids, target).await?;
        let copied = std::mem::take(&mut moved.done);
        if copied.is_empty() {
            return Ok(moved);
        }
        let originals: UidSet = copied.iter().map(|(uid, _)| *uid).collect();
        let validity = Some(folder.validity);
        let marked = self.store(validity, &originals, "\\Deleted", true).await;
        for entry in copied {
            if marked.done.contains(entry.0) {
                moved.done.push(entry);
            } else {
                moved.copied.push(entry);
            }
        }
        // Marked means gone from the folder already; taking them away is only tidier.
        let expunged = if self.can(Feature::UidPlus) && !marked.done.is_empty() && self.is_usable()
        {
            self.in_portions(validity, &marked.done, "UID EXPUNGE", "")
                .await
                .error
        } else {
            None
        };
        moved.error = moved.error.or(marked.error).or(expunged);
        Ok(moved)
    }

    /// Removes the originals of messages whose copies are in their new folder already
    /// ([`Moved::copied`]). It can be repeated.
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
                .in_portions(validity, &marked.done, "UID EXPUNGE", "")
                .await;
            marked.error = marked.error.or(expunged.error);
        }
        Ok(marked)
    }

    /// Copies messages to another folder.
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
        self.transfer(folder, "UID COPY", uids, target).await
    }

    /// `UID MOVE` or `UID COPY`, portion by portion.
    async fn transfer(
        &mut self,
        folder: FolderRef<'_>,
        name: &'static str,
        uids: &UidSet,
        target: &MailboxName,
    ) -> Result<Moved, ImapError> {
        let mut moved = Moved::default();
        let slow = self.timeouts().slow;
        let validity = Some(folder.validity);
        let mut portions = uids.portions(self.batch(), MAX_SET).into_iter();
        for portion in portions.by_ref() {
            if let Err(error) = self.still(validity) {
                moved.left = portion;
                moved.error = Some(error);
                break;
            }
            let command = self
                .command(name)
                .uids(&portion)
                .folder(target)?
                .expecting(5_000, 0);
            let mut told = CopyUids::new(&portion);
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
                        moved.unknown = rest;
                    } else {
                        moved.left = rest;
                    }
                    moved.error = Some(failure.of_change());
                    break;
                }
            };
            if let Err(error) = self.still(validity) {
                moved.unknown = portion;
                moved.error = Some(error);
                break;
            }
            let said = told.said();
            let rest = told.settle(&mut moved);
            if line.status == Status::Ok && cut_at(&line).is_none() {
                if said {
                    moved.gone = moved.gone.union(&rest);
                } else {
                    moved.done.extend(rest.iter().map(|uid| (uid, None)));
                }
                continue;
            }
            if line.status == Status::Ok {
                // The server's own limit, and it said which were done.
                if said {
                    moved.left = rest;
                } else {
                    moved.unknown = rest;
                }
                break;
            }
            // A copy is all or nothing (RFC 3501), a move may stop halfway (RFC 6851) and then says
            // what was moved. Without UIDPLUS it cannot say so.
            let nothing_happened = name == "UID COPY"
                || line.status == Status::Bad
                || self.can(Feature::UidPlus)
                || line.code == Some(Code::TryCreate);
            if nothing_happened {
                moved.left = rest;
            } else {
                moved.unknown = rest;
            }
            moved.error = Some(ImapError::refused(name, &line));
            break;
        }
        moved.left = portions.fold(moved.left, |left, portion| left.union(&portion));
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
            .in_portions(validity, &marked.done, "UID EXPUNGE", "")
            .await;
        // Not removed, and yet not as they were.
        deleted.marked = std::mem::take(&mut deleted.left);
        deleted.unknown = deleted.unknown.union(&marked.unknown);
        deleted.left = marked.left;
        deleted.error = marked.error.or(deleted.error);
        Ok(deleted)
    }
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
