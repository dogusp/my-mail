//! Reading the browser's answer: the request the provider redirects the browser to.
//!
//! Anything on this computer can send requests to the loopback listener, so the request is
//! untrusted. Only a request for `/` whose query has exactly one `state`, equal to this
//! sign-in's, and exactly one of `code` or `error` is an answer; everything else is ignored.

use std::fmt;

use secrecy::SecretString;

use crate::pkce::State;

/// The longest authorisation code accepted. Microsoft's are opaque and change length, Google says at most 256 bytes and that
/// it may change; this is far more than either uses, and the listener reads at most 16 KiB of request.
const MAX_CODE_LEN: usize = 8192;

/// The parameters that must not repeat: a repeated one makes the answer ambiguous.
const SINGLE: &[&str] = &[
    "state",
    "code",
    "error",
    "error_description",
    "error_uri",
    "error_subcode",
    "error_subtype",
];

/// A valid answer.
pub enum Answer {
    /// The user signed in; the code is redeemed next.
    Code(SecretString),
    /// The provider answered with an error.
    Error(AnswerError),
}

/// What the provider said went wrong. Anybody could have written it, and the description can name the account: only the
/// provider's client looks into it, and `Debug` shows nothing.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AnswerError {
    /// `error`: `access_denied` and the like. Never empty.
    pub error: String,
    /// `error_description`.
    pub description: Option<String>,
    /// `error_subcode`, Microsoft's.
    pub subcode: Option<String>,
    /// `error_subtype`, Google's.
    pub subtype: Option<String>,
}

impl fmt::Debug for AnswerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AnswerError([not shown])")
    }
}

impl fmt::Debug for Answer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Code(_) => f.write_str("Code([redacted])"),
            Self::Error(_) => f.write_str("Error([not shown])"),
        }
    }
}

#[cfg(test)]
impl Answer {
    pub(crate) fn code(&self) -> Option<&str> {
        use secrecy::ExposeSecret as _;
        match self {
            Self::Code(code) => Some(code.expose_secret()),
            Self::Error(_) => None,
        }
    }
}

/// Why a request is not the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rejection {
    /// Not `/` (a favicon, a probe).
    OtherPath,
    /// No `state`, or not this sign-in's.
    WrongState,
    /// A parameter that must appear once appears more often.
    Repeated,
    /// Both or neither of `code` and `error`, or an empty or oversized code.
    Malformed,
}

/// Reads a request target (`/path?query`).
pub(crate) fn parse(path: &str, query: Option<&str>, state: &State) -> Result<Answer, Rejection> {
    if path != "/" {
        return Err(Rejection::OtherPath);
    }
    let query = query.unwrap_or("");
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let all = |name: &str| -> Vec<&str> {
        pairs
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .collect()
    };
    // The state is checked before anything else is looked at.
    match all("state").as_slice() {
        [value] if state.matches(value) => {}
        [] | [_] => return Err(Rejection::WrongState),
        _ => return Err(Rejection::Repeated),
    }
    if SINGLE.iter().any(|name| all(name).len() > 1) {
        return Err(Rejection::Repeated);
    }
    let one = |name: &str| all(name).first().map(|value| (*value).to_owned());
    match (one("code"), one("error")) {
        (Some(code), None) => {
            if code.is_empty() || code.len() > MAX_CODE_LEN {
                return Err(Rejection::Malformed);
            }
            Ok(Answer::Code(SecretString::from(code)))
        }
        (None, Some(error)) if !error.is_empty() => Ok(Answer::Error(AnswerError {
            error,
            description: one("error_description"),
            subcode: one("error_subcode"),
            subtype: one("error_subtype"),
        })),
        _ => Err(Rejection::Malformed),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const STATE: &str = "Zm9vYmFyYmF6cXV4cXV1eGNvcmdlZ3JhdWx0Z2FycGx5";

    fn state() -> State {
        State::from_value(STATE)
    }

    fn parse_query(query: &str) -> Result<Answer, Rejection> {
        parse("/", Some(query), &state())
    }

    #[test]
    fn a_code_with_the_right_state_is_the_answer() {
        let answer = parse_query(&format!(
            "code=M.C507_BAY.2.U.abc-def%2B%2F%3D&state={STATE}"
        ))
        .unwrap();
        assert_eq!(answer.code(), Some("M.C507_BAY.2.U.abc-def+/="));
        assert_eq!(format!("{answer:?}"), "Code([redacted])");
        // Unknown parameters (session_state, client_info…) are ignored.
        let answer = parse_query(&format!(
            "session_state=x&state={STATE}&code=abc&client_info=y"
        ))
        .unwrap();
        assert_eq!(answer.code(), Some("abc"));
    }

    #[test]
    fn an_error_with_the_right_state_is_the_answer() {
        let answer = parse_query(&format!(
            "error=access_denied&error_subcode=cancel&error_description=AADSTS65004%3a+User+declined+to+consent.%0d%0aTrace+ID%3a+t-1%0d%0aCorrelation+ID%3a+c-1&state={STATE}"
        ))
        .unwrap();
        assert_eq!(answer.code(), None);
        assert_eq!(format!("{answer:?}"), "Error([not shown])");
        let Answer::Error(error) = answer else {
            panic!("an error answer")
        };
        assert_eq!(error.error, "access_denied");
        assert_eq!(error.subcode.as_deref(), Some("cancel"));
        assert_eq!(error.subtype, None);
        assert_eq!(
            error.description.as_deref(),
            Some("AADSTS65004: User declined to consent.\r\nTrace ID: t-1\r\nCorrelation ID: c-1")
        );
        assert_eq!(format!("{error:?}"), "AnswerError([not shown])");
        // Google's.
        let answer = parse_query(&format!(
            "error=access_denied&error_subtype=invalid_rapt&state={STATE}"
        ));
        let Ok(Answer::Error(error)) = answer else {
            panic!("an error answer")
        };
        assert_eq!(error.subtype.as_deref(), Some("invalid_rapt"));
        assert_eq!((error.description, error.subcode), (None, None));
    }

    #[test]
    fn other_paths_are_not_the_answer() {
        for path in ["/favicon.ico", "", "/callback", "//", "/?"] {
            assert_eq!(
                parse(path, Some(&format!("code=x&state={STATE}")), &state()).unwrap_err(),
                Rejection::OtherPath,
                "{path:?}"
            );
        }
    }

    #[test]
    fn a_missing_or_wrong_state_is_not_the_answer() {
        for query in [
            "code=x".to_owned(),
            "code=x&state=".to_owned(),
            format!("code=x&state={}", &STATE[1..]),
            format!("code=x&state={STATE}x"),
            format!("code=x&STATE={STATE}"),
            format!("code=x&state={}", STATE.to_lowercase()),
            format!("code=x&state%00={STATE}"),
            "error=access_denied".to_owned(),
        ] {
            assert_eq!(
                parse_query(&query).unwrap_err(),
                Rejection::WrongState,
                "{query}"
            );
        }
        assert_eq!(
            parse("/", None, &state()).unwrap_err(),
            Rejection::WrongState
        );
    }

    #[test]
    fn repeated_parameters_are_not_the_answer() {
        for query in [
            format!("code=x&state={STATE}&state={STATE}"),
            format!("code=x&state=other&state={STATE}"),
            format!("code=x&code=y&state={STATE}"),
            format!("error=a&error=b&state={STATE}"),
            format!("error=a&error_description=1&error_description=2&state={STATE}"),
            format!("error=a&error_subtype=1&error_subtype=2&state={STATE}"),
        ] {
            assert_eq!(
                parse_query(&query).unwrap_err(),
                Rejection::Repeated,
                "{query}"
            );
        }
    }

    #[test]
    fn a_malformed_answer_is_not_the_answer() {
        let huge = "c".repeat(MAX_CODE_LEN + 1);
        for query in [
            format!("state={STATE}"),
            format!("code=x&error=access_denied&state={STATE}"),
            format!("code=&state={STATE}"),
            format!("error=&state={STATE}"),
            format!("code={huge}&state={STATE}"),
        ] {
            assert_eq!(
                parse_query(&query).unwrap_err(),
                Rejection::Malformed,
                "{}",
                &query[..40.min(query.len())]
            );
        }
        let longest = "c".repeat(MAX_CODE_LEN);
        assert!(parse_query(&format!("code={longest}&state={STATE}")).is_ok());
    }

    #[test]
    fn broken_encoding_is_decoded_without_failing() {
        // Invalid percent escapes and invalid UTF-8 are decoded lossily, never trusted.
        let answer = parse_query(&format!("code=%ff%fe%&state={STATE}")).unwrap();
        assert_eq!(answer.code(), Some("\u{fffd}\u{fffd}%"));
    }

    proptest! {
        #[test]
        fn no_query_without_the_state_is_ever_the_answer(query in "\\PC{0,200}") {
            prop_assume!(!query.contains(STATE));
            prop_assert!(parse_query(&query).is_err());
        }

        #[test]
        fn any_query_with_the_state_parses_without_panicking(prefix in "\\PC{0,100}", suffix in "\\PC{0,100}") {
            let _ = parse_query(&format!("{prefix}&state={STATE}&{suffix}"));
        }

        #[test]
        fn every_code_with_the_state_comes_back_unchanged(code in "[A-Za-z0-9._~+/=-]{1,500}") {
            let encoded: String = url::form_urlencoded::byte_serialize(code.as_bytes()).collect();
            let answer = parse_query(&format!("code={encoded}&state={STATE}")).unwrap();
            prop_assert_eq!(answer.code(), Some(code.as_str()));
        }
    }
}
