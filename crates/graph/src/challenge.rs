//! The claims challenge of Conditional Access: a `401` whose `WWW-Authenticate` header says
//! `Bearer … error="insufficient_claims", claims="…"`.
//!
//! Microsoft ("Claims challenges, claims requests and client capabilities", and Continuous Access
//! Evaluation): when a policy wants more than the token proves (a revoked session, a new location,
//! a stronger sign-in), the resource refuses the token with this challenge, and the claims must be
//! passed to the next sign-in. A refresh without them gets the same refusal, so the client does
//! not spend one: it reports the refusal with the claims, and the account signs in again.
//!
//! The header follows RFC 7235: challenges (`scheme param=value, …`) separated by commas, values
//! as tokens or quoted strings. Only the `Bearer` challenge's `error` and `claims` are read.

use reqwest::header::{HeaderMap, WWW_AUTHENTICATE};

use crate::text;

/// The longest claims value kept. Microsoft's are a few hundred bytes of base64.
const MAX_CLAIMS_LEN: usize = 8 * 1024;

/// The claims of a Conditional Access challenge in `headers`, if there is one.
pub(crate) fn claims(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(WWW_AUTHENTICATE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(bearer_claims)
}

/// The claims of the `Bearer` challenge in one header value, when its `error` is
/// `insufficient_claims`.
fn bearer_claims(header: &str) -> Option<String> {
    let mut scheme = String::new();
    let mut error = None;
    let mut claims = None;
    let mut found = None;
    for item in Items::new(header) {
        match item {
            Item::Scheme(name) => {
                if let Some(claims) = finish(&scheme, error.take(), claims.take()) {
                    found.get_or_insert(claims);
                }
                scheme = name;
            }
            Item::Param(name, value) if scheme.eq_ignore_ascii_case("bearer") => {
                if name.eq_ignore_ascii_case("error") {
                    error = Some(value);
                } else if name.eq_ignore_ascii_case("claims") {
                    claims = Some(value);
                }
            }
            Item::Param(..) => {}
        }
    }
    found.or_else(|| finish(&scheme, error, claims))
}

fn finish(scheme: &str, error: Option<String>, claims: Option<String>) -> Option<String> {
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    error.filter(|error| error.eq_ignore_ascii_case("insufficient_claims"))?;
    claims.and_then(|claims| text::identifier(&claims, MAX_CLAIMS_LEN))
}

/// What the header holds, in order.
#[derive(Debug, PartialEq, Eq)]
enum Item {
    /// The start of a challenge.
    Scheme(String),
    /// One of its parameters, the value unquoted.
    Param(String, String),
}

/// The items of a `WWW-Authenticate` value.
struct Items<'a> {
    rest: &'a str,
}

impl<'a> Items<'a> {
    fn new(header: &'a str) -> Self {
        Self { rest: header }
    }

    /// A token (RFC 7230's `tchar`s).
    fn token(&mut self) -> &'a str {
        let end = self
            .rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)))
            .unwrap_or(self.rest.len());
        let (token, rest) = self.rest.split_at(end);
        self.rest = rest;
        token
    }

    /// A quoted string after its opening quote, with `\` escapes; it ends at the closing quote
    /// or at the end of the header.
    fn quoted(&mut self) -> String {
        let mut value = String::new();
        let mut chars = self.rest.char_indices();
        while let Some((at, c)) = chars.next() {
            match c {
                '"' => {
                    self.rest = &self.rest[at + 1..];
                    return value;
                }
                '\\' => {
                    if let Some((_, escaped)) = chars.next() {
                        value.push(escaped);
                    }
                }
                c => value.push(c),
            }
        }
        self.rest = "";
        value
    }
}

impl Iterator for Items<'_> {
    type Item = Item;

    fn next(&mut self) -> Option<Item> {
        loop {
            self.rest = self.rest.trim_start_matches([' ', '\t', ',']);
            if self.rest.is_empty() {
                return None;
            }
            let name = self.token();
            if name.is_empty() {
                // Not a token: skip the character.
                let mut chars = self.rest.chars();
                chars.next();
                self.rest = chars.as_str();
                continue;
            }
            let after = self.rest.trim_start_matches([' ', '\t']);
            if let Some(value) = after.strip_prefix('=') {
                // `name=value`, or the `=` padding of a token68 (`Basic abc==`).
                let value = value.trim_start_matches([' ', '\t']);
                self.rest = value;
                let value = if let Some(quoted) = value.strip_prefix('"') {
                    self.rest = quoted;
                    self.quoted()
                } else {
                    self.token().to_owned()
                };
                return Some(Item::Param(name.to_owned(), value));
            }
            return Some(Item::Scheme(name.to_owned()));
        }
    }
}

#[cfg(test)]
mod tests {
    use reqwest::header::HeaderValue;

    use super::*;

    /// Microsoft's example of a Continuous Access Evaluation challenge.
    const CAE: &str = r#"Bearer realm="", authorization_uri="https://login.microsoftonline.com/common/oauth2/authorize", client_id="00000003-0000-0000-c000-000000000000", error="insufficient_claims", claims="eyJhY2Nlc3NfdG9rZW4iOnsibmJmIjp7ImVzc2VudGlhbCI6dHJ1ZSwgInZhbHVlIjoiMTYwNDEwNjY1MSJ9fX0=""#;
    const CLAIMS: &str =
        "eyJhY2Nlc3NfdG9rZW4iOnsibmJmIjp7ImVzc2VudGlhbCI6dHJ1ZSwgInZhbHVlIjoiMTYwNDEwNjY1MSJ9fX0=";

    fn headers(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for value in values {
            headers.append(WWW_AUTHENTICATE, HeaderValue::from_str(value).unwrap());
        }
        headers
    }

    #[test]
    fn a_claims_challenge_is_read() {
        assert_eq!(claims(&headers(&[CAE])).as_deref(), Some(CLAIMS));
        // Among other challenges, in its own header or the same one, in any case.
        assert_eq!(
            claims(&headers(&["Basic realm=\"x\"", CAE])).as_deref(),
            Some(CLAIMS)
        );
        let combined = format!(
            "Basic abc==, {}, Negotiate",
            CAE.replace("Bearer", "bearer")
        );
        assert_eq!(claims(&headers(&[&combined])).as_deref(), Some(CLAIMS));
        // Unquoted values and escapes.
        assert_eq!(
            claims(&headers(&[
                r#"Bearer error=insufficient_claims, claims="a\"b""#
            ]))
            .as_deref(),
            Some("a\"b")
        );
        assert_eq!(
            claims(&headers(&[
                "Bearer claims=abc,error=\"INSUFFICIENT_CLAIMS\""
            ]))
            .as_deref(),
            Some("abc")
        );
    }

    #[test]
    fn anything_else_is_no_claims_challenge() {
        for value in [
            "",
            "Bearer",
            r#"Bearer realm="", error="invalid_token""#,
            r#"Bearer error="invalid_token", claims="abc""#,
            r#"Bearer error="insufficient_claims""#,
            r#"Bearer error="insufficient_claims", claims="""#,
            r#"Bearer error="insufficient_claims", claims="a b""#,
            r#"Basic error="insufficient_claims", claims="abc""#,
            r#"Basic error="insufficient_claims", claims="abc", Bearer realm="""#,
            r#"Bearer error="insufficient_claims", claims="abc"#,
            "=,=,\"\"\"",
        ] {
            let expected = (value == r#"Bearer error="insufficient_claims", claims="abc"#)
                .then(|| "abc".to_owned());
            assert_eq!(claims(&headers(&[value])), expected, "{value}");
        }
        assert_eq!(claims(&HeaderMap::new()), None);
        let mut odd = HeaderMap::new();
        odd.insert(
            WWW_AUTHENTICATE,
            HeaderValue::from_bytes(b"Bearer error=\"insufficient_claims\", claims=\"\xff\"")
                .unwrap(),
        );
        assert_eq!(claims(&odd), None);
        let long = format!(
            r#"Bearer error="insufficient_claims", claims="{}""#,
            "a".repeat(MAX_CLAIMS_LEN + 1)
        );
        assert_eq!(claims(&headers(&[&long])), None);
    }

    #[test]
    fn the_items_are_read_in_order() {
        let items: Vec<Item> = Items::new(r#"Basic abc==, Bearer a="1\\", b=2 ,"#).collect();
        assert_eq!(
            items,
            [
                Item::Scheme("Basic".to_owned()),
                // A token68's padding reads as an empty parameter; only Bearer's are used.
                Item::Param("abc".to_owned(), String::new()),
                Item::Scheme("Bearer".to_owned()),
                Item::Param("a".to_owned(), "1\\".to_owned()),
                Item::Param("b".to_owned(), "2".to_owned()),
            ]
        );
    }
}
