//! PKCE (RFC 7636, `S256`) and the `state` of one sign-in, as in crates/auth, where they are to be
//! shared.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use secrecy::{ExposeSecret as _, SecretString};
use sha2::{Digest as _, Sha256};

use super::SignInError;

/// 256 random bits from the operating system, base64url: 43 characters, the shortest verifier RFC
/// 7636 allows.
fn random_value() -> Result<String, SignInError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(SignInError::Randomness)?;
    let value = URL_SAFE_NO_PAD.encode(bytes);
    bytes.fill(0);
    Ok(value)
}

/// The verifier stays here until the code is redeemed; only the challenge goes to the browser.
pub(crate) struct Pkce(SecretString);

impl Pkce {
    pub(crate) fn generate() -> Result<Self, SignInError> {
        random_value().map(|value| Self(value.into()))
    }

    pub(crate) fn verifier(&self) -> &str {
        self.0.expose_secret()
    }

    /// `BASE64URL-ENCODE(SHA256(ASCII(code_verifier)))` (RFC 7636 §4.2).
    pub(crate) fn challenge(&self) -> String {
        URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier().as_bytes()))
    }
}

/// The browser's answer counts only if it carries this exact value.
pub(crate) struct State(String);

impl State {
    pub(crate) fn generate() -> Result<Self, SignInError> {
        random_value().map(Self)
    }

    #[cfg(any(test, feature = "fuzzing"))]
    pub(crate) fn from_value(value: &str) -> Self {
        Self(value.to_owned())
    }

    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }

    /// Compared without stopping at the first difference, so that the time taken does not tell how
    /// much of a guess was right. The length is no secret.
    pub(crate) fn matches(&self, candidate: &str) -> bool {
        self.0.len() == candidate.len()
            && self
                .0
                .bytes()
                .zip(candidate.bytes())
                .fold(0, |difference, (ours, theirs)| difference | (ours ^ theirs))
                == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_challenge_is_that_of_rfc_7636() {
        let pkce = Pkce(SecretString::from(
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
        ));
        assert_eq!(
            pkce.challenge(),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn every_sign_in_has_values_of_its_own() {
        let (one, two) = (Pkce::generate().unwrap(), Pkce::generate().unwrap());
        assert_eq!(one.verifier().len(), 43);
        assert_ne!(one.verifier(), two.verifier());
        let state = State::generate().unwrap();
        assert!(state.matches(state.as_str()));
        assert!(!state.matches(State::generate().unwrap().as_str()));
        assert!(!state.matches("") && !state.matches(&state.as_str()[1..]));
    }
}
