//! What an answer of the server, or none, means: for the account ([`fault`]) and for a change that was asked for ([`ending`]).
//! Every decision, no I/O.
//!
//! A change ends as "not done" only by a [`Refusal`] to the very first try, which is given before anything is sent. After any other error
//! the same call is made again, and the store counts those the server gave about the call itself. So a change that may have
//! been done is never offered as one that was not.

use std::time::Duration;

use my_mail_model::Kept;
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{Attempt, CalendarError, Refusal};
use my_mail_store::{CHANGED_ELSEWHERE, ItemCall, ItemOutcome};

use super::after::Afterwards;
use crate::status::ProblemKind;

/// People would hear of a change the user did not want to tell them of.
pub const WOULD_TELL: &str = "would_tell";
/// The server does not say whether it tells people: the user decides.
pub const INVITATIONS_UNDECIDED: &str = "invitations_undecided";
/// As [`INVITATIONS_UNDECIDED`], and whatever is chosen the server may write to people as well.
pub const SERVER_MAY_TELL: &str = "invitations_undecided_server_may_tell";
/// The event became another one since the user agreed, and now something would be lost, or people would get mails.
pub const LOSES_SOMETHING: &str = "loses_something";
/// Nothing is before this occurrence any more: it would be a change of the whole series.
pub const WHOLE_SERIES: &str = "whole_series";

/// What holds something back, by what is done about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The account has to sign in again.
    SignInAgain,
    /// The server cannot be reached.
    Offline,
    /// It wants no requests for a while.
    Busy { wait: Option<Duration> },
    /// It failed for the moment, and did not say until when.
    Failing { details: String },
    /// The account's calendars cannot be read. `retries`: trying again by itself makes sense.
    Account {
        kind: ProblemKind,
        details: String,
        retries: bool,
    },
    /// The organisation does not allow it. No try changes that but one the user asks for.
    Blocked { details: String },
    /// Only this cannot be done.
    One { kind: ProblemKind, details: String },
    /// The server does not have this calendar, which its list has to confirm.
    CalendarGone,
}

impl Fault {
    /// Whether it is about the account or the way to its server, so that nothing else would fare better.
    pub(crate) const fn is_of_all(&self) -> bool {
        matches!(
            self,
            Self::SignInAgain
                | Self::Offline
                | Self::Busy { .. }
                | Self::Account { .. }
                | Self::Blocked { .. }
        )
    }
}

/// What to do about an error of the account's server. `is_list`: it was asked for the calendars themselves, without which there
/// is nothing.
pub(crate) fn fault(error: &CalendarError, is_list: bool) -> Fault {
    let details = error.to_string();
    let of_account = |kind, retries| Fault::Account {
        kind,
        details: details.clone(),
        retries,
    };
    let of_one = |kind| Fault::One {
        kind,
        details: details.clone(),
    };
    if error.is_keyring_locked() {
        // Every try would ask the user for it.
        return of_account(ProblemKind::KeyringLocked, false);
    }
    match error.underlying_kind() {
        ErrorKind::SignInAgain => Fault::SignInAgain,
        ErrorKind::Offline => Fault::Offline,
        ErrorKind::Throttled => Fault::Busy {
            wait: error.retry_after(),
        },
        ErrorKind::ServiceUnavailable
        | ErrorKind::OutcomeUnknown
        | ErrorKind::TooSlow
        | ErrorKind::Cancelled => match error.retry_after() {
            Some(wait) => Fault::Busy { wait: Some(wait) },
            None => Fault::Failing { details },
        },
        ErrorKind::PrivateServer => of_account(ProblemKind::PrivateServer, true),
        ErrorKind::NotSecure => of_account(ProblemKind::NotSecure, true),
        ErrorKind::ApiDisabled => of_account(ProblemKind::ApiDisabled, true),
        ErrorKind::PermissionMissing => of_account(ProblemKind::PermissionMissing, true),
        ErrorKind::MailboxUnavailable => of_account(ProblemKind::MailboxUnavailable, true),
        ErrorKind::BlockedByAdmin => Fault::Blocked { details },
        ErrorKind::AccessDenied if is_list => of_account(ProblemKind::AccessDenied, true),
        ErrorKind::AccessDenied => of_one(ProblemKind::AccessDenied),
        ErrorKind::NotFound if !is_list => Fault::CalendarGone,
        _ if error.is_without_token() => of_account(ProblemKind::Token, true),
        _ => of_one(ProblemKind::Unexpected),
    }
}

/// How a change that was asked for ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ending {
    /// The server answered. The text is what is still to be done ([`Afterwards`]).
    Answered(Box<ItemOutcome>, Option<String>),
    /// The same call is made again.
    Again {
        problem: String,
        is_about_it: bool,
        pace: Pace,
        /// Not before that long, however soon it would be: the server said so. It is stored, so it also holds after a new start.
        at_least: Duration,
    },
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

/// What `error` says, for the store: its kind, and the details.
pub(super) fn problem(error: &CalendarError) -> String {
    format!("{:?}: {error}", error.underlying_kind())
}

/// What `answer` means for the change.
pub(super) fn ending(
    call: &ItemCall,
    kept: Option<&Kept>,
    attempt: Attempt,
    answer: Result<ItemOutcome, &CalendarError>,
) -> Ending {
    let error = match answer {
        Ok(outcome) => {
            let after = Afterwards::of(call, kept, &outcome);
            let after = after.and_then(|after| after.to_stored().ok());
            return Ending::Answered(Box::new(outcome), after);
        }
        Err(error) => error,
    };
    if let (Attempt::First, Some(refusal)) = (attempt, error.refusal()) {
        return match refusal {
            Refusal::WouldTell => Ending::Question(WOULD_TELL),
            Refusal::InvitationsUndecided { server_may_tell } => {
                Ending::Question(if server_may_tell {
                    SERVER_MAY_TELL
                } else {
                    INVITATIONS_UNDECIDED
                })
            }
            // What the user saw cannot be compared with what is there now, so nothing is written over it.
            Refusal::Kept => Ending::Question(CHANGED_ELSEWHERE),
            _ => Ending::Failed(problem(error)),
        };
    }
    let is_about_it = error.is_about_the_call();
    Ending::Again {
        problem: problem(error),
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

/// Whether the event has to be read again before anything else can be made of it.
pub(super) fn has_to_be_read(error: &CalendarError) -> bool {
    error.refusal() == Some(Refusal::Kept)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use my_mail_dav::{DavError, Network};
    use my_mail_graph::{GraphError, TokenProblem, TokenUnavailable};
    use my_mail_model::{
        CalendarCall, CalendarOutcome, CalendarWork, CutSince, EventCall, EventNews, EventOutcome,
        EventSaved, EventSeen, EventWork, SinceCut, Telling, Timestamp, Told,
    };

    use super::*;

    fn call() -> ItemCall {
        ItemCall::Event(EventCall {
            calendar: "c".parse().unwrap(),
            work: EventWork::Delete {
                seen: EventSeen {
                    id: "e".parse().unwrap(),
                    occurrence: None,
                },
                note: "Sorry".to_owned(),
            },
            telling: Telling::People,
            at: Timestamp::from_unix_millis(5),
        })
    }

    fn token(problem: TokenProblem) -> CalendarError {
        GraphError::Token(TokenUnavailable::bare(problem)).into()
    }

    fn of(attempt: Attempt, error: &CalendarError) -> Ending {
        ending(&call(), None, attempt, Err(error))
    }

    #[test]
    fn every_error_is_of_the_account_or_of_one_thing() {
        let of_account = |kind, retries| (Some(kind), Some(retries), true);
        for (error, expected) in [
            (DavError::SignInRefused, (None, None, true)),
            (DavError::Offline(Network::Timeout), (None, None, true)),
            (DavError::Busy { retry_after: None }, (None, None, true)),
            (DavError::Server(500), (None, None, false)),
            (DavError::OutcomeUnknown, (None, None, false)),
            (
                DavError::NotPublic,
                of_account(ProblemKind::PrivateServer, true),
            ),
            (
                DavError::NoHome,
                of_account(ProblemKind::MailboxUnavailable, true),
            ),
            (DavError::NotFound, (None, None, false)),
            (DavError::Full, (Some(ProblemKind::Unexpected), None, false)),
        ] {
            let what = format!("{error:?}");
            let fault = fault(&error.into(), false);
            let (kind, retries) = match &fault {
                Fault::Account { kind, retries, .. } => (Some(*kind), Some(*retries)),
                Fault::One { kind, .. } => (Some(*kind), None),
                _ => (None, None),
            };
            assert_eq!((kind, retries, fault.is_of_all()), expected, "{what}");
        }
        let locked = fault(&token(TokenProblem::KeyringLocked), false);
        assert!(matches!(
            locked,
            Fault::Account {
                kind: ProblemKind::KeyringLocked,
                retries: false,
                ..
            }
        ));
        let none = fault(&token(TokenProblem::Other), false);
        assert!(matches!(
            none,
            Fault::Account {
                kind: ProblemKind::Token,
                retries: true,
                ..
            }
        ));
        // Without the list there is nothing at all, and a list that is not there says of no calendar that it is gone.
        let refused = CalendarError::from(Refusal::NotYours);
        assert!(!fault(&refused, false).is_of_all());
        assert!(fault(&refused, true).is_of_all());
        let missing = CalendarError::from(DavError::NotFound);
        assert_eq!(fault(&missing, false), Fault::CalendarGone);
        assert_ne!(fault(&missing, true), Fault::CalendarGone);
    }

    #[test]
    fn only_a_refusal_of_the_first_try_says_that_nothing_was_done() {
        for (refusal, expected) in [
            (Refusal::WouldTell, Some(WOULD_TELL)),
            (
                Refusal::InvitationsUndecided {
                    server_may_tell: false,
                },
                Some(INVITATIONS_UNDECIDED),
            ),
            (
                Refusal::InvitationsUndecided {
                    server_may_tell: true,
                },
                Some(SERVER_MAY_TELL),
            ),
            (Refusal::Kept, Some(CHANGED_ELSEWHERE)),
            (Refusal::NotYours, None),
            (Refusal::NotReadWhole, None),
        ] {
            let error = CalendarError::from(refusal);
            match (of(Attempt::First, &error), expected) {
                (Ending::Question(asked), Some(expected)) => assert_eq!(asked, expected),
                (Ending::Failed(problem), None) => {
                    assert_eq!(problem, format!("{:?}: {error}", error.underlying_kind()));
                }
                (ending, _) => panic!("{refusal:?}: {ending:?}"),
            }
            assert_eq!(has_to_be_read(&error), refusal == Refusal::Kept);
            // An earlier try may have done it.
            let again = of(Attempt::Again, &error);
            assert!(
                matches!(
                    again,
                    Ending::Again {
                        is_about_it: true,
                        pace: Pace::Soon,
                        ..
                    }
                ),
                "{again:?}"
            );
        }
        for attempt in [Attempt::First, Attempt::Again] {
            for error in [DavError::Full, DavError::NoVersion, DavError::NameTaken] {
                let ending = of(attempt, &error.into());
                assert!(matches!(
                    ending,
                    Ending::Again {
                        is_about_it: true,
                        ..
                    }
                ));
            }
        }
    }

    #[test]
    fn trouble_of_the_account_ends_no_change() {
        let beneath = |error: CalendarError| match error {
            CalendarError::Graph(error) => GraphError::OutcomeUnknown(Arc::new(error)).into(),
            other => other,
        };
        for (error, expected) in [
            (token(TokenProblem::SignInAgain), Pace::WithTheAccount),
            (token(TokenProblem::KeyringLocked), Pace::WithTheAccount),
            (
                beneath(token(TokenProblem::KeyringLocked)),
                Pace::WithTheAccount,
            ),
            (token(TokenProblem::Other), Pace::WithTheAccount),
            (
                DavError::Offline(Network::Timeout).into(),
                Pace::WithTheAccount,
            ),
            (
                DavError::Busy { retry_after: None }.into(),
                Pace::WithTheAccount,
            ),
            (DavError::Server(503).into(), Pace::Later),
            (DavError::OutcomeUnknown.into(), Pace::Later),
        ] {
            let ending = of(Attempt::First, &error);
            let Ending::Again {
                is_about_it, pace, ..
            } = ending
            else {
                panic!("{error}: {ending:?}")
            };
            assert_eq!((is_about_it, pace), (false, expected), "{error}");
            // It waits for nothing of its own only where the whole account does.
            if pace == Pace::WithTheAccount {
                assert!(fault(&error, false).is_of_all(), "{error}");
            }
        }
    }

    fn saved(told: Told, is_as_wished: bool) -> EventSaved {
        EventSaved {
            news: vec![EventNews::Removed("e".parse().unwrap())],
            told,
            is_as_wished,
        }
    }

    #[test]
    fn what_is_left_to_do_is_kept_and_nothing_else() {
        let kept = Kept::new("the event".to_owned());
        let after = |outcome| {
            let ending = ending(&call(), Some(&kept), Attempt::First, Ok(outcome));
            let Ending::Answered(_, after) = ending else {
                panic!("{ending:?}")
            };
            after.map(|after| Afterwards::from_stored(&after).unwrap())
        };
        let done =
            |told, is_as_wished| ItemOutcome::Event(EventOutcome::Done(saved(told, is_as_wished)));
        let reached = Told::ByServer {
            not_reached: Vec::new(),
        };
        for outcome in [
            done(Told::Nobody, true),
            done(reached.clone(), true),
            ItemOutcome::Event(EventOutcome::Gone),
            ItemOutcome::Event(EventOutcome::ChangedElsewhere(Vec::new())),
        ] {
            assert_eq!(after(outcome), None);
        }
        // Whoever writes to them needs the event as it was, which is nowhere else.
        let ann = "ann@example.com".parse().unwrap();
        let missed = Told::ByServer {
            not_reached: vec![ann],
        };
        for told in [Told::ByMail, Told::Unknown, missed] {
            let left = after(done(told.clone(), true)).unwrap();
            assert_eq!((left.told, left.before.as_ref()), (told, Some(&kept)));
            assert_eq!(left.call, call());
        }
        let left = after(done(reached, false)).unwrap();
        assert_eq!((left.is_as_wished, left.before), (false, None));
        let since = CutSince::These(Box::new(SinceCut {
            may_be_more: true,
            ..SinceCut::default()
        }));
        for since in [since, CutSince::CannotTell] {
            let left = after(ItemOutcome::Event(EventOutcome::Cut {
                saved: saved(Told::Nobody, true),
                since: since.clone(),
            }));
            assert_eq!(left.unwrap().since, since);
        }
        let shown = format!("{:?}", after(done(Told::ByMail, true)));
        assert!(
            !shown.contains("Sorry") && !shown.contains("the event"),
            "{shown}"
        );
        assert!(Afterwards::from_stored("{}").is_err());
        // Of a calendar only that it is not as it was wished.
        let gone = ItemCall::Calendar(CalendarCall {
            work: CalendarWork::Delete {
                calendar: "c".parse().unwrap(),
            },
            at: Timestamp::from_unix_millis(5),
        });
        let outcome = ItemOutcome::Calendar(CalendarOutcome::Gone);
        assert!(Afterwards::of(&gone, None, &outcome).is_none());
    }
}
