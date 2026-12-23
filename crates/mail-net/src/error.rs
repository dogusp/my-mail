//! What can go wrong on the way to a server.

use std::fmt;
use std::io;

use rustls::CertificateError;

use crate::host::InvalidHost;
use crate::tls::Fingerprint;

/// A certificate nobody vouches for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Untrusted {
    /// The certificate's fingerprint, to show the user.
    pub fingerprint: Fingerprint,
    /// Whether it may be pinned: only a server on this computer (Proton Bridge) can be.
    pub can_pin: bool,
}

/// Why no secure connection exists. No text here names the server or the user, and neither does
/// `Debug`: the names in a certificate are only counted there.
#[derive(thiserror::Error)]
#[non_exhaustive]
pub enum NetError {
    /// The host name does not exist, or no name server answered.
    #[error("the server's name could not be looked up")]
    Lookup(#[source] io::Error),

    /// Only the public internet was allowed ([`Reach::Internet`](crate::Reach::Internet)), and the name
    /// leads to this computer or its own network. Nothing was connected to. A network that wants a
    /// sign-in of its own (hotel, train) does that to every name for a while; in an office or over a
    /// VPN it can be the company's own server, for good. So it is worth trying again later and is not
    /// [`is_offline`](Self::is_offline): the user can type the server in, which allows it.
    #[error("the server's name leads into this network and not to the internet")]
    NotPublic,

    /// No connection could be made.
    #[error("the server could not be reached")]
    Unreachable(#[source] io::Error),

    /// The connection broke after it was made.
    #[error("the connection to the server failed")]
    Broken(#[source] io::Error),

    /// Nothing came in time.
    #[error("the server did not answer in time")]
    Timeout,

    /// The certificate is for other names.
    #[error("the server's certificate is for another name")]
    WrongName {
        /// The names in the certificate, cleaned: while an account is set up they can be offered as
        /// the host name.
        names: Vec<String>,
    },

    /// The certificate has expired or is not valid yet; a wrong clock looks the same.
    #[error("the server's certificate is not valid at this time")]
    CertificateDate,

    /// Nobody this computer trusts vouches for the certificate.
    #[error("the server's certificate is not trusted")]
    Untrusted(Untrusted),

    /// The certificate is not the pinned one.
    #[error("the server's certificate is not the one that was confirmed")]
    PinChanged {
        /// The fingerprint of the certificate it showed.
        fingerprint: Fingerprint,
    },

    /// A pinned certificate is for a server on this computer only, and this one is elsewhere.
    #[error("a pinned certificate is only used for a server on this computer")]
    PinNotLocal,

    /// The handshake failed for another reason.
    #[error("a secure connection to the server could not be made")]
    Handshake(#[source] io::Error),

    /// The server does not offer `STARTTLS`, or refused it.
    #[error("the server does not offer an encrypted connection")]
    NoStartTls,

    /// Bytes came behind the answer to `STARTTLS`, before the handshake. An attacker on the way puts
    /// them there.
    #[error("the server sent something before the encryption began")]
    Injected,

    /// This computer's list of trusted certificates could not be read.
    #[error("the system's trusted certificates could not be read")]
    NoRoots(#[source] rustls::Error),

    /// The host is not one.
    #[error(transparent)]
    InvalidHost(#[from] InvalidHost),
}

impl fmt::Debug for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lookup(error) => f.debug_tuple("Lookup").field(error).finish(),
            Self::NotPublic => f.write_str("NotPublic"),
            Self::Unreachable(error) => f.debug_tuple("Unreachable").field(error).finish(),
            Self::Broken(error) => f.debug_tuple("Broken").field(error).finish(),
            Self::Timeout => f.write_str("Timeout"),
            Self::WrongName { names } => write!(f, "WrongName({} names)", names.len()),
            Self::CertificateDate => f.write_str("CertificateDate"),
            Self::Untrusted(untrusted) => f.debug_tuple("Untrusted").field(untrusted).finish(),
            Self::PinChanged { fingerprint } => f
                .debug_struct("PinChanged")
                .field("fingerprint", fingerprint)
                .finish(),
            Self::PinNotLocal => f.write_str("PinNotLocal"),
            Self::Handshake(error) => f.debug_tuple("Handshake").field(error).finish(),
            Self::NoStartTls => f.write_str("NoStartTls"),
            Self::Injected => f.write_str("Injected"),
            Self::NoRoots(error) => f.debug_tuple("NoRoots").field(error).finish(),
            Self::InvalidHost(error) => f.debug_tuple("InvalidHost").field(error).finish(),
        }
    }
}

impl NetError {
    /// Whether trying again later can help by itself: the network, not the server's identity.
    #[must_use]
    pub fn is_offline(&self) -> bool {
        matches!(
            self,
            Self::Lookup(_) | Self::Unreachable(_) | Self::Broken(_) | Self::Timeout
        )
    }

    /// Sorts what the handshake said. `can_pin` says whether the user named this computer and the server is on it, `seen` is
    /// the certificate, unless it was accepted: what fails then is the proof that the server owns it,
    /// and no pin helps against that.
    pub(crate) fn from_handshake(
        error: io::Error,
        seen: Option<Fingerprint>,
        pinned: bool,
        can_pin: bool,
    ) -> Self {
        let Some(tls) = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        else {
            return Self::Broken(error);
        };
        let rustls::Error::InvalidCertificate(problem) = tls else {
            return Self::Handshake(error);
        };
        if let (true, Some(fingerprint)) = (pinned, seen) {
            return Self::PinChanged { fingerprint };
        }
        if let (true, Some(fingerprint)) = (can_pin, seen) {
            return Self::Untrusted(Untrusted {
                fingerprint,
                can_pin,
            });
        }
        match problem {
            CertificateError::NotValidForNameContext { presented, .. } => Self::WrongName {
                names: presented
                    .iter()
                    .take(20)
                    .map(|name| crate::ServerText::new(certificate_name(name).as_bytes()))
                    .map(|name| name.for_user().to_owned())
                    .filter(|name| !name.is_empty())
                    .collect(),
            },
            CertificateError::NotValidForName => Self::WrongName { names: Vec::new() },
            CertificateError::Expired
            | CertificateError::ExpiredContext { .. }
            | CertificateError::NotValidYet
            | CertificateError::NotValidYetContext { .. } => Self::CertificateDate,
            _ => match seen {
                Some(fingerprint) => Self::Untrusted(Untrusted {
                    fingerprint,
                    can_pin,
                }),
                None => Self::Handshake(error),
            },
        }
    }
}

/// webpki writes a name as `DnsName("mail.example.org")`; the name alone is wanted.
fn certificate_name(presented: &str) -> &str {
    presented
        .split_once("(\"")
        .and_then(|(_, rest)| rest.strip_suffix("\")"))
        .unwrap_or(presented)
}

#[cfg(test)]
mod tests {
    use rustls::pki_types::{ServerName, UnixTime};

    use super::*;

    fn sorted(problem: CertificateError, pinned: bool, can_pin: bool) -> NetError {
        let error = io::Error::other(rustls::Error::InvalidCertificate(problem));
        NetError::from_handshake(error, Some(Fingerprint::of(b"x")), pinned, can_pin)
    }

    #[test]
    fn problems_of_a_certificate_are_told_apart() {
        let wrong_name = CertificateError::NotValidForNameContext {
            expected: ServerName::try_from("mail.example.org").unwrap(),
            presented: vec![
                "DnsName(\"shared.example.net\")".to_owned(),
                "*.example.net\u{202e}".to_owned(),
                String::new(),
            ],
        };
        let NetError::WrongName { names } = sorted(wrong_name.clone(), false, false) else {
            panic!("not a wrong name");
        };
        assert_eq!(names, ["shared.example.net", "*.example.net"]);
        let shown = format!("{:?}", NetError::WrongName { names });
        assert_eq!(shown, "WrongName(2 names)");
        assert!(matches!(
            sorted(CertificateError::NotValidForName, false, false),
            NetError::WrongName { names } if names.is_empty()
        ));
        let expired = CertificateError::ExpiredContext {
            time: UnixTime::now(),
            not_after: UnixTime::now(),
        };
        for problem in [
            expired,
            CertificateError::Expired,
            CertificateError::NotValidYet,
        ] {
            assert!(matches!(
                sorted(problem, false, false),
                NetError::CertificateDate
            ));
        }
        assert!(matches!(
            sorted(CertificateError::UnknownIssuer, false, false),
            NetError::Untrusted(Untrusted { can_pin: false, .. })
        ));
        assert!(matches!(
            sorted(wrong_name.clone(), false, true),
            NetError::Untrusted(_)
        ));
        assert!(matches!(
            sorted(wrong_name, true, true),
            NetError::PinChanged { .. }
        ));
    }

    #[test]
    fn other_failures() {
        let sort = |error| NetError::from_handshake(error, None, false, false);
        assert!(matches!(
            sort(io::ErrorKind::ConnectionReset.into()),
            NetError::Broken(_)
        ));
        assert!(matches!(
            sort(io::Error::other(rustls::Error::HandshakeNotComplete)),
            NetError::Handshake(_)
        ));
        assert!(NetError::Timeout.is_offline());
        assert!(!NetError::NotPublic.is_offline());
        assert!(!NetError::NoStartTls.is_offline());
    }
}
