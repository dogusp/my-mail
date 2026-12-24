//! Where a round of the mailbox stands, as the text the store keeps.
//!
//! `v1:<what>:<history>[:<now>][:told=<history>][:again=<when>][:after=<message>]`. The history's number is from **before** anything of the round was
//! read, so whatever happens meanwhile is told by the next one.
//!
//! **A round goes on from the last message it told, not from a number of messages.** The messages of a round are told in the order of
//! their ids, which never change: so a new start of my-mail finds the place again, however much came or went.

use my_mail_gmail::{HistoryId, MessageId};
use my_mail_model::{DeltaCursor, DeltaLink, Timestamp};

use super::NAME;
use crate::error::ProviderError;

const VERSION: &str = "v1";
const TOLD: &str = "told=";
const AGAIN: &str = "again=";
/// The last of them, as an id may have a colon itself.
const AFTER: &str = ":after=";

/// Where to go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    /// The newest messages are there; now everything is listed.
    List {
        /// How many pages came before the first of the lists. A cursor that stays the same would look like a round without an end.
        waited: u32,
    },
    /// The lists were told up to this message.
    Listed {
        /// How many pages came since that did not go on with the lists.
        waited: u32,
        /// The last one told.
        after: MessageId,
    },
    /// The round is over: what happened since is asked for next.
    Rest,
    /// What happened was told up to this message.
    Changes {
        /// Where the history stood when it was first asked in this round. The next one begins there: those told already may have
        /// changed since.
        now: HistoryId,
        /// The last one told.
        after: MessageId,
    },
}

/// A cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Position {
    pub(super) step: Step,
    /// Where the next round begins, or this one did.
    pub(super) history: HistoryId,
    /// While everything is listed: up to here the history was told in between. The next round begins at `history` all the same, as the
    /// lists may be older than what was told.
    pub(super) told: Option<HistoryId>,
    /// The lists never agreed: they are read once more at this time.
    pub(super) again: Option<Timestamp>,
}

impl Position {
    /// Whether pages came since the last of the lists.
    pub(super) fn has_waited(&self) -> bool {
        matches!(self.step, Step::List { waited } | Step::Listed { waited, .. } if waited > 0)
    }

    /// The same place, one page later.
    pub(super) fn waited(mut self) -> Self {
        if let Step::List { waited } | Step::Listed { waited, .. } = &mut self.step {
            *waited = waited.saturating_add(1);
        }
        self
    }

    /// `None` for what this version did not write.
    pub(super) fn read(text: &str) -> Option<Self> {
        let (text, mut after) = match text.split_once(AFTER) {
            Some((text, id)) => (text, Some(MessageId::new(id)?)),
            None => (text, None),
        };
        let mut parts = text.split(':');
        if parts.next() != Some(VERSION) {
            return None;
        }
        let what = parts.next()?;
        let history = HistoryId::new(parts.next()?.parse().ok()?);
        let step = match what {
            "list" => Step::List {
                waited: parts.next()?.parse().ok()?,
            },
            "rest" => Step::Rest,
            "listed" => Step::Listed {
                waited: parts.next()?.parse().ok()?,
                after: after.take()?,
            },
            "changes" => Step::Changes {
                now: HistoryId::new(parts.next()?.parse().ok()?),
                after: after.take()?,
            },
            _ => return None,
        };
        let mut next = parts.next();
        let told = match next.and_then(|part| part.strip_prefix(TOLD)) {
            Some(told) => {
                next = parts.next();
                Some(HistoryId::new(told.parse().ok()?))
            }
            None => None,
        };
        let again = match next {
            Some(again) => {
                let at = again.strip_prefix(AGAIN)?.parse().ok()?;
                Some(Timestamp::from_unix_millis(at))
            }
            None => None,
        };
        (parts.next().is_none() && after.is_none()).then_some(Self {
            step,
            history,
            told,
            again,
        })
    }

    fn write(&self) -> String {
        let history = self.history;
        let (what, after) = match &self.step {
            Step::List { waited } => (format!("list:{history}:{waited}"), None),
            Step::Rest => (format!("rest:{history}"), None),
            Step::Listed { waited, after } => (format!("listed:{history}:{waited}"), Some(after)),
            Step::Changes { now, after } => (format!("changes:{history}:{now}"), Some(after)),
        };
        let told = self
            .told
            .map(|told| format!(":{TOLD}{told}"))
            .unwrap_or_default();
        let again = self
            .again
            .map(|again| format!(":{AGAIN}{}", again.unix_millis()))
            .unwrap_or_default();
        let after = after
            .map(|after| format!("{AFTER}{after}"))
            .unwrap_or_default();
        format!("{VERSION}:{what}{told}{again}{after}")
    }

    /// As the store keeps it.
    pub(super) fn cursor(&self) -> Result<DeltaCursor, ProviderError> {
        let link: DeltaLink = self
            .write()
            .parse()
            .map_err(|_| ProviderError::UnusableCursor(NAME))?;
        Ok(if self.step == Step::Rest {
            DeltaCursor::Done(link)
        } else {
            DeltaCursor::Next(link)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_position_comes_back() {
        let id = |text| MessageId::new(text).unwrap();
        for step in [
            Step::List { waited: 3 },
            Step::Rest,
            Step::Listed {
                waited: 7,
                after: id("18c0000000000001"),
            },
            Step::Changes {
                now: HistoryId::new(u64::MAX),
                after: id("odd:after=again=1"),
            },
        ] {
            let at = Timestamp::from_unix_millis(1_766_484_000_000);
            for (told, again) in [
                (None, None),
                (None, Some(at)),
                (Some(HistoryId::new(78)), None),
                (Some(HistoryId::new(78)), Some(at)),
            ] {
                let position = Position {
                    step: step.clone(),
                    history: HistoryId::new(77),
                    told,
                    again,
                };
                let cursor = position.cursor().unwrap();
                assert_eq!(Position::read(cursor.link().as_str()), Some(position));
                assert_eq!(
                    matches!(cursor, DeltaCursor::Done(_)),
                    step == Step::Rest,
                    "{cursor:?}"
                );
            }
        }
    }

    #[test]
    fn what_nobody_wrote_is_none() {
        for text in [
            "",
            "v1",
            "v2:rest:1",
            "v1:rest",
            "v1:rest:x",
            "v1:rest:1:again=x",
            "v1:rest:1:2",
            "v1:rest:1:again=1:2",
            "v1:rest:1:after=2",
            "v1:list:1",
            "v1:list:1:x",
            "v1:list:1:0:after=2",
            "v1:list:1:0:told=x",
            "v1:list:1:0:again=1:told=2",
            "v1:listed:1",
            "v1:listed:1:after=",
            "v1:listed:1:after=3",
            "v1:listed:1:x:after=3",
            "v1:listed:1:2",
            "v1:listed:1:2:3:after=3",
            "v1:changes:1:2",
            "v1:changes:1:after=3",
            "v1:changes:1:-1:after=3",
            "v1:other:1",
            "https://graph.example.com/delta",
        ] {
            assert_eq!(Position::read(text), None, "{text}");
        }
    }
}
