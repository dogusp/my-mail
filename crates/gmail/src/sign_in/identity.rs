//! Who signed in, from the claims of the ID token.
//!
//! Its signature is not checked and need not be: my-mail is "communicating directly with Google
//! over an intermediary-free HTTPS channel"
//! (<https://developers.google.com/identity/openid-connect/openid-connect#validatinganidtoken>;
//! crates/auth has the reasoning at length). What is checked is that Google issued it to this
//! client. It only names the account, it opens nothing.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use my_mail_model::EmailAddress;
use serde_json::Value;

use super::SignInError;
use super::client_file::GoogleClient;
use crate::text;

/// The largest ID token read.
const MAX_TOKEN_BYTES: usize = 64 * 1024;
/// "Maximum length of 255 case-sensitive ASCII characters."
const MAX_SUBJECT_BYTES: usize = 255;
/// The longest name kept, in characters.
const MAX_NAME_CHARS: usize = 256;

/// A Google account. `Debug` shows only its id.
#[derive(Clone, PartialEq, Eq)]
pub struct GoogleAccount {
    /// `sub`: "unique among all Google Accounts and never reused". Tell accounts apart by this
    /// alone: an address can change.
    pub subject: String,
    /// Its address, as it is today.
    pub address: Option<EmailAddress>,
    /// The person's name.
    pub name: Option<String>,
    /// The Google Workspace domain (`hd`), when it belongs to one.
    pub domain: Option<String>,
}

impl fmt::Debug for GoogleAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleAccount")
            .field("subject", &self.subject)
            .field("is_workspace", &self.domain.is_some())
            .finish_non_exhaustive()
    }
}

pub(crate) fn read(id_token: &str, client: &GoogleClient) -> Result<GoogleAccount, SignInError> {
    let bad = SignInError::InvalidIdToken;
    if id_token.len() > MAX_TOKEN_BYTES {
        return Err(bad("the ID token is too large"));
    }
    let mut parts = id_token.split('.');
    let (Some(_), Some(claims), Some(_), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(bad("the ID token is not a signed JWT"));
    };
    let claims: Value = URL_SAFE_NO_PAD
        .decode(claims.trim_end_matches('='))
        .ok()
        .and_then(|claims| serde_json::from_slice(&claims).ok())
        .ok_or(bad("the ID token's claims cannot be read"))?;
    if !matches!(
        claims["iss"].as_str(),
        Some("https://accounts.google.com" | "accounts.google.com")
    ) {
        return Err(bad("the ID token is not Google's"));
    }
    let ours = |audience: &Value| audience.as_str() == Some(client.id());
    let audience = &claims["aud"];
    if !ours(audience) && !audience.as_array().is_some_and(|all| all.iter().any(ours)) {
        return Err(bad("the ID token is for another app"));
    }
    let line = |claim: &str| {
        claims[claim]
            .as_str()
            .and_then(|value| text::display_value(value, MAX_NAME_CHARS))
    };
    Ok(GoogleAccount {
        subject: claims["sub"]
            .as_str()
            .and_then(|subject| text::identifier(subject, MAX_SUBJECT_BYTES))
            .ok_or(bad("the ID token does not name the account"))?,
        address: claims["email"]
            .as_str()
            .and_then(|address| address.parse().ok()),
        name: line("name"),
        domain: line("hd"),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ID: &str = "1-a.apps.googleusercontent.com";

    fn token(claims: &Value) -> String {
        format!("e30.{}.c2ln", URL_SAFE_NO_PAD.encode(claims.to_string()))
    }

    fn of(claims: &Value) -> Result<GoogleAccount, SignInError> {
        read(&token(claims), &GoogleClient::pasted(ID, "").unwrap())
    }

    #[test]
    fn the_account_is_named_by_its_subject() {
        let account = of(&json!({
            "iss": "https://accounts.google.com", "aud": ID, "sub": "110169484474386276334",
            "email": "ada@example.com", "name": "Ada\u{202e} L", "hd": "example.com",
        }))
        .unwrap();
        assert_eq!(account.subject, "110169484474386276334");
        assert_eq!(
            account.address.as_ref().unwrap().as_str(),
            "ada@example.com"
        );
        assert_eq!(account.name.as_deref(), Some("Ada L"));
        assert_eq!(account.domain.as_deref(), Some("example.com"));
        let shown = format!("{account:?}");
        assert!(
            !shown.contains("Ada") && !shown.contains("example"),
            "{shown}"
        );
        let bare =
            of(&json!({"iss": "accounts.google.com", "aud": ["x", ID], "sub": "1"})).unwrap();
        assert_eq!((bare.address, bare.name, bare.domain), (None, None, None));
    }

    #[test]
    fn another_token_is_refused() {
        let good = json!({"iss": "accounts.google.com", "aud": ID, "sub": "1"});
        for (claim, value) in [
            ("iss", json!("https://accounts.google.com.example")),
            ("iss", Value::Null),
            ("aud", json!("2-b.apps.googleusercontent.com")),
            ("aud", json!([])),
            ("sub", json!("")),
            ("sub", json!(7)),
            ("sub", json!("x".repeat(256))),
        ] {
            let mut claims = good.clone();
            claims[claim] = value;
            assert!(of(&claims).is_err(), "{claims}");
        }
        let client = GoogleClient::pasted(ID, "").unwrap();
        for bad in [
            "",
            "a.b",
            "a.b.c.d",
            "a.!.c",
            "a.e30x.c",
            &"x".repeat(MAX_TOKEN_BYTES + 1),
        ] {
            assert!(read(bad, &client).is_err());
        }
    }
}
