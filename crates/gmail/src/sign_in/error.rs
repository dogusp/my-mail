//! What can go wrong while signing in to Google, sorted by what the user can do about it.

use std::fmt;
use std::io;
use std::time::Duration;

use my_mail_auth::AccessToken;
use reqwest::StatusCode;
use serde_json::Value;

use super::scope::Scope;
use crate::text;
use crate::tokens::{TokenProblem, TokenUnavailable};

/// The longest error word kept.
const MAX_CODE_BYTES: usize = 64;

/// An OAuth error of Google's: its words, never its description, which can name the account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthError {
    /// The HTTP status; none when the browser brought it.
    pub status: Option<u16>,
    /// `error`: `invalid_grant`, `access_denied` …
    pub error: String,
    /// `error_subtype`, which says more: `invalid_rapt` for a sign-in the organisation wants
    /// renewed.
    pub subtype: Option<String>,
}

impl OAuthError {
    pub(crate) fn new(status: Option<StatusCode>, error: &str, subtype: Option<&str>) -> Self {
        Self {
            status: status.map(|status| status.as_u16()),
            error: text::identifier(error, MAX_CODE_BYTES).unwrap_or_else(|| "unknown".to_owned()),
            subtype: subtype.and_then(|subtype| text::identifier(subtype, MAX_CODE_BYTES)),
        }
    }

    /// `{"error": "…", "error_subtype": "…"}`; `None` when the body is something else.
    pub(crate) fn parse(status: StatusCode, body: &[u8]) -> Option<Self> {
        let value: Value = serde_json::from_slice(body).ok()?;
        Some(Self::new(
            Some(status),
            value["error"].as_str()?,
            value["error_subtype"].as_str(),
        ))
    }
}

impl fmt::Display for OAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.error)?;
        if let Some(subtype) = &self.subtype {
            write!(f, " / {subtype}")?;
        }
        if let Some(status) = self.status {
            write!(f, ", HTTP {status}")?;
        }
        Ok(())
    }
}

/// What to do about a failed sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SignInErrorKind {
    /// The user said no at Google.
    Declined,
    /// The user stopped it in my-mail.
    Stopped,
    /// The account has to sign in again in the browser.
    SignInAgain,
    /// No connection.
    Offline,
    /// The organisation's administrator does not allow it.
    BlockedByAdmin,
    /// Google does not accept the client id (deleted, for another organisation, wrong secret): the
    /// user has to look at it in Google's console.
    ClientRefused,
    /// The user did not tick a permission my-mail cannot do without.
    PermissionMissing,
    /// Google is busy or failing: try again later.
    Busy,
    /// Anything else.
    Other,
}

/// Everything that can go wrong while signing in. `Display` never holds a token, a code, an address
/// or the client's id and secret.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SignInError {
    /// The operating system gave no random numbers.
    #[error("no random numbers for the sign-in")]
    Randomness(#[source] getrandom::Error),
    /// No port could be opened for the browser's answer.
    #[error("the browser's answer could not be waited for")]
    Listener(#[source] io::Error),
    /// Stopped by [`SignInStopper::stop`](super::SignInStopper::stop).
    #[error("the sign-in was stopped")]
    Stopped,
    /// The user said no.
    #[error("the sign-in was declined ({0})")]
    Declined(OAuthError),
    /// The stored sign-in is no longer good.
    #[error("the account has to sign in again ({0})")]
    SignInAgain(OAuthError),
    /// The administrator does not allow it.
    #[error("the organisation does not allow this app ({0})")]
    BlockedByAdmin(OAuthError),
    /// Google does not accept the client id.
    #[error("Google does not accept the client ID ({0})")]
    ClientRefused(OAuthError),
    /// A permission my-mail cannot do without was not ticked.
    #[error("the sign-in lacks a permission ({})", missing.iter().map(Scope::as_str).collect::<Vec<_>>().join(", "))]
    PermissionMissing {
        /// What was not granted.
        missing: Vec<Scope>,
    },
    /// The new tokens belong to another account.
    #[error("Google answered for another account")]
    AccountMismatch,
    /// No connection could be made.
    #[error("Google could not be reached")]
    Offline(#[source] reqwest::Error),
    /// The connection failed after it was made.
    #[error("the connection to Google failed")]
    Network(#[source] reqwest::Error),
    /// No secure connection could be made.
    #[error("a secure connection to Google could not be made")]
    Tls(#[source] reqwest::Error),
    /// No answer in time.
    #[error("Google did not answer in time")]
    Timeout,
    /// Google is busy or failing, and the retries ran out.
    #[error("Google's sign-in is unavailable (HTTP {status})")]
    Busy {
        /// The HTTP status.
        status: u16,
        /// How long Google asked to wait.
        retry_after: Option<Duration>,
    },
    /// Any other refusal.
    #[error("Google refused the sign-in ({0})")]
    Refused(OAuthError),
    /// The answer was not what the documentation describes.
    #[error("unexpected answer from Google's sign-in (HTTP {status}): {problem}")]
    UnexpectedResponse {
        /// The HTTP status.
        status: u16,
        /// What was wrong.
        problem: &'static str,
    },
    /// The ID token does not name an account of this sign-in.
    #[error("Google's answer does not name the account: {0}")]
    InvalidIdToken(&'static str),
    /// The configured address is not usable.
    #[error("invalid address of Google's sign-in: {0}")]
    InvalidEndpoint(&'static str),
    /// The HTTP client could not be set up.
    #[error("the HTTP client could not be set up")]
    HttpClient(#[source] reqwest::Error),
}

impl SignInError {
    /// What to do about it.
    #[must_use]
    pub fn kind(&self) -> SignInErrorKind {
        match self {
            Self::Declined(_) => SignInErrorKind::Declined,
            Self::Stopped => SignInErrorKind::Stopped,
            Self::SignInAgain(_) | Self::AccountMismatch => SignInErrorKind::SignInAgain,
            Self::BlockedByAdmin(_) => SignInErrorKind::BlockedByAdmin,
            Self::ClientRefused(_) => SignInErrorKind::ClientRefused,
            Self::PermissionMissing { .. } => SignInErrorKind::PermissionMissing,
            Self::Offline(_) | Self::Network(_) => SignInErrorKind::Offline,
            Self::Timeout | Self::Busy { .. } => SignInErrorKind::Busy,
            Self::Randomness(_)
            | Self::Listener(_)
            | Self::Tls(_)
            | Self::Refused(_)
            | Self::UnexpectedResponse { .. }
            | Self::InvalidIdToken(_)
            | Self::InvalidEndpoint(_)
            | Self::HttpClient(_) => SignInErrorKind::Other,
        }
    }

    /// Sorts an OAuth error by its word. In the browser `access_denied` is the user's no; the words
    /// are those of
    /// <https://developers.google.com/identity/protocols/oauth2/native-app#authorization-errors>
    /// and of its token endpoint.
    pub(crate) fn from_oauth(error: OAuthError) -> Self {
        match error.error.as_str() {
            "access_denied" => Self::Declined(error),
            "invalid_grant" => Self::SignInAgain(error),
            "admin_policy_enforced" => Self::BlockedByAdmin(error),
            "invalid_client"
            | "unauthorized_client"
            | "deleted_client"
            | "org_internal"
            | "redirect_uri_mismatch" => Self::ClientRefused(error),
            _ => Self::Refused(error),
        }
    }
}

impl From<SignInError> for TokenUnavailable {
    fn from(error: SignInError) -> Self {
        let problem = match error.kind() {
            SignInErrorKind::SignInAgain | SignInErrorKind::PermissionMissing => {
                TokenProblem::SignInAgain
            }
            SignInErrorKind::Offline => TokenProblem::Offline,
            SignInErrorKind::BlockedByAdmin => TokenProblem::BlockedByAdmin,
            _ => TokenProblem::Other,
        };
        Self::new(problem, error)
    }
}

/// Whether two access tokens are the same one.
pub(crate) fn same_token(one: &AccessToken, two: &AccessToken) -> bool {
    one.expose_secret() == two.expose_secret()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_decide_what_to_do() {
        for (word, kind) in [
            ("access_denied", SignInErrorKind::Declined),
            ("invalid_grant", SignInErrorKind::SignInAgain),
            ("admin_policy_enforced", SignInErrorKind::BlockedByAdmin),
            ("invalid_client", SignInErrorKind::ClientRefused),
            ("deleted_client", SignInErrorKind::ClientRefused),
            ("org_internal", SignInErrorKind::ClientRefused),
            ("invalid_request", SignInErrorKind::Other),
            ("bad word\n", SignInErrorKind::Other),
        ] {
            let error = SignInError::from_oauth(OAuthError::new(None, word, None));
            assert_eq!(error.kind(), kind, "{word}");
        }
    }

    #[test]
    fn a_description_is_never_kept() {
        let body = br#"{"error":"invalid_grant","error_subtype":"invalid_rapt","error_description":"ada@example.com"}"#;
        let error = OAuthError::parse(StatusCode::BAD_REQUEST, body).unwrap();
        assert_eq!(error.to_string(), "invalid_grant / invalid_rapt, HTTP 400");
        assert!(!format!("{error:?}").contains("ada"));
        for other in [&b"<html>"[..], b"{}", br#"{"error":{"code":5}}"#] {
            assert_eq!(OAuthError::parse(StatusCode::BAD_REQUEST, other), None);
        }
    }

    #[test]
    fn a_token_source_says_what_the_client_needs() {
        let of = |word: &str| {
            TokenUnavailable::from(SignInError::from_oauth(OAuthError::new(None, word, None)))
                .problem()
        };
        assert_eq!(of("invalid_grant"), TokenProblem::SignInAgain);
        assert_eq!(of("admin_policy_enforced"), TokenProblem::BlockedByAdmin);
        assert_eq!(of("invalid_client"), TokenProblem::Other);
    }
}
