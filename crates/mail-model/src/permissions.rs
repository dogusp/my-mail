//! The permissions an account granted (OAuth 2.0 scopes), as they are kept to know what still has to be asked for.

use std::collections::BTreeSet;

/// The longest name of a permission.
pub const MAX_PERMISSION_LEN: usize = 256;
/// The most permissions that are kept.
const MAX_PERMISSIONS: usize = 200;

/// The names of the permissions that were granted, as the provider writes them. None at all means that nobody knows: an account
/// without any permission cannot be signed in to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Permissions(BTreeSet<String>);

impl Permissions {
    /// From the `scope` of a token's answer: names with spaces between. What cannot be the name of a permission (RFC 6749
    /// 3.3) is left out, and so asked for again.
    #[must_use]
    pub fn new(list: &str) -> Self {
        Self(
            list.split_ascii_whitespace()
                .filter(|name| {
                    name.len() <= MAX_PERMISSION_LEN
                        && name
                            .bytes()
                            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'"' | b'\\'))
                })
                .take(MAX_PERMISSIONS)
                .map(str::to_owned)
                .collect(),
        )
    }

    /// Whether this one is among them, written the same way.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.0.contains(name)
    }

    /// Whether none is known.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Each of them, sorted.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    /// As one line with spaces between, as [`Self::new`] reads it.
    #[must_use]
    pub fn to_line(&self) -> String {
        self.iter().collect::<Vec<_>>().join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_comes_back_sorted_and_once() {
        let granted = Permissions::new("  Mail.Send openid\nhttps://example.com/auth/mail openid");
        assert_eq!(
            granted.to_line(),
            "Mail.Send https://example.com/auth/mail openid"
        );
        assert_eq!(Permissions::new(&granted.to_line()), granted);
        assert!(granted.has("Mail.Send") && !granted.has("mail.send"));
        assert!(Permissions::new(" ").is_empty() && !granted.is_empty());
    }

    #[test]
    fn what_is_no_name_is_left_out() {
        let long = "a".repeat(MAX_PERMISSION_LEN);
        let granted = Permissions::new(&format!("a\"b c\\d \u{e9} e\u{7}f {long} {long}a good"));
        assert_eq!(granted.iter().collect::<Vec<_>>(), [long.as_str(), "good"]);
        let many: Vec<String> = (0..500).map(|number| number.to_string()).collect();
        assert_eq!(
            Permissions::new(&many.join(" ")).iter().count(),
            MAX_PERMISSIONS
        );
    }
}
