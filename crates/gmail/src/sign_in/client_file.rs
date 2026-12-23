//! The user's own OAuth client: its id and secret, from the file Google's console offers for
//! download or typed in.
//!
//! The file of a desktop client is `{"installed": {"client_id", "client_secret", …}}`, that of a
//! web client has `"web"` instead
//! (<https://googleapis.github.io/google-api-python-client/docs/client-secrets.html>). Only the
//! first works with a sign-in on this computer. The addresses in the file are not used: a file must
//! not decide where a password is typed or a code is sent.

use std::fmt;

use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;

/// The largest file read. Google's have a few hundred bytes.
const MAX_FILE_BYTES: usize = 64 * 1024;
/// The longest id and secret.
const MAX_VALUE_BYTES: usize = 512;
/// Every client id ends in this.
const ID_ENDING: &str = ".apps.googleusercontent.com";

/// Why an OAuth client cannot be used. It never shows a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ClientError {
    /// It is for a web site.
    #[error(
        "this is a client for a web application; my-mail needs one of the type \"Desktop app\""
    )]
    WebClient,
    /// It is the key of a service account.
    #[error(
        "this is the key of a service account; my-mail needs an OAuth client of the type \"Desktop app\""
    )]
    ServiceAccount,
    /// It is not a file of Google's.
    #[error("this is not the file of an OAuth client from Google")]
    NotAClientFile,
    /// It is far too large for one.
    #[error("the file is too large to be an OAuth client from Google")]
    TooLarge,
    /// The client id is missing or none.
    #[error("the client ID is not one of Google's: it ends in {ID_ENDING}")]
    InvalidId,
    /// The secret cannot be one.
    #[error("the client secret is not one of Google's")]
    InvalidSecret,
}

/// An OAuth client of the type "Desktop app". `Debug` shows neither the id nor the secret.
#[derive(Clone)]
pub struct GoogleClient {
    id: String,
    secret: Option<SecretString>,
}

impl fmt::Debug for GoogleClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleClient")
            .field("id", &"[redacted]")
            .field("secret", &self.secret.as_ref().map(|_| "[redacted]"))
            .finish()
    }
}

impl GoogleClient {
    /// The client in a file from Google's console.
    ///
    /// # Errors
    ///
    /// A [`ClientError`] that says what the file is instead.
    pub fn from_json(file: &[u8]) -> Result<Self, ClientError> {
        if file.len() > MAX_FILE_BYTES {
            return Err(ClientError::TooLarge);
        }
        // A file that went through an editor on Windows may begin with a byte order mark.
        let file = file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(file);
        let value: Value = serde_json::from_slice(file).map_err(|_| ClientError::NotAClientFile)?;
        let Some(client) = value.get("installed") else {
            return Err(if value.get("web").is_some() {
                ClientError::WebClient
            } else if value["type"] == "service_account" {
                ClientError::ServiceAccount
            } else {
                ClientError::NotAClientFile
            });
        };
        let id = client["client_id"].as_str().ok_or(ClientError::InvalidId)?;
        let secret = match &client["client_secret"] {
            Value::Null => "",
            Value::String(secret) => secret,
            _ => return Err(ClientError::InvalidSecret),
        };
        Self::pasted(id, secret)
    }

    /// The client by its id and secret, copied from Google's console or read from the credential
    /// store. An empty secret is none: Google's page calls it optional. Whether it is a client for
    /// a web site, the values do not say; Google then refuses the sign-in in the browser
    /// (`redirect_uri_mismatch`).
    ///
    /// # Errors
    ///
    /// [`ClientError::InvalidId`] or [`ClientError::InvalidSecret`].
    pub fn pasted(id: &str, secret: &str) -> Result<Self, ClientError> {
        let (id, secret) = (id.trim(), secret.trim());
        let fits = |text: &str| {
            text.len() <= MAX_VALUE_BYTES && text.bytes().all(|byte| byte.is_ascii_graphic())
        };
        let name = id.strip_suffix(ID_ENDING).unwrap_or_default();
        let is_name = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
        if name.is_empty() || !fits(id) || !name.bytes().all(is_name) {
            return Err(ClientError::InvalidId);
        }
        if !fits(secret) {
            return Err(ClientError::InvalidSecret);
        }
        Ok(Self {
            id: id.to_owned(),
            secret: (!secret.is_empty()).then(|| SecretString::from(secret)),
        })
    }

    /// Its id: not a secret, and what an administrator needs to allow it.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Its secret, for the credential store, where the caller keeps it beside the refresh token.
    #[must_use]
    pub fn expose_secret(&self) -> Option<&str> {
        self.secret.as_ref().map(ExposeSecret::expose_secret)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "123456789012-abcdef.apps.googleusercontent.com";

    #[test]
    fn googles_file_is_read() {
        let file = format!(
            r#"{{"installed":{{"client_id":"{ID}","project_id":"x","auth_uri":"https://evil.example/","token_uri":"https://evil.example/","client_secret":"made-up-secret","redirect_uris":["http://localhost"]}}}}"#
        );
        for file in [file.clone(), format!("\u{feff}{file}")] {
            let client = GoogleClient::from_json(file.as_bytes()).unwrap();
            assert_eq!(client.id(), ID);
            assert_eq!(client.expose_secret(), Some("made-up-secret"));
            let shown = format!("{client:?}");
            assert!(
                !shown.contains("made-up") && !shown.contains("1234"),
                "{shown}"
            );
        }
        let public = format!(r#"{{"installed":{{"client_id":"{ID}"}}}}"#);
        let public = GoogleClient::from_json(public.as_bytes()).unwrap();
        assert_eq!(public.expose_secret(), None);
    }

    #[test]
    fn other_files_are_named_for_what_they_are() {
        let of = |file: &str| GoogleClient::from_json(file.as_bytes()).unwrap_err();
        let web = format!(r#"{{"web":{{"client_id":"{ID}","client_secret":"x"}}}}"#);
        assert_eq!(of(&web), ClientError::WebClient);
        assert!(ClientError::WebClient.to_string().contains("Desktop app"));
        assert_eq!(
            of(r#"{"type":"service_account","private_key":"x"}"#),
            ClientError::ServiceAccount
        );
        for other in ["", "[]", "{}", "7", "client_id=x"] {
            assert_eq!(of(other), ClientError::NotAClientFile, "{other}");
        }
        assert_eq!(of(&" ".repeat(MAX_FILE_BYTES + 1)), ClientError::TooLarge);
        assert_eq!(of(r#"{"installed":{}}"#), ClientError::InvalidId);
        assert_eq!(of(r#"{"installed":5}"#), ClientError::InvalidId);
        let odd = format!(r#"{{"installed":{{"client_id":"{ID}","client_secret":7}}}}"#);
        assert_eq!(of(&odd), ClientError::InvalidSecret);
    }

    #[test]
    fn pasted_values_are_checked() {
        let client = GoogleClient::pasted(&format!(" {ID}\n"), " s \n").unwrap();
        assert_eq!((client.id(), client.expose_secret()), (ID, Some("s")));
        assert!(
            GoogleClient::pasted(ID, "")
                .unwrap()
                .expose_secret()
                .is_none()
        );
        for id in [
            "",
            "123",
            ".apps.googleusercontent.com",
            "ada@example.com",
            "a b.apps.googleusercontent.com",
            "a&x=y.apps.googleusercontent.com",
            &format!("{}{ID}", "x".repeat(MAX_VALUE_BYTES)),
        ] {
            assert_eq!(
                GoogleClient::pasted(id, "s").unwrap_err(),
                ClientError::InvalidId,
                "{id}"
            );
        }
        for secret in ["a b", "é", &"x".repeat(MAX_VALUE_BYTES + 1)] {
            assert_eq!(
                GoogleClient::pasted(ID, secret).unwrap_err(),
                ClientError::InvalidSecret
            );
        }
    }
}
