//! Reading the browser's answer. Anything on this computer can send requests to the listener, so
//! only one for `/` with exactly one `state`, this sign-in's, and exactly one of `code` or `error`
//! is an answer (crates/auth has the same rules).

use std::fmt;

use secrecy::SecretString;

use super::error::OAuthError;
use super::pkce::State;

/// The longest code taken: Google says at most 256 bytes
/// (<https://developers.google.com/identity/protocols/oauth2#size>), and that it may change.
const MAX_CODE_BYTES: usize = 8192;

/// A valid answer.
pub(crate) enum Callback {
    Code(SecretString),
    Error(OAuthError),
}

impl fmt::Debug for Callback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Code(_) => f.write_str("Code([redacted])"),
            Self::Error(error) => write!(f, "Error({error})"),
        }
    }
}

/// Why a request is not the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rejection {
    /// Not `/`: a favicon, a probe.
    OtherPath,
    /// Without this sign-in's `state`, ambiguous, or without a usable code or error.
    NotOurs,
}

pub(crate) fn parse(path: &str, query: Option<&str>, state: &State) -> Result<Callback, Rejection> {
    if path != "/" {
        return Err(Rejection::OtherPath);
    }
    let query = query.unwrap_or_default().as_bytes();
    // `Err`: the parameter is there more than once.
    let one = |name: &str| {
        let mut values = url::form_urlencoded::parse(query)
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.into_owned());
        match (values.next(), values.next()) {
            (_, Some(_)) => Err(Rejection::NotOurs),
            (value, None) => Ok(value),
        }
    };
    if !one("state")?.is_some_and(|value| state.matches(&value)) {
        return Err(Rejection::NotOurs);
    }
    match (one("code")?, one("error")?) {
        (Some(code), None) if !code.is_empty() && code.len() <= MAX_CODE_BYTES => {
            Ok(Callback::Code(code.into()))
        }
        (None, Some(error)) if !error.is_empty() => Ok(Callback::Error(OAuthError::new(
            None,
            &error,
            one("error_subtype")?.as_deref(),
        ))),
        _ => Err(Rejection::NotOurs),
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use secrecy::ExposeSecret as _;

    use super::*;

    const STATE: &str = "c3RhdGUtb2YtdGhpcy1zaWduLWluLWZvci10ZXN0czAx";

    fn of(path: &str, query: &str) -> Result<Callback, Rejection> {
        parse(path, Some(query), &State::from_value(STATE))
    }

    #[test]
    fn an_answer_is_read() {
        let answer = of(
            "/",
            &format!("state={STATE}&code=4%2F0Aab-c&scope=openid&authuser=0"),
        );
        let Ok(Callback::Code(code)) = &answer else {
            panic!("{answer:?}")
        };
        assert_eq!(code.expose_secret(), "4/0Aab-c");
        assert!(!format!("{answer:?}").contains("0Aab"));
        let answer = of("/", &format!("error=access_denied&state={STATE}"));
        let Ok(Callback::Error(error)) = answer else {
            panic!("{answer:?}")
        };
        assert_eq!(error.error, "access_denied");
    }

    #[test]
    fn anything_else_is_not_the_answer() {
        assert_eq!(
            of("/favicon.ico", &format!("state={STATE}&code=x")).unwrap_err(),
            Rejection::OtherPath
        );
        assert!(parse("/", None, &State::from_value(STATE)).is_err());
        for query in [
            "code=x".to_owned(),
            format!("code=x&state={STATE}x"),
            format!("code=x&state={STATE}&state={STATE}"),
            format!("code=x&code=y&state={STATE}"),
            format!("error=x&error=y&state={STATE}"),
            format!("code=x&error=y&state={STATE}"),
            format!("code=&state={STATE}"),
            format!("error=&state={STATE}"),
            format!("state={STATE}"),
            format!("code={}&state={STATE}", "x".repeat(MAX_CODE_BYTES + 1)),
        ] {
            assert_eq!(of("/", &query).unwrap_err(), Rejection::NotOurs);
        }
    }

    proptest! {
        #[test]
        fn nothing_counts_without_the_state(query in "\\PC{0,200}") {
            prop_assume!(!query.contains(STATE));
            prop_assert!(of("/", &query).is_err());
            let _ = of("/", &format!("state={STATE}&{query}"));
        }
    }
}
