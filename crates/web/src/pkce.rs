//! PKCE (RFC 7636, method `S256`) and the `state` parameter: random values from the operating
//! system's CSPRNG, and the comparison that checks them.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use secrecy::{ExposeSecret as _, SecretString};
use sha2::{Digest as _, Sha256};

/// Random bytes behind each value: 256 bits, which encode to 43 characters, the shortest verifier
/// RFC 7636 §4.1 allows and the length its own example uses.
const RANDOM_BYTES: usize = 32;

/// 256 random bits from the operating system, base64url without padding.
fn random_value() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; RANDOM_BYTES];
    getrandom::fill(&mut bytes)?;
    let value = URL_SAFE_NO_PAD.encode(bytes);
    bytes.fill(0);
    Ok(value)
}

/// The PKCE pair of one sign-in: the verifier stays here until the code is redeemed; only the
/// challenge goes to the browser. `Debug` shows neither.
pub struct Pkce {
    verifier: SecretString,
    challenge: String,
}

impl fmt::Debug for Pkce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pkce([redacted])")
    }
}

impl Pkce {
    /// A new verifier and its `S256` challenge.
    ///
    /// # Errors
    ///
    /// The operating system gave no random numbers.
    pub fn generate() -> Result<Self, getrandom::Error> {
        let verifier = random_value()?;
        let challenge = challenge_for(&verifier);
        Ok(Self {
            verifier: SecretString::from(verifier),
            challenge,
        })
    }

    /// What proves, when the code is redeemed, that this is who asked for it. A secret.
    #[must_use]
    pub fn verifier(&self) -> &str {
        self.verifier.expose_secret()
    }

    /// What the browser is sent with, for the method `S256`.
    #[must_use]
    pub fn challenge(&self) -> &str {
        &self.challenge
    }
}

/// `BASE64URL-ENCODE(SHA256(ASCII(code_verifier)))` (RFC 7636 §4.2).
fn challenge_for(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The `state` of one sign-in: the browser's answer counts only if it carries this exact value.
pub struct State(String);

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("State([redacted])")
    }
}

impl State {
    /// A new one.
    ///
    /// # Errors
    ///
    /// The operating system gave no random numbers.
    pub fn generate() -> Result<Self, getrandom::Error> {
        random_value().map(Self)
    }

    #[cfg(any(test, feature = "fuzzing"))]
    pub(crate) fn from_value(value: &str) -> Self {
        Self(value.to_owned())
    }

    /// The value, for the address the browser is sent to.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `candidate` is this state, compared in constant time.
    #[must_use]
    pub fn matches(&self, candidate: &str) -> bool {
        constant_time_eq(&self.0, candidate)
    }
}

/// Compares two strings without stopping at the first difference, so the time taken does not tell
/// how much of a guess was right. The length is not secret (it is always 43 here).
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

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use proptest::prelude::*;

    use super::*;

    #[test]
    fn the_challenge_matches_rfc_7636_appendix_b() {
        assert_eq!(
            challenge_for("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn a_verifier_is_43_unreserved_characters_and_its_challenge_fits() {
        let pkce = Pkce::generate().unwrap();
        assert_eq!(pkce.verifier().len(), 43);
        assert!(
            pkce.verifier()
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'),
            "RFC 7636 §4.1 allows only unreserved characters"
        );
        assert_eq!(pkce.challenge(), challenge_for(pkce.verifier()));
        assert_eq!(pkce.challenge().len(), 43);
        assert_eq!(format!("{pkce:?}"), "Pkce([redacted])");
        let state = State::generate().unwrap();
        assert_eq!(format!("{state:?}"), "State([redacted])");
    }

    #[test]
    fn every_sign_in_gets_new_values() {
        let mut seen = HashSet::new();
        for _ in 0..1000 {
            assert!(seen.insert(Pkce::generate().unwrap().verifier().to_owned()));
            assert!(seen.insert(State::generate().unwrap().as_str().to_owned()));
        }
    }

    #[test]
    fn state_matches_only_itself() {
        let state = State::generate().unwrap();
        let value = state.as_str().to_owned();
        assert!(state.matches(&value));
        assert!(!state.matches(""));
        assert!(!state.matches(&value[..42]));
        assert!(!state.matches(&format!("{value}x")));
        let mut flipped = value.into_bytes();
        flipped[0] = if flipped[0] == b'A' { b'B' } else { b'A' };
        assert!(!state.matches(std::str::from_utf8(&flipped).unwrap()));
    }

    proptest! {
        #[test]
        fn constant_time_eq_agrees_with_eq(a in "\\PC{0,64}", b in "\\PC{0,64}") {
            prop_assert_eq!(constant_time_eq(&a, &b), a == b);
            prop_assert!(constant_time_eq(&a, &a.clone()));
        }

        #[test]
        fn a_challenge_is_always_43_url_safe_characters(verifier in "[A-Za-z0-9._~-]{43,128}") {
            let challenge = challenge_for(&verifier);
            prop_assert_eq!(challenge.len(), 43);
            prop_assert!(challenge.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'));
        }
    }
}
