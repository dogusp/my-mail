//! Tokens and other secrets, kept in memory that is wiped when they are dropped and never shown by
//! `Debug` or `Display`.

use std::fmt;
use std::time::{Duration, SystemTime};

use secrecy::{ExposeSecret as _, SecretString};

/// A refresh token: it signs the account in again without the user. It lives in the credential
/// store and in memory only, never in a file, a log or an error message.
#[derive(Clone)]
pub struct RefreshToken(SecretString);

impl RefreshToken {
    /// Wraps a refresh token.
    #[must_use]
    pub fn new(token: String) -> Self {
        Self(SecretString::from(token))
    }

    /// The token itself, to send it to the token endpoint or to the credential store.
    #[must_use]
    pub fn expose_secret(&self) -> &str {
        self.0.expose_secret()
    }
}

impl fmt::Debug for RefreshToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RefreshToken([redacted])")
    }
}

/// An access token for Microsoft Graph and the moment it stops being valid. It lives in memory
/// only.
///
/// The moment is on the wall clock ([`SystemTime`]), as Microsoft's own libraries keep it
/// (`expires_on`): a laptop that slept through the token's expiry wakes up with the token expired.
/// The monotonic clock would not see that, because it stops while the computer sleeps. A wall
/// clock set back can make a token look fresh after Microsoft stopped accepting it; Microsoft
/// Graph then answers `401` and the caller follows [`Session::reject`](crate::Session::reject).
#[derive(Clone)]
pub struct AccessToken {
    token: SecretString,
    expires_at: SystemTime,
}

impl AccessToken {
    /// Wraps an access token that is valid until `expires_at`.
    #[must_use]
    pub fn new(token: String, expires_at: SystemTime) -> Self {
        Self {
            token: SecretString::from(token),
            expires_at,
        }
    }

    /// The token itself, for the `Authorization: Bearer` header.
    #[must_use]
    pub fn expose_secret(&self) -> &str {
        self.token.expose_secret()
    }

    /// When the token stops being valid.
    #[must_use]
    pub fn expires_at(&self) -> SystemTime {
        self.expires_at
    }

    /// Whether the token is still good at `now` for at least `margin` more: a request that starts
    /// with it must not have it expire on the way.
    #[must_use]
    pub fn is_fresh_at(&self, now: SystemTime, margin: Duration) -> bool {
        now.checked_add(margin)
            .is_some_and(|deadline| deadline < self.expires_at)
    }

    /// Whether two values hold the same token.
    pub(crate) fn same_token(&self, other: &Self) -> bool {
        constant_time_eq(self.expose_secret(), other.expose_secret())
    }
}

/// Compares two strings without stopping at the first difference, so the time taken does not tell
/// how much of a guess was right. The length is not secret.
fn constant_time_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter()
        .zip(b)
        .fold(0_u8, |difference, (x, y)| difference | (x ^ y))
        == 0
}

impl fmt::Debug for AccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessToken")
            .field("token", &"[redacted]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_never_show_in_debug_output() {
        let refresh = RefreshToken::new("rt-secret-value".to_owned());
        assert_eq!(format!("{refresh:?}"), "RefreshToken([redacted])");
        assert_eq!(refresh.expose_secret(), "rt-secret-value");

        let access = AccessToken::new("at-secret-value".to_owned(), SystemTime::now());
        let shown = format!("{access:?}");
        assert!(!shown.contains("at-secret-value"), "{shown}");
        assert!(shown.contains("[redacted]"));
        assert_eq!(access.expose_secret(), "at-secret-value");
        assert_eq!(access.clone().expose_secret(), "at-secret-value");
    }

    #[test]
    fn an_access_token_is_fresh_only_with_the_margin_left() {
        let now = SystemTime::now();
        let margin = Duration::from_secs(300);
        let token = AccessToken::new("t".to_owned(), now + Duration::from_secs(3600));
        assert_eq!(token.expires_at(), now + Duration::from_secs(3600));
        assert!(token.is_fresh_at(now, margin));
        assert!(token.is_fresh_at(now + Duration::from_secs(3299), margin));
        assert!(!token.is_fresh_at(now + Duration::from_mins(55), margin));
        assert!(!token.is_fresh_at(now + Duration::from_secs(4000), margin));
        assert!(token.is_fresh_at(now + Duration::from_secs(3599), Duration::ZERO));
        assert!(!token.is_fresh_at(now + Duration::from_secs(3600), Duration::ZERO));
        // A margin so large the deadline cannot be represented is never fresh.
        assert!(!token.is_fresh_at(now, Duration::MAX));
    }

    #[test]
    fn same_token_compares_the_tokens_not_the_expiry() {
        let now = SystemTime::now();
        let a = AccessToken::new("same".to_owned(), now);
        let b = AccessToken::new("same".to_owned(), now + Duration::from_secs(1));
        let c = AccessToken::new("other".to_owned(), now);
        assert!(a.same_token(&b));
        assert!(!a.same_token(&c));
    }

    proptest::proptest! {
        #[test]
        fn constant_time_eq_agrees_with_eq(a in "\\PC{0,64}", b in "\\PC{0,64}") {
            proptest::prop_assert_eq!(constant_time_eq(&a, &b), a == b);
            proptest::prop_assert!(constant_time_eq(&a, &a.clone()));
        }
    }
}
