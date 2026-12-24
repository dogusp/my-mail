//! What can go wrong in a sign-in or a refresh, sorted by what the person in front of the screen
//! can do about it (`docs/DESIGN.md` §3.3).

use std::fmt::{self, Write as _};
use std::io;

use my_mail_model::{ClientId, is_default_ignorable};

use crate::aadsts::{self, Class};

/// The longest text kept from one field of Microsoft's error answer. The answer reaches us from
/// the browser's address or from the network, so nothing in it is trusted to be short.
const MAX_FIELD_CHARS: usize = 4096;
/// The longest identifier kept (`error`, trace and correlation ids, timestamps).
const MAX_ID_CHARS: usize = 128;
/// The most error codes kept.
const MAX_CODES: usize = 16;

/// Which endpoint answered with the error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Endpoint {
    /// The authorisation endpoint, through the browser's redirect.
    Authorize,
    /// The token endpoint.
    Token,
}

/// Microsoft's own description of a failed request: the OAuth `error`, the human description, the
/// `AADSTS` codes and the ids Microsoft's support (or the organisation's IT team) needs to find the
/// request in their logs. It never holds a token.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerError {
    endpoint: Endpoint,
    http_status: Option<u16>,
    error: String,
    description: Option<String>,
    codes: Vec<u32>,
    trace_id: Option<String>,
    correlation_id: Option<String>,
    timestamp: Option<String>,
    suberror: Option<String>,
}

/// The fields of an error answer, as received.
#[derive(Debug, Default)]
pub(crate) struct RawServerError {
    pub(crate) error: String,
    pub(crate) description: Option<String>,
    pub(crate) codes: Vec<u32>,
    pub(crate) trace_id: Option<String>,
    pub(crate) correlation_id: Option<String>,
    pub(crate) timestamp: Option<String>,
    pub(crate) suberror: Option<String>,
}

/// Keeps printable, honest text only: line breaks become `\n`, other control characters a space,
/// invisible characters (Unicode's default-ignorable code points: the bidirectional controls that
/// reorder what is shown, the zero-width ones) are removed, and the text is cut at `max`
/// characters. Microsoft's description can quote the account and comes through the browser's
/// address, so it is untrusted text.
fn clean(text: &str, max: usize) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter(|c| !is_default_ignorable(*c))
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn clean_id(text: Option<String>) -> Option<String> {
    text.map(|text| clean(&text, MAX_ID_CHARS).replace('\n', " "))
        .filter(|text| !text.is_empty())
}

/// The value of a `Name: value` line in Microsoft's description, such as `Trace ID: …`.
fn line_value(description: &str, name: &str) -> Option<String> {
    description.lines().find_map(|line| {
        line.trim()
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix(':'))
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    })
}

/// Every `AADSTS<digits>` in a description, in order.
pub(crate) fn codes_in(description: &str) -> Vec<u32> {
    let mut codes = Vec::new();
    let mut rest = description;
    while let Some(at) = rest.find("AADSTS") {
        rest = &rest[at + "AADSTS".len()..];
        let digits: String = rest
            .chars()
            .take_while(char::is_ascii_digit)
            .take(10)
            .collect();
        if let Ok(code) = digits.parse::<u32>()
            && !codes.contains(&code)
        {
            codes.push(code);
        }
        if codes.len() == MAX_CODES {
            break;
        }
    }
    codes
}

impl ServerError {
    pub(crate) fn new(endpoint: Endpoint, http_status: Option<u16>, raw: RawServerError) -> Self {
        let description = raw
            .description
            .map(|text| clean(&text, MAX_FIELD_CHARS))
            .filter(|text| !text.is_empty());
        let mut codes = raw.codes;
        codes.truncate(MAX_CODES);
        if codes.is_empty() {
            // The browser's redirect has no `error_codes`; the codes are in the description.
            codes = description.as_deref().map(codes_in).unwrap_or_default();
        }
        let from_description = |name: &str| {
            description
                .as_deref()
                .and_then(|text| line_value(text, name))
        };
        let trace_id = raw.trace_id.or_else(|| from_description("Trace ID"));
        let correlation_id = raw
            .correlation_id
            .or_else(|| from_description("Correlation ID"));
        let timestamp = raw.timestamp.or_else(|| from_description("Timestamp"));
        let error = clean(&raw.error, MAX_ID_CHARS).replace('\n', " ");
        Self {
            endpoint,
            http_status,
            error: if error.is_empty() {
                "unknown_error".to_owned()
            } else {
                error
            },
            description,
            codes,
            trace_id: clean_id(trace_id),
            correlation_id: clean_id(correlation_id),
            timestamp: clean_id(timestamp),
            suberror: clean_id(raw.suberror),
        }
    }

    /// Which endpoint answered.
    #[must_use]
    pub fn endpoint(&self) -> Endpoint {
        self.endpoint
    }

    /// The HTTP status of the token endpoint's answer; `None` for the browser's redirect.
    #[must_use]
    pub fn http_status(&self) -> Option<u16> {
        self.http_status
    }

    /// The OAuth error (`invalid_grant`, `access_denied`…).
    #[must_use]
    pub fn error(&self) -> &str {
        &self.error
    }

    /// Microsoft's description of the error, if it sent one. It can name the account (an address),
    /// so it is shown to the user and copied on request, but never logged.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// The `AADSTS` codes, most specific first.
    #[must_use]
    pub fn codes(&self) -> &[u32] {
        &self.codes
    }

    /// The first `AADSTS` code, the one the error is about.
    #[must_use]
    pub fn code(&self) -> Option<u32> {
        self.codes.first().copied()
    }

    /// The request's trace id in Microsoft's logs.
    #[must_use]
    pub fn trace_id(&self) -> Option<&str> {
        self.trace_id.as_deref()
    }

    /// The request's correlation id in Microsoft's logs.
    #[must_use]
    pub fn correlation_id(&self) -> Option<&str> {
        self.correlation_id.as_deref()
    }

    /// When Microsoft saw the error, as Microsoft wrote it.
    #[must_use]
    pub fn timestamp(&self) -> Option<&str> {
        self.timestamp.as_deref()
    }

    /// Microsoft's finer classification (`suberror`: `bad_token`, `consent_required`…).
    #[must_use]
    pub fn suberror(&self) -> Option<&str> {
        self.suberror.as_deref()
    }

    /// Everything above as plain text, for "Details" and "Copy details".
    #[must_use]
    pub fn details(&self) -> String {
        let mut text = match self.endpoint {
            Endpoint::Authorize => format!("Sign-in page error: {}", self.error),
            Endpoint::Token => format!("Token endpoint error: {}", self.error),
        };
        if let Some(status) = self.http_status {
            let _ = write!(text, " (HTTP {status})");
        }
        if let Some(suberror) = &self.suberror {
            let _ = write!(text, "\nSuberror: {suberror}");
        }
        if !self.codes.is_empty() {
            let codes: Vec<String> = self
                .codes
                .iter()
                .map(|code| format!("AADSTS{code}"))
                .collect();
            let _ = write!(text, "\nCodes: {}", codes.join(", "));
        }
        if let Some(description) = &self.description {
            // The description repeats the ids below on its own lines; they are shown once.
            let lines: Vec<&str> = description
                .lines()
                .filter(|line| {
                    let line = line.trim();
                    !line.starts_with("Trace ID:")
                        && !line.starts_with("Correlation ID:")
                        && !line.starts_with("Timestamp:")
                })
                .collect();
            let body = lines.join("\n");
            let body = body.trim();
            if !body.is_empty() {
                text.push('\n');
                text.push_str(body);
            }
        }
        for (name, value) in [
            ("Trace ID", &self.trace_id),
            ("Correlation ID", &self.correlation_id),
            ("Timestamp", &self.timestamp),
        ] {
            if let Some(value) = value {
                let _ = write!(text, "\n{name}: {value}");
            }
        }
        text
    }
}

impl fmt::Display for ServerError {
    /// The error and its codes, without the description (which may name the account).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.error)?;
        if !self.codes.is_empty() {
            let codes: Vec<String> = self
                .codes
                .iter()
                .map(|code| format!("AADSTS{code}"))
                .collect();
            write!(f, " ({})", codes.join(", "))?;
        }
        Ok(())
    }
}

impl fmt::Debug for ServerError {
    /// Like `Display` plus the ids: the description stays out of debug output and logs.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerError")
            .field("endpoint", &self.endpoint)
            .field("http_status", &self.http_status)
            .field("error", &self.error)
            .field("codes", &self.codes)
            .field("suberror", &self.suberror)
            .field("trace_id", &self.trace_id)
            .field("correlation_id", &self.correlation_id)
            .finish_non_exhaustive()
    }
}

/// Where in the flow an error answer came from; the same code can mean different things.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// The browser came back with an error.
    Authorize,
    /// Redeeming the authorisation code.
    Redeem,
    /// Using the refresh token.
    Refresh,
}

/// The sign-in states of `docs/DESIGN.md` §3.3 an error leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AuthErrorKind {
    /// The user pressed Cancel in my-mail: go back quietly.
    Stopped,
    /// "Sign-in was cancelled." with "Try again".
    Cancelled,
    /// "Your organisation needs to approve my-mail first" with the message for the IT team.
    AdminConsentRequired,
    /// "Your organisation's rules don't allow signing in from here." with the AADSTS code.
    BlockedByPolicy,
    /// "You're offline." with "Try again".
    Offline,
    /// The account's sign-in expired or was revoked: the user signs in again in the browser.
    SignInAgain,
    /// One plain sentence, "Try again", and "Details".
    Other,
}

/// Everything that can go wrong in a sign-in or a refresh.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AuthError {
    /// The sign-in was stopped in my-mail (its Cancel button) before it finished.
    #[error("the sign-in was stopped")]
    Stopped,

    /// The user cancelled on Microsoft's page: `AADSTS65004`, `error_subcode=cancel`, or an
    /// `access_denied` without a code.
    #[error("the sign-in was cancelled in the browser: {0}")]
    Cancelled(Box<ServerError>),

    /// The organisation lets only an administrator approve a new app (`AADSTS65001`, `AADSTS90094`
    /// and their kin, listed with sources in the crate's error-code table).
    #[error("an administrator must approve the app first: {details}")]
    AdminConsentRequired {
        /// The app the administrator has to approve, for the message to the IT team.
        client_id: ClientId,
        /// Microsoft's answer.
        details: Box<ServerError>,
    },

    /// The organisation's rules (Conditional Access, security defaults, device or app policies,
    /// tenant restrictions, the user not being assigned to the app) do not allow this sign-in.
    #[error("the organisation's rules do not allow this sign-in (AADSTS{code})")]
    BlockedByPolicy {
        /// The `AADSTS` code, for the IT team.
        code: u32,
        /// Microsoft's answer.
        details: Box<ServerError>,
    },

    /// The app registration does not fit this sign-in: an unknown client id or tenant, a
    /// single-tenant app used for another tenant, a missing `http://localhost` redirect URI, or a
    /// registration that is not a public ("Mobile and desktop") client.
    #[error("the app registration does not fit this sign-in (AADSTS{code})")]
    RegistrationMisconfigured {
        /// The `AADSTS` code.
        code: u32,
        /// Microsoft's answer.
        details: Box<ServerError>,
    },

    /// The refresh token expired or was revoked, or the organisation wants the user to sign in
    /// again (a new factor, a changed password).
    #[error("the account has to sign in again: {0}")]
    SignInAgain(Box<ServerError>),

    /// Microsoft's sign-in service could not be reached: no network, the name could not be
    /// resolved, or the connection was refused or timed out.
    #[error("Microsoft's sign-in service cannot be reached")]
    Offline(#[source] reqwest::Error),

    /// The connection broke or timed out after it was made.
    #[error("the connection to Microsoft's sign-in service failed")]
    Network(#[source] reqwest::Error),

    /// Microsoft refused the request for another reason; [`ServerError::details`] says which.
    #[error("Microsoft's sign-in service refused the request: {0}")]
    Server(Box<ServerError>),

    /// Microsoft's answer could not be used. The body is not kept: an answer can contain tokens,
    /// and a proxy's page can echo the request.
    #[error(
        "Microsoft's sign-in service gave an answer that cannot be used (HTTP {status}): {problem}"
    )]
    UnexpectedResponse {
        /// The HTTP status.
        status: u16,
        /// What was wrong with it.
        problem: &'static str,
    },

    /// The ID token in Microsoft's answer is not one this sign-in can accept.
    #[error("the ID token cannot be used: {0}")]
    InvalidIdToken(&'static str),

    /// A refresh came back for another account than the one it was made for.
    #[error("the token endpoint answered for a different account")]
    AccountMismatch,

    /// The loopback listener for the browser's answer could not be opened, or stopped.
    #[error("could not listen for the browser's answer")]
    Listener(#[source] io::Error),

    /// The operating system's random number generator failed.
    #[error("the system's random number generator failed: {0}")]
    Randomness(getrandom::Error),

    /// The HTTP client could not be created.
    #[error("could not create the HTTP client")]
    HttpClient(#[source] reqwest::Error),

    /// The identity platform's address is not usable.
    #[error("invalid identity platform address: {0}")]
    InvalidEndpoint(&'static str),
}

impl AuthError {
    /// Sorts Microsoft's error answer by what it means at this stage.
    pub(crate) fn from_server(details: ServerError, stage: Stage, client_id: ClientId) -> Self {
        let classified = details
            .codes()
            .iter()
            .find_map(|code| aadsts::classify(*code).map(|class| (class, *code)));
        let details = Box::new(details);
        match classified {
            Some((Class::Cancelled, _)) => Self::Cancelled(details),
            Some((Class::AdminConsent, _)) if stage == Stage::Refresh => {
                // Consent was withdrawn after the account was added; a new sign-in shows the
                // administrator's page if it is still needed.
                Self::SignInAgain(details)
            }
            Some((Class::AdminConsent, _)) => Self::AdminConsentRequired { client_id, details },
            Some((Class::Policy, code)) => Self::BlockedByPolicy { code, details },
            Some((Class::Misconfigured, code)) => Self::RegistrationMisconfigured { code, details },
            Some((Class::SignInAgain, _)) if stage == Stage::Refresh => Self::SignInAgain(details),
            // During a sign-in, "sign in again" is what the user is already doing.
            Some((Class::SignInAgain, _)) => Self::Server(details),
            // The browser's own word for a cancel (`error_subcode=cancel`, as MSAL reads it), or
            // a bare `access_denied`: the user turned the sign-in down. An `access_denied` with a
            // code this crate does not know is not assumed to be a cancel: it is shown with its
            // details.
            None if stage == Stage::Authorize
                && (details.suberror() == Some("cancel")
                    || (details.error() == "access_denied" && details.codes().is_empty())) =>
            {
                Self::Cancelled(details)
            }
            None => match (stage, details.error()) {
                (
                    Stage::Refresh,
                    "invalid_grant"
                    | "interaction_required"
                    | "login_required"
                    | "consent_required",
                ) => Self::SignInAgain(details),
                _ => Self::Server(details),
            },
        }
    }

    /// Whether Microsoft says that a permission that was asked for is not granted (any more).
    pub(crate) fn lacks_consent(&self) -> bool {
        self.server_error().is_some_and(|said| {
            let is_consent = |code: &u32| aadsts::classify(*code) == Some(Class::AdminConsent);
            said.codes().iter().any(is_consent)
                || said.error() == "consent_required"
                || said.suberror() == Some("consent_required")
        })
    }

    /// Whether a token for one permission alone was refused because the user has to be asked for it in the browser (again): it was taken back, or
    /// the organisation wants something more than a refresh token for it. The account's sign-in is as good as before.
    #[must_use]
    pub fn needs_permission(&self) -> bool {
        self.lacks_consent()
            || self
                .server_error()
                .is_some_and(|said| said.error() == "interaction_required")
    }

    /// Which sign-in state this error leads to.
    #[must_use]
    pub fn kind(&self) -> AuthErrorKind {
        match self {
            Self::Stopped => AuthErrorKind::Stopped,
            Self::Cancelled(_) => AuthErrorKind::Cancelled,
            Self::AdminConsentRequired { .. } => AuthErrorKind::AdminConsentRequired,
            Self::BlockedByPolicy { .. } => AuthErrorKind::BlockedByPolicy,
            Self::Offline(_) => AuthErrorKind::Offline,
            Self::SignInAgain(_) => AuthErrorKind::SignInAgain,
            Self::RegistrationMisconfigured { .. }
            | Self::Network(_)
            | Self::Server(_)
            | Self::UnexpectedResponse { .. }
            | Self::InvalidIdToken(_)
            | Self::AccountMismatch
            | Self::Listener(_)
            | Self::Randomness(_)
            | Self::HttpClient(_)
            | Self::InvalidEndpoint(_) => AuthErrorKind::Other,
        }
    }

    /// Microsoft's answer, when the error is one.
    #[must_use]
    pub fn server_error(&self) -> Option<&ServerError> {
        match self {
            Self::Cancelled(details)
            | Self::AdminConsentRequired { details, .. }
            | Self::BlockedByPolicy { details, .. }
            | Self::RegistrationMisconfigured { details, .. }
            | Self::SignInAgain(details)
            | Self::Server(details) => Some(details),
            _ => None,
        }
    }

    /// The `AADSTS` code the error is about, if Microsoft sent one.
    #[must_use]
    pub fn code(&self) -> Option<u32> {
        match self {
            Self::BlockedByPolicy { code, .. } | Self::RegistrationMisconfigured { code, .. } => {
                Some(*code)
            }
            _ => self.server_error().and_then(ServerError::code),
        }
    }

    /// The technical details for "Details" and "Copy details": the error, its causes and
    /// Microsoft's answer. Never a token.
    #[must_use]
    pub fn technical_details(&self) -> String {
        if let Some(details) = self.server_error() {
            return format!("{self}\n{}", details.details());
        }
        let mut text = self.to_string();
        let mut source = std::error::Error::source(self);
        while let Some(cause) = source {
            let _ = write!(text, "\nCaused by: {cause}");
            source = cause.source();
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;

    const CLIENT: ClientId =
        ClientId::from_hyphenated("00001111-aaaa-2222-bbbb-3333cccc4444").unwrap();

    fn server(error: &str, codes: &[u32]) -> ServerError {
        ServerError::new(
            Endpoint::Token,
            Some(400),
            RawServerError {
                error: error.to_owned(),
                codes: codes.to_vec(),
                ..RawServerError::default()
            },
        )
    }

    #[test]
    fn codes_are_found_in_a_description() {
        assert_eq!(codes_in("AADSTS65004: User declined"), vec![65004]);
        assert_eq!(
            codes_in("AADSTS50076: x\r\nsee AADSTS53003 and AADSTS50076 again"),
            vec![50076, 53003]
        );
        assert_eq!(codes_in("no code here"), Vec::<u32>::new());
        assert_eq!(codes_in("AADSTS: nothing"), Vec::<u32>::new());
        assert_eq!(codes_in("AADSTS99999999999 too long"), Vec::<u32>::new());
        assert_eq!(codes_in("AADSTS"), Vec::<u32>::new());
        let many = (1..=40).fold(String::new(), |mut text, n| {
            let _ = write!(text, "AADSTS{n} ");
            text
        });
        assert_eq!(codes_in(&many).len(), MAX_CODES);
    }

    #[test]
    fn the_browsers_error_gets_its_ids_from_the_description() {
        let error = ServerError::new(
            Endpoint::Authorize,
            None,
            RawServerError {
                error: "access_denied".to_owned(),
                description: Some(
                    "AADSTS65004: User declined to consent to access the app.\r\nTrace ID: \
                     11111111-2222-3333-4444-555555555555\r\nCorrelation ID: \
                     66666666-7777-8888-9999-000000000000\r\nTimestamp: 2026-12-15 10:00:00Z"
                        .to_owned(),
                ),
                ..RawServerError::default()
            },
        );
        assert_eq!(error.codes(), &[65004]);
        assert_eq!(error.code(), Some(65004));
        assert_eq!(
            error.trace_id(),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert_eq!(
            error.correlation_id(),
            Some("66666666-7777-8888-9999-000000000000")
        );
        assert_eq!(error.timestamp(), Some("2026-12-15 10:00:00Z"));
        assert_eq!(error.http_status(), None);
        assert_eq!(error.endpoint(), Endpoint::Authorize);
        assert_eq!(
            error.details(),
            "Sign-in page error: access_denied\nCodes: AADSTS65004\nAADSTS65004: User declined \
             to consent to access the app.\nTrace ID: 11111111-2222-3333-4444-555555555555\n\
             Correlation ID: 66666666-7777-8888-9999-000000000000\nTimestamp: 2026-12-15 10:00:00Z"
        );
        assert_eq!(error.to_string(), "access_denied (AADSTS65004)");
    }

    #[test]
    fn explicit_fields_win_over_the_description() {
        let error = ServerError::new(
            Endpoint::Token,
            Some(400),
            RawServerError {
                error: "invalid_grant".to_owned(),
                description: Some("AADSTS70008: expired\r\nTrace ID: from-text".to_owned()),
                codes: vec![70008],
                trace_id: Some("from-field".to_owned()),
                suberror: Some("bad_token".to_owned()),
                ..RawServerError::default()
            },
        );
        assert_eq!(error.trace_id(), Some("from-field"));
        assert_eq!(error.suberror(), Some("bad_token"));
        let details = error.details();
        assert!(
            details
                .starts_with("Token endpoint error: invalid_grant (HTTP 400)\nSuberror: bad_token")
        );
        assert!(details.contains("Trace ID: from-field"));
        assert!(!details.contains("from-text"));
    }

    #[test]
    fn hostile_fields_are_cleaned_and_cut() {
        let error = ServerError::new(
            Endpoint::Authorize,
            None,
            RawServerError {
                error: "\u{1b}[31mbad\nerror".to_owned(),
                description: Some(format!("x\u{0}y\u{7}{}", "z".repeat(10_000))),
                trace_id: Some("   ".to_owned()),
                correlation_id: Some("a".repeat(1000)),
                codes: (0..100).collect(),
                ..RawServerError::default()
            },
        );
        assert_eq!(error.error(), "[31mbad error");
        let description = error.description().unwrap();
        assert!(description.starts_with("x y "));
        assert_eq!(description.chars().count(), MAX_FIELD_CHARS);
        assert_eq!(error.trace_id(), None);
        assert_eq!(error.correlation_id().unwrap().len(), MAX_ID_CHARS);
        assert_eq!(error.codes().len(), MAX_CODES);
    }

    #[test]
    fn an_empty_error_is_named_unknown() {
        let error = server("", &[]);
        assert_eq!(error.error(), "unknown_error");
        assert_eq!(error.code(), None);
        assert_eq!(error.description(), None);
        assert_eq!(
            error.details(),
            "Token endpoint error: unknown_error (HTTP 400)"
        );
    }

    #[test]
    fn the_debug_output_leaves_the_description_out() {
        let error = ServerError::new(
            Endpoint::Token,
            Some(400),
            RawServerError {
                error: "invalid_grant".to_owned(),
                description: Some("User account 'person@example.com' ...".to_owned()),
                ..RawServerError::default()
            },
        );
        let shown = format!("{error:?}");
        assert!(!shown.contains("example.com"), "{shown}");
        assert!(shown.contains("invalid_grant"));
        let error = AuthError::Server(Box::new(error));
        assert!(!format!("{error:?}").contains("example.com"));
        assert!(!error.to_string().contains("example.com"));
    }

    #[test]
    fn every_listed_code_leads_to_its_state_at_every_stage() {
        use crate::aadsts::{ADMIN_CONSENT, CANCELLED, MISCONFIGURED, POLICY, SIGN_IN_AGAIN};
        let stages = [Stage::Authorize, Stage::Redeem, Stage::Refresh];
        for stage in stages {
            for code in CANCELLED {
                let error =
                    AuthError::from_server(server("access_denied", &[*code]), stage, CLIENT);
                assert_eq!(
                    error.kind(),
                    AuthErrorKind::Cancelled,
                    "{code} at {stage:?}"
                );
            }
            for code in ADMIN_CONSENT {
                let error =
                    AuthError::from_server(server("invalid_grant", &[*code]), stage, CLIENT);
                if stage == Stage::Refresh {
                    assert_eq!(error.kind(), AuthErrorKind::SignInAgain, "{code}");
                } else {
                    assert_eq!(error.kind(), AuthErrorKind::AdminConsentRequired, "{code}");
                    let AuthError::AdminConsentRequired { client_id, .. } = error else {
                        unreachable!()
                    };
                    assert_eq!(client_id, CLIENT);
                }
            }
            for code in POLICY.iter().chain(&[530_003]) {
                let error =
                    AuthError::from_server(server("invalid_grant", &[*code]), stage, CLIENT);
                assert_eq!(error.kind(), AuthErrorKind::BlockedByPolicy, "{code}");
                assert_eq!(error.code(), Some(*code));
            }
            for code in MISCONFIGURED {
                let error =
                    AuthError::from_server(server("invalid_request", &[*code]), stage, CLIENT);
                assert!(
                    matches!(error, AuthError::RegistrationMisconfigured { code: c, .. } if c == *code),
                    "{code}"
                );
                assert_eq!(error.kind(), AuthErrorKind::Other);
                assert_eq!(error.code(), Some(*code));
            }
            for code in SIGN_IN_AGAIN {
                let error =
                    AuthError::from_server(server("invalid_grant", &[*code]), stage, CLIENT);
                let expected = if stage == Stage::Refresh {
                    AuthErrorKind::SignInAgain
                } else {
                    AuthErrorKind::Other
                };
                assert_eq!(error.kind(), expected, "{code} at {stage:?}");
            }
        }
    }

    #[test]
    fn the_first_classified_code_decides() {
        // An unknown code first, then a policy code: the policy code decides and is carried.
        let error = AuthError::from_server(
            server("invalid_grant", &[1, 53003, 65001]),
            Stage::Redeem,
            CLIENT,
        );
        assert!(matches!(
            error,
            AuthError::BlockedByPolicy { code: 53003, .. }
        ));
    }

    #[test]
    fn without_a_known_code_the_oauth_error_decides() {
        let cases = [
            (Stage::Authorize, "access_denied", AuthErrorKind::Other),
            (Stage::Authorize, "invalid_request", AuthErrorKind::Other),
            (Stage::Authorize, "invalid_grant", AuthErrorKind::Other),
            (Stage::Redeem, "access_denied", AuthErrorKind::Other),
            (Stage::Redeem, "invalid_grant", AuthErrorKind::Other),
            (Stage::Refresh, "invalid_grant", AuthErrorKind::SignInAgain),
            (
                Stage::Refresh,
                "interaction_required",
                AuthErrorKind::SignInAgain,
            ),
            (Stage::Refresh, "login_required", AuthErrorKind::SignInAgain),
            (
                Stage::Refresh,
                "consent_required",
                AuthErrorKind::SignInAgain,
            ),
            (Stage::Refresh, "invalid_client", AuthErrorKind::Other),
            (
                Stage::Refresh,
                "temporarily_unavailable",
                AuthErrorKind::Other,
            ),
        ];
        for (stage, oauth_error, kind) in cases {
            let error = AuthError::from_server(server(oauth_error, &[54005]), stage, CLIENT);
            assert_eq!(error.kind(), kind, "{oauth_error} at {stage:?}");
        }
    }

    fn browser(error: &str, subcode: Option<&str>, codes: &[u32]) -> ServerError {
        ServerError::new(
            Endpoint::Authorize,
            None,
            RawServerError {
                error: error.to_owned(),
                codes: codes.to_vec(),
                suberror: subcode.map(str::to_owned),
                ..RawServerError::default()
            },
        )
    }

    #[test]
    fn a_cancel_is_told_by_its_code_its_subcode_or_a_bare_access_denied() {
        let kind = |details, stage| AuthError::from_server(details, stage, CLIENT).kind();
        // The user declined: Microsoft's code for it, with or without the subcode.
        assert_eq!(
            kind(
                browser("access_denied", Some("cancel"), &[65004]),
                Stage::Authorize
            ),
            AuthErrorKind::Cancelled
        );
        assert_eq!(
            kind(browser("access_denied", None, &[65004]), Stage::Authorize),
            AuthErrorKind::Cancelled
        );
        // No code at all: a cancel.
        assert_eq!(
            kind(browser("access_denied", None, &[]), Stage::Authorize),
            AuthErrorKind::Cancelled
        );
        // The browser's subcode says cancel even when the code is one we do not know, and for
        // another OAuth error.
        assert_eq!(
            kind(
                browser("access_denied", Some("cancel"), &[12345]),
                Stage::Authorize
            ),
            AuthErrorKind::Cancelled
        );
        assert_eq!(
            kind(
                browser("server_error", Some("cancel"), &[]),
                Stage::Authorize
            ),
            AuthErrorKind::Cancelled
        );
        // An access_denied with a code we do not know is not a cancel: its details are shown.
        let unknown = AuthError::from_server(
            browser("access_denied", None, &[12345]),
            Stage::Authorize,
            CLIENT,
        );
        assert!(matches!(unknown, AuthError::Server(_)), "{unknown:?}");
        assert_eq!(unknown.code(), Some(12345));
        // Another subcode is no cancel.
        assert_eq!(
            kind(
                browser("access_denied", Some("other"), &[12345]),
                Stage::Authorize
            ),
            AuthErrorKind::Other
        );
        // A known code decides before the subcode: the administrator's page is not a cancel even
        // if the browser calls leaving it one (unverified until the live run; ARCHITECTURE §5).
        for consent in [65001, 90094] {
            assert_eq!(
                kind(
                    browser("access_denied", Some("cancel"), &[consent]),
                    Stage::Authorize
                ),
                AuthErrorKind::AdminConsentRequired,
                "{consent}"
            );
            assert_eq!(
                kind(browser("access_denied", None, &[consent]), Stage::Authorize),
                AuthErrorKind::AdminConsentRequired,
                "{consent}"
            );
        }
        // The subcode means something only in the browser's answer.
        assert_eq!(
            kind(browser("access_denied", Some("cancel"), &[]), Stage::Redeem),
            AuthErrorKind::Other
        );
        assert_eq!(
            kind(
                browser("invalid_grant", Some("cancel"), &[]),
                Stage::Refresh
            ),
            AuthErrorKind::SignInAgain
        );
    }

    #[test]
    fn invisible_characters_are_removed_from_microsofts_text() {
        let error = ServerError::new(
            Endpoint::Authorize,
            None,
            RawServerError {
                error: "access\u{200b}_denied\u{202e}".to_owned(),
                description: Some(
                    "User '\u{202e}moc.elpmaxe@x\u{202c}' \u{2066}declined\u{2069}\u{feff}\u{2060}\u{200c}\u{200d}\u{061c}\u{200e}\u{200f}\u{202a}\u{202b}\u{202d}\u{2067}\u{2068}."
                        .to_owned(),
                ),
                trace_id: Some("\u{200b}t-1\u{202e}".to_owned()),
                ..RawServerError::default()
            },
        );
        assert_eq!(error.error(), "access_denied");
        assert_eq!(error.description(), Some("User 'moc.elpmaxe@x' declined."));
        assert_eq!(error.trace_id(), Some("t-1"));
    }

    #[test]
    fn every_error_says_what_happened_and_has_a_kind() {
        let details = || Box::new(server("invalid_grant", &[70008]));
        let io = || io::Error::other("address in use");
        let cases: Vec<(AuthError, AuthErrorKind, &str)> = vec![
            (
                AuthError::Stopped,
                AuthErrorKind::Stopped,
                "the sign-in was stopped",
            ),
            (
                AuthError::Cancelled(details()),
                AuthErrorKind::Cancelled,
                "the sign-in was cancelled in the browser: invalid_grant (AADSTS70008)",
            ),
            (
                AuthError::AdminConsentRequired {
                    client_id: CLIENT,
                    details: details(),
                },
                AuthErrorKind::AdminConsentRequired,
                "an administrator must approve the app first: invalid_grant (AADSTS70008)",
            ),
            (
                AuthError::BlockedByPolicy {
                    code: 53003,
                    details: details(),
                },
                AuthErrorKind::BlockedByPolicy,
                "the organisation's rules do not allow this sign-in (AADSTS53003)",
            ),
            (
                AuthError::RegistrationMisconfigured {
                    code: 50011,
                    details: details(),
                },
                AuthErrorKind::Other,
                "the app registration does not fit this sign-in (AADSTS50011)",
            ),
            (
                AuthError::SignInAgain(details()),
                AuthErrorKind::SignInAgain,
                "the account has to sign in again: invalid_grant (AADSTS70008)",
            ),
            (
                AuthError::Server(details()),
                AuthErrorKind::Other,
                "Microsoft's sign-in service refused the request: invalid_grant (AADSTS70008)",
            ),
            (
                AuthError::UnexpectedResponse {
                    status: 502,
                    problem: "the answer is not JSON",
                },
                AuthErrorKind::Other,
                "Microsoft's sign-in service gave an answer that cannot be used (HTTP 502): the answer is not JSON",
            ),
            (
                AuthError::InvalidIdToken("no oid claim"),
                AuthErrorKind::Other,
                "the ID token cannot be used: no oid claim",
            ),
            (
                AuthError::AccountMismatch,
                AuthErrorKind::Other,
                "the token endpoint answered for a different account",
            ),
            (
                AuthError::Listener(io()),
                AuthErrorKind::Other,
                "could not listen for the browser's answer",
            ),
            (
                AuthError::InvalidEndpoint("not https"),
                AuthErrorKind::Other,
                "invalid identity platform address: not https",
            ),
        ];
        for (error, kind, text) in cases {
            assert_eq!(error.to_string(), text);
            assert_eq!(error.kind(), kind, "{error:?}");
        }
    }

    #[test]
    fn codes_and_details_come_from_microsofts_answer() {
        let error = AuthError::SignInAgain(Box::new(server("invalid_grant", &[70008, 50000])));
        assert_eq!(error.code(), Some(70008));
        assert!(error.server_error().is_some());
        assert_eq!(
            error.technical_details(),
            "the account has to sign in again: invalid_grant (AADSTS70008, AADSTS50000)\n\
             Token endpoint error: invalid_grant (HTTP 400)\nCodes: AADSTS70008, AADSTS50000"
        );
        let blocked = AuthError::BlockedByPolicy {
            code: 53003,
            details: Box::new(server("invalid_grant", &[1, 53003])),
        };
        assert_eq!(blocked.code(), Some(53003));
        assert_eq!(AuthError::Stopped.code(), None);
        assert!(AuthError::Stopped.server_error().is_none());
    }

    #[test]
    fn technical_details_follow_the_causes() {
        let error = AuthError::Listener(io::Error::other("address in use"));
        assert_eq!(
            error.technical_details(),
            "could not listen for the browser's answer\nCaused by: address in use"
        );
        assert!(error.source().is_some());
        assert_eq!(
            AuthError::Stopped.technical_details(),
            "the sign-in was stopped"
        );
    }

    #[test]
    fn errors_cross_threads() {
        fn assert_traits<T: Send + Sync + 'static + std::error::Error>() {}
        assert_traits::<AuthError>();
    }
}
