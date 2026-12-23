//! The permissions my-mail asks Google for.
//!
//! A crate for the calendar or for contacts names its own with [`Scope::new`]; the sign-in serves
//! them all.

use std::collections::BTreeSet;
use std::fmt;

/// One permission, by the address Google gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Scope(&'static str);

impl Scope {
    /// The permission Google writes so. It is part of the program, never something read from
    /// outside.
    #[must_use]
    pub const fn new(scope: &'static str) -> Self {
        Self(scope)
    }

    /// As Google writes it.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        self.0
    }
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

/// Reading, sending, labels, the bin: everything but deleting for good
/// (<https://developers.google.com/workspace/gmail/api/auth/scopes>). Without it there is no mail.
pub const GMAIL: Scope = Scope::new("https://www.googleapis.com/auth/gmail.modify");
/// Writing the automatic reply and the filters.
pub const GMAIL_SETTINGS: Scope =
    Scope::new("https://www.googleapis.com/auth/gmail.settings.basic");
/// Who signed in (`sub`).
pub const OPENID: Scope = Scope::new("openid");
/// The account's address.
pub const EMAIL: Scope = Scope::new("email");
/// The account's name.
pub const PROFILE: Scope = Scope::new("profile");

/// The permissions the user granted: they can untick single ones.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrantedScopes(BTreeSet<String>);

impl GrantedScopes {
    /// From the `scope` of a token's answer, or what was kept of it.
    #[must_use]
    pub fn new(list: &str) -> Self {
        Self(
            list.split_ascii_whitespace()
                .take(200)
                // Google answers with the long form of these two.
                .map(|scope| match scope {
                    "https://www.googleapis.com/auth/userinfo.email" => EMAIL.0,
                    "https://www.googleapis.com/auth/userinfo.profile" => PROFILE.0,
                    other => other,
                })
                .map(str::to_owned)
                .collect(),
        )
    }

    /// Whether this one is among them.
    #[must_use]
    pub fn has(&self, scope: Scope) -> bool {
        self.0.contains(scope.0)
    }

    /// As one line, to be kept.
    #[must_use]
    pub fn to_line(&self) -> String {
        self.0
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn granted_scopes_are_read_in_either_form() {
        let granted = GrantedScopes::new(
            "openid https://www.googleapis.com/auth/userinfo.email  https://www.googleapis.com/auth/gmail.modify",
        );
        assert!(granted.has(OPENID) && granted.has(EMAIL) && granted.has(GMAIL));
        assert!(!granted.has(PROFILE) && !granted.has(GMAIL_SETTINGS));
        assert_eq!(GrantedScopes::new(&granted.to_line()), granted);
        assert!(!GrantedScopes::new("").has(GMAIL));
    }
}
