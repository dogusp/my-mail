//! Errors as the reasons the interface has words for.

use my_mail_graph::{ErrorKind, GraphError, TokenProblem};
use my_mail_store::StoreError;

use super::view::{Problem, ProblemReason};
use crate::accounts::error_details;

impl Problem {
    pub(crate) fn from_graph(error: &GraphError) -> Self {
        let keyring = matches!(error.underlying(), GraphError::Token(token)
            if token.problem() == TokenProblem::KeyringLocked);
        let reason = match error.underlying().kind() {
            _ if keyring => ProblemReason::KeyringLocked,
            ErrorKind::SignInAgain => ProblemReason::SignInAgain,
            ErrorKind::Offline => ProblemReason::Offline,
            ErrorKind::Throttled => ProblemReason::Busy,
            ErrorKind::ServiceUnavailable => ProblemReason::NoAnswer,
            ErrorKind::NotFound => ProblemReason::NotFound,
            ErrorKind::AccessDenied => ProblemReason::NotAllowed,
            ErrorKind::MailboxUnavailable => ProblemReason::MailboxUnavailable,
            _ => ProblemReason::Unexpected,
        };
        Self {
            reason,
            details: error_details(error),
        }
    }

    pub(crate) fn from_store(error: &StoreError) -> Self {
        Self {
            reason: ProblemReason::Storage,
            details: error_details(error),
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
            ProblemReason::Offline | ProblemReason::Busy | ProblemReason::NoAnswer
        )
    }
}
