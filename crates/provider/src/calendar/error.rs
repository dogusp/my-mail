//! What can go wrong with a calendar or contacts, at any provider.

use std::time::Duration;

use my_mail_dav::{BadAnswer, DavError};
use my_mail_gmail::GmailError;
use my_mail_google::GoogleError;
use my_mail_graph::GraphError;
use my_mail_model::{EventField, RepeatProblem};

use crate::error::{ErrorKind, beneath_gmail};

/// Something that is not done, whoever the provider is. **Nothing was sent.**
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The server cannot keep this part of what is wished.
    #[error("the server cannot keep this: {0:?}")]
    Unsupported(EventField),
    /// People would hear of it, and the user did not ask for that.
    #[error("people would hear of this")]
    WouldTell,
    /// The server does not say whether it tells people by itself, and the user has to decide
    /// ([`Telling::Chosen`](my_mail_model::Telling::Chosen)).
    #[error("the server does not say whether it tells people, and the user has to decide")]
    InvitationsUndecided {
        /// Whatever is chosen, the server may write to people as well.
        server_may_tell: bool,
    },
    /// It is somebody else's meeting, and this is not the user's own part of it.
    #[error("only its organiser can change this")]
    NotYours,
    /// It is the account's main calendar, where invitations arrive. It is never deleted, whatever its server allows.
    #[error("this is the main calendar, which is never deleted")]
    MainCalendar,
    /// An answer from somebody who is not invited by name.
    #[error("the user is not invited to this by name")]
    NotInvited,
    /// The time that was to be proposed is over by now. The answer is not given without it.
    #[error("the time that was to be proposed is over")]
    ProposalPassed,
    /// It was not read whole; writing it would lose the rest.
    #[error("this could not be read whole and cannot be changed")]
    NotReadWhole,
    /// How it is to repeat makes no sense.
    #[error(transparent)]
    Repeats(#[from] RepeatProblem),
    /// What was kept of it cannot be read, or belongs to something else: read the calendar again.
    #[error("what was kept of this cannot be read")]
    Kept,
    /// The account has no such thing.
    #[error("the account does not offer this")]
    NotOffered,
    /// my-mail's copy of a file that was to go with it is gone, or is not what the user chose any more.
    #[error("the copy of a file that was to be attached is damaged or gone")]
    FileGone,
    /// A file that was to go with it is larger than the server takes.
    #[error("a file is larger than the server takes")]
    TooLarge,
    /// There is no room for a file that was to go with it.
    #[error("there is no room for a file")]
    QuotaExceeded,
    /// The server does not take one of the files.
    #[error("the server does not take one of the files")]
    FileRefused,
    /// What was made for a cut was deleted again by an earlier try, or by somebody else, and its id can't be used once more. Only within
    /// [`CalendarError::TakenBack`].
    #[error("what an earlier try made is deleted again, and its id is used up")]
    UsedUp,
    /// Whose calendar it is does not share this, or not any more.
    #[error("this is not shared")]
    NotShared,
    /// It makes no sense, which is a mistake of the caller.
    #[error("{0}")]
    Invalid(&'static str),
}

/// An error of a calendar. `Display` can be logged and shown under "Details".
#[derive(Debug, thiserror::Error)]
pub enum CalendarError {
    /// Microsoft Graph's.
    #[error(transparent)]
    Graph(#[from] GraphError),
    /// Google's.
    #[error(transparent)]
    Google(#[from] GoogleError),
    /// That of a `CalDAV` or `CardDAV` server.
    #[error(transparent)]
    Dav(DavError),
    /// Something that takes several calls stopped in the middle, as others changed the same meanwhile.
    #[error("what was made is changed by others all the time")]
    Unsettled,
    /// Something was refused in the middle, and what is there since could not be looked at or taken back.
    #[error("what became of it could not be looked at")]
    NotSeen,
    /// The server refused a step, and what was made for it is **certainly deleted again**. People who were invited by then got an invitation and a
    /// cancellation, and would get both once more, so this ends it: only the user has it tried again. Then it is made under another
    /// [`NewItemKey`](my_mail_model::NewItemKey), as this one is used up: Google takes no id twice, whether anybody was invited or not, and what
    /// Exchange does with the `transactionId` of a deleted event is documented nowhere. At a server of one's own this is said only where it told
    /// people itself; otherwise the refusal stands alone, and the same call can be made again. Within is why it was refused.
    #[error(transparent)]
    TakenBack(Box<Self>),
    /// The calendar is not there.
    #[error("the calendar is not there")]
    NoCalendar,
    /// Nothing was sent, or all of it was taken back.
    #[error(transparent)]
    Refused(#[from] Refusal),
}

impl From<DavError> for CalendarError {
    fn from(error: DavError) -> Self {
        match error {
            DavError::WouldTell => Self::Refused(Refusal::WouldTell),
            DavError::InvitationsUndecided { server_may_tell } => {
                Self::Refused(Refusal::InvitationsUndecided { server_may_tell })
            }
            DavError::NotReadWhole => Self::Refused(Refusal::NotReadWhole),
            other => Self::Dav(other),
        }
    }
}

impl CalendarError {
    /// What is done about it. After [`ErrorKind::OutcomeUnknown`] the same call is made again, as
    /// [`Attempt::Again`](crate::calendar::Attempt::Again).
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Graph(error) => error.kind().into(),
            Self::TakenBack(why) => why.kind(),
            Self::Google(error) => error.kind().into(),
            Self::Dav(error) => of_dav(error),
            Self::Unsettled | Self::NotSeen => ErrorKind::OutcomeUnknown,
            Self::NoCalendar => ErrorKind::NotFound,
            Self::Refused(Refusal::Unsupported(_) | Refusal::NotOffered) => ErrorKind::Unsupported,
            Self::Refused(
                Refusal::NotYours
                | Refusal::NotInvited
                | Refusal::MainCalendar
                | Refusal::NotShared,
            ) => ErrorKind::AccessDenied,
            Self::Refused(Refusal::TooLarge) => ErrorKind::TooLarge,
            Self::Refused(Refusal::QuotaExceeded) => ErrorKind::QuotaExceeded,
            Self::Refused(_) => ErrorKind::Other,
        }
    }

    /// Google's error beneath an unknown outcome, or the error itself.
    fn google(&self) -> Option<&GmailError> {
        match self {
            Self::Google(GoogleError::Request { error, .. }) => Some(beneath_gmail(error)),
            _ => None,
        }
    }

    /// As [`Self::kind`], but for an unknown outcome the kind of what went wrong underneath, where it is known. As with
    /// [`ProviderError::underlying_kind`](crate::ProviderError::underlying_kind) this is what the user is told, and never that
    /// nothing was done.
    #[must_use]
    pub fn underlying_kind(&self) -> ErrorKind {
        match (self, self.google()) {
            (Self::Graph(error), _) => error.underlying().kind().into(),
            (Self::TakenBack(why), _) => why.underlying_kind(),
            (_, Some(error)) => error.kind().into(),
            _ => self.kind(),
        }
    }

    /// Whether the server answered about this very call, and not merely was away, busy or closed to the account. Only such an
    /// answer can, after a few of them, end a change of the user's. One nobody knows the outcome of is judged by what went wrong
    /// underneath.
    #[must_use]
    pub fn is_about_the_call(&self) -> bool {
        matches!(self, Self::Unsettled | Self::NotSeen)
            || (!self.is_without_token() && is_about_the_call(self.underlying_kind()))
    }

    /// Whether the keyring stayed locked, so that there was nothing to sign in with. A server of one's own is given its
    /// password beforehand.
    #[must_use]
    pub fn is_keyring_locked(&self) -> bool {
        match (self, self.google()) {
            (Self::Graph(error), _) => matches!(error.underlying(), GraphError::Token(token)
                if token.problem() == my_mail_graph::TokenProblem::KeyringLocked),
            (_, Some(GmailError::Token(token))) => {
                token.problem() == my_mail_gmail::TokenProblem::KeyringLocked
            }
            _ => false,
        }
    }

    /// Whether no access token could be had, for whatever reason: the account's trouble, and never the call's.
    #[must_use]
    pub fn is_without_token(&self) -> bool {
        match (self, self.google()) {
            (Self::Graph(error), _) => matches!(error.underlying(), GraphError::Token(_)),
            (_, Some(error)) => matches!(error, GmailError::Token(_)),
            _ => false,
        }
    }

    /// `error` about something else, once it is certain that what an earlier try made is deleted: whatever is refused then, the next try needs
    /// another key.
    pub(super) fn after_taking_back(self) -> Self {
        if ends_it(&self) {
            Self::TakenBack(Box::new(self))
        } else {
            self
        }
    }

    /// Why nothing was sent, when that is so. It never is after [`Self::TakenBack`].
    #[must_use]
    pub const fn refusal(&self) -> Option<Refusal> {
        match self {
            Self::Refused(refusal) => Some(*refusal),
            _ => None,
        }
    }

    /// How long the server asked to wait, when it said.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Graph(error) => error.retry_after(),
            Self::TakenBack(why) => why.retry_after(),
            Self::Google(error) => error.retry_after(),
            Self::Dav(DavError::Busy { retry_after }) => *retry_after,
            Self::Dav(_)
            | Self::Unsettled
            | Self::NotSeen
            | Self::NoCalendar
            | Self::Refused(_) => None,
        }
    }

    /// The claims the next sign-in has to ask for, which only Microsoft's Conditional Access has.
    #[must_use]
    pub fn claims(&self) -> Option<&str> {
        match self {
            Self::Graph(error) => error.underlying().claims(),
            _ => None,
        }
    }
}

/// Whether the server refused this very step, so that what was done for it is taken back. A step nobody knows the outcome of is none: it is
/// looked at again.
pub(super) fn ends_it(error: &CalendarError) -> bool {
    error.is_about_the_call() && error.kind() != ErrorKind::OutcomeUnknown
}

/// What refusing to look at something, or to take it back, comes to: it is still there, so that must not be told as if nothing had been made.
pub(super) fn in_doubt(error: impl Into<CalendarError>) -> CalendarError {
    let error = error.into();
    if ends_it(&error) {
        CalendarError::NotSeen
    } else {
        error
    }
}

/// Whether an error of this kind says something about what was asked for, and not about the server, the way to it or the account.
pub(crate) const fn is_about_the_call(kind: ErrorKind) -> bool {
    match kind {
        ErrorKind::NotFound
        | ErrorKind::AccessDenied
        | ErrorKind::QuotaExceeded
        | ErrorKind::TooLarge
        | ErrorKind::AlreadyExists
        | ErrorKind::InvalidRecipients
        | ErrorKind::Changed
        | ErrorKind::Unsupported
        | ErrorKind::Other => true,
        ErrorKind::SignInAgain
        | ErrorKind::PermissionMissing
        | ErrorKind::BlockedByAdmin
        | ErrorKind::ApiDisabled
        | ErrorKind::Offline
        | ErrorKind::NotSecure
        | ErrorKind::PrivateServer
        | ErrorKind::Throttled
        | ErrorKind::ServiceUnavailable
        | ErrorKind::CursorExpired
        | ErrorKind::MailboxUnavailable
        | ErrorKind::OutcomeUnknown
        | ErrorKind::TooSlow
        | ErrorKind::SendingLimit
        | ErrorKind::Cancelled => false,
    }
}

fn of_dav(error: &DavError) -> ErrorKind {
    match error {
        DavError::Offline(_) => ErrorKind::Offline,
        DavError::NotPublic => ErrorKind::PrivateServer,
        DavError::Certificate(_) => ErrorKind::NotSecure,
        DavError::SignInRefused => ErrorKind::SignInAgain,
        DavError::NoWayToSignIn | DavError::NoHome => ErrorKind::MailboxUnavailable,
        DavError::Forbidden(_) => ErrorKind::AccessDenied,
        DavError::NotFound => ErrorKind::NotFound,
        DavError::Busy { .. } => ErrorKind::Throttled,
        DavError::Full => ErrorKind::QuotaExceeded,
        DavError::TooLarge { .. } => ErrorKind::TooLarge,
        // A page to sign in at stands before a server that is there again later.
        DavError::Server(_)
        | DavError::BadAnswer(BadAnswer::SomethingElse | BadAnswer::Incomplete)
        | DavError::InvitationsUnknown => ErrorKind::ServiceUnavailable,
        DavError::OutcomeUnknown => ErrorKind::OutcomeUnknown,
        DavError::NameTaken => ErrorKind::AlreadyExists,
        DavError::NoVersion | DavError::Unsupported => ErrorKind::Unsupported,
        _ => ErrorKind::Other,
    }
}

#[cfg(test)]
mod tests {
    use my_mail_dav::Network;

    use super::*;

    #[test]
    fn a_kind_means_the_same_at_a_server_of_ones_own() {
        for (error, kind) in [
            (DavError::Offline(Network::Timeout), ErrorKind::Offline),
            (DavError::NotPublic, ErrorKind::PrivateServer),
            (DavError::SignInRefused, ErrorKind::SignInAgain),
            (DavError::NoHome, ErrorKind::MailboxUnavailable),
            (DavError::NotFound, ErrorKind::NotFound),
            (DavError::Full, ErrorKind::QuotaExceeded),
            (DavError::TooLarge { limit: None }, ErrorKind::TooLarge),
            (DavError::Server(503), ErrorKind::ServiceUnavailable),
            (DavError::OutcomeUnknown, ErrorKind::OutcomeUnknown),
            (DavError::NameTaken, ErrorKind::AlreadyExists),
            (DavError::NoVersion, ErrorKind::Unsupported),
            (DavError::NoClient, ErrorKind::Other),
        ] {
            assert_eq!(CalendarError::from(error).kind(), kind);
        }
        let wait = Some(Duration::from_secs(7));
        let busy = CalendarError::from(DavError::Busy { retry_after: wait });
        assert_eq!(
            (busy.kind(), busy.retry_after()),
            (ErrorKind::Throttled, wait)
        );
    }

    #[test]
    fn only_what_is_said_about_the_call_can_end_it() {
        for (error, is_about_it) in [
            (DavError::Offline(Network::Timeout), false),
            (DavError::Busy { retry_after: None }, false),
            (DavError::Server(500), false),
            (DavError::SignInRefused, false),
            (DavError::OutcomeUnknown, false),
            (DavError::Full, true),
            (DavError::NotFound, true),
            (DavError::NoVersion, true),
            (DavError::NotReadWhole, true),
        ] {
            assert_eq!(CalendarError::from(error).is_about_the_call(), is_about_it);
        }
        for error in [CalendarError::Unsettled, CalendarError::NotSeen] {
            assert!(error.is_about_the_call());
            assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        }
    }

    #[test]
    fn what_was_taken_back_says_why() {
        let whys: [fn() -> CalendarError; 4] = [
            || GraphError::InvalidInput("no such thing").into(),
            || GoogleError::InvalidInput("no such thing").into(),
            || DavError::Full.into(),
            || Refusal::FileGone.into(),
        ];
        for why in whys {
            let (error, plain) = (CalendarError::TakenBack(Box::new(why())), why());
            assert_eq!(error.kind(), plain.kind());
            assert_eq!(error.underlying_kind(), plain.underlying_kind());
            assert_eq!(error.to_string(), plain.to_string());
            assert!(error.is_about_the_call() && ends_it(&error));
            // Something was sent, whatever refused it.
            assert_eq!((error.refusal(), error.retry_after()), (None, None));
        }
    }

    #[test]
    fn what_cannot_be_looked_at_is_no_refusal() {
        for refused in [
            in_doubt(GraphError::InvalidInput("no such thing")),
            in_doubt(DavError::Full),
        ] {
            assert!(matches!(refused, CalendarError::NotSeen));
        }
        // What passes is asked again as it is.
        let busy = in_doubt(GraphError::CheckAgain);
        assert!(matches!(busy, CalendarError::Graph(GraphError::CheckAgain)));
        let busy = in_doubt(DavError::Server(500));
        assert!(matches!(busy, CalendarError::Dav(DavError::Server(500))));
    }

    #[test]
    fn only_an_answer_about_the_step_itself_takes_it_back() {
        assert!(ends_it(&Refusal::FileRefused.into()));
        for error in [GraphError::CheckAgain, GraphError::Cancelled] {
            assert!(!ends_it(&error.into()));
        }
        // Looking again may show that it was done.
        assert!(!ends_it(&CalendarError::Unsettled));
        assert!(!ends_it(&CalendarError::NotSeen));
    }

    /// The client of `CalDAV` servers takes a second series back by itself, and has to mean the same by "refused for good".
    #[test]
    fn a_server_of_ones_own_refuses_for_good_what_ends_a_call() {
        for error in [
            DavError::Offline(Network::Timeout),
            DavError::NotPublic,
            DavError::SignInRefused,
            DavError::NoWayToSignIn,
            DavError::NoHome,
            DavError::NotFound,
            DavError::Busy { retry_after: None },
            DavError::Full,
            DavError::TooLarge { limit: None },
            DavError::Server(500),
            DavError::BadAnswer(BadAnswer::SomethingElse),
            DavError::BadAnswer(BadAnswer::Incomplete),
            DavError::OutcomeUnknown,
            DavError::WouldTell,
            DavError::InvitationsUnknown,
            DavError::InvitationsUndecided {
                server_may_tell: true,
            },
            DavError::NotReadWhole,
            DavError::NoVersion,
            DavError::NameTaken,
            DavError::Unsupported,
            DavError::NoClient,
        ] {
            let (is_final, what) = (error.is_final(), format!("{error:?}"));
            assert_eq!(is_final, ends_it(&error.into()), "{what}");
        }
    }

    #[test]
    fn a_locked_keyring_is_found_beneath_an_unknown_outcome() {
        use std::sync::Arc;

        use my_mail_gmail::{TokenProblem as GmailToken, TokenUnavailable as GmailUnavailable};
        use my_mail_google::Service;
        use my_mail_graph::{TokenProblem, TokenUnavailable};

        let graph = GraphError::Token(TokenUnavailable::new(TokenProblem::KeyringLocked, "locked"));
        let google = GmailError::Token(GmailUnavailable::new(GmailToken::KeyringLocked, "locked"));
        for error in [
            CalendarError::from(GraphError::OutcomeUnknown(Arc::new(graph))),
            CalendarError::from(GoogleError::Request {
                service: Service::Calendar,
                error: GmailError::OutcomeUnknown(Arc::new(google)),
            }),
        ] {
            assert!(error.is_keyring_locked());
            assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
            assert_ne!(error.underlying_kind(), ErrorKind::OutcomeUnknown);
            // However long it stays locked, that ends no change.
            assert!(error.is_without_token() && !error.is_about_the_call());
        }
        let own = CalendarError::from(DavError::OutcomeUnknown);
        assert!(!own.is_keyring_locked());
        assert_eq!(own.underlying_kind(), ErrorKind::OutcomeUnknown);
    }

    #[test]
    fn what_was_refused_says_so_wherever_it_was_noticed() {
        for (error, refusal) in [
            (DavError::WouldTell, Refusal::WouldTell),
            (
                DavError::InvitationsUndecided {
                    server_may_tell: true,
                },
                Refusal::InvitationsUndecided {
                    server_may_tell: true,
                },
            ),
            (DavError::NotReadWhole, Refusal::NotReadWhole),
        ] {
            let error = CalendarError::from(error);
            assert_eq!(error.refusal(), Some(refusal));
            assert_eq!((error.retry_after(), error.claims()), (None, None));
        }
        assert_eq!(CalendarError::from(DavError::NotFound).refusal(), None);
    }
}
