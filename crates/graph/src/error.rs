//! What can go wrong talking to Microsoft Graph, sorted by what the sync engine does about it.
//!
//! Graph answers a failure with an HTTP status and `{"error": {"code", "message", "innerError":
//! {"code", "request-id", "date", …}}}` (<https://learn.microsoft.com/graph/errors>). Microsoft:
//! "You should only code against error codes returned in code properties", and the message "isn't
//! localized and shouldn't be displayed directly to the user". So the codes decide, the most
//! detailed one first, and the message is not kept at all: it can quote an address or a subject,
//! and nothing here may show it. What is kept is what a bug report needs: the status, the codes
//! (checked to be identifiers), Microsoft's request id and the date of the answer.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use reqwest::StatusCode;

use crate::text;
use crate::tokens::{TokenProblem, TokenUnavailable};

/// The most error codes kept from one answer (the top-level code and its nested inner codes).
const MAX_CODES: usize = 8;
/// The longest error code kept. Graph's codes are short identifiers (`syncStateNotFound`,
/// `ErrorItemNotFound`).
const MAX_CODE_LEN: usize = 64;
/// The longest request id or date kept.
const MAX_ID_LEN: usize = 64;
/// How deep nested `innerError` objects are followed.
const MAX_DEPTH: usize = 8;

/// What Microsoft Graph said about a failed request: never its message, only what can be
/// coded against and what Microsoft's support needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError {
    status: u16,
    codes: Vec<String>,
    request_id: Option<String>,
    date: Option<String>,
}

impl ServiceError {
    /// Reads an error answer. A body that is not Graph's error JSON leaves the codes empty.
    pub(crate) fn parse(status: StatusCode, body: &[u8]) -> Self {
        let mut error = Self {
            status: status.as_u16(),
            codes: Vec::new(),
            request_id: None,
            date: None,
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
            return error;
        };
        let mut current = value.get("error");
        for _ in 0..MAX_DEPTH {
            let Some(object) = current.and_then(serde_json::Value::as_object) else {
                break;
            };
            if let Some(code) = object
                .get("code")
                .and_then(serde_json::Value::as_str)
                .and_then(|code| text::identifier(code, MAX_CODE_LEN))
                && error.codes.len() < MAX_CODES
            {
                error.codes.push(code);
            }
            let id_field = |name: &str| {
                object
                    .get(name)
                    .and_then(serde_json::Value::as_str)
                    .map(|value| text::one_line(value, MAX_ID_LEN))
                    .filter(|value| !value.is_empty())
            };
            if error.request_id.is_none() {
                error.request_id = id_field("request-id");
            }
            if error.date.is_none() {
                error.date = id_field("date");
            }
            // Microsoft writes both spellings: `innerError` in answers, `innererror` in the
            // reference.
            current = object
                .get("innerError")
                .or_else(|| object.get("innererror"));
        }
        error
    }

    /// The HTTP status.
    #[must_use]
    pub fn status(&self) -> u16 {
        self.status
    }

    /// The error codes, the top-level one first and the most detailed last. Empty when the
    /// answer was not Graph's error JSON.
    #[must_use]
    pub fn codes(&self) -> &[String] {
        &self.codes
    }

    /// Whether a code says that the service has no time or the mailbox is moving, whatever the status is.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        BUSY_CODES.iter().any(|code| self.has_code(code))
    }

    /// Whether any of the codes is `code` (compared without regard to case: Graph's own codes
    /// are camelCase, Exchange's `PascalCase`).
    #[must_use]
    pub fn has_code(&self, code: &str) -> bool {
        self.codes
            .iter()
            .any(|known| known.eq_ignore_ascii_case(code))
    }

    /// Microsoft's id of the request, for its support.
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    /// When Microsoft answered, as it wrote it.
    #[must_use]
    pub fn date(&self) -> Option<&str> {
        self.date.as_deref()
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HTTP {}", self.status)?;
        if !self.codes.is_empty() {
            write!(f, ", {}", self.codes.join(" / "))?;
        }
        if let Some(id) = &self.request_id {
            write!(f, ", request id {id}")?;
        }
        if let Some(date) = &self.date {
            write!(f, ", {date}")?;
        }
        Ok(())
    }
}

/// Codes that mean a delta link can no longer be used and the collection must be synchronised
/// from the start. `syncStateNotFound` ("The delta token is expired and data must be synchronized
/// again") and `resyncRequired` ("The delta token is no longer valid, and the app must reset the
/// sync state") are Graph's (its error reference until 2024; the delta query overview still names
/// `syncStateNotFound`); `ErrorInvalidSyncStateData` is Exchange's ("you must resynchronize
/// without the sync state", the EWS `ResponseCode` reference), which the Outlook service behind
/// Graph's mail delta uses.
const DELTA_EXPIRED_CODES: &[&str] = &[
    "syncStateNotFound",
    "resyncRequired",
    "ErrorInvalidSyncStateData",
];
/// The item asked for does not exist (any more): Graph's `itemNotFound`, Exchange's
/// `ErrorItemNotFound` and `ErrorSyncFolderNotFound` (a delta of a folder that is gone).
const NOT_FOUND_CODES: &[&str] = &[
    "itemNotFound",
    "ErrorItemNotFound",
    "ErrorSyncFolderNotFound",
];
/// The mailbox is over its storage quota: Graph's `quotaLimitReached`, Exchange's
/// `ErrorQuotaExceeded` (which the folder delta returns with `403`, its reference says).
const QUOTA_CODES: &[&str] = &["quotaLimitReached", "ErrorQuotaExceeded"];
/// The app or user is being throttled: Graph's `activityLimitReached` ("The app or user has been
/// throttled") and the code of its `429` answers, `TooManyRequests`.
const THROTTLED_CODES: &[&str] = &["activityLimitReached", "TooManyRequests"];
/// The service is busy or the mailbox is moving: Graph's `serviceNotAvailable`, Exchange's
/// `ErrorServerBusy`, `ErrorMailboxStoreUnavailable`, `ErrorMailboxMoveInProgress` and
/// `ErrorTimeoutExpired`.
const BUSY_CODES: &[&str] = &[
    "serviceNotAvailable",
    "ErrorServerBusy",
    "ErrorMailboxStoreUnavailable",
    "ErrorMailboxMoveInProgress",
    "ErrorTimeoutExpired",
];
/// The caller may not do this: Graph's `accessDenied`, Exchange's `ErrorAccessDenied`.
const ACCESS_DENIED_CODES: &[&str] = &["accessDenied", "ErrorAccessDenied"];
/// The mailbox cannot be reached through Graph at all: Microsoft's "REST API is not yet supported
/// for this mailbox" (`404`, "Error code: `MailboxNotEnabledForRESTAPI` or
/// `MailboxNotSupportedForRESTAPI`"), for a mailbox on an Exchange server of its own rather than in
/// Microsoft 365, or one that is inactive, soft-deleted or without an Exchange Online licence
/// (Microsoft's troubleshooting article "REST API is not yet supported for this mailbox error").
/// It comes with `404`, so it is told apart before "not found": no folder of such a mailbox exists.
const MAILBOX_UNAVAILABLE_CODES: &[&str] = &[
    "MailboxNotEnabledForRESTAPI",
    "MailboxNotSupportedForRESTAPI",
];

/// The message or an attachment is over a size limit: Exchange's `ErrorMessageSizeExceeded` ("the
/// message that you are trying to send exceeds the allowed limits") and
/// `ErrorAttachmentSizeLimitExceeded` (these and the three lists below are from the EWS
/// `ResponseCode` reference).
const TOO_LARGE_CODES: &[&str] = &[
    "ErrorMessageSizeExceeded",
    "ErrorAttachmentSizeLimitExceeded",
];
/// "An attempt is made to create a folder that has the same name as another folder in the same
/// parent."
const ALREADY_EXISTS_CODES: &[&str] = &["ErrorFolderExists"];
/// "The recipient collection on your message […] is invalid", for example when there is none.
const RECIPIENT_CODES: &[&str] = &["ErrorInvalidRecipients", "ErrorMissingRecipients"];
/// "A user cannot immediately send more requests because the submission quota has been reached."
const SENDING_LIMIT_CODES: &[&str] = &["ErrorSubmissionQuotaExceeded"];

/// What the sync engine does about an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The account must sign in again in the browser (DESIGN §3.1, "Account needs sign-in").
    SignInAgain,
    /// No connection: work from the cache and try again when online.
    Offline,
    /// Microsoft is slowing this mailbox down: try again after [`GraphError::retry_after`].
    Throttled,
    /// Microsoft's service is failing or busy for now: try again later.
    ServiceUnavailable,
    /// The delta link expired or was reset: synchronise the collection from the start, keeping
    /// what is stored until the new round has been read.
    DeltaExpired,
    /// The folder or item is gone.
    NotFound,
    /// The account may not read this.
    AccessDenied,
    /// The mailbox is full.
    QuotaExceeded,
    /// The mailbox cannot be reached through Microsoft Graph: it is on an Exchange server of its
    /// own, or inactive, or has no Exchange Online licence. Nothing the app does changes that.
    MailboxUnavailable,
    /// Nobody knows whether it was done, and doing it again could do it twice: find out first
    /// ([`GraphError::OutcomeUnknown`]).
    OutcomeUnknown,
    /// The message or an attachment is larger than the mailbox allows.
    TooLarge,
    /// A folder of that name is already there.
    AlreadyExists,
    /// The message has no usable recipient, or one that is not an address.
    InvalidRecipients,
    /// The account sent as much as it may for now; the message was not sent.
    SendingLimit,
    /// The user cancelled it.
    Cancelled,
    /// Anything else; [`GraphError`]'s details say what.
    Other,
}

/// Everything that can go wrong talking to Microsoft Graph.
///
/// `Display` is a plain sentence with the status and Microsoft's codes and ids; it never holds a
/// token, an address, a subject or Microsoft's message, so it can be logged and shown under
/// "Details".
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GraphError {
    /// No access token could be had.
    #[error(transparent)]
    Token(#[from] TokenUnavailable),

    /// Microsoft Graph refused the access token twice (once, and again with a fresh one), or
    /// once with a claims challenge, which no refresh can answer.
    #[error("Microsoft Graph refused the access token ({error})")]
    Unauthorized {
        /// The answer.
        error: ServiceError,
        /// The claims a Conditional Access challenge asks the next sign-in for
        /// (`WWW-Authenticate: Bearer error="insufficient_claims", claims="…"`), as Microsoft
        /// sent them (base64). Not a secret: it names policies, not credentials.
        claims: Option<String>,
    },

    /// No connection could be made to Microsoft Graph.
    #[error("Microsoft Graph could not be reached")]
    Offline(#[source] reqwest::Error),

    /// The connection broke after it was made.
    #[error("the connection to Microsoft Graph failed")]
    Network(#[source] reqwest::Error),

    /// Microsoft Graph did not answer in time: connected, but slow.
    #[error("Microsoft Graph did not answer in time")]
    Timeout(#[source] reqwest::Error),

    /// A download stopped: nothing more came for as long as a request may take.
    #[error("Microsoft Graph stopped answering")]
    Stalled,

    /// No secure connection could be made: the certificate was not accepted or the TLS handshake
    /// failed (a network that intercepts HTTPS, a wrong clock, …). Never "offline": retrying the
    /// same network does not help, and the user may have to.
    #[error("a secure connection to Microsoft Graph could not be made")]
    Tls(#[source] reqwest::Error),

    /// The answer arrived but could not be decoded (a broken compressed stream).
    #[error("the answer from Microsoft Graph could not be decoded")]
    Decode(#[source] reqwest::Error),

    /// Throttled, and the retries ran out or the wait asked for is longer than the client sits
    /// through.
    #[error("Microsoft Graph is throttling this mailbox ({error})")]
    Throttled {
        /// The answer.
        error: ServiceError,
        /// How long Microsoft asked to wait, if it said.
        retry_after: Option<Duration>,
    },

    /// Not sent: an earlier answer asked the whole mailbox to wait, longer than the client sits
    /// through, and that wait is not over.
    #[error("Microsoft Graph asked this mailbox to wait ({} s left)", retry_after.as_secs())]
    MailboxPaused {
        /// How much of the wait is left.
        retry_after: Duration,
    },

    /// Not sent, or turned away: what the request rests on was found out too long ago by now
    /// (deleting for good what was just seen in Deleted Items). Find out again, then ask again.
    #[error("the request came too late after its check")]
    CheckAgain,

    /// Not done: the message is no draft any more. It was sent or deleted since it was looked at, and a file
    /// added or removed now would only change what Sent Items says was sent.
    #[error("the message is not a draft any more")]
    NotADraft,

    /// The service failed or was busy, and the retries ran out.
    #[error("Microsoft Graph is unavailable ({error})")]
    ServiceUnavailable {
        /// The answer.
        error: ServiceError,
        /// How long Microsoft asked to wait, if it said.
        retry_after: Option<Duration>,
    },

    /// The delta link can no longer be used: `410 Gone` (Microsoft's "synchronization reset"),
    /// or one of the codes of an expired or invalid sync state.
    #[error("the delta link expired; the folder has to be synchronised again ({0})")]
    DeltaExpired(ServiceError),

    /// The folder or item does not exist.
    #[error("not found in the mailbox ({0})")]
    NotFound(ServiceError),

    /// The account may not do this.
    #[error("access denied ({0})")]
    AccessDenied(ServiceError),

    /// The mailbox is over its quota.
    #[error("the mailbox is full ({0})")]
    QuotaExceeded(ServiceError),

    /// The mailbox cannot be reached through Microsoft Graph (`MailboxNotEnabledForRESTAPI`).
    #[error("this mailbox is not available through Microsoft Graph ({0})")]
    MailboxUnavailable(ServiceError),

    /// A request that must not be repeated (sending, creating, copying) got no answer that says
    /// whether it was done: the connection broke after it was sent, the answer did not come in
    /// time or could not be read, or the server failed. It may have been done.
    #[error("it is not known whether Microsoft Graph did what it was asked ({0})")]
    OutcomeUnknown(#[source] Arc<GraphError>),

    /// The message or attachment is over a size limit (`413`, `ErrorMessageSizeExceeded`).
    #[error("too large for the mailbox ({0})")]
    TooLarge(ServiceError),

    /// The file is larger than Outlook takes as an attachment; nothing was sent.
    #[error("a file of {size} bytes is over the limit of {limit} bytes for an attachment")]
    AttachmentTooLarge {
        /// The file's size in bytes.
        size: u64,
        /// The largest size in bytes.
        limit: u64,
    },

    /// A folder of the same name is already in that place (`ErrorFolderExists`).
    #[error("a folder of that name already exists ({0})")]
    AlreadyExists(ServiceError),

    /// The recipients cannot be used (`ErrorInvalidRecipients`): there are none, or one is not an
    /// address.
    #[error("the recipients cannot be used ({0})")]
    InvalidRecipients(ServiceError),

    /// The account's sending quota is used up for now (`ErrorSubmissionQuotaExceeded`).
    #[error("the account may not send more for now ({0})")]
    SendingLimit(ServiceError),

    /// The file to attach could not be read, or its size changed meanwhile.
    #[error("the file to attach could not be read")]
    AttachmentRead(#[source] std::io::Error),

    /// The upload was cancelled and nothing of it is attached.
    #[error("the upload was cancelled")]
    Cancelled,

    /// Something asked for that Microsoft Graph would refuse (an empty folder name, …); nothing
    /// was sent.
    #[error("not a usable request: {0}")]
    InvalidInput(&'static str),

    /// Any other refusal.
    #[error("Microsoft Graph refused the request ({0})")]
    Rejected(ServiceError),

    /// The answer was not what the documentation describes.
    #[error("unexpected answer from Microsoft Graph (HTTP {status}): {problem}")]
    UnexpectedResponse {
        /// The HTTP status.
        status: u16,
        /// What was wrong, in a few words.
        problem: &'static str,
    },

    /// A delta round does not end: Graph sent a next link it had sent before, or more pages or
    /// changes than a mailbox can have.
    #[error("the delta round from Microsoft Graph does not end")]
    EndlessRound,

    /// A link in Graph's answer is not under Microsoft Graph's address; it was not followed, so
    /// the access token went nowhere else.
    #[error("a link outside Microsoft Graph was not followed")]
    ForeignLink,

    /// A stored link cannot be used: it is not an address, or not under the configured Graph
    /// address (stored for another one). Like an expired link, the round starts again.
    #[error("a stored delta link cannot be used")]
    InvalidLink,

    /// The configured address of Microsoft Graph is not usable.
    #[error("invalid Microsoft Graph address: {0}")]
    InvalidEndpoint(&'static str),

    /// The HTTP client could not be set up.
    #[error("the HTTP client could not be set up")]
    HttpClient(#[source] reqwest::Error),
}

impl GraphError {
    /// What the sync engine does about it.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Token(token) => match token.problem() {
                TokenProblem::SignInAgain => ErrorKind::SignInAgain,
                TokenProblem::Offline => ErrorKind::Offline,
                TokenProblem::KeyringLocked | TokenProblem::Other => ErrorKind::Other,
            },
            Self::Unauthorized { .. } => ErrorKind::SignInAgain,
            Self::Offline(_) | Self::Network(_) => ErrorKind::Offline,
            Self::Throttled { .. }
            | Self::MailboxPaused { .. }
            | Self::CheckAgain
            | Self::NotADraft => ErrorKind::Throttled,
            Self::ServiceUnavailable { .. } | Self::Timeout(_) | Self::Stalled => {
                ErrorKind::ServiceUnavailable
            }
            // A stored link that cannot be used is as good as expired: start the round again.
            Self::DeltaExpired(_) | Self::InvalidLink => ErrorKind::DeltaExpired,
            Self::NotFound(_) => ErrorKind::NotFound,
            Self::AccessDenied(_) => ErrorKind::AccessDenied,
            Self::QuotaExceeded(_) => ErrorKind::QuotaExceeded,
            Self::MailboxUnavailable(_) => ErrorKind::MailboxUnavailable,
            Self::OutcomeUnknown(_) => ErrorKind::OutcomeUnknown,
            Self::TooLarge(_) | Self::AttachmentTooLarge { .. } => ErrorKind::TooLarge,
            Self::AlreadyExists(_) => ErrorKind::AlreadyExists,
            Self::InvalidRecipients(_) => ErrorKind::InvalidRecipients,
            Self::SendingLimit(_) => ErrorKind::SendingLimit,
            Self::Cancelled => ErrorKind::Cancelled,
            Self::Rejected(_)
            | Self::AttachmentRead(_)
            | Self::InvalidInput(_)
            | Self::Tls(_)
            | Self::Decode(_)
            | Self::UnexpectedResponse { .. }
            | Self::EndlessRound
            | Self::ForeignLink
            | Self::InvalidEndpoint(_)
            | Self::HttpClient(_) => ErrorKind::Other,
        }
    }

    /// What went wrong underneath an [`GraphError::OutcomeUnknown`] (no connection, no answer in
    /// time, a server failure); any other error is its own.
    #[must_use]
    pub fn underlying(&self) -> &Self {
        match self {
            Self::OutcomeUnknown(cause) => cause.underlying(),
            _ => self,
        }
    }

    /// How long Microsoft asked to wait before the next request, when it said.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Throttled { retry_after, .. } | Self::ServiceUnavailable { retry_after, .. } => {
                *retry_after
            }
            Self::MailboxPaused { retry_after } => Some(*retry_after),
            Self::OutcomeUnknown(cause) => cause.retry_after(),
            _ => None,
        }
    }

    /// Microsoft's answer, when there was one.
    #[must_use]
    pub fn service_error(&self) -> Option<&ServiceError> {
        match self {
            Self::Unauthorized { error, .. }
            | Self::Throttled { error, .. }
            | Self::ServiceUnavailable { error, .. }
            | Self::DeltaExpired(error)
            | Self::NotFound(error)
            | Self::AccessDenied(error)
            | Self::QuotaExceeded(error)
            | Self::MailboxUnavailable(error)
            | Self::TooLarge(error)
            | Self::AlreadyExists(error)
            | Self::InvalidRecipients(error)
            | Self::SendingLimit(error)
            | Self::Rejected(error) => Some(error),
            Self::OutcomeUnknown(cause) => cause.service_error(),
            _ => None,
        }
    }

    /// The claims a Conditional Access challenge asked for, when the token was refused with one.
    #[must_use]
    pub fn claims(&self) -> Option<&str> {
        match self {
            Self::Unauthorized { claims, .. } => claims.as_deref(),
            _ => None,
        }
    }

    /// A request whose outcome `cause` leaves open.
    pub(crate) fn unknown(cause: Self) -> Self {
        Self::OutcomeUnknown(Arc::new(cause))
    }

    /// Whether Graph said the item asked for does not exist: a `404` sorted as "not found" (not a
    /// mailbox Graph cannot reach, which also comes with `404`).
    pub(crate) fn is_missing_item(&self) -> bool {
        matches!(self, Self::NotFound(error) if error.status == 404)
    }

    /// Sorts a failed answer (not `401`, which the client handles first) by its codes, then
    /// by its status. `delta` says the request was a delta round, where `410 Gone` means "start
    /// again" (Microsoft's "synchronization reset").
    pub(crate) fn from_answer(
        error: ServiceError,
        delta: bool,
        retry_after: Option<Duration>,
    ) -> Self {
        let any = |codes: &[&str]| codes.iter().any(|code| error.has_code(code));
        if any(DELTA_EXPIRED_CODES) || (delta && error.status == 410) {
            return Self::DeltaExpired(error);
        }
        if any(MAILBOX_UNAVAILABLE_CODES) {
            return Self::MailboxUnavailable(error);
        }
        if any(QUOTA_CODES) || error.status == 507 {
            return Self::QuotaExceeded(error);
        }
        if any(TOO_LARGE_CODES) || error.status == 413 {
            return Self::TooLarge(error);
        }
        if any(ALREADY_EXISTS_CODES) {
            return Self::AlreadyExists(error);
        }
        if any(RECIPIENT_CODES) {
            return Self::InvalidRecipients(error);
        }
        if any(SENDING_LIMIT_CODES) {
            return Self::SendingLimit(error);
        }
        if any(NOT_FOUND_CODES) || matches!(error.status, 404 | 410) {
            return Self::NotFound(error);
        }
        if any(ACCESS_DENIED_CODES) || error.status == 403 {
            return Self::AccessDenied(error);
        }
        let status =
            StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        if any(THROTTLED_CODES) || crate::retry::is_throttling(status) {
            return Self::Throttled { error, retry_after };
        }
        if any(BUSY_CODES) || crate::retry::is_retryable(status) {
            return Self::ServiceUnavailable { error, retry_after };
        }
        Self::Rejected(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(code: u16) -> StatusCode {
        StatusCode::from_u16(code).unwrap()
    }

    fn answer(code: u16, body: &str) -> GraphError {
        GraphError::from_answer(
            ServiceError::parse(status(code), body.as_bytes()),
            true,
            None,
        )
    }

    fn with_code(status: u16, code: &str) -> GraphError {
        answer(
            status,
            &format!(r#"{{"error":{{"code":"{code}","message":"secret@example.com"}}}}"#),
        )
    }

    #[test]
    fn graphs_error_body_is_read_without_its_message() {
        let body = r#"{"error":{"code":"TooManyRequests","message":"Please retry, person@example.com","innerError":{"code":"429","date":"2020-08-18T12:51:51","message":"Please retry after","request-id":"00000000-0000-4000-8000-000000000429","status":"429"}}}"#;
        let error = ServiceError::parse(status(429), body.as_bytes());
        assert_eq!(error.status(), 429);
        assert_eq!(error.codes(), ["TooManyRequests", "429"]);
        assert_eq!(
            error.request_id(),
            Some("00000000-0000-4000-8000-000000000429")
        );
        assert_eq!(error.date(), Some("2020-08-18T12:51:51"));
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("example.com"), "{shown}");
        assert!(!shown.contains("Please retry"), "{shown}");
        assert_eq!(
            error.to_string(),
            "HTTP 429, TooManyRequests / 429, request id 00000000-0000-4000-8000-000000000429, 2020-08-18T12:51:51"
        );
    }

    #[test]
    fn nested_inner_errors_are_followed_to_a_limit() {
        let body = r#"{"error":{"code":"badRequest","innererror":{"code":"invalidRange","innerError":{"code":"fragmentOverlap"}}}}"#;
        let error = ServiceError::parse(status(400), body.as_bytes());
        assert_eq!(
            error.codes(),
            ["badRequest", "invalidRange", "fragmentOverlap"]
        );
        assert!(error.has_code("FRAGMENTOVERLAP"));
        assert!(!error.has_code("other"));

        let mut deep = String::from(r#"{"code":"c"}"#);
        for _ in 0..50 {
            deep = format!(r#"{{"code":"c","innerError":{deep}}}"#);
        }
        let error = ServiceError::parse(status(400), format!(r#"{{"error":{deep}}}"#).as_bytes());
        assert_eq!(error.codes().len(), MAX_CODES);
    }

    #[test]
    fn odd_codes_and_ids_are_not_kept() {
        let body = format!(
            r#"{{"error":{{"code":"has space","innerError":{{"code":"{}","request-id":"a\u202Eb\nc","date":42}}}}}}"#,
            "x".repeat(65)
        );
        let error = ServiceError::parse(status(400), body.as_bytes());
        assert_eq!(error.codes(), &[] as &[String]);
        assert_eq!(error.request_id(), Some("ab c"));
        assert_eq!(error.date(), None);
        assert_eq!(error.to_string(), "HTTP 400, request id ab c");
    }

    #[test]
    fn answers_that_are_not_graphs_json_have_no_codes() {
        for body in [
            "",
            "<html>proxy</html>",
            "[]",
            r#"{"error":"x"}"#,
            r#"{"error":{"code":5}}"#,
            "{",
        ] {
            let error = ServiceError::parse(status(502), body.as_bytes());
            assert_eq!(error.codes(), &[] as &[String], "{body}");
            assert_eq!(error.to_string(), "HTTP 502");
        }
    }

    #[test]
    fn codes_decide_before_statuses() {
        for code in DELTA_EXPIRED_CODES {
            for status in [400, 403, 404, 410] {
                assert_eq!(
                    with_code(status, code).kind(),
                    ErrorKind::DeltaExpired,
                    "{code} {status}"
                );
            }
        }
        // Any case.
        assert_eq!(
            with_code(400, "SyncStateNotFound").kind(),
            ErrorKind::DeltaExpired
        );
        for code in QUOTA_CODES {
            assert_eq!(
                with_code(403, code).kind(),
                ErrorKind::QuotaExceeded,
                "{code}"
            );
        }
        for code in NOT_FOUND_CODES {
            assert_eq!(with_code(400, code).kind(), ErrorKind::NotFound, "{code}");
        }
        for code in MAILBOX_UNAVAILABLE_CODES {
            // With the 404 it comes with, and before "not found".
            let error = with_code(404, code);
            assert_eq!(error.kind(), ErrorKind::MailboxUnavailable, "{code}");
            assert!(!error.is_missing_item());
        }
        assert!(with_code(404, "ErrorItemNotFound").is_missing_item());
        assert!(answer(404, "").is_missing_item());
        assert!(!with_code(410, "itemNotFound").is_missing_item());
        for code in ACCESS_DENIED_CODES {
            assert_eq!(
                with_code(400, code).kind(),
                ErrorKind::AccessDenied,
                "{code}"
            );
        }
        for code in THROTTLED_CODES {
            assert_eq!(with_code(400, code).kind(), ErrorKind::Throttled, "{code}");
        }
        for code in BUSY_CODES {
            let error = with_code(500, code);
            assert_eq!(error.kind(), ErrorKind::ServiceUnavailable, "{code}");
            assert!(error.service_error().unwrap().is_busy(), "{code}");
        }
        let failed = with_code(500, "generalException");
        assert!(!failed.service_error().unwrap().is_busy());
        for code in BUSY_CODES {
            assert_eq!(
                with_code(400, code).kind(),
                ErrorKind::ServiceUnavailable,
                "{code}"
            );
        }
    }

    #[test]
    fn statuses_decide_without_a_known_code() {
        let cases = [
            (410, ErrorKind::DeltaExpired),
            (507, ErrorKind::QuotaExceeded),
            (404, ErrorKind::NotFound),
            (403, ErrorKind::AccessDenied),
            (429, ErrorKind::Throttled),
            (509, ErrorKind::Throttled),
            (500, ErrorKind::ServiceUnavailable),
            (502, ErrorKind::ServiceUnavailable),
            (503, ErrorKind::ServiceUnavailable),
            (504, ErrorKind::ServiceUnavailable),
            (400, ErrorKind::Other),
            (409, ErrorKind::Other),
            (501, ErrorKind::Other),
        ];
        for (status, kind) in cases {
            assert_eq!(with_code(status, "someNewCode").kind(), kind, "{status}");
            assert_eq!(answer(status, "").kind(), kind, "{status}");
        }
        // 410 outside a delta round is "gone", not "start again".
        let gone = GraphError::from_answer(ServiceError::parse(status(410), b""), false, None);
        assert_eq!(gone.kind(), ErrorKind::NotFound);
        // A server error that is not one of the transient ones is a refusal, not retried.
        let odd = GraphError::from_answer(ServiceError::parse(status(599), b""), false, None);
        assert_eq!(odd.kind(), ErrorKind::Other);
    }

    #[test]
    fn the_wait_is_reported_with_throttling() {
        let wait = Some(Duration::from_secs(30));
        let throttled = GraphError::from_answer(ServiceError::parse(status(429), b""), false, wait);
        assert_eq!(throttled.retry_after(), wait);
        let busy = GraphError::from_answer(ServiceError::parse(status(503), b""), false, wait);
        assert_eq!(busy.retry_after(), wait);
        assert!(busy.service_error().is_some());
        let rejected = GraphError::from_answer(ServiceError::parse(status(400), b""), false, wait);
        assert_eq!(rejected.retry_after(), None);
        assert!(GraphError::ForeignLink.service_error().is_none());
    }

    #[test]
    fn every_error_has_a_kind_and_a_plain_sentence() {
        let service = || {
            ServiceError::parse(status(401), br#"{"error":{"code":"InvalidAuthenticationToken","message":"person@example.com"}}"#)
        };
        let cases: Vec<(GraphError, ErrorKind)> = vec![
            (
                GraphError::Token(TokenUnavailable::bare(TokenProblem::SignInAgain)),
                ErrorKind::SignInAgain,
            ),
            (
                GraphError::Token(TokenUnavailable::bare(TokenProblem::Offline)),
                ErrorKind::Offline,
            ),
            (
                GraphError::Token(TokenUnavailable::bare(TokenProblem::Other)),
                ErrorKind::Other,
            ),
            (
                GraphError::Unauthorized {
                    error: service(),
                    claims: None,
                },
                ErrorKind::SignInAgain,
            ),
            (
                GraphError::MailboxPaused {
                    retry_after: Duration::from_secs(90),
                },
                ErrorKind::Throttled,
            ),
            (
                GraphError::MailboxUnavailable(service()),
                ErrorKind::MailboxUnavailable,
            ),
            (GraphError::DeltaExpired(service()), ErrorKind::DeltaExpired),
            (GraphError::InvalidLink, ErrorKind::DeltaExpired),
            (GraphError::NotFound(service()), ErrorKind::NotFound),
            (GraphError::AccessDenied(service()), ErrorKind::AccessDenied),
            (
                GraphError::QuotaExceeded(service()),
                ErrorKind::QuotaExceeded,
            ),
            (GraphError::Rejected(service()), ErrorKind::Other),
            (
                GraphError::UnexpectedResponse {
                    status: 200,
                    problem: "the answer is not JSON",
                },
                ErrorKind::Other,
            ),
            (GraphError::ForeignLink, ErrorKind::Other),
            (GraphError::EndlessRound, ErrorKind::Other),
            (GraphError::InvalidEndpoint("x"), ErrorKind::Other),
        ];
        for (error, kind) in cases {
            assert_eq!(error.kind(), kind, "{error:?}");
            let shown = format!("{error} {error:?}");
            assert!(!shown.contains("example.com"), "{shown}");
        }
        assert_eq!(
            GraphError::Unauthorized {
                error: service(),
                claims: Some("eyJ9".to_owned())
            }
            .to_string(),
            "Microsoft Graph refused the access token (HTTP 401, InvalidAuthenticationToken)"
        );
        let paused = GraphError::MailboxPaused {
            retry_after: Duration::from_millis(119_400),
        };
        assert_eq!(paused.retry_after(), Some(Duration::from_millis(119_400)));
        assert_eq!(
            paused.to_string(),
            "Microsoft Graph asked this mailbox to wait (119 s left)"
        );
        assert!(paused.service_error().is_none());
        assert_eq!(paused.claims(), None);
    }
}
