//! Where a round of the mailbox stands, as the text the store keeps.
//!
//! `v1:<what>:<history>[:<now>][:again=<when>][:after=<message>]`. The history's number is from **before** anything of the round was
//! read, so whatever happens meanwhile is told by the next one.
//!
//! **A round goes on from the last message it told, not from a number of messages.** The messages of a round are told in the order of
//! their ids, which never change: so a new start of my-mail finds the place again, however much came or went.

use my_mail_gmail::{HistoryId, MessageId};
use my_mail_model::{DeltaCursor, DeltaLink, Timestamp};

use super::NAME;
use crate::error::ProviderError;

const VERSION: &str = "v1";
const AGAIN: &str = "again=";
/// The last of them, as an id may have a colon itself.
const AFTER: &str = ":after=";

/// Where to go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Step {
    /// The newest messages are there; now everything is listed.
    List,
    /// The lists were told up to this message.
    Listed {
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
    /// The lists never agreed: they are read once more at this time.
    pub(super) again: Option<Timestamp>,
}

impl Position {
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
            "list" => Step::List,
            "rest" => Step::Rest,
            "listed" => Step::Listed {
                after: after.take()?,
            },
            "changes" => Step::Changes {
                now: HistoryId::new(parts.next()?.parse().ok()?),
                after: after.take()?,
            },
            _ => return None,
        };
        let again = match parts.next() {
            Some(again) => {
                let at = again.strip_prefix(AGAIN)?.parse().ok()?;
                Some(Timestamp::from_unix_millis(at))
            }
            None => None,
        };
        (parts.next().is_none() && after.is_none()).then_some(Self {
            step,
            history,
            again,
        })
    }

    fn write(&self) -> String {
        let history = self.history;
        let (what, after) = match &self.step {
            Step::List => (format!("list:{history}"), None),
            Step::Rest => (format!("rest:{history}"), None),
            Step::Listed { after } => (format!("listed:{history}"), Some(after)),
            Step::Changes { now, after } => (format!("changes:{history}:{now}"), Some(after)),
        };
        let again = self
            .again
            .map(|again| format!(":{AGAIN}{}", again.unix_millis()))
            .unwrap_or_default();
        let after = after
            .map(|after| format!("{AFTER}{after}"))
            .unwrap_or_default();
        format!("{VERSION}:{what}{again}{after}")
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
            Step::List,
            Step::Rest,
            Step::Listed {
                after: id("18c0000000000001"),
            },
            Step::Changes {
                now: HistoryId::new(u64::MAX),
                after: id("odd:after=again=1"),
            },
        ] {
            for again in [None, Some(Timestamp::from_unix_millis(1_766_484_000_000))] {
                let position = Position {
                    step: step.clone(),
                    history: HistoryId::new(77),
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
            "v1:list:1:after=2",
            "v1:listed:1",
            "v1:listed:1:after=",
            "v1:listed:1:2:after=3",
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
