//! Signing in: the SASL mechanisms as exchanges of bytes.
//!
//! IMAP and SMTP wrap the same exchange in their own commands: [`Mechanism::choose`] picks the
//! strongest mechanism the server offers for the credential, [`Exchange::initial`] is what the
//! client says first, [`Exchange::respond`] answers each challenge, and [`Exchange::finish`] must
//! be asked once the server says yes: with SCRAM it says whether the server proved that it knows
//! the password too. Base64 is the protocol's business, not this module's.
//!
//! No CRAM-MD5, DIGEST-MD5 or NTLM: none of them protects anything that TLS does not.

use std::borrow::Cow;
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use hmac::{Hmac, KeyInit, Mac};
use icu_normalizer::ComposingNormalizerBorrowed;
use secrecy::zeroize::Zeroizing;
use secrecy::{ExposeSecret, SecretString};
use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::credential::Credential;
use crate::host::Host;

/// The fewest rounds of hashing accepted: fewer would let whoever sits behind the server's
/// certificate guess the password from the proof (RFC 7677 asks for 4,096).
const MIN_ITERATIONS: u32 = 4_096;
/// The most rounds: about a second of work. More would only keep the computer busy.
const MAX_ITERATIONS: u32 = 1_000_000;
/// The longest challenge read.
const MAX_CHALLENGE: usize = 8 * 1024;

/// How a credential is shown to the server, the strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mechanism {
    /// `SCRAM-SHA-256` (RFC 7677): the password itself is never sent.
    ScramSha256,
    /// `SCRAM-SHA-1` (RFC 5802).
    ScramSha1,
    /// `PLAIN` (RFC 4616).
    Plain,
    /// `LOGIN`, never standardised; what Exchange offers.
    Login,
    /// `OAUTHBEARER` (RFC 7628).
    OAuthBearer,
    /// `XOAUTH2`, Google's and Microsoft's older form.
    XOAuth2,
}

const FOR_PASSWORDS: [Mechanism; 4] = [
    Mechanism::ScramSha256,
    Mechanism::ScramSha1,
    Mechanism::Plain,
    Mechanism::Login,
];
const FOR_TOKENS: [Mechanism; 2] = [Mechanism::OAuthBearer, Mechanism::XOAuth2];

impl Mechanism {
    /// The name in the protocol.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::ScramSha256 => "SCRAM-SHA-256",
            Self::ScramSha1 => "SCRAM-SHA-1",
            Self::Plain => "PLAIN",
            Self::Login => "LOGIN",
            Self::OAuthBearer => "OAUTHBEARER",
            Self::XOAuth2 => "XOAUTH2",
        }
    }

    /// The strongest mechanism the server offers for this credential, if there is one.
    #[must_use]
    pub fn choose<'a>(
        offered: impl IntoIterator<Item = &'a str>,
        credential: &Credential,
    ) -> Option<Self> {
        let usable: &[Self] = match credential {
            Credential::Password { .. } => &FOR_PASSWORDS,
            Credential::Bearer { .. } => &FOR_TOKENS,
        };
        offered
            .into_iter()
            .filter_map(|name| {
                usable
                    .iter()
                    .position(|mechanism| mechanism.name().eq_ignore_ascii_case(name))
            })
            .min()
            .map(|index| usable[index])
    }
}

/// The exchange went wrong: the server broke the mechanism's rules or could not prove itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SaslError {
    /// The credential does not fit the mechanism.
    #[error("the sign-in method does not fit the credential")]
    WrongCredential,
    /// No random numbers.
    #[error("the system gave no random numbers")]
    NoRandomness,
    /// The challenge makes no sense for the mechanism.
    #[error("the server broke the rules of the sign-in ({0})")]
    Challenge(&'static str),
    /// The server did not prove that it knows the password: it is not who it says it is, or lies.
    #[error("the server could not prove that it knows the account")]
    ServerNotProven,
    /// The work was cancelled with its runtime.
    #[error("the sign-in was interrupted")]
    Interrupted,
}

enum State {
    Plain,
    LoginUser,
    LoginPassword,
    /// The token was sent; a challenge now is an error report that wants a closing answer.
    Token {
        closing: &'static [u8],
    },
    ScramFirst(Scram),
    ScramFinal {
        hash: Hash,
        server_key: Zeroizing<Vec<u8>>,
        signed: Vec<u8>,
    },
    ScramProven,
    Refused,
    Over,
}

struct Scram {
    hash: Hash,
    nonce: String,
    first_bare: String,
    password: SecretString,
}

/// One sign-in. `Debug` shows the mechanism only.
pub struct Exchange {
    mechanism: Mechanism,
    credential: Credential,
    host: Host,
    port: u16,
    state: State,
}

impl fmt::Debug for Exchange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Exchange({})", self.mechanism.name())
    }
}

impl Exchange {
    /// Begins to sign in at `host`.
    ///
    /// # Errors
    ///
    /// [`SaslError::WrongCredential`] when the mechanism is not one for this credential, or
    /// [`SaslError::NoRandomness`].
    pub fn new(
        mechanism: Mechanism,
        credential: Credential,
        host: Host,
        port: u16,
    ) -> Result<Self, SaslError> {
        let mut random = [0_u8; 24];
        getrandom::fill(&mut random).map_err(|_| SaslError::NoRandomness)?;
        Self::with_nonce(mechanism, credential, host, port, BASE64.encode(random))
    }

    fn with_nonce(
        mechanism: Mechanism,
        credential: Credential,
        host: Host,
        port: u16,
        nonce: String,
    ) -> Result<Self, SaslError> {
        let state = match (mechanism, &credential) {
            (Mechanism::Plain, Credential::Password { .. }) => State::Plain,
            (Mechanism::Login, Credential::Password { .. }) => State::LoginUser,
            (Mechanism::ScramSha1, Credential::Password { user, password }) => {
                State::ScramFirst(Scram::new(Hash::Sha1, user, password, nonce))
            }
            (Mechanism::ScramSha256, Credential::Password { user, password }) => {
                State::ScramFirst(Scram::new(Hash::Sha256, user, password, nonce))
            }
            (Mechanism::OAuthBearer, Credential::Bearer { .. }) => {
                State::Token { closing: b"\x01" }
            }
            (Mechanism::XOAuth2, Credential::Bearer { .. }) => State::Token { closing: b"" },
            _ => return Err(SaslError::WrongCredential),
        };
        Ok(Self {
            mechanism,
            credential,
            host,
            port,
            state,
        })
    }

    /// The mechanism.
    #[must_use]
    pub fn mechanism(&self) -> Mechanism {
        self.mechanism
    }

    /// What the client says first, or nothing for `LOGIN`, which waits to be asked.
    #[must_use]
    pub fn initial(&self) -> Option<Zeroizing<Vec<u8>>> {
        let text = match (&self.credential, self.mechanism) {
            (Credential::Password { user, password }, Mechanism::Plain) => {
                Zeroizing::new(format!("\0{user}\0{}", password.expose_secret()))
            }
            (Credential::Bearer { user, token }, Mechanism::OAuthBearer) => {
                Zeroizing::new(format!(
                    "n,a={},\x01host={}\x01port={}\x01auth=Bearer {}\x01\x01",
                    saslname(user),
                    self.host.as_str(),
                    self.port,
                    token.expose_secret()
                ))
            }
            (Credential::Bearer { user, token }, _) => Zeroizing::new(format!(
                "user={user}\x01auth=Bearer {}\x01\x01",
                token.expose_secret()
            )),
            _ => match &self.state {
                State::ScramFirst(scram) => Zeroizing::new(format!("n,,{}", scram.first_bare)),
                _ => return None,
            },
        };
        Some(Zeroizing::new(text.as_bytes().to_vec()))
    }

    /// The answer to a challenge. SCRAM hashes the password many thousand times here, away from the
    /// runtime's threads.
    ///
    /// # Errors
    ///
    /// [`SaslError`]; the connection is of no use afterwards.
    pub async fn respond(&mut self, challenge: &[u8]) -> Result<Zeroizing<Vec<u8>>, SaslError> {
        if challenge.len() > MAX_CHALLENGE {
            return Err(SaslError::Challenge("too long"));
        }
        let state = std::mem::replace(&mut self.state, State::Over);
        let (state, answer) = match (state, &self.credential) {
            (State::LoginUser, credential) => (
                State::LoginPassword,
                Zeroizing::new(credential.user().as_bytes().to_vec()),
            ),
            (State::LoginPassword, Credential::Password { password, .. }) => (
                State::Plain,
                Zeroizing::new(password.expose_secret().as_bytes().to_vec()),
            ),
            (State::Token { closing }, _) => (State::Refused, Zeroizing::new(closing.to_vec())),
            (State::ScramFirst(scram), _) => {
                let first = std::str::from_utf8(challenge)
                    .map_err(|_| SaslError::Challenge("not text"))?
                    .to_owned();
                tokio::task::spawn_blocking(move || scram.prove(&first))
                    .await
                    .map_err(|_| SaslError::Interrupted)??
            }
            (
                State::ScramFinal {
                    hash,
                    server_key,
                    signed,
                },
                _,
            ) => {
                let signature = challenge
                    .strip_prefix(b"v=")
                    .and_then(|rest| rest.split(|b| *b == b',').next())
                    .and_then(|text| BASE64.decode(text).ok())
                    .ok_or(SaslError::ServerNotProven)?;
                if !hash.verify(&server_key, &signed, &signature) {
                    return Err(SaslError::ServerNotProven);
                }
                (State::ScramProven, Zeroizing::new(Vec::new()))
            }
            _ => return Err(SaslError::Challenge("one too many")),
        };
        self.state = state;
        Ok(answer)
    }

    /// To be asked when the server says that the sign-in succeeded.
    ///
    /// # Errors
    ///
    /// [`SaslError::ServerNotProven`] when SCRAM ended before the server proved itself: whoever
    /// answered does not know the password, and nothing it says is to be believed.
    pub fn finish(self) -> Result<(), SaslError> {
        match self.state {
            State::ScramFirst(_) | State::ScramFinal { .. } => Err(SaslError::ServerNotProven),
            _ => Ok(()),
        }
    }
}

/// A user name inside SCRAM and OAUTHBEARER: `=` and `,` are written as `=3D` and `=2C`.
fn saslname(user: &str) -> String {
    user.replace('=', "=3D").replace(',', "=2C")
}

/// `SASLprep` (RFC 4013) as far as it changes a string: characters that stand for nothing go,
/// every space becomes the ordinary one, and NFKC. A string it forbids is used as it is; the
/// server could not have prepared it either.
fn prepare(text: &str) -> Cow<'_, str> {
    if text.is_ascii() {
        return Cow::Borrowed(text);
    }
    let mapped: String = text
        .chars()
        .filter(|c| {
            !matches!(c, '\u{ad}' | '\u{34f}' | '\u{1806}' | '\u{180b}'..='\u{180d}'
                | '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}')
        })
        .map(|c| match c {
            '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}' => ' ',
            other => other,
        })
        .collect();
    let normal = ComposingNormalizerBorrowed::new_nfkc()
        .normalize(&mapped)
        .into_owned();
    if normal.is_empty() || normal.chars().any(char::is_control) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(normal)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hash {
    Sha1,
    Sha256,
}

impl Hash {
    fn digest(self, data: &[u8]) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(match self {
            Self::Sha1 => Sha1::digest(data).to_vec(),
            Self::Sha256 => Sha256::digest(data).to_vec(),
        })
    }

    fn salted(self, password: &str, salt: &[u8], iterations: u32) -> Zeroizing<Vec<u8>> {
        let password = password.as_bytes();
        let mut key = Zeroizing::new(vec![0; if self == Self::Sha1 { 20 } else { 32 }]);
        match self {
            Self::Sha1 => pbkdf2::pbkdf2_hmac::<Sha1>(password, salt, iterations, &mut key),
            Self::Sha256 => pbkdf2::pbkdf2_hmac::<Sha256>(password, salt, iterations, &mut key),
        }
        key
    }

    fn mac(self, key: &[u8], data: &[u8]) -> Zeroizing<Vec<u8>> {
        // HMAC takes a key of any length, so there is no error to report.
        Zeroizing::new(match self {
            Self::Sha1 => Hmac::<Sha1>::new_from_slice(key)
                .map(|mac| mac.chain_update(data).finalize().into_bytes().to_vec())
                .unwrap_or_default(),
            Self::Sha256 => Hmac::<Sha256>::new_from_slice(key)
                .map(|mac| mac.chain_update(data).finalize().into_bytes().to_vec())
                .unwrap_or_default(),
        })
    }

    /// Compares in constant time.
    fn verify(self, key: &[u8], data: &[u8], signature: &[u8]) -> bool {
        match self {
            Self::Sha1 => Hmac::<Sha1>::new_from_slice(key)
                .is_ok_and(|mac| mac.chain_update(data).verify_slice(signature).is_ok()),
            Self::Sha256 => Hmac::<Sha256>::new_from_slice(key)
                .is_ok_and(|mac| mac.chain_update(data).verify_slice(signature).is_ok()),
        }
    }
}

impl Scram {
    fn new(hash: Hash, user: &str, password: &SecretString, nonce: String) -> Self {
        Self {
            hash,
            first_bare: format!("n={},r={nonce}", saslname(&prepare(user))),
            nonce,
            password: password.clone(),
        }
    }

    /// The server's first message (`r=…,s=…,i=…`) answered with the proof.
    fn prove(self, server_first: &str) -> Result<(State, Zeroizing<Vec<u8>>), SaslError> {
        let mut fields = server_first.split(',');
        let mut field = |name: &str| fields.next().and_then(|field| field.strip_prefix(name));
        // An extension the client must understand comes first, as `m=`, and ends it here.
        let nonce = field("r=").ok_or(SaslError::Challenge("no nonce"))?;
        let salt = field("s=")
            .and_then(|text| BASE64.decode(text).ok())
            .filter(|salt| !salt.is_empty())
            .ok_or(SaslError::Challenge("no salt"))?;
        let iterations = field("i=")
            .and_then(|text| text.parse::<u32>().ok())
            .filter(|count| (MIN_ITERATIONS..=MAX_ITERATIONS).contains(count))
            .ok_or(SaslError::Challenge("a number of rounds out of range"))?;
        // The server adds to our nonce; one that is not ours or not longer is a replay.
        if nonce.len() <= self.nonce.len() || !nonce.starts_with(&self.nonce) {
            return Err(SaslError::Challenge("another nonce"));
        }
        let salted = self
            .hash
            .salted(&prepare(self.password.expose_secret()), &salt, iterations);
        let client_key = self.hash.mac(&salted, b"Client Key");
        // `biws` is the base64 of `n,,`: no channel binding.
        let without_proof = format!("c=biws,r={nonce}");
        let signed = format!("{},{server_first},{without_proof}", self.first_bare).into_bytes();
        let signature = self.hash.mac(&self.hash.digest(&client_key), &signed);
        let proof: Zeroizing<Vec<u8>> = Zeroizing::new(
            client_key
                .iter()
                .zip(signature.iter())
                .map(|(key, signature)| key ^ signature)
                .collect(),
        );
        let answer = Zeroizing::new(
            format!("{without_proof},p={}", BASE64.encode(proof.as_slice())).into_bytes(),
        );
        let state = State::ScramFinal {
            hash: self.hash,
            server_key: self.hash.mac(&salted, b"Server Key"),
            signed,
        };
        Ok((state, answer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password() -> Credential {
        Credential::password("user", "pencil".into()).unwrap()
    }

    fn token() -> Credential {
        Credential::bearer("a=b,c@example.org", "tok.en".into()).unwrap()
    }

    fn exchange(mechanism: Mechanism, credential: Credential, nonce: &str) -> Exchange {
        let host = Host::new("server.example.com").unwrap();
        Exchange::with_nonce(mechanism, credential, host, 143, nonce.to_owned()).unwrap()
    }

    #[test]
    fn the_strongest_mechanism_is_chosen() {
        let all = [
            "LOGIN",
            "plain",
            "SCRAM-SHA-1",
            "SCRAM-SHA-256",
            "XOAUTH2",
            "OAUTHBEARER",
        ];
        assert_eq!(
            Mechanism::choose(all, &password()),
            Some(Mechanism::ScramSha256)
        );
        assert_eq!(
            Mechanism::choose(all, &token()),
            Some(Mechanism::OAuthBearer)
        );
        assert_eq!(
            Mechanism::choose(["LOGIN", "PLAIN"], &password()),
            Some(Mechanism::Plain)
        );
        assert_eq!(
            Mechanism::choose(["XOAUTH2"], &token()),
            Some(Mechanism::XOAuth2)
        );
        assert_eq!(
            Mechanism::choose(["CRAM-MD5", "NTLM", "XOAUTH2"], &password()),
            None
        );
        assert_eq!(Mechanism::choose(["PLAIN"], &token()), None);
    }

    #[test]
    fn a_mechanism_wants_its_own_credential() {
        let host = Host::new("a.example").unwrap();
        for (mechanism, credential) in [
            (Mechanism::Plain, token()),
            (Mechanism::ScramSha256, token()),
            (Mechanism::XOAuth2, password()),
        ] {
            assert_eq!(
                Exchange::new(mechanism, credential, host.clone(), 993).unwrap_err(),
                SaslError::WrongCredential
            );
        }
    }

    #[tokio::test]
    async fn plain_and_login() {
        let plain = exchange(Mechanism::Plain, password(), "");
        assert_eq!(plain.initial().unwrap().as_slice(), b"\0user\0pencil");
        assert_eq!(plain.finish(), Ok(()));

        let mut login = exchange(Mechanism::Login, password(), "");
        assert!(login.initial().is_none());
        assert_eq!(
            login.respond(b"Username:").await.unwrap().as_slice(),
            b"user"
        );
        assert_eq!(
            login.respond(b"Password:").await.unwrap().as_slice(),
            b"pencil"
        );
        assert_eq!(
            login.respond(b"More:").await.unwrap_err(),
            SaslError::Challenge("one too many")
        );
    }

    #[tokio::test]
    async fn tokens_and_their_refusal() {
        // The example of RFC 7628 §4.1, with a name that has to be escaped.
        let mut bearer = exchange(Mechanism::OAuthBearer, token(), "");
        assert_eq!(
            bearer.initial().unwrap().as_slice(),
            b"n,a=a=3Db=2Cc@example.org,\x01host=server.example.com\x01port=143\x01auth=Bearer tok.en\x01\x01"
        );
        assert_eq!(
            bearer
                .respond(b"{\"status\":\"invalid_token\"}")
                .await
                .unwrap()
                .as_slice(),
            b"\x01"
        );
        assert!(bearer.respond(b"again").await.is_err());

        let mut old = exchange(Mechanism::XOAuth2, token(), "");
        assert_eq!(
            old.initial().unwrap().as_slice(),
            b"user=a=b,c@example.org\x01auth=Bearer tok.en\x01\x01"
        );
        assert!(old.respond(b"{}").await.unwrap().is_empty());
    }

    /// RFC 5802 §5.
    #[tokio::test]
    async fn scram_sha_1_as_in_the_rfc() {
        let mut scram = exchange(Mechanism::ScramSha1, password(), "fyko+d2lbbFgONRv9qkxdawL");
        assert_eq!(
            scram.initial().unwrap().as_slice(),
            b"n,,n=user,r=fyko+d2lbbFgONRv9qkxdawL"
        );
        let proof = scram
            .respond(b"r=fyko+d2lbbFgONRv9qkxdawL3rfcNHYJY1ZVvWVs7j,s=QSXCR+Q6sek8bf92,i=4096")
            .await
            .unwrap();
        assert_eq!(
            proof.as_slice(),
            b"c=biws,r=fyko+d2lbbFgONRv9qkxdawL3rfcNHYJY1ZVvWVs7j,p=v0X8v3Bz2T0CJGbJQyF0X+HI4Ts="
        );
        assert!(
            scram
                .respond(b"v=rmF9pqV8S7suAoZWja4dJRkFsKQ=")
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(scram.finish(), Ok(()));
    }

    /// RFC 7677 §3.
    #[tokio::test]
    async fn scram_sha_256_as_in_the_rfc() {
        let mut scram = exchange(Mechanism::ScramSha256, password(), "rOprNGfwEbeRWgbNEkqO");
        let proof = scram
            .respond(b"r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,s=W22ZaJ0SNY7soEsUEjb6gQ==,i=4096")
            .await
            .unwrap();
        assert_eq!(
            proof.as_slice(),
            b"c=biws,r=rOprNGfwEbeRWgbNEkqO%hvYDpWUa2RaTCAfuxFIlj)hNlF$k0,p=dHzbZapWIk4jUhN+Ute9ytag9zjfMHgsqmmiz7AndVQ="
        );
        assert!(
            scram
                .respond(b"v=6rriTRBi23WpRR/wtup+mMhUZUn/dB5nLTJRsjl95G4=")
                .await
                .is_ok()
        );
        assert_eq!(scram.finish(), Ok(()));
    }

    #[tokio::test]
    async fn a_server_that_does_not_know_the_password_is_found_out() {
        let first = b"r=abcdef,s=QSXCR+Q6sek8bf92,i=4096";
        for last in ["v=AAAA", "e=other-error", "", "v=!!", "v="] {
            let mut scram = exchange(Mechanism::ScramSha256, password(), "abc");
            scram.respond(first).await.unwrap();
            assert_eq!(
                scram.respond(last.as_bytes()).await.unwrap_err(),
                SaslError::ServerNotProven,
                "{last}"
            );
        }
        // It says yes without having proved anything.
        let unasked = exchange(Mechanism::ScramSha256, password(), "abc");
        assert_eq!(unasked.finish(), Err(SaslError::ServerNotProven));
        let mut halfway = exchange(Mechanism::ScramSha256, password(), "abc");
        halfway.respond(first).await.unwrap();
        assert_eq!(halfway.finish(), Err(SaslError::ServerNotProven));
    }

    #[tokio::test]
    async fn a_scram_challenge_out_of_bounds_is_refused() {
        for first in [
            "",
            "r=abc,s=QSXC,i=4096",
            "r=xyzdef,s=QSXC,i=4096",
            "r=abcdef,s=,i=4096",
            "r=abcdef,s=!,i=4096",
            "r=abcdef,s=QSXC,i=4095",
            "r=abcdef,s=QSXC,i=1000001",
            "r=abcdef,s=QSXC,i=4294967296",
            "r=abcdef,s=QSXC",
            "m=x,r=abcdef,s=QSXC,i=4096",
        ] {
            let mut scram = exchange(Mechanism::ScramSha1, password(), "abc");
            assert!(
                matches!(
                    scram.respond(first.as_bytes()).await,
                    Err(SaslError::Challenge(_))
                ),
                "{first}"
            );
        }
        let mut scram = exchange(Mechanism::ScramSha1, password(), "abc");
        assert!(scram.respond(b"\xff").await.is_err());
        let mut scram = exchange(Mechanism::ScramSha1, password(), "abc");
        assert!(scram.respond(&vec![b'a'; MAX_CHALLENGE + 1]).await.is_err());
    }

    #[test]
    fn passwords_are_prepared() {
        // The examples of RFC 4013 §3, and a space that is none.
        assert_eq!(prepare("I\u{ad}X"), "IX");
        assert_eq!(prepare("user"), "user");
        assert_eq!(prepare("\u{aa}"), "a");
        assert_eq!(prepare("\u{2168}"), "IX");
        assert_eq!(prepare("a\u{a0}b"), "a b");
        assert_eq!(prepare("u\u{308}"), "\u{fc}");
        // Forbidden, or nothing left: as it is.
        assert_eq!(prepare("\u{85}ä"), "\u{85}ä");
        assert_eq!(prepare("\u{ad}"), "\u{ad}");
    }

    #[test]
    fn debug_shows_the_mechanism_only() {
        let plain = exchange(Mechanism::Plain, password(), "");
        assert_eq!(format!("{plain:?}"), "Exchange(PLAIN)");
    }
}
