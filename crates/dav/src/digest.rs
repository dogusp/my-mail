//! The two ways a password is shown to a server: as it is (Basic) and as a digest (RFC 7616), which some servers want
//! alone. Both only ever over TLS.

use std::fmt::Write as _;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use md5::Md5;
use my_mail_net::Credential;
use reqwest::header::{HeaderMap, HeaderValue, WWW_AUTHENTICATE};
use secrecy::ExposeSecret as _;
use sha2::{Digest as _, Sha256};

/// How a server wants to be signed in to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Algorithm {
    Md5,
    Sha256,
}

/// What a server asked for with its `401`.
#[derive(Clone)]
pub(crate) struct Challenge {
    algorithm: Algorithm,
    /// The name of the algorithm as the server wrote it, if it did.
    algorithm_name: Option<String>,
    realm: String,
    nonce: String,
    opaque: Option<String>,
    has_qop: bool,
    /// How often the nonce was used.
    count: u32,
    pub(crate) is_stale: bool,
}

/// What the ways a server offers mean for us.
pub(crate) enum Offer {
    /// It takes the password as it is, or says nothing of how it takes one.
    Basic,
    Digest(Box<Challenge>),
    /// It takes a token.
    Bearer,
    /// Something my-mail doesn't know.
    Other,
}

/// Reads the ways a `401` names. Basic comes first: over TLS a digest protects nothing more.
pub(crate) fn offer(headers: &HeaderMap) -> Offer {
    let mut digest: Option<Challenge> = None;
    let mut has_bearer = false;
    let mut has_any = false;
    for value in headers.get_all(WWW_AUTHENTICATE) {
        let text = String::from_utf8_lossy(value.as_bytes());
        for (scheme, parameters) in challenges(&text) {
            has_any = true;
            if scheme.eq_ignore_ascii_case("basic") {
                return Offer::Basic;
            }
            has_bearer |= scheme.eq_ignore_ascii_case("bearer");
            if scheme.eq_ignore_ascii_case("digest")
                && let Some(found) = Challenge::read(&parameters)
                && digest
                    .as_ref()
                    .is_none_or(|known| known.algorithm == Algorithm::Md5)
            {
                digest = Some(found);
            }
        }
    }
    match digest {
        Some(challenge) => Offer::Digest(Box::new(challenge)),
        None if has_bearer => Offer::Bearer,
        None if has_any => Offer::Other,
        None => Offer::Basic,
    }
}

type Parameters = Vec<(String, String)>;

/// Takes `Digest realm="a, b", nonce=x, Basic realm=y` apart.
fn challenges(text: &str) -> Vec<(String, Parameters)> {
    let mut found: Vec<(String, Parameters)> = Vec::new();
    let mut rest = text;
    while found.len() < 10 {
        rest = rest.trim_start_matches([' ', '\t', ',']);
        let end = rest.find([' ', '\t', ',', '=']).unwrap_or(rest.len());
        if end == 0 {
            // A stray `=`: nothing after it can be told apart.
            break;
        }
        let (word, after) = rest.split_at(end);
        let after = after.trim_start_matches([' ', '\t']);
        let Some(value) = after.strip_prefix('=') else {
            found.push((word.to_owned(), Vec::new()));
            rest = after;
            continue;
        };
        let value = value.trim_start_matches([' ', '\t']);
        let (value, after) = if let Some(quoted) = value.strip_prefix('"') {
            unquote(quoted)
        } else {
            let end = value.find([',', ' ', '\t']).unwrap_or(value.len());
            (value[..end].to_owned(), &value[end..])
        };
        rest = after;
        if let Some((_, parameters)) = found.last_mut()
            && parameters.len() < 20
        {
            parameters.push((word.to_ascii_lowercase(), value));
        }
    }
    found
}

fn unquote(text: &str) -> (String, &str) {
    let mut value = String::new();
    let mut letters = text.char_indices();
    while let Some((at, letter)) = letters.next() {
        match letter {
            '"' => return (value, &text[at + 1..]),
            '\\' => value.extend(letters.next().map(|(_, letter)| letter)),
            _ => value.push(letter),
        }
    }
    (value, "")
}

impl Challenge {
    fn read(parameters: &Parameters) -> Option<Self> {
        let get = |name: &str| {
            parameters
                .iter()
                .find_map(|(known, value)| (known == name).then(|| value.clone()))
        };
        let algorithm_name = get("algorithm");
        let algorithm = match algorithm_name.as_deref() {
            None => Algorithm::Md5,
            Some(name) if name.eq_ignore_ascii_case("MD5") => Algorithm::Md5,
            Some(name) if name.eq_ignore_ascii_case("SHA-256") => Algorithm::Sha256,
            Some(_) => return None,
        };
        // `auth-int` signs the content too; no server asks for it alone.
        let has_qop = match get("qop") {
            None => false,
            Some(ways) => {
                if !ways
                    .split(',')
                    .any(|way| way.trim().eq_ignore_ascii_case("auth"))
                {
                    return None;
                }
                true
            }
        };
        Some(Self {
            algorithm,
            algorithm_name,
            realm: get("realm")?,
            nonce: get("nonce")?,
            opaque: get("opaque"),
            has_qop,
            count: 0,
            is_stale: get("stale").is_some_and(|stale| stale.eq_ignore_ascii_case("true")),
        })
    }

    /// The header for one request. `path` is its path with the query, `nonce` a word of ours.
    pub(crate) fn answer(
        &mut self,
        user: &str,
        password: &str,
        method: &str,
        path: &str,
        own: &str,
    ) -> Option<HeaderValue> {
        self.count = self.count.saturating_add(1);
        let count = format!("{:08x}", self.count);
        let secret = self.hash(&format!("{user}:{}:{password}", self.realm));
        let what = self.hash(&format!("{method}:{path}"));
        let response = if self.has_qop {
            self.hash(&format!(
                "{secret}:{}:{count}:{own}:auth:{what}",
                self.nonce
            ))
        } else {
            self.hash(&format!("{secret}:{}:{what}", self.nonce))
        };
        let quote = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
        let mut header = format!(
            "Digest username=\"{}\", realm=\"{}\", nonce=\"{}\", uri=\"{path}\", response=\"{response}\"",
            quote(user),
            quote(&self.realm),
            quote(&self.nonce),
        );
        if let Some(name) = &self.algorithm_name {
            let _ = write!(header, ", algorithm={name}");
        }
        if let Some(opaque) = &self.opaque {
            let _ = write!(header, ", opaque=\"{}\"", quote(opaque));
        }
        if self.has_qop {
            let _ = write!(header, ", qop=auth, nc={count}, cnonce=\"{own}\"");
        }
        sensitive(&header)
    }

    fn hash(&self, text: &str) -> String {
        match self.algorithm {
            Algorithm::Md5 => hex(&Md5::digest(text)),
            Algorithm::Sha256 => hex(&Sha256::digest(text)),
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

/// The header for a password as it is, or a token.
pub(crate) fn plain(credential: &Credential) -> Option<HeaderValue> {
    match credential {
        Credential::Password { user, password } => {
            let both = format!("{user}:{}", password.expose_secret());
            sensitive(&format!("Basic {}", BASE64.encode(both)))
        }
        Credential::Bearer { token, .. } => sensitive(&format!("Bearer {}", token.expose_secret())),
    }
}

/// Marked, so that no `Debug` shows it and HTTP/2 does not keep it in its table.
fn sensitive(text: &str) -> Option<HeaderValue> {
    let mut value = HeaderValue::from_bytes(text.as_bytes()).ok()?;
    value.set_sensitive(true);
    Some(value)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn headers(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(WWW_AUTHENTICATE, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    fn digest(value: &str) -> Challenge {
        match offer(&headers(&[value])) {
            Offer::Digest(challenge) => *challenge,
            _ => panic!("no digest in {value}"),
        }
    }

    /// The examples of RFC 7616 3.9.1.
    #[test]
    fn the_standards_examples() {
        let ask = |algorithm: &str| {
            format!(
                "Digest realm=\"http-auth@example.org\", qop=\"auth, auth-int\", algorithm={algorithm}, \
                 nonce=\"7ypf/xlj9XXwfDPEoM4URrv/xwf94BcCAzFZH4GiTo0v\", \
                 opaque=\"FQhe/qaU925kfnzjCev0ciny7QMkPqMAFRtzCUYo5tdS\""
            )
        };
        for (algorithm, response) in [
            ("MD5", "8ca523f5e9506fed4657c9700eebdbec"),
            (
                "SHA-256",
                "753927fa0e85d155564e2e272a28d1802ca10daf4496794697cf8db5856cb6c1",
            ),
        ] {
            let mut challenge = digest(&ask(algorithm));
            let header = challenge
                .answer(
                    "Mufasa",
                    "Circle of Life",
                    "GET",
                    "/dir/index.html",
                    "f2/wE4q74E6zIJEtWaHKaf5wv/H5QzzpXusqGemxURZJ",
                )
                .unwrap();
            assert!(header.is_sensitive());
            let text = header.to_str().unwrap();
            assert!(text.contains(&format!("response=\"{response}\"")), "{text}");
            assert!(text.contains("nc=00000001"));
            assert!(text.contains(&format!("algorithm={algorithm}")));
        }
        // Both offered: the better one.
        let both = headers(&[&ask("SHA-256"), &ask("MD5")]);
        let Offer::Digest(challenge) = offer(&both) else {
            panic!("a digest")
        };
        assert_eq!(challenge.algorithm, Algorithm::Sha256);
    }

    #[test]
    fn without_qop_as_of_old() {
        // RFC 2069's form, by its own rule.
        let mut challenge = digest("Digest realm=\"r\", nonce=\"n\"");
        let header = challenge.answer("u", "p", "PUT", "/x", "c").unwrap();
        let text = header.to_str().unwrap();
        let expected = {
            let h = |text: &str| hex(&Md5::digest(text));
            h(&format!("{}:n:{}", h("u:r:p"), h("PUT:/x")))
        };
        assert!(text.contains(&expected) && !text.contains("nc="), "{text}");
    }

    #[test]
    fn ways_are_told_apart() {
        let kind = |values: &[&str]| match offer(&headers(values)) {
            Offer::Basic => "basic",
            Offer::Digest(_) => "digest",
            Offer::Bearer => "bearer",
            Offer::Other => "other",
        };
        assert_eq!(kind(&[]), "basic");
        assert_eq!(kind(&["Basic realm=\"a, b\""]), "basic");
        assert_eq!(
            kind(&["Digest realm=\"a, Basic b\", nonce=\"1\""]),
            "digest"
        );
        assert_eq!(
            kind(&["Digest realm=a, nonce=1, Basic realm=\"x\""]),
            "basic"
        );
        assert_eq!(kind(&["Bearer realm=\"x\", Negotiate"]), "bearer");
        assert_eq!(kind(&["Negotiate"]), "other");
        assert_eq!(
            kind(&["Digest realm=a, nonce=1, algorithm=MD5-sess"]),
            "other"
        );
        assert_eq!(kind(&["Digest realm=a, nonce=1, qop=auth-int"]), "other");
        assert!(digest("Digest realm=a, nonce=1, stale=TRUE").is_stale);
        assert_eq!(digest(r#"Digest realm="a\"b", nonce="1"#).realm, "a\"b");
    }

    #[test]
    fn a_password_is_never_shown() {
        let credential = Credential::password("ann", "käse:1".into()).unwrap();
        let header = plain(&credential).unwrap();
        assert_eq!(format!("{header:?}"), "Sensitive");
        assert_eq!(header.as_bytes(), b"Basic YW5uOmvDpHNlOjE=");
        let token = Credential::bearer("ann", "t0ken".into()).unwrap();
        assert_eq!(plain(&token).unwrap().as_bytes(), b"Bearer t0ken");
    }

    proptest! {
        #[test]
        fn nothing_panics(text in "[ -~]{0,80}") {
            let _ = offer(&headers(&[&text]));
        }
    }
}
