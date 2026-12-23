//! The name of a mail server.

use std::fmt;
use std::net::IpAddr;

use rustls::pki_types::ServerName;

/// A server name that is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a usable server name")]
pub struct InvalidHost;

/// The host of a mail server: a DNS name in its ASCII form or an address.
///
/// `Debug` does not show it: a company's server names its company.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Host {
    ascii: String,
    address: Option<IpAddr>,
}

impl Host {
    /// Reads a host as the user or a settings file wrote it. Letters outside ASCII become the
    /// `xn--` form; a port, a path or a user name is refused.
    ///
    /// # Errors
    ///
    /// [`InvalidHost`] when it is neither a host name nor an address.
    pub fn new(text: &str) -> Result<Self, InvalidHost> {
        let text = text.trim();
        let bare = text
            .strip_prefix('[')
            .and_then(|inner| inner.strip_suffix(']'))
            .unwrap_or(text);
        if let Ok(address) = bare.parse::<IpAddr>() {
            return Ok(Self {
                ascii: address.to_string(),
                address: Some(address),
            });
        }
        match url::Host::parse(text) {
            Ok(url::Host::Domain(name)) => {
                let name = name.trim_end_matches('.').to_owned();
                // The check TLS makes of a name, made before anything is asked of the network.
                ServerName::try_from(name.as_str()).map_err(|_| InvalidHost)?;
                Ok(Self {
                    ascii: name,
                    address: None,
                })
            }
            // `0x7f.1` and the like are addresses in disguise; nobody writes a server that way.
            _ => Err(InvalidHost),
        }
    }

    /// The ASCII form, as DNS, TLS and the sign-in use it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.ascii
    }

    /// The address, when it was given as one.
    #[must_use]
    pub fn address(&self) -> Option<IpAddr> {
        self.address
    }

    /// Whether it names this computer itself: `localhost`, or a loopback address. A name that only
    /// leads here does not; whoever owns that name decided it, not the user.
    #[must_use]
    pub fn is_this_computer(&self) -> bool {
        self.ascii == "localhost"
            || self
                .address
                .is_some_and(|address| address.to_canonical().is_loopback())
    }

    /// Whether it is a name that never is on the internet: one without a dot, or in a domain for
    /// local networks. An address is no name.
    #[must_use]
    pub fn is_local_name(&self) -> bool {
        const LOCAL: [&str; 8] = [
            "local",
            "localhost",
            "localdomain",
            "internal",
            "intranet",
            "lan",
            "home",
            "arpa",
        ];
        self.address.is_none()
            && self
                .ascii
                .rsplit_once('.')
                .is_none_or(|(_, ending)| LOCAL.contains(&ending))
    }

    pub(crate) fn server_name(&self) -> Result<ServerName<'static>, InvalidHost> {
        match self.address {
            Some(address) => Ok(ServerName::IpAddress(address.into())),
            None => ServerName::try_from(self.ascii.clone()).map_err(|_| InvalidHost),
        }
    }
}

impl fmt::Debug for Host {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[host]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_are_read() {
        assert_eq!(
            Host::new(" IMAP.Example.org. ").unwrap().as_str(),
            "imap.example.org"
        );
        assert_eq!(
            Host::new("posta.münchen.example").unwrap().as_str(),
            "posta.xn--mnchen-3ya.example"
        );
        let local = Host::new("127.0.0.1").unwrap();
        assert!(local.address().unwrap().is_loopback());
        assert_eq!(Host::new("[::1]").unwrap(), Host::new("::1").unwrap());
        for host in ["127.0.0.1", "::1", "imap.example.org"] {
            assert!(Host::new(host).unwrap().server_name().is_ok());
        }
    }

    #[test]
    fn what_is_no_host_is_refused() {
        for text in [
            "",
            "a b",
            "host:993",
            "user@host",
            "host/path",
            "0x7f.1",
            "a\r\nb",
            "a..b",
            &"a".repeat(300),
        ] {
            assert_eq!(Host::new(text), Err(InvalidHost), "{text:?}");
        }
    }

    #[test]
    fn names_of_this_computer_and_its_network() {
        for (text, is_here, is_local) in [
            ("localhost", true, true),
            ("LOCALHOST.", true, true),
            ("127.0.0.1", true, false),
            ("127.8.8.8", true, false),
            ("::1", true, false),
            ("::ffff:127.0.0.1", true, false),
            ("192.168.1.1", false, false),
            ("mail.localhost", false, true),
            ("router", false, true),
            ("nas.lan", false, true),
            ("1.0.0.127.in-addr.arpa", false, true),
            ("imap.example.org", false, false),
            ("localhost.example.org", false, false),
        ] {
            let host = Host::new(text).unwrap();
            let found = (host.is_this_computer(), host.is_local_name());
            assert_eq!(found, (is_here, is_local), "{text}");
        }
    }

    #[test]
    fn debug_shows_no_name() {
        assert_eq!(
            format!("{:?}", Host::new("mail.example.org").unwrap()),
            "[host]"
        );
    }
}
