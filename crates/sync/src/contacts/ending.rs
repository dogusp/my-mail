//! What an answer of the server, or none, means for the account ([`fault`]) and for a change of contacts ([`ending`]). Every
//! decision, no I/O.
//!
//! As with calendars, a change ends as "not done" only by a refusal of the very first try, which is given before anything is sent.

use std::time::Duration;

use my_mail_model::{ContactOutcome, Timestamp};
use my_mail_provider::contacts::{Attempt, ContactError, ContactRefusal};
use my_mail_store::CHANGED_ELSEWHERE;

use crate::calendars::ending::{self as calendars, Fault};
use crate::status::ProblemKind;

/// How a change that was asked for ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ending {
    /// The server answered.
    Answered(Box<ContactOutcome>),
    /// The same call is made again.
    Again {
        problem: String,
        is_about_it: bool,
        pace: Pace,
        /// Not before that long: the server said so.
        at_least: Duration,
    },
    /// An earlier call may have made it, and the server cannot say yet. Nothing was sent now.
    NotKnownYet { wait: Duration, last: Timestamp },
    /// Nothing was sent, and nothing would be by trying again.
    Failed(String),
    /// Nothing was sent: the user decides.
    Question(&'static str),
}

/// How soon a call is made again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Pace {
    /// As soon as the account is asked for anything.
    WithTheAccount,
    /// The server refuses this very call: a few tries shortly after each other, so that the user hears of it.
    Soon,
    /// Later and later.
    Later,
}

/// What to do about an error of the account's server. `is_list`: it was asked for the address books themselves.
pub(super) fn fault(error: &ContactError, is_list: bool) -> Fault {
    match error {
        ContactError::Provider(error) => calendars::fault(error, is_list),
        ContactError::DirectoryClosed(_)
        | ContactError::NotKnownYet { .. }
        | ContactError::Refused(_) => Fault::One {
            kind: ProblemKind::Unexpected,
            details: error.to_string(),
        },
    }
}

/// Whether the contact has to be read again before anything else can be made of it.
pub(super) fn has_to_be_read(error: &ContactError) -> bool {
    matches!(
        error.refusal(),
        Some(ContactRefusal::Kept | ContactRefusal::NotReadWhole(_))
    )
}

/// What `answer` means for the change.
pub(super) fn ending(attempt: Attempt, answer: Result<ContactOutcome, &ContactError>) -> Ending {
    let error = match answer {
        Ok(outcome) => return Ending::Answered(Box::new(outcome)),
        Err(error) => error,
    };
    let problem = format!("{:?}: {error}", error.underlying_kind());
    match (attempt, error) {
        // What the user saw cannot be compared with what is there now, so nothing is written over it.
        (Attempt::First, error) if has_to_be_read(error) => {
            return Ending::Question(CHANGED_ELSEWHERE);
        }
        (Attempt::First, ContactError::Refused(_)) => return Ending::Failed(problem),
        (Attempt::Again { last }, ContactError::NotKnownYet { retry_after }) => {
            return Ending::NotKnownYet {
                wait: *retry_after,
                last,
            };
        }
        _ => {}
    }
    let is_about_it = error.is_about_the_call();
    Ending::Again {
        problem,
        is_about_it,
        pace: match fault(error, false) {
            fault if fault.is_of_all() => Pace::WithTheAccount,
            Fault::Failing { .. } => Pace::Later,
            _ if is_about_it => Pace::Soon,
            _ => Pace::Later,
        },
        at_least: error.retry_after().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use my_mail_dav::{DavError, Network};
    use my_mail_model::ContactField;

    use super::*;

    const AGAIN: Attempt = Attempt::Again {
        last: Timestamp::from_unix_millis(7),
    };

    #[test]
    fn only_a_refusal_of_the_first_try_says_that_nothing_was_done() {
        for (refusal, expected) in [
            (ContactRefusal::Kept, true),
            (ContactRefusal::NotReadWhole(ContactField::Notes), true),
            (ContactRefusal::Nobody, false),
            (ContactRefusal::EmptyGroup, false),
        ] {
            let error = ContactError::from(refusal);
            assert_eq!(has_to_be_read(&error), expected);
            match ending(Attempt::First, Err(&error)) {
                Ending::Question(CHANGED_ELSEWHERE) => assert!(expected, "{refusal:?}"),
                Ending::Failed(_) => assert!(!expected, "{refusal:?}"),
                ending => panic!("{refusal:?}: {ending:?}"),
            }
            assert!(matches!(
                ending(AGAIN, Err(&error)),
                Ending::Again {
                    is_about_it: true,
                    pace: Pace::Soon,
                    ..
                }
            ));
        }
    }

    #[test]
    fn what_is_not_known_yet_keeps_the_time_it_was_asked() {
        let retry_after = Duration::from_mins(3);
        let error = ContactError::NotKnownYet { retry_after };
        assert_eq!(
            ending(AGAIN, Err(&error)),
            Ending::NotKnownYet {
                wait: retry_after,
                last: Timestamp::from_unix_millis(7)
            }
        );
        // Nobody asked before, so there is no time to keep.
        let first = ending(Attempt::First, Err(&error));
        assert!(
            matches!(first, Ending::Again { is_about_it: false, at_least, .. } if at_least == retry_after),
            "{first:?}"
        );
        assert!(!fault(&error, false).is_of_all());
    }

    #[test]
    fn trouble_of_the_account_ends_no_change() {
        for (error, pace, is_about_it) in [
            (
                DavError::Offline(Network::Timeout),
                Pace::WithTheAccount,
                false,
            ),
            (DavError::SignInRefused, Pace::WithTheAccount, false),
            (DavError::Server(503), Pace::Later, false),
            (DavError::OutcomeUnknown, Pace::Later, false),
            (DavError::Full, Pace::Soon, true),
        ] {
            let error = ContactError::from(error);
            for attempt in [Attempt::First, AGAIN] {
                let ending = ending(attempt, Err(&error));
                assert!(
                    matches!(&ending, Ending::Again { pace: found, is_about_it: about, .. }
                        if (*found, *about) == (pace, is_about_it)),
                    "{error}: {ending:?}"
                );
            }
        }
        let missing = ContactError::from(DavError::NotFound);
        assert_eq!(fault(&missing, false), Fault::CalendarGone);
        assert_ne!(fault(&missing, true), Fault::CalendarGone);
    }
}
