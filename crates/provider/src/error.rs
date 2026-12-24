//! What can go wrong at any provider, sorted by what is done about it.

use std::time::Duration;

use my_mail_gmail::GmailError;
use my_mail_graph::GraphError;
use my_mail_imap::ImapError;

/// What is done about an error. Each means the same whoever the provider is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// The account must sign in again: in the browser, or with a new password.
    SignInAgain,
    /// The sign-in did not include the permission for this: ask for it in a new one.
    PermissionMissing,
    /// The organisation does not let my-mail in; its administrator can.
    BlockedByAdmin,
    /// The interface my-mail uses is switched off in the user's own project at the provider.
    ApiDisabled,
    /// No connection: work from what is stored and try again when online.
    Offline,
    /// No connection that is secure: the server's certificate is not in order, or the network answers in its place. Nothing
    /// was sent. Trying again at once does not help.
    NotSecure,
    /// The server's name was found on the network and leads into the user's own. Try again later, as when offline, and
    /// offer to type the server in.
    PrivateServer,
    /// Too many requests: try again after [`ProviderError::retry_after`], or later.
    Throttled,
    /// The service is failing or busy for now: try again later.
    ServiceUnavailable,
    /// The cursor of the sync is good no longer: read the folder or the mailbox from the start, keeping what is stored
    /// until that is done.
    CursorExpired,
    /// The folder or item is gone.
    NotFound,
    /// The account may not do this.
    AccessDenied,
    /// The mailbox is full.
    QuotaExceeded,
    /// The mailbox cannot be reached in this way at all, whatever the app does.
    MailboxUnavailable,
    /// Nobody knows whether it was done, and doing it again could do it twice: find out first.
    OutcomeUnknown,
    /// The message or a file is larger than the provider takes.
    TooLarge,
    /// The connection is too slow for something of this size: repeat it only when the user says so.
    TooSlow,
    /// Something of that name is already there.
    AlreadyExists,
    /// The message has no usable recipient, or one that is not an address.
    InvalidRecipients,
    /// The account sent as much as it may for now; the message was not sent.
    SendingLimit,
    /// It is not what it was when it was last seen: look again.
    Changed,
    /// The server cannot do this.
    Unsupported,
    /// The user cancelled it.
    Cancelled,
    /// Anything else; the error's details say what.
    Other,
}

impl From<my_mail_graph::ErrorKind> for ErrorKind {
    fn from(kind: my_mail_graph::ErrorKind) -> Self {
        use my_mail_graph::ErrorKind as Graph;
        match kind {
            Graph::SignInAgain => Self::SignInAgain,
            Graph::Offline => Self::Offline,
            Graph::Throttled => Self::Throttled,
            Graph::ServiceUnavailable => Self::ServiceUnavailable,
            Graph::DeltaExpired => Self::CursorExpired,
            Graph::NotFound => Self::NotFound,
            Graph::AccessDenied => Self::AccessDenied,
            Graph::QuotaExceeded => Self::QuotaExceeded,
            Graph::MailboxUnavailable => Self::MailboxUnavailable,
            Graph::OutcomeUnknown => Self::OutcomeUnknown,
            Graph::TooLarge => Self::TooLarge,
            Graph::AlreadyExists => Self::AlreadyExists,
            Graph::InvalidRecipients => Self::InvalidRecipients,
            Graph::SendingLimit => Self::SendingLimit,
            Graph::Cancelled => Self::Cancelled,
            // The crate may add kinds; until they have a place here they are what they were before.
            _ => Self::Other,
        }
    }
}

impl From<my_mail_gmail::ErrorKind> for ErrorKind {
    fn from(kind: my_mail_gmail::ErrorKind) -> Self {
        use my_mail_gmail::ErrorKind as Gmail;
        match kind {
            Gmail::SignInAgain => Self::SignInAgain,
            Gmail::Offline => Self::Offline,
            Gmail::Throttled => Self::Throttled,
            Gmail::ServiceUnavailable => Self::ServiceUnavailable,
            Gmail::HistoryExpired => Self::CursorExpired,
            Gmail::NotFound => Self::NotFound,
            Gmail::PermissionMissing => Self::PermissionMissing,
            Gmail::BlockedByAdmin => Self::BlockedByAdmin,
            Gmail::ApiDisabled => Self::ApiDisabled,
            Gmail::AccessDenied => Self::AccessDenied,
            Gmail::OutcomeUnknown => Self::OutcomeUnknown,
            Gmail::TooLarge => Self::TooLarge,
            Gmail::AlreadyExists => Self::AlreadyExists,
            Gmail::SendingLimit => Self::SendingLimit,
            Gmail::Changed => Self::Changed,
            _ => Self::Other,
        }
    }
}

impl From<my_mail_imap::ErrorKind> for ErrorKind {
    fn from(kind: my_mail_imap::ErrorKind) -> Self {
        use my_mail_imap::ErrorKind as Imap;
        match kind {
            Imap::SignInAgain => Self::SignInAgain,
            Imap::Offline => Self::Offline,
            Imap::NotSecure => Self::NotSecure,
            Imap::PrivateServer => Self::PrivateServer,
            Imap::ServiceUnavailable => Self::ServiceUnavailable,
            Imap::FolderRenumbered => Self::CursorExpired,
            Imap::NotFound => Self::NotFound,
            Imap::AccessDenied => Self::AccessDenied,
            Imap::QuotaExceeded => Self::QuotaExceeded,
            Imap::OutcomeUnknown => Self::OutcomeUnknown,
            Imap::TooLarge => Self::TooLarge,
            Imap::TooSlow => Self::TooSlow,
            Imap::AlreadyExists => Self::AlreadyExists,
            Imap::Unsupported => Self::Unsupported,
            _ => Self::Other,
        }
    }
}

/// An error of whichever client an account has. `Display` is the client's own sentence, which can be logged and shown
/// under "Details".
#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    /// Microsoft Graph's.
    #[error(transparent)]
    Graph(#[from] GraphError),
    /// The Gmail API's.
    #[error(transparent)]
    Gmail(#[from] GmailError),
    /// An IMAP server's.
    #[error(transparent)]
    Imap(#[from] ImapError),
    /// The server, which is named, handed out a cursor that cannot be kept (far too long).
    #[error("{0}'s link for the next page cannot be stored")]
    UnusableCursor(&'static str),
    /// The server, which is named, was asked for news of a folder where it has only those of a mailbox, or the other way.
    #[error("{0} does not tell its news in this way")]
    WrongScope(&'static str),
    /// The server, which is named, has nothing like it.
    #[error("{0} cannot do this")]
    Unsupported(&'static str),
    /// What was known of a round at the server, which is named, is lost, or too old: it has to begin anew.
    #[error("what {0} said is not known any more and has to be read again from the start")]
    StartOver(&'static str),
    /// The server, which is named, does not have it any more.
    #[error("it is gone from {0}")]
    Gone(&'static str),
    /// What the server, which is named, gave as a message cannot be read.
    #[error("{0} gave a message that cannot be read")]
    Unreadable(&'static str),
    /// my-mail is being closed.
    #[error("it was ended before it was done")]
    Interrupted,
}

impl ProviderError {
    /// What is done about it.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Graph(error) => error.kind().into(),
            Self::Gmail(error) => error.kind().into(),
            Self::Imap(error) => error.kind().into(),
            Self::StartOver(_) => ErrorKind::CursorExpired,
            Self::Gone(_) => ErrorKind::NotFound,
            Self::UnusableCursor(_) | Self::Unreadable(_) | Self::Interrupted => ErrorKind::Other,
            Self::WrongScope(_) | Self::Unsupported(_) => ErrorKind::Unsupported,
        }
    }

    /// As [`Self::kind`], but for an unknown outcome the kind of what went wrong underneath: no connection, no answer in
    /// time, a failing server.
    #[must_use]
    pub fn underlying_kind(&self) -> ErrorKind {
        match self {
            Self::Graph(error) => error.underlying().kind().into(),
            Self::Gmail(error) => beneath_gmail(error).kind().into(),
            Self::Imap(error) => beneath_imap(error).kind().into(),
            Self::UnusableCursor(_)
            | Self::WrongScope(_)
            | Self::Unsupported(_)
            | Self::StartOver(_)
            | Self::Gone(_)
            | Self::Unreadable(_)
            | Self::Interrupted => self.kind(),
        }
    }

    /// Whether the keyring stayed locked, so that there was nothing to sign in with. As [`Self::underlying_kind`], this says
    /// what to tell the user and never that nothing was done: an unknown outcome stays one ([`Self::kind`]).
    #[must_use]
    pub fn is_keyring_locked(&self) -> bool {
        match self {
            Self::Graph(error) => matches!(error.underlying(), GraphError::Token(token)
                if token.problem() == my_mail_graph::TokenProblem::KeyringLocked),
            Self::Gmail(error) => matches!(beneath_gmail(error), GmailError::Token(token)
                if token.problem() == my_mail_gmail::TokenProblem::KeyringLocked),
            Self::Imap(error) => matches!(beneath_imap(error), ImapError::Credential(credential)
                if credential.problem() == my_mail_imap::CredentialProblem::KeyringLocked),
            Self::UnusableCursor(_)
            | Self::WrongScope(_)
            | Self::Unsupported(_)
            | Self::StartOver(_)
            | Self::Gone(_)
            | Self::Unreadable(_)
            | Self::Interrupted => false,
        }
    }

    /// Whether there was nothing to sign in with. An earlier attempt of the same call may have got through all the same: whether
    /// it can be repeated, only [`Self::kind`] says.
    #[must_use]
    pub fn is_without_token(&self) -> bool {
        match self {
            Self::Graph(error) => matches!(error.underlying(), GraphError::Token(_)),
            Self::Gmail(error) => matches!(beneath_gmail(error), GmailError::Token(_)),
            Self::Imap(error) => matches!(beneath_imap(error), ImapError::Credential(_)),
            Self::UnusableCursor(_)
            | Self::WrongScope(_)
            | Self::Unsupported(_)
            | Self::StartOver(_)
            | Self::Gone(_)
            | Self::Unreadable(_)
            | Self::Interrupted => false,
        }
    }

    /// Whether the server may have done what ended with this error: it was reached, and no answer says that it turned the
    /// request away. For changes that do no harm when they are repeated, and that are looked at before the user is told.
    #[must_use]
    pub fn may_have_arrived(&self) -> bool {
        let Self::Graph(error) = self else {
            return self.kind() == ErrorKind::OutcomeUnknown;
        };
        if let Some(answer) = error.service_error() {
            // 509 is throttling.
            return matches!(answer.status(), 408 | 500..=508 | 510..=599);
        }
        matches!(
            error,
            GraphError::Network(_)
                | GraphError::Timeout(_)
                | GraphError::Stalled
                | GraphError::Decode(_)
                | GraphError::UnexpectedResponse { .. }
                | GraphError::OutcomeUnknown(_)
        )
    }

    /// Whether the server's list of what is new goes on for ever.
    #[must_use]
    pub fn is_endless(&self) -> bool {
        matches!(
            self,
            Self::Graph(GraphError::EndlessRound) | Self::Gmail(GmailError::EndlessList)
        )
    }

    /// How long the provider asked to wait, when it said. IMAP has no word for it.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Graph(error) => error.retry_after(),
            Self::Gmail(error) => error.retry_after(),
            Self::Imap(_)
            | Self::UnusableCursor(_)
            | Self::WrongScope(_)
            | Self::Unsupported(_)
            | Self::StartOver(_)
            | Self::Gone(_)
            | Self::Unreadable(_)
            | Self::Interrupted => None,
        }
    }

    /// The claims the next sign-in has to ask for, which only Microsoft's Conditional Access has.
    #[must_use]
    pub fn claims(&self) -> Option<&str> {
        match self {
            Self::Graph(error) => error.underlying().claims(),
            Self::Gmail(_)
            | Self::Imap(_)
            | Self::UnusableCursor(_)
            | Self::WrongScope(_)
            | Self::Unsupported(_)
            | Self::StartOver(_)
            | Self::Gone(_)
            | Self::Unreadable(_)
            | Self::Interrupted => None,
        }
    }
}

/// What went wrong beneath an unknown outcome, or the error itself.
pub(crate) fn beneath_gmail(error: &GmailError) -> &GmailError {
    match error {
        GmailError::OutcomeUnknown(cause) => beneath_gmail(cause),
        error => error,
    }
}

/// As [`beneath_gmail`].
fn beneath_imap(error: &ImapError) -> &ImapError {
    match error {
        ImapError::OutcomeUnknown(cause) => beneath_imap(cause),
        error => error,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn a_kind_means_the_same_at_every_provider() {
        use my_mail_gmail::ErrorKind as Gmail;
        use my_mail_graph::ErrorKind as Graph;
        use my_mail_imap::ErrorKind as Imap;

        for (graph, gmail, imap, ours) in [
            (
                Graph::SignInAgain,
                Gmail::SignInAgain,
                Imap::SignInAgain,
                ErrorKind::SignInAgain,
            ),
            (
                Graph::Offline,
                Gmail::Offline,
                Imap::Offline,
                ErrorKind::Offline,
            ),
            (
                Graph::DeltaExpired,
                Gmail::HistoryExpired,
                Imap::FolderRenumbered,
                ErrorKind::CursorExpired,
            ),
            (
                Graph::ServiceUnavailable,
                Gmail::ServiceUnavailable,
                Imap::ServiceUnavailable,
                ErrorKind::ServiceUnavailable,
            ),
            (
                Graph::NotFound,
                Gmail::NotFound,
                Imap::NotFound,
                ErrorKind::NotFound,
            ),
            (
                Graph::AccessDenied,
                Gmail::AccessDenied,
                Imap::AccessDenied,
                ErrorKind::AccessDenied,
            ),
            (
                Graph::OutcomeUnknown,
                Gmail::OutcomeUnknown,
                Imap::OutcomeUnknown,
                ErrorKind::OutcomeUnknown,
            ),
            (
                Graph::TooLarge,
                Gmail::TooLarge,
                Imap::TooLarge,
                ErrorKind::TooLarge,
            ),
            (
                Graph::AlreadyExists,
                Gmail::AlreadyExists,
                Imap::AlreadyExists,
                ErrorKind::AlreadyExists,
            ),
            (Graph::Other, Gmail::Other, Imap::Other, ErrorKind::Other),
        ] {
            assert_eq!(ErrorKind::from(graph), ours);
            assert_eq!(ErrorKind::from(gmail), ours);
            assert_eq!(ErrorKind::from(imap), ours);
        }
        for (graph, ours) in [
            (Graph::Throttled, ErrorKind::Throttled),
            (Graph::QuotaExceeded, ErrorKind::QuotaExceeded),
            (Graph::MailboxUnavailable, ErrorKind::MailboxUnavailable),
            (Graph::InvalidRecipients, ErrorKind::InvalidRecipients),
            (Graph::SendingLimit, ErrorKind::SendingLimit),
            (Graph::Cancelled, ErrorKind::Cancelled),
        ] {
            assert_eq!(ErrorKind::from(graph), ours);
        }
        for (gmail, ours) in [
            (Gmail::Throttled, ErrorKind::Throttled),
            (Gmail::PermissionMissing, ErrorKind::PermissionMissing),
            (Gmail::BlockedByAdmin, ErrorKind::BlockedByAdmin),
            (Gmail::ApiDisabled, ErrorKind::ApiDisabled),
            (Gmail::SendingLimit, ErrorKind::SendingLimit),
            (Gmail::Changed, ErrorKind::Changed),
        ] {
            assert_eq!(ErrorKind::from(gmail), ours);
        }
        for (imap, ours) in [
            (Imap::NotSecure, ErrorKind::NotSecure),
            (Imap::PrivateServer, ErrorKind::PrivateServer),
            (Imap::QuotaExceeded, ErrorKind::QuotaExceeded),
            (Imap::TooSlow, ErrorKind::TooSlow),
            (Imap::Unsupported, ErrorKind::Unsupported),
        ] {
            assert_eq!(ErrorKind::from(imap), ours);
        }
    }

    #[test]
    fn the_clients_error_is_kept_as_it_is() {
        let wait = Duration::from_secs(90);
        let paused = || GraphError::MailboxPaused { retry_after: wait };
        let error = ProviderError::from(paused());
        assert_eq!(error.kind(), ErrorKind::Throttled);
        assert_eq!(error.retry_after(), Some(wait));
        assert_eq!(error.claims(), None);
        assert_eq!(error.to_string(), paused().to_string());

        let gmail = ProviderError::from(GmailError::Paused { retry_after: wait });
        assert_eq!(
            (gmail.kind(), gmail.retry_after()),
            (ErrorKind::Throttled, Some(wait))
        );

        let imap = ProviderError::from(ImapError::TooSlow);
        assert_eq!(
            (imap.kind(), imap.retry_after()),
            (ErrorKind::TooSlow, None)
        );
        assert_eq!((gmail.claims(), imap.claims()), (None, None));

        let cursor = ProviderError::UnusableCursor("Microsoft Graph");
        assert_eq!(
            (cursor.kind(), cursor.retry_after()),
            (ErrorKind::Other, None)
        );
        assert_eq!(cursor.claims(), None);
        assert_eq!(
            cursor.to_string(),
            "Microsoft Graph's link for the next page cannot be stored"
        );
        let scope = ProviderError::WrongScope("Microsoft Graph");
        assert_eq!(scope.kind(), ErrorKind::Unsupported);
        assert_eq!(scope.underlying_kind(), ErrorKind::Unsupported);
        for (error, kind) in [
            (ProviderError::StartOver("Gmail"), ErrorKind::CursorExpired),
            (ProviderError::Gone("Gmail"), ErrorKind::NotFound),
            (ProviderError::Unreadable("Gmail"), ErrorKind::Other),
            (ProviderError::Interrupted, ErrorKind::Other),
        ] {
            assert_eq!((error.kind(), error.underlying_kind()), (kind, kind));
            assert_eq!((error.retry_after(), error.claims()), (None, None));
            assert!(!error.is_endless() && !error.is_without_token() && !error.is_keyring_locked());
        }
    }

    fn unknown(cause: ProviderError) -> ProviderError {
        match cause {
            ProviderError::Graph(error) => GraphError::OutcomeUnknown(Arc::new(error)).into(),
            ProviderError::Gmail(error) => GmailError::OutcomeUnknown(Arc::new(error)).into(),
            ProviderError::Imap(error) => ImapError::OutcomeUnknown(Arc::new(error)).into(),
            error => error,
        }
    }

    #[test]
    fn what_went_wrong_underneath_is_known() {
        let wait = Duration::from_secs(1);
        for (cause, kind) in [
            (
                GraphError::MailboxPaused { retry_after: wait }.into(),
                ErrorKind::Throttled,
            ),
            (GmailError::Timeout.into(), ErrorKind::ServiceUnavailable),
            (ImapError::Timeout.into(), ErrorKind::Offline),
        ] {
            let error = unknown(cause);
            assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
            assert_eq!(error.underlying_kind(), kind);
        }
        let plain = ProviderError::from(ImapError::TooSlow);
        assert_eq!(plain.underlying_kind(), ErrorKind::TooSlow);
    }

    #[test]
    fn a_locked_keyring_is_told_from_other_reasons_to_have_no_token() {
        use my_mail_gmail::{TokenProblem as GmailToken, TokenUnavailable as GmailUnavailable};
        use my_mail_graph::{TokenProblem, TokenUnavailable};
        use my_mail_imap::{CredentialProblem, CredentialUnavailable};

        let graph = |problem| {
            ProviderError::from(GraphError::Token(TokenUnavailable::new(
                problem, "no token",
            )))
        };
        let gmail = |problem| {
            ProviderError::from(GmailError::Token(GmailUnavailable::new(
                problem, "no token",
            )))
        };
        let imap = |problem| {
            ProviderError::from(ImapError::Credential(CredentialUnavailable::new(
                problem, None,
            )))
        };
        for (error, is_locked) in [
            (graph(TokenProblem::KeyringLocked), true),
            (graph(TokenProblem::Other), false),
            (gmail(GmailToken::KeyringLocked), true),
            (gmail(GmailToken::Other), false),
            (imap(CredentialProblem::KeyringLocked), true),
            (imap(CredentialProblem::Other), false),
        ] {
            assert!(!error.is_endless());
            assert_ne!(error.kind(), ErrorKind::OutcomeUnknown);
            assert!(error.is_without_token());
            assert_eq!(error.is_keyring_locked(), is_locked);
            // The reason is found under an unknown outcome too, which stays one: a write is not repeated for it.
            let after_a_write = unknown(error);
            assert!(after_a_write.is_without_token());
            assert_eq!(after_a_write.is_keyring_locked(), is_locked);
            assert_eq!(after_a_write.kind(), ErrorKind::OutcomeUnknown);
        }
        for error in [
            GraphError::EndlessRound.into(),
            GmailError::EndlessList.into(),
            ImapError::TooSlow.into(),
            ProviderError::UnusableCursor(""),
        ] {
            assert!(!error.is_without_token() && !error.is_keyring_locked());
        }
        assert!(ProviderError::from(GraphError::EndlessRound).is_endless());
        assert!(ProviderError::from(GmailError::EndlessList).is_endless());
    }
}
