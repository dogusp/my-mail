//! What is known of a move at a server that moves by copying: where the message goes, from which number on its copy can be there, and how
//! it was marked when it was copied.
//!
//! Such a move is three commands, and my-mail can end between any two of them. What was begun is written down before the copy is made
//! ([`MoveLog`]), so that the next start knows which copy is whose: it is finished instead of made again, a move the user wants to
//! somewhere else begins at the copy, and **how the original was marked meanwhile is passed on before it goes**.
//!
//! At Gmail a deletion for good is one too: into the bin, and out of it. There the message's number at Gmail is written down, which is the same in
//! every folder, so that the next try finds it wherever the first one left it.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use my_mail_imap::{
    Connection, Flag, Flags, FolderRef, ImapError, Keyword, MailboxName, Uid, UidSet, UidValidity,
};
use my_mail_model::ServerId;

use super::act::{Verdict, verdict};
use super::ids::{Mark, MessageAt};
use crate::error::ProviderError;

/// The first line of what is written down: how the rest is to be read.
const VERSION: &str = "1";
/// Nothing is known.
const NONE: &str = "-";

/// What a [`MoveLog`] answers with.
pub type Waiting<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// It could not be written or read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the moves that were begun could not be kept")]
pub struct MoveLogUnavailable;

/// Where moves are written down that were begun, one text for each message. It outlives my-mail.
///
/// Whoever keeps it lets go of a text when the message has an answer: it was moved, the move was refused, or the server said where the
/// message is or that it is gone. "Nobody knows" and a try that failed are none. When the message gets another id, because its folder
/// was numbered anew, the text stays with the message. A text that was kept for too long says from where it was, and is not believed of a
/// message that is somewhere else: its "copy" would be the message itself.
pub trait MoveLog: Send + Sync {
    /// Writes these down, in place of what was written of the same messages. It is on the disk when this ends.
    fn begin(&self, moves: Vec<(ServerId, String)>) -> Waiting<'_, Result<(), MoveLogUnavailable>>;

    /// What was written down of these messages.
    fn begun(
        &self,
        messages: Vec<ServerId>,
    ) -> Waiting<'_, Result<HashMap<ServerId, String>, MoveLogUnavailable>>;
}

/// Any [`MoveLog`], or none.
#[derive(Clone, Default)]
pub(super) struct Log(Option<Arc<dyn MoveLog>>);

impl Log {
    pub(super) fn new(log: impl MoveLog + 'static) -> Self {
        Self(Some(Arc::new(log)))
    }

    pub(super) async fn begin(&self, moves: Vec<(ServerId, String)>) -> Result<(), ProviderError> {
        let Some(log) = &self.0 else {
            return Ok(());
        };
        log.begin(moves).await.map_err(unavailable)
    }

    pub(super) async fn begun(
        &self,
        messages: Vec<ServerId>,
    ) -> Result<HashMap<ServerId, Moving>, ProviderError> {
        let Some(log) = self.0.as_ref().filter(|_| !messages.is_empty()) else {
            return Ok(HashMap::new());
        };
        let begun = log.begun(messages).await.map_err(unavailable)?;
        let read = |(id, text): (ServerId, String)| {
            let moving = Moving::read(&text, &id)?;
            Some((id, moving))
        };
        Ok(begun.into_iter().filter_map(read).collect())
    }
}

impl fmt::Debug for Log {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Log")
            .field(&self.0.is_some())
            .finish()
    }
}

fn unavailable(error: MoveLogUnavailable) -> ProviderError {
    tracing::warn!(%error, "a move waits");
    ProviderError::Interrupted
}

/// A move that was begun.
#[derive(Debug, Clone)]
pub(super) struct Moving {
    pub(super) target: ServerId,
    /// What arrives there from here on can be the message.
    pub(super) since: Option<Mark>,
    /// How the message was marked then.
    pub(super) flags: Option<Flags>,
    /// The copy is there, and the original has to go.
    pub(super) copied: Option<ServerId>,
    /// The message's number at Gmail: it goes into the bin to be deleted there for good.
    pub(super) number: Option<u64>,
}

impl Moving {
    pub(super) const fn new(target: ServerId, since: Option<Mark>, flags: Option<Flags>) -> Self {
        Self {
            target,
            since,
            flags,
            copied: None,
            number: None,
        }
    }

    /// The first half of a deletion for good: the message `number` goes into `bin`.
    pub(super) const fn to_delete(bin: ServerId, number: u64) -> Self {
        let mut moving = Self::new(bin, None, None);
        moving.number = Some(number);
        moving
    }

    /// To be written down for the message that had the id `of`: the version, that id, the target, from which number on, the flags, the keywords,
    /// and for a deletion the number at Gmail. None of them has a line's end in it.
    pub(super) fn write(&self, of: &ServerId) -> String {
        let since = self
            .since
            .map_or_else(|| NONE.to_owned(), |mark| mark.to_string());
        let (marks, keywords) = self.flags.as_ref().map_or_else(
            || (NONE.to_owned(), String::new()),
            |flags| {
                let marks = [
                    (flags.seen, 's'),
                    (flags.answered, 'a'),
                    (flags.flagged, 'f'),
                ];
                let marks = marks.iter().filter(|(is_set, _)| *is_set);
                let keywords: Vec<&str> = flags.keywords.iter().map(Keyword::as_str).collect();
                (marks.map(|(_, mark)| *mark).collect(), keywords.join(" "))
            },
        );
        let number = self.number.map(|number| number.to_string());
        let mut lines = vec![
            VERSION,
            of.as_str(),
            self.target.as_str(),
            &since,
            &marks,
            &keywords,
        ];
        lines.extend(number.as_deref());
        lines.join("\n")
    }

    /// Reads [`Self::write`] back for the message that has the id `of` now; `None` for anything else, which says as little as nothing, and for
    /// a message that is not the one that was to be moved, or not there any more.
    pub(super) fn read(text: &str, of: &ServerId) -> Option<Self> {
        let mut lines = text.split('\n');
        if lines.next()? != VERSION {
            return None;
        }
        let then = MessageAt::read(&lines.next()?.parse().ok()?)?;
        let now = MessageAt::read(of)?;
        // Its number may be another one only where the folder was numbered anew.
        if then.is(&now) == Some(false) {
            return None;
        }
        let target = lines.next()?.parse().ok()?;
        if target == now.folder {
            return None;
        }
        let since = match lines.next()? {
            NONE => None,
            mark => Some(Mark::read(mark)?),
        };
        let marks = lines.next()?;
        let keywords = lines.next()?.split(' ').filter_map(Keyword::new);
        let flags = (marks != NONE).then(|| Flags {
            seen: marks.contains('s'),
            answered: marks.contains('a'),
            flagged: marks.contains('f'),
            keywords: keywords.collect(),
            ..Flags::default()
        });
        let number = match lines.next() {
            None => None,
            Some(number) => Some(number.parse().ok()?),
        };
        Some(Self {
            number,
            ..Self::new(target, since, flags)
        })
    }
}

/// What is to be set on a copy, or with `set` false taken from it: what changed at the original since it was copied. Where nobody knows how it
/// was `then`, the original has the last word, as it was the only one anybody saw.
fn missing(now: &Flags, then: Option<&Flags>, copy: &Flags, set: bool) -> Vec<Flag> {
    let is_missing = |now: bool, then: Option<bool>, copy: bool| {
        now == set && copy != set && then.is_none_or(|then| then != now)
    };
    let marks = [
        (Flag::Seen, now.seen, then.map(|then| then.seen), copy.seen),
        (
            Flag::Answered,
            now.answered,
            then.map(|then| then.answered),
            copy.answered,
        ),
        (
            Flag::Flagged,
            now.flagged,
            then.map(|then| then.flagged),
            copy.flagged,
        ),
    ];
    let marks = marks
        .into_iter()
        .filter(|(_, now, then, copy)| is_missing(*now, *then, *copy))
        .map(|(flag, ..)| flag);
    let words = if set { &now.keywords } else { &copy.keywords };
    let words = words
        .iter()
        .filter(|word| {
            is_missing(
                now.has(word),
                then.map(|then| then.has(word)),
                copy.has(word),
            )
        })
        .map(|word| Flag::Keyword(word.clone()));
    marks.chain(words).collect()
}

/// Marks the copy of a message in `to` as its original was marked since. `false` when the copy could not be seen or changed, and nobody
/// can say why: then the original has to stay.
pub(super) async fn pass_on(
    connection: &mut Connection,
    to: &MailboxName,
    copy: &ServerId,
    now: &Flags,
    then: Option<&Flags>,
) -> Result<bool, ImapError> {
    let Some(at) = MessageAt::read(copy) else {
        return Ok(false);
    };
    let folder = FolderRef {
        name: to,
        validity: at.validity,
    };
    let uids = UidSet::from(at.uid);
    let batch = connection.flags(folder, &uids).await?;
    if let Some(reply) = batch.busy {
        return Err(ImapError::Unavailable(reply));
    }
    let Some(there) = batch.found.into_iter().find(|one| one.uid == at.uid) else {
        return Ok(false);
    };
    for set in [true, false] {
        let mut flags = missing(now, then, &there.flags, set);
        if let Some(open) = connection.open_folder().filter(|_| set) {
            // What the folder doesn't keep, no move would bring there.
            let keeps = &open.permanent_flags;
            flags.retain(|flag| match flag {
                Flag::Keyword(word) => keeps.any_keyword || keeps.flags.has(word),
                _ => true,
            });
        }
        if flags.is_empty() {
            continue;
        }
        let error = match connection.change_flags(folder, &uids, &flags, set).await {
            Ok(acted) if acted.done.contains(at.uid) => continue,
            Ok(acted) => acted.error,
            Err(error) => Some(error),
        };
        match error.map(verdict) {
            // It keeps no marks there, whoever sets them.
            Some(Verdict::Refused(..)) => {}
            Some(Verdict::Trouble(error)) => return Err(error),
            Some(Verdict::Failing | Verdict::Look) | None => return Ok(false),
        }
    }
    Ok(true)
}

impl Mark {
    fn read(text: &str) -> Option<Self> {
        let (validity, first) = text.split_once('.')?;
        let validity = UidValidity::new(validity.parse().ok()?)?;
        Some(Self::new(validity, Uid::new(first.parse().ok()?)?))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn flags(marks: [bool; 3], words: &[&str]) -> Flags {
        let [seen, answered, flagged] = marks;
        Flags {
            seen,
            answered,
            flagged,
            keywords: words.iter().filter_map(|word| Keyword::new(word)).collect(),
            ..Flags::default()
        }
    }

    #[test]
    fn what_was_written_down_comes_back() {
        let mark = Mark::read("7.12").unwrap();
        let of: ServerId = "f-0.7.4".parse().unwrap();
        for since in [None, Some(mark)] {
            for flags in [
                None,
                Some(flags([false; 3], &[])),
                Some(flags([true, false, true], &["$Forwarded", "a,b;c-"])),
            ] {
                let moving = Moving::new("f-1.x".parse().unwrap(), since, flags.clone());
                let text = moving.write(&of);
                let read = Moving::read(&text, &of).unwrap();
                assert_eq!((&read.target, &read.flags), (&moving.target, &flags));
                assert_eq!(read.write(&of), text);
                assert_eq!(read.since.is_some(), since.is_some());
            }
        }
        let deletion = Moving::to_delete("f-1".parse().unwrap(), u64::MAX);
        let read = Moving::read(&deletion.write(&of), &of).unwrap();
        assert_eq!(read.number, Some(u64::MAX));
        assert_eq!(read.target, deletion.target);
        let good = "1\nf-0.7.4\nf-1\n7.12\ns\n";
        assert_eq!(Moving::read(good, &of).unwrap().number, None);
        // Numbered anew it is the same message. Under another number, in another folder or where it was to go it is not.
        for (id, is_it) in [
            ("f-0.8.1", true),
            ("f-0.7.5", false),
            ("f-2.7.4", false),
            ("f-1.7.4", false),
            ("f-1.8.1", false),
            ("no-number", false),
        ] {
            let read = Moving::read(good, &id.parse().unwrap());
            assert_eq!(read.is_some(), is_it, "{id}");
        }
        assert!(Moving::read("1\nf-0.7.4\nf-0\n7.12\ns\n", &of).is_none());
        for bad in [
            "",
            "2\nf-0.7.4\nf-1\n7.12\ns\n",
            "1\n\nf-1\n7.12\ns\n",
            "1\nf-0\nf-1\n7.12\ns\n",
            "1\nf-0.7.4\n\n7.12\ns\n",
            "1\nf-0.7.4\nf-1\n0.12\ns\n",
            "1\nf-0.7.4\nf-1\n7\ns\n",
            "1\nf-0.7.4\nf-1\n7.x\ns\n",
            "1\nf-0.7.4\nf-1\n7.12\ns",
            "1\nf-0.7.4\nf-1\n-\n-\n\n",
            "1\nf-0.7.4\nf-1\n-\n-\n\nx",
        ] {
            assert!(Moving::read(bad, &of).is_none(), "{bad:?}");
        }
    }

    proptest! {
        #[test]
        fn no_text_is_trouble(text in ".*") {
            let _ = Moving::read(&text, &"f-0.7.4".parse().unwrap());
        }

        /// Applying what is missing gives the copy what changed at the original, and leaves alone what did not.
        #[test]
        fn what_changed_is_passed_on(
            now in any::<[bool; 4]>(),
            then in any::<Option<[bool; 4]>>(),
            copy in any::<[bool; 4]>(),
        ) {
            let of = |[a, b, c, word]: [bool; 4]| {
                flags([a, b, c], if word { &["Travel"] } else { &[] })
            };
            let list = |flags: &Flags| {
                [flags.seen, flags.answered, flags.flagged, !flags.keywords.is_empty()]
            };
            let (is, before, there) = (of(now), then.map(of), of(copy));
            let mut after = list(&there);
            for set in [true, false] {
                for flag in missing(&is, before.as_ref(), &there, set) {
                    let at = match flag {
                        Flag::Seen => 0,
                        Flag::Answered => 1,
                        Flag::Flagged => 2,
                        _ => 3,
                    };
                    prop_assert_ne!(after[at], set);
                    after[at] = set;
                }
            }
            for at in 0..4 {
                let has_changed = then.is_none_or(|then| then[at] != now[at]);
                prop_assert_eq!(after[at], if has_changed { now[at] } else { copy[at] });
            }
        }
    }
}
