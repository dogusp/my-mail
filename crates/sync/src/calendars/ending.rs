//! What an answer of the server, or none, means: for the account ([`fault`]) and for a change that was asked for ([`ending`]).
//! Every decision, no I/O.
//!
//! A change ends as "not done" only by a [`Refusal`] to the very first try, which is given before anything is sent, or by
//! [`CalendarError::TakenBack`] of any provider, after which nothing is there and another try would write to people again; that is an ending of its
//! own ([`Ending::TakenBack`]), as the next try needs another key. After any other error
//! the same call is made again, and the store counts those the server gave about the call itself. So a change that may have
//! been done is never offered as one that was not.

use std::time::Duration;

use my_mail_model::Kept;
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{Attempt, CalendarError, Refusal};
use my_mail_store::{
    BOTH_STAY, CALENDAR_GONE, CHANGED_ELSEWHERE, GONE, ItemCall, ItemOutcome, KEPT_LOST,
};

use super::after::Afterwards;
use crate::status::ProblemKind;

/// People would hear of a change the user did not want to tell them of.
pub const WOULD_TELL: &str = "would_tell";
/// The server does not say whether it tells people: the user decides.
pub const INVITATIONS_UNDECIDED: &str = "invitations_undecided";
/// As [`INVITATIONS_UNDECIDED`], and whatever is chosen the server may write to people as well.
pub const SERVER_MAY_TELL: &str = "invitations_undecided_server_may_tell";
pub use my_mail_store::LOSES_SOMETHING;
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
    /// The server answered, and this is still to be done.
    Answered(Box<ItemOutcome>, Option<Box<Afterwards>>),
    /// The same call is made again.
    Again {
        problem: String,
        is_about_it: bool,
        /// Nobody knows whether it was done.
        is_doubted: bool,
        pace: Pace,
        /// Not before that long, however soon it would be: the server said so. It is stored, so it also holds after a new start.
        at_least: Duration,
    },
    /// Nothing was sent, and nothing would be by trying again.
    Failed(String),
    /// The same, after something was made and is certainly deleted again: the next try may not make it under the same name.
    TakenBack(String),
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

/// What `error` says, for the store: its kind, and the details. Where the server refused only the look at what became of it, that is
/// "not seen": named by the refusal alone it would read as if nothing had been done.
pub(super) fn problem(error: &CalendarError) -> String {
    // Why it was refused is what the user can do something about, whatever was taken back for it.
    let why = match error {
        CalendarError::TakenBack(why) => &**why,
        other => other,
    };
    let word = match (why, why.refusal()) {
        (_, Some(refusal)) => format!("{refusal:?}"),
        (CalendarError::Unsettled, None) => "Unsettled".to_owned(),
        (CalendarError::NotSeen, None) => "NotSeen".to_owned(),
        (CalendarError::NoCalendar, None) => "NoCalendar".to_owned(),
        _ if error.kind() == ErrorKind::OutcomeUnknown && error.is_about_the_call() => {
            "NotSeen".to_owned()
        }
        _ => format!("{:?}", error.underlying_kind()),
    };
    format!("{}: {error}", first_word(&word))
}

fn first_word(text: &str) -> &str {
    text.split(|letter: char| !letter.is_ascii_alphanumeric())
        .next()
        .unwrap_or_default()
}

/// Why a change could not be made, as far as the user can do something about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WhyNot {
    /// Nobody answered, or nobody could.
    NoAnswer,
    /// The account has to sign in again.
    SignInAgain,
    /// The account may not do this.
    NotAllowed,
    /// It is not there any more.
    Gone,
    /// Its calendar is not there any more.
    CalendarGone,
    /// There is no room left for it.
    NoRoom,
    /// It is too large, or a file that goes with it is.
    TooLarge,
    /// my-mail's copy of a file that was to go with it is damaged or gone.
    FileGone,
    /// It is somebody else's meeting.
    NotYours,
    /// The user is not invited by name, so there is nothing to answer.
    NotInvited,
    /// The time that was to be proposed is over by now.
    ProposalPassed,
    /// The account's main calendar is never deleted.
    MainCalendar,
    /// The server has no way to keep or to do this.
    NotSupported,
    /// Others changed it all the time.
    Unsettled,
    /// It was refused in the middle, and what became of it could not be looked at. It may be there.
    NotSeen,
    /// A move left it in both calendars, as somebody changed the new one meanwhile.
    BothStay,
    /// What this computer kept of the event is lost. Trying again has it read, and nothing more.
    LostHere,
    /// The server refused it for another reason.
    Refused,
}

impl From<&CalendarError> for WhyNot {
    fn from(error: &CalendarError) -> Self {
        Self::of(&problem(error))
    }
}

impl WhyNot {
    /// What stands in the store as the problem of a change that failed.
    #[must_use]
    pub fn of(problem: &str) -> Self {
        match problem {
            GONE => return Self::Gone,
            CALENDAR_GONE => return Self::CalendarGone,
            KEPT_LOST => return Self::LostHere,
            BOTH_STAY => return Self::BothStay,
            _ => {}
        }
        match first_word(problem) {
            "Offline" | "NotSecure" | "PrivateServer" | "Throttled" | "ServiceUnavailable"
            | "OutcomeUnknown" | "TooSlow" => Self::NoAnswer,
            "SignInAgain" => Self::SignInAgain,
            "AccessDenied" | "PermissionMissing" | "BlockedByAdmin" | "ApiDisabled"
            | "MailboxUnavailable" | "NotShared" => Self::NotAllowed,
            "NotFound" => Self::Gone,
            "NoCalendar" => Self::CalendarGone,
            "QuotaExceeded" => Self::NoRoom,
            "TooLarge" => Self::TooLarge,
            "FileGone" => Self::FileGone,
            "NotYours" => Self::NotYours,
            "NotInvited" => Self::NotInvited,
            "ProposalPassed" => Self::ProposalPassed,
            "MainCalendar" => Self::MainCalendar,
            "Unsupported" | "NotOffered" | "NotReadWhole" => Self::NotSupported,
            "Unsettled" | "Changed" => Self::Unsettled,
            "NotSeen" => Self::NotSeen,
            _ => Self::Refused,
        }
    }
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
            return Ending::Answered(Box::new(outcome), after.map(Box::new));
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
    if matches!(error, CalendarError::TakenBack(_)) {
        return Ending::TakenBack(problem(error));
    }
    let is_about_it = error.is_about_the_call();
    Ending::Again {
        problem: problem(error),
        is_about_it,
        is_doubted: error.kind() == ErrorKind::OutcomeUnknown,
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
    use my_mail_google::GoogleError;
    use my_mail_graph::{GraphError, TokenProblem, TokenUnavailable};
    use my_mail_model::{
        CalendarCall, CalendarOutcome, CalendarWork, ClaimedAddress, CutSince, DisplayName,
        EventCall, EventField, EventNews, EventOutcome, EventSaved, EventSeen, EventWork, Mailbox,
        SinceCut, Telling, Timestamp, Told,
    };

    use super::*;
    use crate::calendars::HeldBack;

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
                    // The refusal itself is named, not only its kind: the user is told by it what they can do.
                    let (word, why) = match refusal {
                        Refusal::NotYours => ("NotYours", WhyNot::NotYours),
                        _ => ("NotReadWhole", WhyNot::NotSupported),
                    };
                    assert_eq!(problem, format!("{word}: {error}"));
                    assert_eq!(WhyNot::of(&problem), why);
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
                        is_doubted: false,
                        ..
                    }
                ));
            }
        }
    }

    #[test]
    fn what_people_got_a_cancellation_for_is_not_tried_again() {
        for attempt in [Attempt::First, Attempt::Again] {
            for (why, expected) in [
                (
                    GraphError::InvalidInput("no such thing").into(),
                    WhyNot::Refused,
                ),
                (
                    GoogleError::InvalidInput("no such thing").into(),
                    WhyNot::Refused,
                ),
                (DavError::Full.into(), WhyNot::NoRoom),
                (DavError::TooLarge { limit: None }.into(), WhyNot::TooLarge),
                // It is no refusal of the first try any more, which would say that nothing was sent; but it is named.
                (Refusal::FileGone.into(), WhyNot::FileGone),
                (Refusal::WouldTell.into(), WhyNot::Refused),
                (Refusal::UsedUp.into(), WhyNot::Refused),
            ] {
                let error = CalendarError::TakenBack(Box::new(why));
                // Never as a plain failure: the store would have it made under the same name again.
                let Ending::TakenBack(problem) = of(attempt, &error) else {
                    panic!("{attempt:?}: {error:?}")
                };
                assert_eq!(WhyNot::of(&problem), expected, "{error:?}");
                assert!(!has_to_be_read(&error));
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
                is_about_it,
                is_doubted,
                pace,
                ..
            } = ending
            else {
                panic!("{error}: {ending:?}")
            };
            assert_eq!((is_about_it, pace), (false, expected), "{error}");
            // Whatever is told of the trouble, an answer to a meeting may have reached its organiser.
            let is_unknown = error.kind() == ErrorKind::OutcomeUnknown;
            assert_eq!(is_doubted, is_unknown, "{error}");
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
            after.map(|after| Afterwards::from_stored(&after.to_stored().unwrap()).unwrap())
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
            ItemOutcome::Event(EventOutcome::ChangedElsewhere(Vec::new()).after_taking_back()),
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

    /// What happened to a series and who was told are two things to say: one doesn't go with the other.
    #[test]
    fn each_part_that_was_said_leaves_the_other() {
        let since = CutSince::These(Box::default());
        let after = |told, is_as_wished, since, no_address| Afterwards {
            call: call(),
            told,
            told_there: Told::Nobody,
            is_as_wished,
            since,
            before: Some(Kept::new("the event".to_owned())),
            me: vec!["mailto:me@example.com".to_owned()],
            me_there: Vec::new(),
            no_address,
            held: None,
        };
        let both = || after(Told::Unknown, false, since.clone(), 2);
        let left = both().without_cut().unwrap();
        assert_eq!(left, after(Told::Unknown, false, CutSince::Nothing, 2));
        assert_eq!(left.without_telling(), None);
        let left = both().without_telling().unwrap();
        assert_eq!((&left.told, &left.since), (&Told::Nobody, &since));
        assert!(left.is_as_wished && left.before.is_none() && left.me.is_empty());
        assert_eq!(left.no_address, 0);
        assert_eq!(left.without_cut(), None);
        // Each of the other three is still to be said.
        for (told, is_as_wished, no_address) in [
            (Told::Unknown, true, 0),
            (Told::Nobody, false, 0),
            (Told::Nobody, true, 1),
        ] {
            let one = after(told, is_as_wished, since.clone(), no_address);
            assert!(one.without_cut().is_some());
        }
    }

    /// Once the mails are in the outbox, what they say is done, and nothing else is.
    #[test]
    fn mails_settle_what_is_certain_and_no_more() {
        let missed = Told::ByServer {
            not_reached: vec!["ann@example.com".parse().unwrap()],
        };
        let after = |told, told_there, is_as_wished| Afterwards {
            call: call(),
            told,
            told_there,
            is_as_wished,
            since: CutSince::Nothing,
            before: Some(Kept::new("the event".to_owned())),
            me: vec!["mailto:me@example.com".to_owned()],
            me_there: vec!["mailto:me@example.org".to_owned()],
            no_address: 0,
            held: None,
        };
        for told in [Told::ByMail, missed.clone()] {
            let one = after(told.clone(), Told::Nobody, true);
            assert!(one.needs_mail() && !one.all_told());
            assert_eq!(one.after_mails(0), None);
            assert_eq!(after(Told::Nobody, told.clone(), true).after_mails(0), None);
            // Those without a mail address are still to be said, and nothing else is.
            let left = after(told, Told::Nobody, true).after_mails(2).unwrap();
            assert!(left.all_told() && left.before.is_none() && left.me.is_empty());
            assert_eq!(left.no_address, 2);
            let read = Afterwards::from_stored(&left.to_stored().unwrap());
            assert_eq!(read, Ok(left));
        }
        let left = after(Told::ByMail, Told::Unknown, true).after_mails(0);
        let left = left.unwrap();
        assert_eq!((left.told, left.told_there), (Told::Nobody, Told::Unknown));
        assert!(left.before.is_some() && left.me.len() == 1);
        let left = after(missed, Told::Nobody, false).after_mails(0).unwrap();
        assert!(!left.is_as_wished && left.all_told() && !left.needs_mail());
        assert_eq!((left.before, left.me), (None, Vec::new()));
        assert!(!after(Told::Unknown, Told::Nobody, true).needs_mail());
        // Both addresses are stored, and one that was written before there were any is still read.
        let one = after(Told::ByMail, Told::ByMail, true);
        let text = one.to_stored().unwrap();
        assert_eq!(Afterwards::from_stored(&text), Ok(one.clone()));
        let mut old: serde_json::Value = serde_json::from_str(&text).unwrap();
        for name in ["me", "me_there", "no_address"] {
            old["value"].as_object_mut().unwrap().remove(name).unwrap();
        }
        let old = Afterwards::from_stored(&old.to_string()).unwrap();
        assert_eq!((old.me.len(), old.no_address), (0, 0));
        assert_eq!(old.before, one.before);
    }

    /// It is a question of its own, which keeps all a mail needs and nothing of what else is left.
    #[test]
    fn whoever_a_mail_was_held_back_from_is_left_by_themselves() {
        let person = |name: &str, address: &str| Mailbox {
            name: DisplayName::new(name),
            address: ClaimedAddress::new(address),
        };
        let held = |here: Vec<Mailbox>, there: Vec<Mailbox>| HeldBack {
            here,
            there,
            is_certain: true,
        };
        let after = Afterwards {
            call: call(),
            told: Told::ByMail,
            told_there: Told::Unknown,
            is_as_wished: false,
            since: CutSince::CannotTell,
            before: Some(Kept::new("the event".to_owned())),
            me: vec!["mailto:me@example.com".to_owned()],
            me_there: vec!["mailto:me@example.org".to_owned()],
            no_address: 2,
            held: None,
        };
        assert_eq!(after.held_back(None), None);
        assert_eq!(after.held_back(Some(held(Vec::new(), Vec::new()))), None);
        let mateo = person("Mateo Silva", "mateo@example.org");
        let nameless = person("", "sam@example.org");
        for (here, there) in [
            (vec![mateo.clone(), nameless.clone()], Vec::new()),
            (Vec::new(), vec![mateo.clone()]),
        ] {
            let left = after.held_back(Some(held(here, there))).unwrap();
            assert!(left.all_told() && !left.needs_mail() && left.is_as_wished);
            assert_eq!((left.no_address, &left.since), (0, &CutSince::Nothing));
            assert_eq!((&left.before, &left.call), (&after.before, &after.call));
            assert_eq!((&left.me, &left.me_there), (&after.me, &after.me_there));
            let text = left.to_stored().unwrap();
            assert_eq!(Afterwards::from_stored(&text), Ok(left.clone()));
            let shown = format!("{left:?}");
            assert!(
                !shown.contains("Mateo") && !shown.contains("example"),
                "{shown}"
            );
        }
        // Where there is nobody, nothing is written of it.
        assert!(!after.to_stored().unwrap().contains("held"));
    }

    /// It was sent, and the look at what became of it was refused: that is no refusal of the change.
    #[test]
    fn a_refused_look_is_not_told_as_a_refusal() {
        let unknown = |beneath| CalendarError::from(GraphError::OutcomeUnknown(Arc::new(beneath)));
        let error = unknown(GraphError::InvalidInput("no such thing"));
        assert_eq!(WhyNot::from(&error), WhyNot::NotSeen);
        let away = unknown(GraphError::Token(TokenUnavailable::bare(
            TokenProblem::SignInAgain,
        )));
        assert_eq!(WhyNot::from(&away), WhyNot::SignInAgain);
    }

    #[test]
    fn why_it_failed_is_read_from_what_is_stored() {
        let refused = |refusal| CalendarError::Refused(refusal);
        let dav = |error: DavError| CalendarError::from(error);
        for (error, why) in [
            (
                dav(DavError::Offline(Network::Unreachable)),
                WhyNot::NoAnswer,
            ),
            (refused(Refusal::NotYours), WhyNot::NotYours),
            (refused(Refusal::NotInvited), WhyNot::NotInvited),
            (refused(Refusal::ProposalPassed), WhyNot::ProposalPassed),
            (refused(Refusal::MainCalendar), WhyNot::MainCalendar),
            (refused(Refusal::NotShared), WhyNot::NotAllowed),
            (refused(Refusal::NotOffered), WhyNot::NotSupported),
            (refused(Refusal::NotReadWhole), WhyNot::NotSupported),
            (
                refused(Refusal::Unsupported(EventField::Repeats)),
                WhyNot::NotSupported,
            ),
            (refused(Refusal::Invalid("no end")), WhyNot::Refused),
            (refused(Refusal::FileGone), WhyNot::FileGone),
            (refused(Refusal::TooLarge), WhyNot::TooLarge),
            (refused(Refusal::QuotaExceeded), WhyNot::NoRoom),
            (refused(Refusal::FileRefused), WhyNot::Refused),
            (refused(Refusal::UsedUp), WhyNot::Refused),
            (CalendarError::Unsettled, WhyNot::Unsettled),
            (CalendarError::NotSeen, WhyNot::NotSeen),
            (CalendarError::NoCalendar, WhyNot::CalendarGone),
        ] {
            assert_eq!(WhyNot::of(&problem(&error)), why, "{error:?}");
        }
        for (word, why) in [
            (GONE, WhyNot::Gone),
            (CALENDAR_GONE, WhyNot::CalendarGone),
            (KEPT_LOST, WhyNot::LostHere),
            (BOTH_STAY, WhyNot::BothStay),
            ("SignInAgain: 401", WhyNot::SignInAgain),
            ("AccessDenied: 403", WhyNot::NotAllowed),
            ("NotFound: 404", WhyNot::Gone),
            ("QuotaExceeded: 507", WhyNot::NoRoom),
            ("TooLarge: 413", WhyNot::TooLarge),
            ("Other: 400", WhyNot::Refused),
            ("", WhyNot::Refused),
        ] {
            assert_eq!(WhyNot::of(word), why, "{word}");
        }
    }
}
