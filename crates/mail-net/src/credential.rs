//! Who signs in, and with what.

use std::fmt;

use secrecy::{ExposeSecret, SecretString};

/// The longest user name, password or token; an OAuth token of a few kilobytes is ordinary.
const MAX_LEN: usize = 16 * 1024;

/// A user name, password or token that no sign-in can carry: empty, longer than 16 KB, or with a
/// NUL or a line break in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the user name or password cannot be used")]
pub struct UnusableCredential;

/// What signs one account in. `Debug` shows neither the user nor the secret.
#[derive(Clone)]
pub enum Credential {
    /// A password or an app password.
    Password {
        /// The user name, often the address.
        user: String,
        /// The password.
        password: SecretString,
    },
    /// An OAuth access token.
    Bearer {
        /// The user name, the address.
        user: String,
        /// The access token.
        token: SecretString,
    },
}

impl Credential {
    /// A user name and a password.
    ///
    /// # Errors
    ///
    /// [`UnusableCredential`] when either is empty, too long, or has a NUL or a line break.
    pub fn password(user: &str, password: SecretString) -> Result<Self, UnusableCredential> {
        check(user)?;
        check(password.expose_secret())?;
        Ok(Self::Password {
            user: user.to_owned(),
            password,
        })
    }

    /// A user name and an OAuth access token.
    ///
    /// # Errors
    ///
    /// [`UnusableCredential`], as for a password; a token is visible ASCII besides.
    pub fn bearer(user: &str, token: SecretString) -> Result<Self, UnusableCredential> {
        check(user)?;
        // XOAUTH2 has no way to write a control character inside a user name.
        if user.chars().any(char::is_control) {
            return Err(UnusableCredential);
        }
        check(token.expose_secret())?;
        if !token.expose_secret().bytes().all(|b| b.is_ascii_graphic()) {
            return Err(UnusableCredential);
        }
        Ok(Self::Bearer {
            user: user.to_owned(),
            token,
        })
    }

    /// The user name.
    #[must_use]
    pub fn user(&self) -> &str {
        match self {
            Self::Password { user, .. } | Self::Bearer { user, .. } => user,
        }
    }
}

fn check(text: &str) -> Result<(), UnusableCredential> {
    let unusable = text.is_empty()
        || text.len() > MAX_LEN
        || text.bytes().any(|b| matches!(b, 0 | b'\r' | b'\n'));
    if unusable {
        Err(UnusableCredential)
    } else {
        Ok(())
    }
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Password { .. } => "Password([hidden])",
            Self::Bearer { .. } => "Bearer([hidden])",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusable_credentials_are_refused() {
        for (user, password) in [
            ("", "x"),
            ("a", ""),
            ("a\0", "x"),
            ("a", "x\ny"),
            ("a\r", "x"),
        ] {
            assert!(Credential::password(user, password.into()).is_err());
            assert!(Credential::bearer(user, password.into()).is_err());
        }
        assert!(Credential::password("a", "x".repeat(MAX_LEN + 1).into()).is_err());
        assert!(Credential::bearer("a", "tök".into()).is_err());
        assert!(Credential::bearer("a", "a b".into()).is_err());
        assert!(Credential::bearer("a\u{1}auth=x", "t".into()).is_err());
        assert!(Credential::password("a", "pä ss".into()).is_ok());
    }

    #[test]
    fn debug_hides_everything() {
        let password = Credential::password("ann@example.org", "hunter2".into()).unwrap();
        let bearer = Credential::bearer("ann@example.org", "ya29.token".into()).unwrap();
        assert_eq!(
            format!("{password:?} {bearer:?}"),
            "Password([hidden]) Bearer([hidden])"
        );
        assert_eq!(password.user(), "ann@example.org");
        assert_eq!(bearer.user(), "ann@example.org");
    }
}
