//! The address an account is added with, and names on the internet.

use std::fmt;

use my_mail_model::{EmailAddress, ParseAddressError};
use my_mail_net::Host;

/// Why an address cannot be looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AddressProblem {
    /// The end is missing: no `@`, nothing behind it, or a name without a dot (`alex@example`).
    #[error("the end of the address is missing")]
    NoEnding,
    /// It is no address.
    #[error(transparent)]
    Invalid(ParseAddressError),
}

/// A domain name in its ASCII form (`xn--…` for letters outside ASCII), with at least one dot.
///
/// `Debug` does not show it: with a small domain it names a person.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Domain(String);

impl Domain {
    /// Reads a domain; `None` when it is an address, has no dot or is no name at all.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let host = Host::new(text).ok()?;
        (host.address().is_none() && host.as_str().contains('.'))
            .then(|| Self(host.as_str().to_owned()))
    }

    /// The ASCII form. Shown to the user as it is, so that look-alike letters are seen.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The part somebody registered: `example.co.uk` of `mail.example.co.uk`.
    #[must_use]
    pub fn registrable(&self) -> &str {
        registrable(&self.0)
    }
}

impl fmt::Debug for Domain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[domain]")
    }
}

/// The registrable part of a host name; the whole of it when it has none (an address, a suffix).
fn registrable(name: &str) -> &str {
    psl::domain_str(name).unwrap_or(name)
}

/// A host in two parts, for a card that shows it with its registrable domain emphasised:
/// `("imap.", "example.net")`. An address is all in the second.
#[must_use]
pub fn split_host(host: &Host) -> (&str, &str) {
    let name = host.as_str();
    let domain = if host.address().is_some() {
        name
    } else {
        registrable(name)
    };
    name.split_at(name.len() - domain.len())
}

/// Whether two hosts belong to the same registrable domain.
pub(crate) fn same_domain(a: &Host, b: &Host) -> bool {
    a.address().is_none() && b.address().is_none() && split_host(a).1 == split_host(b).1
}

/// A mail address and the ASCII form of its domain. `Debug` shows neither.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    email: EmailAddress,
    domain: Domain,
}

impl Address {
    /// Reads what the user typed.
    ///
    /// # Errors
    ///
    /// [`AddressProblem`], for the line under the field.
    pub fn new(text: &str) -> Result<Self, AddressProblem> {
        let email: EmailAddress = text.parse().map_err(|error| match error {
            ParseAddressError::NoAtSign | ParseAddressError::EmptyDomain => {
                AddressProblem::NoEnding
            }
            other => AddressProblem::Invalid(other),
        })?;
        if !email.domain().contains('.') {
            return Err(AddressProblem::NoEnding);
        }
        let domain = Domain::new(email.domain())
            .ok_or(AddressProblem::Invalid(ParseAddressError::InvalidDomain))?;
        Ok(Self { email, domain })
    }

    /// The address as typed.
    #[must_use]
    pub fn email(&self) -> &EmailAddress {
        &self.email
    }

    /// Its domain.
    #[must_use]
    pub fn domain(&self) -> &Domain {
        &self.domain
    }

    /// The address with its domain in ASCII, as servers know their users.
    #[must_use]
    pub fn for_sign_in(&self) -> String {
        format!("{}@{}", self.email.local_part(), self.domain.as_str())
    }

    /// Fills in the user name of a settings file: `%EMAILADDRESS%`, `%EMAILLOCALPART%` and
    /// `%EMAILDOMAIN%`. `None` when it wants something else that only the user knows, or is none.
    pub(crate) fn fill(&self, template: &str) -> Option<String> {
        let mut filled = String::new();
        let mut rest = template.trim();
        while let Some((before, after)) = rest.split_once('%') {
            filled.push_str(before);
            let (name, after) = after.split_once('%')?;
            match name {
                "EMAILADDRESS" => filled.push_str(&self.for_sign_in()),
                "EMAILLOCALPART" => filled.push_str(self.email.local_part()),
                "EMAILDOMAIN" => filled.push_str(self.domain.as_str()),
                _ => return None,
            }
            rest = after;
        }
        filled.push_str(rest);
        let usable = !filled.is_empty()
            && filled.len() <= MAX_USER
            && !filled
                .chars()
                .any(|c| c.is_control() || my_mail_model::is_default_ignorable(c));
        usable.then_some(filled)
    }
}

/// The longest user name a settings file may give.
const MAX_USER: usize = 512;

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn addresses_are_read() {
        let address = Address::new(" Ann.B@Example.ORG ").unwrap();
        assert_eq!(address.domain().as_str(), "example.org");
        assert_eq!(address.for_sign_in(), "Ann.B@example.org");
        let idn = Address::new("ann@post.münchen.example").unwrap();
        assert_eq!(idn.domain().as_str(), "post.xn--mnchen-3ya.example");
        assert_eq!(idn.domain().registrable(), "xn--mnchen-3ya.example");
        assert_eq!(idn.for_sign_in(), "ann@post.xn--mnchen-3ya.example");
        assert_eq!(idn.email().as_str(), "ann@post.münchen.example");
        assert!(!format!("{idn:?}").contains("nchen"));
    }

    #[test]
    fn a_missing_end_is_told_from_no_address() {
        for text in ["alex", "alex@", "alex@example", "alex@localhost"] {
            assert_eq!(Address::new(text), Err(AddressProblem::NoEnding), "{text}");
        }
        for text in [
            "",
            "@example.org",
            "a b@example.org",
            "a@b..org",
            "a@1.2.3.4",
            "a@[1.2.3.4]",
        ] {
            assert!(
                matches!(Address::new(text), Err(AddressProblem::Invalid(_))),
                "{text}"
            );
        }
    }

    #[test]
    fn hosts_are_split_at_their_domain() {
        let split = |text| {
            let host = Host::new(text).unwrap();
            let (before, domain) = split_host(&host);
            (before.to_owned(), domain.to_owned())
        };
        assert_eq!(
            split("imap.example.co.uk"),
            ("imap.".into(), "example.co.uk".into())
        );
        // The trick the emphasis is there for.
        assert_eq!(
            split("imap.gmail.com.evil.example"),
            ("imap.gmail.com.".into(), "evil.example".into())
        );
        assert_eq!(split("127.0.0.1"), (String::new(), "127.0.0.1".into()));
        assert_eq!(split("co.uk"), (String::new(), "co.uk".into()));
        let host = |text| Host::new(text).unwrap();
        assert!(same_domain(
            &host("mail.example.org"),
            &host("host7.example.org")
        ));
        assert!(!same_domain(&host("a.github.io"), &host("b.github.io")));
        assert!(!same_domain(&host("127.0.0.1"), &host("127.0.0.1")));
    }

    #[test]
    fn user_names_are_filled_in() {
        let ann = Address::new("ann@example.org").unwrap();
        let filled = |template: &str| ann.fill(template);
        assert_eq!(filled("%EMAILADDRESS%").unwrap(), "ann@example.org");
        assert_eq!(
            filled("%EMAILLOCALPART%.%EMAILDOMAIN%").unwrap(),
            "ann.example.org"
        );
        assert_eq!(filled(" x-%EMAILLOCALPART% ").unwrap(), "x-ann");
        assert_eq!(filled("shared").unwrap(), "shared");
        for template in [
            "",
            "%USERID%",
            "%EMAILADDRESS",
            "100%",
            "a\nb",
            "a\u{202e}b",
        ] {
            assert_eq!(filled(template), None, "{template:?}");
        }
        assert_eq!(filled(&"x".repeat(MAX_USER + 1)), None);
    }

    proptest! {
        #[test]
        fn nothing_panics(text in ".{0,80}") {
            if let Ok(address) = Address::new(&text) {
                prop_assert!(address.domain().as_str().is_ascii());
                prop_assert!(address.domain().as_str().ends_with(address.domain().registrable()));
            }
            let ann = Address::new("ann@example.org").unwrap();
            if let Some(user) = ann.fill(&text) {
                prop_assert!(!user.contains('%') && !user.is_empty());
            }
        }
    }
}
