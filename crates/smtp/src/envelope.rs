//! Who a message is from and whom it goes to, as the server is told. The message's own header plays
//! no part: Bcc recipients stand here and nowhere else.

use std::fmt;

use my_mail_model::EmailAddress;

/// Why an envelope cannot be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EnvelopeError {
    /// Nobody would get it.
    #[error("the message has no recipient")]
    NoRecipients,
    /// The domain of this address has no form in ASCII, so it cannot exist.
    #[error("the domain of an address is not possible")]
    ImpossibleDomain(EmailAddress),
}

/// An address and how it is written in a command.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Path {
    pub(crate) address: EmailAddress,
    /// The domain is ASCII; the part before the `@` is as it was given.
    pub(crate) written: String,
}

impl Path {
    fn new(address: &EmailAddress) -> Result<Self, EnvelopeError> {
        let domain = idna::domain_to_ascii(address.domain())
            .ok()
            .filter(|domain| !domain.is_empty())
            .ok_or_else(|| EnvelopeError::ImpossibleDomain(address.clone()))?;
        let written = format!("{}@{domain}", address.local_part());
        // `EmailAddress` has no control characters. A line break here would be a command of its own,
        // so this does not rest on another crate alone.
        if written.chars().any(char::is_control) {
            return Err(EnvelopeError::ImpossibleDomain(address.clone()));
        }
        Ok(Self {
            address: address.clone(),
            written,
        })
    }

    fn is_international(&self) -> bool {
        !self.written.is_ascii()
    }
}

/// The sender and the recipients. `Debug` shows only how many there are.
#[derive(Clone, PartialEq, Eq)]
pub struct Envelope {
    pub(crate) from: Path,
    pub(crate) to: Vec<Path>,
}

impl Envelope {
    /// An envelope from `from` to everyone in `to`, each address once.
    ///
    /// # Errors
    ///
    /// [`EnvelopeError`] when there is no recipient or a domain cannot exist.
    pub fn new<'a>(
        from: &EmailAddress,
        to: impl IntoIterator<Item = &'a EmailAddress>,
    ) -> Result<Self, EnvelopeError> {
        let from = Path::new(from)?;
        let mut paths = Vec::new();
        let mut known = std::collections::HashSet::new();
        for address in to {
            let path = Path::new(address)?;
            if known.insert(path.written.clone()) {
                paths.push(path);
            }
        }
        if paths.is_empty() {
            return Err(EnvelopeError::NoRecipients);
        }
        Ok(Self { from, to: paths })
    }

    /// How many recipients there are.
    #[must_use]
    pub fn recipient_count(&self) -> usize {
        self.to.len()
    }

    /// The first address that only a server with `SMTPUTF8` takes: one with letters outside ASCII
    /// before the `@`. A domain alone needs none.
    #[must_use]
    pub fn international_address(&self) -> Option<&EmailAddress> {
        std::iter::once(&self.from)
            .chain(&self.to)
            .find(|path| path.is_international())
            .map(|path| &path.address)
    }
}

impl fmt::Debug for Envelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Envelope({} recipients)", self.to.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str) -> EmailAddress {
        text.parse().unwrap()
    }

    #[test]
    fn everyone_is_written_once_with_an_ascii_domain() {
        let to = [
            address("ann@example.org"),
            address("bob@münchen.example"),
            address("ann@EXAMPLE.org"),
            address("bob@xn--mnchen-3ya.example"),
            address("Ann@example.org"),
        ];
        let envelope = Envelope::new(&address("me@example.org"), &to).unwrap();
        let written: Vec<_> = envelope.to.iter().map(|p| p.written.as_str()).collect();
        assert_eq!(
            written,
            [
                "ann@example.org",
                "bob@xn--mnchen-3ya.example",
                "Ann@example.org"
            ]
        );
        assert_eq!(envelope.recipient_count(), 3);
        assert_eq!(envelope.international_address(), None);
        assert_eq!(format!("{envelope:?}"), "Envelope(3 recipients)");
    }

    #[test]
    fn an_international_address_is_found() {
        let (me, jose) = (address("me@example.org"), address("josé@example.org"));
        let envelope = Envelope::new(&me, [&me, &jose]).unwrap();
        assert_eq!(envelope.international_address(), Some(&jose));
        let envelope = Envelope::new(&jose, [&me]).unwrap();
        assert_eq!(envelope.international_address(), Some(&jose));
    }

    #[test]
    fn an_envelope_that_goes_nowhere_is_refused() {
        let me = address("me@example.org");
        assert_eq!(
            Envelope::new(&me, []).unwrap_err(),
            EnvelopeError::NoRecipients
        );
        let nowhere = address("ann@xn--a.example");
        let error = Envelope::new(&me, [&nowhere]).unwrap_err();
        assert_eq!(error, EnvelopeError::ImpossibleDomain(nowhere));
        assert!(!format!("{error:?} {error}").contains("ann"));
    }
}
