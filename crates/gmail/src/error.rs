//! What can go wrong talking to the Gmail API, sorted by what the caller does about it.
//!
//! Google answers a failure with an HTTP status and `{"error": {"code", "message", "status",
//! "errors": [{"domain", "reason", "message"}], "details": [{"@type", "reason", …}]}}`
//! (<https://developers.google.com/workspace/gmail/api/guides/handle-errors>). The reasons decide,
//! then the status. The message is not kept: it can quote an address or a query. Two things only
//! the message says are read from it and kept as such: which limit was reached, and until when to
//! wait.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use my_mail_model::Timestamp;
use reqwest::StatusCode;
use serde_json::Value;

use crate::text;
use crate::tokens::{TokenProblem, TokenUnavailable};

/// The most reasons kept from one answer.
const MAX_REASONS: usize = 8;
/// The longest reason kept. Google's are short identifiers (`userRateLimitExceeded`).
const MAX_REASON_BYTES: usize = 64;

/// Which limit a `429` is about, by the words Google documents for its message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Limit {
    /// "User-rate limit exceeded (Mail sending)": the account sent as much as it may for now.
    Sending,
    /// "Too many concurrent requests for user".
    Concurrency,
    /// A rate, or the amount of data in a day.
    Rate,
}

/// What Google said about a failed request: never its message, only what can be coded against.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError {
    status: u16,
    reasons: Vec<String>,
    limit: Limit,
    try_again_at: Option<Timestamp>,
}

impl ServiceError {
    /// Reads an error answer. A body that is not Google's error JSON leaves the reasons empty.
    pub(crate) fn parse(status: StatusCode, body: &[u8]) -> Self {
        let value: Value = serde_json::from_slice(body).unwrap_or_default();
        let error = &value["error"];
        let mut reasons: Vec<String> = Vec::new();
        let mut keep = |reason: &Value| {
            if let Some(reason) = reason
                .as_str()
                .and_then(|reason| text::identifier(reason, MAX_REASON_BYTES))
                && reasons.len() < MAX_REASONS
                && !reasons.contains(&reason)
            {
                reasons.push(reason);
            }
        };
        for list in ["errors", "details"] {
            for item in error[list].as_array().into_iter().flatten() {
                keep(&item["reason"]);
            }
        }
        keep(&error["status"]);
        let message = error["message"].as_str().unwrap_or_default();
        let limit = if message.contains("Mail sending") {
            Limit::Sending
        } else if message.contains("concurrent requests") {
            Limit::Concurrency
        } else {
            Limit::Rate
        };
        Self {
            status: status.as_u16(),
            reasons,
            limit,
            try_again_at: try_again_at(message),
        }
    }

    /// The HTTP status.
    #[must_use]
    pub fn status(&self) -> u16 {
        self.status
    }

    /// The reasons, those of the Gmail API first (`rateLimitExceeded`), then Google's common ones
    /// (`SERVICE_DISABLED`), the most general last (`PERMISSION_DENIED`).
    #[must_use]
    pub fn reasons(&self) -> &[String] {
        &self.reasons
    }

    /// Whether `reason` is among them.
    #[must_use]
    pub fn has_reason(&self, reason: &str) -> bool {
        self.reasons.iter().any(|known| known == reason)
    }

    /// Which limit was reached. It means something only for an answer that is about one.
    #[must_use]
    pub fn limit(&self) -> Limit {
        self.limit
    }

    fn any(&self, reasons: &[&str]) -> bool {
        reasons.iter().any(|reason| self.has_reason(reason))
    }

    /// How long to wait by the moment in the message.
    pub(crate) fn wait_in_message(&self, now: Timestamp) -> Option<Duration> {
        let wait = self
            .try_again_at?
            .unix_millis()
            .saturating_sub(now.unix_millis());
        Some(Duration::from_millis(u64::try_from(wait).unwrap_or(0)))
    }

    /// Whether Google turned the request away because there were too many: nothing was done.
    pub(crate) fn is_throttling(&self) -> bool {
        self.status == 429 || (self.status == 403 && self.any(RATE_REASONS))
    }

    /// Whether the project's own daily limit was reached: waiting a few seconds does not help.
    pub(crate) fn is_daily_limit(&self) -> bool {
        matches!(self.status, 403 | 429) && self.any(DAILY_REASONS)
    }
}

/// The moment in "… Retry after 2015-05-23T14:30:00.000Z". Google says that an answer about a daily
/// limit comes "with a retry time" but not where; this is where developers report it. `Retry-After`
/// counts first.
fn try_again_at(message: &str) -> Option<Timestamp> {
    let (_, after) = message.split_once("Retry after ")?;
    text::utc_moment(after)
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HTTP {}", self.status)?;
        if !self.reasons.is_empty() {
            write!(f, ", {}", self.reasons.join(" / "))?;
        }
        Ok(())
    }
}

/// Too many requests in a minute (`403`; the quota page calls the answer "403: User rate limit
/// exceeded").
const RATE_REASONS: &[&str] = &[
    "rateLimitExceeded",
    "userRateLimitExceeded",
    "RATE_LIMIT_EXCEEDED",
];
/// "Your project reaches its API limit."
const DAILY_REASONS: &[&str] = &["dailyLimitExceeded", "quotaExceeded"];
/// "The domain administrators have disabled Gmail apps." The second is Google's common word for it.
const DOMAIN_REASONS: &[&str] = &[
    "domainPolicy",
    "ORG_RESTRICTION_VIOLATION",
    "USER_BLOCKED_BY_ADMIN",
];
/// The Gmail API is not switched on in the project of the client id, which its owner does by hand
/// (`SERVICE_DISABLED`: "The request is calling a disabled service for a consumer",
/// `google/api/error_reason.proto`; `accessNotConfigured` is the older word of the same).
const DISABLED_REASONS: &[&str] = &["SERVICE_DISABLED", "accessNotConfigured"];
/// "The provided access token doesn't have at least one of the acceptable scopes"
/// (`error_reason.proto`).
const SCOPE_REASONS: &[&str] = &["ACCESS_TOKEN_SCOPE_INSUFFICIENT", "insufficientPermissions"];

/// What to do about an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The account must sign in again in the browser.
    SignInAgain,
    /// No connection: work from the cache and try again when online.
    Offline,
    /// Too many requests, or the project's or account's share is used up: try again after
    /// [`GmailError::retry_after`], or later.
    Throttled,
    /// Google's service is failing for now: try again later.
    ServiceUnavailable,
    /// The history no longer reaches back to the cursor: read the mailbox again
    /// ([`GmailClient::inventory`](crate::GmailClient::inventory)), keeping what is stored.
    HistoryExpired,
    /// The message, draft, label or filter is gone.
    NotFound,
    /// The sign-in did not include the permission for this: ask for it in a new sign-in.
    PermissionMissing,
    /// The organisation does not let my-mail use Gmail; its administrator can.
    BlockedByAdmin,
    /// The Gmail API is not switched on in the user's Google Cloud project.
    ApiDisabled,
    /// The account may not do this.
    AccessDenied,
    /// Nobody knows whether it was done, and doing it again could do it twice: find out first.
    OutcomeUnknown,
    /// The message is larger than Gmail takes.
    TooLarge,
    /// A label of that name is already there.
    AlreadyExists,
    /// The account sent as much as it may for now; the message was not sent.
    SendingLimit,
    /// The draft is not what it was when it was last seen: look at it again.
    Changed,
    /// Anything else; [`GmailError`]'s details say what.
    Other,
}

/// Everything that can go wrong talking to the Gmail API.
///
/// `Display` is a plain sentence with the status and Google's reasons; it never holds a token, an
/// address, a subject or Google's message, so it can be logged and shown under "Details".
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GmailError {
    /// No access token could be had.
    #[error(transparent)]
    Token(#[from] TokenUnavailable),

    /// Gmail refused the access token twice: once, and again with a fresh one.
    #[error("Gmail refused the access token ({0})")]
    Unauthorized(ServiceError),

    /// No connection could be made; nothing was sent.
    #[error("Gmail could not be reached")]
    Offline(#[source] reqwest::Error),

    /// The connection broke after it was made.
    #[error("the connection to Gmail failed")]
    Network(#[source] reqwest::Error),

    /// Connected, but no answer in time.
    #[error("Gmail did not answer in time")]
    Timeout,

    /// No secure connection could be made (a network that intercepts HTTPS, a wrong clock). Never
    /// "offline": trying the same network again does not help.
    #[error("a secure connection to Gmail could not be made")]
    Tls(#[source] reqwest::Error),

    /// The answer arrived but could not be decoded (a broken compressed stream).
    #[error("the answer from Gmail could not be decoded")]
    Decode(#[source] reqwest::Error),

    /// Too many requests, and the retries ran out or the wait asked for is longer than the client
    /// sits through. Nothing was done.
    #[error("Gmail is slowing this account down ({error})")]
    Throttled {
        /// The answer.
        error: ServiceError,
        /// How long Google asked to wait, if it said.
        retry_after: Option<Duration>,
    },

    /// Not sent: an earlier answer asked the whole mailbox to wait, longer than the client sits
    /// through.
    #[error("Gmail asked this account to wait ({} s left)", retry_after.as_secs())]
    Paused {
        /// How much of the wait is left.
        retry_after: Duration,
    },

    /// The account sent as much as it may for now. This message was not sent.
    #[error("the account may not send more for now ({error})")]
    SendingLimit {
        /// The answer.
        error: ServiceError,
        /// How long Google asked to wait, if it said.
        retry_after: Option<Duration>,
    },

    /// The service failed, and the retries ran out.
    #[error("Gmail is unavailable ({error})")]
    ServiceUnavailable {
        /// The answer.
        error: ServiceError,
        /// How long Google asked to wait, if it said.
        retry_after: Option<Duration>,
    },

    /// The history no longer reaches back to the cursor (`404` from `history.list`).
    #[error("the history of the mailbox does not go back that far ({0})")]
    HistoryExpired(ServiceError),

    /// It does not exist.
    #[error("not found in the mailbox ({0})")]
    NotFound(ServiceError),

    /// The access token lacks the permission for this.
    #[error("the sign-in did not include the permission for this ({0})")]
    PermissionMissing(ServiceError),

    /// The organisation's administrator does not allow it.
    #[error("the organisation does not allow this app to use Gmail ({0})")]
    BlockedByAdmin(ServiceError),

    /// The Gmail API is switched off in the project the client id belongs to.
    #[error("the Gmail API is not switched on in the Google Cloud project ({0})")]
    ApiDisabled(ServiceError),

    /// The account may not do this.
    #[error("access denied ({0})")]
    AccessDenied(ServiceError),

    /// A request that must not be repeated got no answer that says whether it was done.
    #[error("it is not known whether Gmail did what it was asked ({0})")]
    OutcomeUnknown(#[source] Arc<GmailError>),

    /// Gmail refused the size.
    #[error("too large for Gmail ({0})")]
    TooLarge(ServiceError),

    /// The message is larger than Gmail takes; nothing was sent.
    #[error("a message of {size} bytes is over the limit of {limit} bytes")]
    MessageTooLarge {
        /// The message's size in bytes.
        size: u64,
        /// The largest size in bytes.
        limit: u64,
    },

    /// A label of that name is there already (`409`).
    #[error("a label of that name already exists ({0})")]
    AlreadyExists(ServiceError),

    /// The draft was changed or sent elsewhere since it was last seen; nothing was done.
    #[error("the draft was changed meanwhile")]
    DraftChanged,

    /// Not sent: what it rests on was found out too long ago by the time it could leave.
    #[error("the request came too late after its check")]
    CheckAgain,

    /// Something asked for that Gmail would refuse; nothing was sent.
    #[error("not a usable request: {0}")]
    InvalidInput(&'static str),

    /// The file could not be written.
    #[error("the content could not be written")]
    Write(#[source] std::io::Error),

    /// The file to upload could not be read, or is shorter than was said; Gmail has nothing of it.
    #[error("the content could not be read")]
    Source(#[source] std::io::Error),

    /// Any other refusal.
    #[error("Gmail refused the request ({0})")]
    Rejected(ServiceError),

    /// The answer was not what the documentation describes.
    #[error("unexpected answer from Gmail (HTTP {status}): {problem}")]
    UnexpectedResponse {
        /// The HTTP status.
        status: u16,
        /// What was wrong, in a few words.
        problem: &'static str,
    },

    /// A list does not end: Gmail gave a page it had given before, or more than a mailbox can have.
    #[error("the list from Gmail does not end")]
    EndlessList,

    /// Gmail named an address outside Google for an upload; nothing was sent there.
    #[error("an address outside Gmail was not used")]
    ForeignLink,

    /// The configured address of the Gmail API is not usable.
    #[error("invalid Gmail address: {0}")]
    InvalidEndpoint(&'static str),

    /// The HTTP client could not be set up.
    #[error("the HTTP client could not be set up")]
    HttpClient(#[source] reqwest::Error),
}

impl GmailError {
    /// What to do about it.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Self::Token(token) => match token.problem() {
                TokenProblem::SignInAgain => ErrorKind::SignInAgain,
                TokenProblem::Offline => ErrorKind::Offline,
                TokenProblem::BlockedByAdmin => ErrorKind::BlockedByAdmin,
                TokenProblem::KeyringLocked | TokenProblem::Other => ErrorKind::Other,
            },
            Self::Unauthorized(_) => ErrorKind::SignInAgain,
            Self::Offline(_) | Self::Network(_) => ErrorKind::Offline,
            Self::Throttled { .. } | Self::Paused { .. } => ErrorKind::Throttled,
            Self::ServiceUnavailable { .. } | Self::Timeout => ErrorKind::ServiceUnavailable,
            Self::HistoryExpired(_) => ErrorKind::HistoryExpired,
            Self::NotFound(_) => ErrorKind::NotFound,
            Self::PermissionMissing(_) => ErrorKind::PermissionMissing,
            Self::BlockedByAdmin(_) => ErrorKind::BlockedByAdmin,
            Self::ApiDisabled(_) => ErrorKind::ApiDisabled,
            Self::AccessDenied(_) => ErrorKind::AccessDenied,
            Self::OutcomeUnknown(_) => ErrorKind::OutcomeUnknown,
            Self::TooLarge(_) | Self::MessageTooLarge { .. } => ErrorKind::TooLarge,
            Self::AlreadyExists(_) => ErrorKind::AlreadyExists,
            Self::SendingLimit { .. } => ErrorKind::SendingLimit,
            Self::DraftChanged | Self::CheckAgain => ErrorKind::Changed,
            Self::Rejected(_)
            | Self::InvalidInput(_)
            | Self::Write(_)
            | Self::Source(_)
            | Self::Tls(_)
            | Self::Decode(_)
            | Self::UnexpectedResponse { .. }
            | Self::EndlessList
            | Self::ForeignLink
            | Self::InvalidEndpoint(_)
            | Self::HttpClient(_) => ErrorKind::Other,
        }
    }

    /// How long Google asked to wait before the next request, when it said.
    #[must_use]
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::Throttled { retry_after, .. }
            | Self::SendingLimit { retry_after, .. }
            | Self::ServiceUnavailable { retry_after, .. } => *retry_after,
            Self::Paused { retry_after } => Some(*retry_after),
            Self::OutcomeUnknown(cause) => cause.retry_after(),
            _ => None,
        }
    }

    /// Google's answer, when there was one.
    #[must_use]
    pub fn service_error(&self) -> Option<&ServiceError> {
        match self {
            Self::Throttled { error, .. }
            | Self::SendingLimit { error, .. }
            | Self::ServiceUnavailable { error, .. }
            | Self::Unauthorized(error)
            | Self::HistoryExpired(error)
            | Self::NotFound(error)
            | Self::PermissionMissing(error)
            | Self::BlockedByAdmin(error)
            | Self::ApiDisabled(error)
            | Self::AccessDenied(error)
            | Self::TooLarge(error)
            | Self::AlreadyExists(error)
            | Self::Rejected(error) => Some(error),
            Self::OutcomeUnknown(cause) => cause.service_error(),
            _ => None,
        }
    }

    /// A request whose outcome `cause` leaves open.
    pub(crate) fn unknown(cause: Self) -> Self {
        Self::OutcomeUnknown(Arc::new(cause))
    }

    pub(crate) fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound(_))
    }

    /// Sorts a failed answer that is not to be repeated (any more): by its reasons, then by its
    /// status.
    pub(crate) fn from_answer(error: ServiceError, retry_after: Option<Duration>) -> Self {
        if error.is_throttling() || error.is_daily_limit() {
            return if error.status == 429 && error.limit == Limit::Sending {
                Self::SendingLimit { error, retry_after }
            } else {
                Self::Throttled { error, retry_after }
            };
        }
        match error.status {
            401 => Self::Unauthorized(error),
            403 if error.any(DOMAIN_REASONS) => Self::BlockedByAdmin(error),
            403 if error.any(DISABLED_REASONS) => Self::ApiDisabled(error),
            403 if error.any(SCOPE_REASONS) => Self::PermissionMissing(error),
            403 => Self::AccessDenied(error),
            404 | 410 => Self::NotFound(error),
            409 => Self::AlreadyExists(error),
            413 => Self::TooLarge(error),
            408 | 500..=599 => Self::ServiceUnavailable { error, retry_after },
            _ => Self::Rejected(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(status: u16, body: &str) -> GmailError {
        let status = StatusCode::from_u16(status).unwrap();
        GmailError::from_answer(ServiceError::parse(status, body.as_bytes()), None)
    }

    fn with_reason(status: u16, reason: &str) -> GmailError {
        answer(
            status,
            &format!(
                r#"{{"error":{{"code":{status},"message":"secret@example.com","errors":[{{"domain":"global","reason":"{reason}","message":"secret@example.com"}}]}}}}"#
            ),
        )
    }

    #[test]
    fn googles_error_is_read_without_its_message() {
        let error = with_reason(403, "domainPolicy");
        assert_eq!(error.kind(), ErrorKind::BlockedByAdmin);
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains("example.com"), "{shown}");
        assert_eq!(
            error.service_error().unwrap().to_string(),
            "HTTP 403, domainPolicy"
        );
    }

    #[test]
    fn reasons_decide_before_statuses() {
        for (status, reason, kind) in [
            (401, "authError", ErrorKind::SignInAgain),
            (403, "rateLimitExceeded", ErrorKind::Throttled),
            (403, "userRateLimitExceeded", ErrorKind::Throttled),
            (403, "dailyLimitExceeded", ErrorKind::Throttled),
            (403, "accessNotConfigured", ErrorKind::ApiDisabled),
            (403, "insufficientPermissions", ErrorKind::PermissionMissing),
            (403, "forbidden", ErrorKind::AccessDenied),
            (404, "notFound", ErrorKind::NotFound),
            (410, "gone", ErrorKind::NotFound),
            (409, "aborted", ErrorKind::AlreadyExists),
            (413, "uploadTooLarge", ErrorKind::TooLarge),
            (429, "rateLimitExceeded", ErrorKind::Throttled),
            (400, "badRequest", ErrorKind::Other),
            // A reason that belongs to another status decides nothing.
            (400, "rateLimitExceeded", ErrorKind::Other),
            (408, "", ErrorKind::ServiceUnavailable),
            (500, "backendError", ErrorKind::ServiceUnavailable),
            (503, "", ErrorKind::ServiceUnavailable),
        ] {
            assert_eq!(
                with_reason(status, reason).kind(),
                kind,
                "{status} {reason}"
            );
        }
    }

    #[test]
    fn googles_common_error_details_are_read_too() {
        let body = r#"{"error":{"code":403,"message":"x","status":"PERMISSION_DENIED","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"SERVICE_DISABLED","domain":"googleapis.com","metadata":{"consumer":"projects/123"}}]}}"#;
        let error = answer(403, body);
        assert_eq!(error.kind(), ErrorKind::ApiDisabled);
        assert_eq!(
            error.service_error().unwrap().reasons(),
            ["SERVICE_DISABLED", "PERMISSION_DENIED"]
        );
        assert!(!format!("{error:?}").contains("projects/123"));
        let scope = body.replace("SERVICE_DISABLED", "ACCESS_TOKEN_SCOPE_INSUFFICIENT");
        assert_eq!(answer(403, &scope).kind(), ErrorKind::PermissionMissing);
    }

    #[test]
    fn the_limits_of_a_429_are_told_apart() {
        let body = |message: &str| format!(r#"{{"error":{{"code":429,"message":"{message}"}}}}"#);
        let parse = |message: &str| {
            ServiceError::parse(StatusCode::TOO_MANY_REQUESTS, body(message).as_bytes())
        };
        let sending = parse(
            "Too many requests: User-rate limit exceeded (Mail sending). Retry after 2001-09-09T01:46:50.000Z",
        );
        assert_eq!(sending.limit(), Limit::Sending);
        let now = Timestamp::from_unix_millis(1_000_000_000_000);
        assert_eq!(sending.wait_in_message(now), Some(Duration::from_secs(10)));
        let later = Timestamp::from_unix_millis(2_000_000_000_000);
        assert_eq!(sending.wait_in_message(later), Some(Duration::ZERO));
        assert_eq!(
            GmailError::from_answer(sending, None).kind(),
            ErrorKind::SendingLimit
        );
        let concurrent = parse("Too many requests: Too many concurrent requests for user");
        assert_eq!(concurrent.limit(), Limit::Concurrency);
        assert_eq!(concurrent.wait_in_message(now), None);
        assert_eq!(parse("Retry after soon").wait_in_message(now), None);
        assert_eq!(parse("x").limit(), Limit::Rate);
    }

    #[test]
    fn answers_that_are_not_googles_have_no_reasons() {
        for body in [
            "",
            "<html>",
            "[]",
            r#"{"error":"x"}"#,
            r#"{"error":{"errors":{}}}"#,
        ] {
            let error = ServiceError::parse(StatusCode::BAD_GATEWAY, body.as_bytes());
            assert!(error.reasons().is_empty(), "{body}");
            assert_eq!(error.to_string(), "HTTP 502");
        }
        let many: Vec<String> = (0..20).map(|n| format!(r#"{{"reason":"r{n}"}}"#)).collect();
        let body = format!(
            r#"{{"error":{{"errors":[{{"reason":"has space"}},{{"reason":7}},{}]}}}}"#,
            many.join(",")
        );
        let error = ServiceError::parse(StatusCode::BAD_REQUEST, body.as_bytes());
        assert_eq!(error.reasons().len(), MAX_REASONS);
        assert_eq!(error.reasons()[0], "r0");
    }

    #[test]
    fn an_unknown_outcome_keeps_its_cause() {
        let cause = GmailError::from_answer(
            ServiceError::parse(StatusCode::BAD_GATEWAY, b""),
            Some(Duration::from_secs(3)),
        );
        let error = GmailError::unknown(cause);
        assert_eq!(error.kind(), ErrorKind::OutcomeUnknown);
        assert_eq!(error.retry_after(), Some(Duration::from_secs(3)));
        assert_eq!(error.service_error().unwrap().status(), 502);
    }

    #[test]
    fn a_token_problem_has_its_own_kind() {
        for (problem, kind) in [
            (TokenProblem::SignInAgain, ErrorKind::SignInAgain),
            (TokenProblem::Offline, ErrorKind::Offline),
            (TokenProblem::BlockedByAdmin, ErrorKind::BlockedByAdmin),
            (TokenProblem::KeyringLocked, ErrorKind::Other),
            (TokenProblem::Other, ErrorKind::Other),
        ] {
            assert_eq!(
                GmailError::from(TokenUnavailable::bare(problem)).kind(),
                kind
            );
        }
    }
}
