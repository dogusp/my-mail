//! What a message does next after an answer of the server. Pure: the model test goes through every order of answers.
//!
//! - **Nothing is lost**: a message ends as there, or as failed or not certain, which is told, never otherwise.
//! - **What may have arrived is never sent again.** After an answer that never came it stays *asked* and is looked for, after longer and
//!   longer: a server can still be taking it in when my-mail has long gone, so not seeing it proves nothing. After the last look it is told
//!   as not certain. Only one that went with its folder goes again.
//! - An answer about the account, not about the message, holds the import and costs the message nothing.

use std::time::Duration;

use my_mail_model::Timestamp;
use my_mail_provider::ErrorKind;

use super::wait::{Hold, hold_after};

/// When a message whose answer never came is looked for. The server can still be taking it in, and its search can be behind.
const LOOKS: [Duration; 3] = [
    Duration::from_secs(10),
    Duration::from_mins(1),
    Duration::from_mins(5),
];

/// A message the server refuses is offered once more, as a refusal can be about the moment.
const REFUSALS: u32 = 2;

/// So often it is sent when each time no answer comes and it is not there: something about it ends the connection.
const TRIES: u32 = 5;

/// So often a look that ends with an error of its own is made again before the message is told as unsure.
const VAIN_LOOKS: u32 = 10;

/// So many refusals one after the other are about the server, not about the messages.
const IN_A_ROW: usize = 20;

/// Why a message did not come in, or not for certain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Problem {
    /// The file is damaged there.
    Damaged,
    /// It ended the program that reads the file.
    Stopped,
    /// It is no mail.
    NotMail,
    /// It is larger than what the server takes.
    TooLarge,
    /// More came out of the file than it can hold.
    TooMuch,
    /// The connection was too slow for something of its size.
    TooSlow,
    /// The server does not take it.
    Refused,
    /// Its answer never came, however often it was sent, and it is not there.
    NoAnswer,
    /// There is one with its number that has something else in it: nobody knows whether it came in.
    Unsure,
    /// Its answer never came, and the server did not show it, however often it was looked for. It can still appear.
    NotShown,
    /// Its answer never came, and nobody could look for it.
    NotLooked,
}

impl Problem {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 11] = [
        Self::Damaged,
        Self::Stopped,
        Self::NotMail,
        Self::TooLarge,
        Self::TooMuch,
        Self::TooSlow,
        Self::Refused,
        Self::NoAnswer,
        Self::Unsure,
        Self::NotShown,
        Self::NotLooked,
    ];

    /// As it is stored. Never changed.
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::Damaged => "damaged",
            Self::Stopped => "stopped",
            Self::NotMail => "not_mail",
            Self::TooLarge => "too_large",
            Self::TooMuch => "too_much",
            Self::TooSlow => "too_slow",
            Self::Refused => "refused",
            Self::NoAnswer => "no_answer",
            Self::Unsure => "unsure",
            Self::NotShown => "not_shown",
            Self::NotLooked => "not_looked",
        }
    }
}

/// How often a message was tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tried {
    /// How often it was sent, this time included, without those times the account was in the way.
    pub(crate) sent: u32,
    /// How often it was looked for in vain since then.
    pub(crate) looked: u32,
}

/// What came of asking the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    /// It has the message, under this id if it said one.
    There(Option<String>),
    /// It does not take this message. It is certainly not there.
    Refused {
        /// Because of its size.
        too_large: bool,
    },
    /// Nothing about this message. Unless it is [`ErrorKind::OutcomeUnknown`], the message is certainly not there.
    Error {
        /// What.
        kind: ErrorKind,
        /// When the server wants to be asked again.
        after: Option<Duration>,
    },
}

/// What came of looking for a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Look {
    /// It is there.
    There(Option<String>),
    /// It is certainly not: what it was to go into is gone.
    Gone,
    /// It is not seen. The server can be behind, or still at it.
    NotSeen,
    /// Others have its number, and none of them is it for certain.
    Unsure,
    /// Nothing was found out.
    Error {
        /// Why.
        kind: ErrorKind,
        /// When the server wants to be asked again.
        after: Option<Duration>,
    },
}

/// What becomes of the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Next {
    /// It is in.
    There(Option<String>),
    /// It waits to be sent again.
    Again,
    /// The same, and this time does not count: the account was in the way.
    Held,
    /// Nobody knows; it is looked for then.
    LookAt(Timestamp),
    /// It does not come in.
    Failed(Problem),
    /// It may be in, and nobody can say for certain, for this reason: it is named, never sent again and never taken out.
    Unsure(Problem),
}

/// What becomes of the message, and whether the import goes on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    /// The message.
    pub(crate) next: Next,
    /// Why the import waits.
    pub(crate) hold: Option<Hold>,
}

impl From<Next> for Step {
    fn from(next: Next) -> Self {
        Self { next, hold: None }
    }
}

fn soon(now: Timestamp, after: Duration) -> Timestamp {
    let after = i64::try_from(after.as_millis()).unwrap_or(i64::MAX);
    Timestamp::from_unix_millis(now.unix_millis().saturating_add(after))
}

/// After the message was sent. `misses` is how often in a row the server had no time.
pub(crate) fn after_put(answer: Answer, tried: Tried, misses: u32, now: Timestamp) -> Step {
    match answer {
        Answer::There(id) => Next::There(id).into(),
        Answer::Refused { too_large: true } => Next::Failed(Problem::TooLarge).into(),
        Answer::Refused { too_large: false } => refused(tried).into(),
        Answer::Error {
            kind: ErrorKind::OutcomeUnknown,
            ..
        } => Next::LookAt(soon(now, LOOKS[0])).into(),
        // Certainly not there: the time ran out before the server had all of it.
        Answer::Error {
            kind: ErrorKind::TooSlow,
            ..
        } if tried.sent >= TRIES => Next::Failed(Problem::TooSlow).into(),
        Answer::Error { kind, after } => match hold_after(kind, after, misses, now) {
            Some(hold) => Step {
                // Too slow is about its size as well.
                next: if kind == ErrorKind::TooSlow {
                    Next::Again
                } else {
                    Next::Held
                },
                hold: Some(hold),
            },
            None if kind == ErrorKind::TooLarge => Next::Failed(Problem::TooLarge).into(),
            None => refused(tried).into(),
        },
    }
}

fn refused(tried: Tried) -> Next {
    if tried.sent < REFUSALS {
        Next::Again
    } else {
        Next::Failed(Problem::Refused)
    }
}

/// After the message was looked for.
pub(crate) fn after_look(look: Look, tried: Tried, misses: u32, now: Timestamp) -> Step {
    match look {
        Look::There(id) => Next::There(id).into(),
        Look::Unsure => Next::Unsure(Problem::Unsure).into(),
        Look::Gone => send_again(tried).into(),
        Look::NotSeen => {
            let next = usize::try_from(tried.looked).ok();
            match next.and_then(|looked| LOOKS.get(looked + 1)) {
                Some(after) => Next::LookAt(soon(now, *after)).into(),
                None => Next::Unsure(Problem::NotShown).into(),
            }
        }
        // It stays asked, whatever happens to the import: nobody may send it before somebody has looked.
        Look::Error { kind, after } => {
            let hold = match hold_after(kind, after, misses, now) {
                Some(hold) => hold,
                None if misses >= VAIN_LOOKS => return Next::Unsure(Problem::NotLooked).into(),
                None => Hold::busy(after, misses, now),
            };
            Step {
                next: Next::LookAt(hold.until.unwrap_or(now)),
                hold: Some(hold),
            }
        }
    }
}

fn send_again(tried: Tried) -> Next {
    if tried.sent < TRIES {
        Next::Again
    } else {
        Next::Failed(Problem::NoAnswer)
    }
}

/// Watches for a server that refuses everything: without it, all messages would end as failed one after the other.
#[derive(Debug, Default)]
pub(crate) struct Row {
    refused: Vec<i64>,
    /// Those that may be in all the same: they count, and never go again.
    not_shown: usize,
    /// It was too many: whatever was on its way then is given back as well.
    is_over: bool,
}

impl Row {
    /// Takes in what became of message `item`. When too many were refused in a row, gives them back: they are to wait, and
    /// the import holds (also when there is none to give back) with [`ImportReason::Refusing`](super::wait::ImportReason::Refusing).
    pub(crate) fn add(&mut self, item: i64, next: &Next) -> Option<Vec<i64>> {
        match next {
            Next::There(_) => *self = Self::default(),
            Next::Failed(Problem::Refused | Problem::NoAnswer | Problem::TooSlow) => {
                self.refused.push(item);
            }
            Next::Unsure(Problem::NotShown) => self.not_shown += 1,
            Next::Failed(_) | Next::Unsure(_) | Next::Again | Next::Held | Next::LookAt(_) => {
                return None;
            }
        }
        self.is_over |= self.refused.len() + self.not_shown >= IN_A_ROW;
        let is_new = !self.refused.is_empty() || self.not_shown > 0;
        self.not_shown = if self.is_over { 0 } else { self.not_shown };
        (self.is_over && is_new).then(|| std::mem::take(&mut self.refused))
    }
}

#[cfg(test)]
mod tests {
    use super::super::wait::ImportReason;
    use super::*;

    const NOW: Timestamp = Timestamp::from_unix_millis(1_000_000);

    fn tried(sent: u32, looked: u32) -> Tried {
        Tried { sent, looked }
    }

    fn error(kind: ErrorKind) -> Answer {
        Answer::Error { kind, after: None }
    }

    #[test]
    fn a_problem_comes_back_from_its_code() {
        let mut codes = std::collections::HashSet::new();
        for problem in Problem::ALL {
            assert!(codes.insert(problem.code()));
        }
    }

    #[test]
    fn no_answer_is_never_sent_again_unseen() {
        for sent in 1..9 {
            let step = after_put(error(ErrorKind::OutcomeUnknown), tried(sent, 0), 3, NOW);
            let at = Timestamp::from_unix_millis(1_010_000);
            assert_eq!(step, Next::LookAt(at).into());
        }
    }

    #[test]
    fn a_refusal_is_heard_twice() {
        let no =
            |too_large, sent| after_put(Answer::Refused { too_large }, tried(sent, 0), 0, NOW).next;
        assert_eq!(no(false, 1), Next::Again);
        assert_eq!(no(false, 2), Next::Failed(Problem::Refused));
        assert_eq!(no(true, 1), Next::Failed(Problem::TooLarge));
        for kind in [ErrorKind::Other, ErrorKind::AccessDenied] {
            assert_eq!(
                after_put(error(kind), tried(1, 0), 0, NOW).next,
                Next::Again
            );
            let step = after_put(error(kind), tried(2, 0), 0, NOW);
            assert_eq!(step, Next::Failed(Problem::Refused).into());
        }
        let step = after_put(error(ErrorKind::TooLarge), tried(1, 0), 0, NOW);
        assert_eq!(step, Next::Failed(Problem::TooLarge).into());
    }

    #[test]
    fn what_is_about_the_account_costs_the_message_nothing() {
        for kind in [
            ErrorKind::Offline,
            ErrorKind::SignInAgain,
            ErrorKind::Throttled,
            ErrorKind::QuotaExceeded,
            ErrorKind::NotFound,
        ] {
            let step = after_put(error(kind), tried(9, 0), 0, NOW);
            assert_eq!(step.next, Next::Held, "{kind:?}");
            assert!(step.hold.is_some(), "{kind:?}");
        }
    }

    #[test]
    fn it_is_looked_for_until_the_server_must_know() {
        let next = |look, sent, looked| after_look(look, tried(sent, looked), 0, NOW).next;
        let at =
            |seconds: i64| Next::LookAt(Timestamp::from_unix_millis(1_000_000 + seconds * 1000));
        assert_eq!(next(Look::NotSeen, 1, 0), at(60));
        assert_eq!(next(Look::NotSeen, 1, 1), at(300));
        let not_shown = Next::Unsure(Problem::NotShown);
        assert_eq!(next(Look::NotSeen, 1, 2), not_shown);
        assert_eq!(next(Look::NotSeen, 1, u32::MAX), not_shown);
        assert_eq!(next(Look::Gone, 4, 0), Next::Again);
        assert_eq!(next(Look::Gone, 5, 0), Next::Failed(Problem::NoAnswer));
        assert_eq!(next(Look::Unsure, 1, 0), Next::Unsure(Problem::Unsure));
        let id = Some("7".to_owned());
        assert_eq!(next(Look::There(id.clone()), 1, 0), Next::There(id));
    }

    #[test]
    fn a_look_that_fails_leaves_it_asked() {
        for kind in [ErrorKind::Offline, ErrorKind::Other, ErrorKind::NotFound] {
            let step = after_look(Look::Error { kind, after: None }, tried(9, 9), 0, NOW);
            assert!(matches!(step.next, Next::LookAt(_)), "{kind:?}");
            assert!(step.hold.is_some(), "{kind:?}");
        }
    }

    #[test]
    fn a_look_that_never_works_is_told() {
        let look = |misses| {
            let error = Look::Error {
                kind: ErrorKind::Other,
                after: None,
            };
            after_look(error, tried(1, 0), misses, NOW)
        };
        assert_eq!(look(9).hold.unwrap().reason, ImportReason::Busy);
        assert_eq!(look(10), Next::Unsure(Problem::NotLooked).into());
    }

    #[test]
    fn a_line_too_slow_for_a_message_does_not_hold_the_others_for_ever() {
        let put = |sent| after_put(error(ErrorKind::TooSlow), tried(sent, 0), 0, NOW);
        assert_eq!(put(4).next, Next::Again);
        assert_eq!(put(4).hold.unwrap().reason, ImportReason::Busy);
        assert_eq!(put(5), Next::Failed(Problem::TooSlow).into());
    }

    #[test]
    fn a_server_that_refuses_everything_is_noticed() {
        let mut row = Row::default();
        let no = Next::Failed(Problem::Refused);
        for item in 0..19 {
            assert_eq!(row.add(item, &no), None);
        }
        assert_eq!(row.add(50, &Next::There(None)), None);
        for item in 0..19 {
            assert_eq!(row.add(item, &no), None);
            assert_eq!(row.add(99, &Next::Failed(Problem::TooLarge)), None);
        }
        assert_eq!(row.add(19, &no), Some((0..20).collect()));
        // Those that were on their way.
        assert_eq!(row.add(20, &no), Some(vec![20]));
        assert_eq!(row.add(21, &Next::Again), None);
        assert_eq!(row.add(22, &Next::There(None)), None);
        assert_eq!(row.add(23, &no), None);
    }

    /// It takes everything and never answers: that is no fault of the messages, and none of them goes a second time.
    #[test]
    fn a_server_that_never_answers_is_noticed() {
        let mut row = Row::default();
        let not_shown = Next::Unsure(Problem::NotShown);
        for item in 0..18 {
            assert_eq!(row.add(item, &not_shown), None);
        }
        assert_eq!(row.add(18, &Next::Failed(Problem::Refused)), None);
        assert_eq!(row.add(19, &not_shown), Some(vec![18]));
        assert_eq!(row.add(20, &not_shown), Some(Vec::new()));
        assert_eq!(row.add(21, &Next::There(None)), None);
        assert_eq!(row.add(22, &not_shown), None);
    }
}
