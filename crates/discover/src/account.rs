//! From the settings an account is added with to the servers that are kept with it ([`MailServers`]), and back. The origin goes both
//! ways: servers a stranger named stay bound to the internet at every later start.

use std::num::NonZeroU16;

use my_mail_model::{MailServer, MailServers, ParseIdentityError};
use my_mail_net::{Fingerprint, Host, InvalidHost, Trust};

use crate::settings::{Ready, Server, Side, Way};

/// Why the servers of an account cannot be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotKept {
    /// Nobody said yet what one signs in with there.
    #[error("the user name for a server is missing")]
    NoUser(Side),
    /// The port is 0.
    #[error("a server has no port")]
    NoPort(Side),
    /// The server's name or the user's cannot be stored.
    #[error(transparent)]
    Unusable(#[from] ParseIdentityError),
}

impl Ready {
    /// The settings of an account that is there already, from what is kept of it: as [`of_account`](Self::of_account), with the
    /// origin they were added with.
    ///
    /// # Errors
    ///
    /// [`InvalidHost`] when a kept name is none a connection can be made to.
    pub fn of_kept(kept: &MailServers) -> Result<Self, InvalidHost> {
        Ok(Self::of_account(
            server(kept.incoming())?,
            server(kept.outgoing())?,
            kept.origin(),
        ))
    }

    /// What to keep of an account with these settings, once its sign-in succeeded. The user names have to be those that worked
    /// ([`with_user`](Self::with_user)); a certificate is kept only where it counts, for a program on this computer.
    ///
    /// # Errors
    ///
    /// [`NotKept`].
    pub fn to_keep(&self) -> Result<MailServers, NotKept> {
        Ok(MailServers::new(
            self.kept(Side::Incoming)?,
            self.kept(Side::Outgoing)?,
            self.origin(),
        ))
    }

    fn kept(&self, side: Side) -> Result<MailServer, NotKept> {
        let server = self.server(side);
        let user = server.user.as_deref().ok_or(NotKept::NoUser(side))?;
        let port = NonZeroU16::new(server.way.port).ok_or(NotKept::NoPort(side))?;
        let kept = MailServer::new(server.host.as_str(), port, server.way.encryption, user)?;
        Ok(kept.with_pinned(match self.trust_in(server) {
            Trust::System => None,
            Trust::Pinned(certificate) => Some(*certificate.as_bytes()),
        }))
    }
}

fn server(kept: &MailServer) -> Result<Server, InvalidHost> {
    let way = Way {
        port: kept.port(),
        encryption: kept.encryption(),
    };
    let host = Host::new(kept.host())?;
    let mut server = Server::new(host, way, Some(kept.login().to_owned()));
    if let Some(certificate) = kept.pinned() {
        server.trust = Trust::Pinned(Fingerprint::from_bytes(*certificate));
    }
    Ok(server)
}

#[cfg(test)]
mod tests {
    use my_mail_net::Reach;

    use super::*;
    use crate::Provider;
    use crate::settings::{Encryption, Origin};

    fn pinned() -> Trust {
        Trust::Pinned(Fingerprint::of(b"certificate"))
    }

    fn ready(host: &str, origin: Origin) -> Ready {
        let one = |way| Server::new(Host::new(host).unwrap(), way, Some("ann".to_owned()));
        Ready::of_account(one(Way::tls(993)), one(Way::start_tls(587)), origin)
    }

    #[test]
    fn an_account_comes_back_as_it_was_added() {
        for host in [
            "mail.example.org",
            "192.0.2.7",
            "::1",
            "b\u{fc}cher.example",
        ] {
            for origin in Origin::ALL {
                let added = ready(host, origin);
                let kept = added.to_keep().unwrap();
                assert_eq!(kept.origin(), origin);
                assert_eq!(kept.outgoing().encryption(), Encryption::StartTls);
                let back = Ready::of_kept(&kept).unwrap();
                assert_eq!(back, added, "{host} {origin:?}");
                let reach = if origin.is_outside() {
                    Reach::Internet
                } else {
                    Reach::Anywhere
                };
                assert_eq!(back.imap_server().reach, reach);
                assert_eq!(back.smtp_server().reach, reach);
            }
        }
    }

    #[test]
    fn a_provider_is_known_again() {
        let one = |host, way| Server::new(Host::new(host).unwrap(), way, Some("ann".to_owned()));
        let added = Ready::of_account(
            one("imap.gmail.com", Way::tls(993)),
            one("smtp.gmail.com", Way::tls(465)),
            Origin::Table,
        );
        assert_eq!(added.provider(), Some(Provider::Google));
        let back = Ready::of_kept(&added.to_keep().unwrap()).unwrap();
        assert_eq!(back.provider(), Some(Provider::Google));
    }

    #[test]
    fn a_certificate_is_kept_for_this_computer_alone() {
        for (host, origin, is_kept) in [
            ("127.0.0.1", Origin::Typed, true),
            ("mail.example.org", Origin::Typed, false),
            ("127.0.0.1", Origin::Website, false),
        ] {
            let kept = ready(host, origin)
                .with_trust(Side::Outgoing, pinned())
                .to_keep()
                .unwrap();
            assert_eq!(kept.incoming().pinned(), None);
            assert_eq!(kept.outgoing().pinned().is_some(), is_kept, "{host}");
            let trust = Ready::of_kept(&kept).unwrap().smtp_server().trust;
            assert_eq!(trust, if is_kept { pinned() } else { Trust::System });
        }
    }

    #[test]
    fn what_is_missing_is_said() {
        let whole = ready("mail.example.org", Origin::Typed);
        let with = |change: fn(&mut Server)| {
            let mut outgoing = whole.outgoing().clone();
            change(&mut outgoing);
            Ready::of_account(whole.incoming().clone(), outgoing, Origin::Typed).to_keep()
        };
        assert_eq!(
            with(|server| server.user = None),
            Err(NotKept::NoUser(Side::Outgoing))
        );
        assert_eq!(
            with(|server| server.way.port = 0),
            Err(NotKept::NoPort(Side::Outgoing))
        );
        assert_eq!(
            with(|server| server.user = Some(String::new())),
            Err(NotKept::Unusable(ParseIdentityError::Login))
        );
        let port = NonZeroU16::new(993).unwrap();
        let odd = MailServer::new("a..b", port, Encryption::Tls, "ann").unwrap();
        let kept = MailServers::new(odd.clone(), odd, Origin::Typed);
        assert_eq!(Ready::of_kept(&kept), Err(InvalidHost));
    }
}
