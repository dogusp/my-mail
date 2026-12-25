//! Errors as the reasons the interface has words for.

use my_mail_graph::{GraphError, TokenProblem};
use my_mail_provider::{ErrorKind, ProviderError};
use my_mail_store::StoreError;

use super::view::{Problem, ProblemReason};
use crate::accounts::error_details;

impl Problem {
    pub(crate) fn from_graph(error: &GraphError) -> Self {
        let keyring = matches!(error.underlying(), GraphError::Token(token)
            if token.problem() == TokenProblem::KeyringLocked);
        let kind = error.underlying().kind().into();
        Self::of(kind, keyring, error_details(error))
    }

    pub(crate) fn from_provider(error: &ProviderError) -> Self {
        Self::of(
            error.underlying_kind(),
            error.is_keyring_locked(),
            error_details(error),
        )
    }

    fn of(kind: ErrorKind, keyring: bool, details: String) -> Self {
        let reason = match kind {
            _ if keyring => ProblemReason::KeyringLocked,
            ErrorKind::SignInAgain => ProblemReason::SignInAgain,
            ErrorKind::Offline => ProblemReason::Offline,
            ErrorKind::Throttled => ProblemReason::Busy,
            ErrorKind::ServiceUnavailable => ProblemReason::NoAnswer,
            ErrorKind::NotFound => ProblemReason::NotFound,
            ErrorKind::AccessDenied | ErrorKind::BlockedByAdmin => ProblemReason::NotAllowed,
            ErrorKind::PermissionMissing => ProblemReason::PermissionMissing,
            ErrorKind::ApiDisabled => ProblemReason::ApiDisabled,
            ErrorKind::PrivateServer => ProblemReason::PrivateServer,
            ErrorKind::NotSecure => ProblemReason::NotSecure,
            ErrorKind::MailboxUnavailable => ProblemReason::MailboxUnavailable,
            _ => ProblemReason::Unexpected,
        };
        Self { reason, details }
    }

    pub(crate) fn from_store(error: &StoreError) -> Self {
        Self {
            reason: ProblemReason::Storage,
            details: error_details(error),
        }
    }

    /// The server took longer than anybody waits.
    pub(crate) fn slow() -> Self {
        Self {
            reason: ProblemReason::Busy,
            details: "no answer in time".to_owned(),
        }
    }

    /// There is no connection.
    pub(crate) fn offline() -> Self {
        Self {
            reason: ProblemReason::Offline,
            details: String::new(),
        }
    }

    /// What was asked for is not there.
    pub(crate) fn not_found() -> Self {
        Self {
            reason: ProblemReason::NotFound,
            details: String::new(),
        }
    }

    /// Another time was proposed where none is taken.
    pub(crate) fn no_proposals() -> Self {
        Self {
            reason: ProblemReason::NoProposals,
            details: String::new(),
        }
    }

    /// The time that was proposed came before it could be sent.
    pub(crate) fn proposal_passed() -> Self {
        Self {
            reason: ProblemReason::ProposalPassed,
            details: String::new(),
        }
    }

    /// A mail my-mail was to send by itself did not go.
    pub(crate) fn not_mailed() -> Self {
        Self {
            reason: ProblemReason::Unexpected,
            details: "the mail was not sent".to_owned(),
        }
    }

    /// The calendar did not take what was to be written there.
    pub(crate) fn not_saved() -> Self {
        Self {
            reason: ProblemReason::Unexpected,
            details: "the calendar did not take it".to_owned(),
        }
    }

    /// The account is not shown, so nothing is asked for it.
    pub(crate) fn no_account() -> Self {
        Self {
            reason: ProblemReason::SignInAgain,
            details: String::new(),
        }
    }

    /// Whether the same request can succeed later without anybody doing anything.
    pub(crate) const fn passes(&self) -> bool {
        matches!(
            self.reason,
            ProblemReason::Offline
                | ProblemReason::PrivateServer
                | ProblemReason::Busy
                | ProblemReason::NoAnswer
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_only_other_providers_say_has_its_own_reason() {
        for (kind, reason, passes) in [
            (ErrorKind::BlockedByAdmin, ProblemReason::NotAllowed, false),
            (
                ErrorKind::PermissionMissing,
                ProblemReason::PermissionMissing,
                false,
            ),
            (ErrorKind::ApiDisabled, ProblemReason::ApiDisabled, false),
            (ErrorKind::PrivateServer, ProblemReason::PrivateServer, true),
            (ErrorKind::NotSecure, ProblemReason::NotSecure, false),
        ] {
            let problem = Problem::of(kind, false, String::new());
            assert_eq!(problem.reason, reason);
            assert_eq!(problem.passes(), passes, "{reason:?}");
        }
    }
}
