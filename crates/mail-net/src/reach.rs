//! Which addresses a server's name may lead to.
//!
//! A name says nothing about where it leads: whoever owns it can point it at a machine in the user's
//! own network, and can change that between two questions. So whoever checks a name's addresses has
//! to connect to exactly those, and must not ask for the name again. [`Reach`] is how a caller says
//! what is allowed; the certificate is always held against the name, whatever the address was.

use std::io;
use std::net::{IpAddr, SocketAddr};

use my_mail_model::is_public_address;

use crate::error::NetError;
use crate::host::Host;

/// Where a server may be. There is no default: the caller knows who named the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// Wherever the name leads, the user's own network included: they typed it, or my-mail knows
    /// it.
    Anywhere,
    /// The public internet only: a stranger named it (DNS, a web page). Every connection asks for the
    /// name anew, looks at each address, and goes to the very ones it looked at. A single one that is
    /// not public refuses them all, with [`NetError::NotPublic`].
    Internet,
    /// These addresses, which the caller has just checked; the name is not asked for. For one
    /// connection: a server that is kept for later ones has another by then.
    Checked(Vec<IpAddr>),
}

impl Reach {
    /// The addresses to connect to. `lookup` asks for the name, and is asked once at most.
    pub(crate) async fn addresses<F>(
        &self,
        host: &Host,
        port: u16,
        lookup: impl FnOnce(String) -> F,
    ) -> Result<Vec<SocketAddr>, NetError>
    where
        F: Future<Output = io::Result<Vec<IpAddr>>>,
    {
        let only_public = match self {
            Self::Checked(addresses) => return Ok(at_port(addresses.clone(), port)),
            Self::Internet => true,
            Self::Anywhere => false,
        };
        if only_public && host.is_local_name() {
            // Asking could already reach something in the house.
            return Err(NetError::NotPublic);
        }
        let addresses = match host.address() {
            Some(address) => vec![address],
            None => lookup(host.as_str().to_owned())
                .await
                .map_err(NetError::Lookup)?,
        };
        if only_public && !addresses.iter().copied().all(is_public_address) {
            tracing::debug!("a name from outside leads into this network");
            return Err(NetError::NotPublic);
        }
        Ok(at_port(addresses, port))
    }
}

fn at_port(addresses: Vec<IpAddr>, port: u16) -> Vec<SocketAddr> {
    addresses
        .into_iter()
        .map(|address| SocketAddr::new(address, port))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const PUBLIC: &str = "93.184.215.14";

    /// What a name that leads to `found` gives, and how often it was asked for.
    async fn addresses(
        reach: &Reach,
        host: &str,
        found: &[&str],
    ) -> (Result<Vec<String>, NetError>, u32) {
        let asked = Cell::new(0);
        let found: Vec<IpAddr> = found.iter().map(|text| text.parse().unwrap()).collect();
        let host = Host::new(host).unwrap();
        let result = reach
            .addresses(&host, 993, |name| {
                assert_eq!(name, host.as_str());
                asked.set(asked.get() + 1);
                async { Ok(found) }
            })
            .await;
        let result = result.map(|all| all.iter().map(SocketAddr::to_string).collect());
        (result, asked.get())
    }

    #[tokio::test]
    async fn checked_addresses_are_used_without_asking_for_the_name() {
        let checked = Reach::Checked(vec![
            PUBLIC.parse().unwrap(),
            "2606:2800::1".parse().unwrap(),
        ]);
        let (result, asked) = addresses(&checked, "imap.example.org", &["10.0.0.1"]).await;
        assert_eq!(result.unwrap(), ["93.184.215.14:993", "[2606:2800::1]:993"]);
        assert_eq!(asked, 0);
    }

    #[tokio::test]
    async fn a_name_from_outside_that_leads_into_this_network_is_refused() {
        for private in [
            &["127.0.0.1"][..],
            &["::1"],
            &["10.0.0.1"],
            &["192.168.1.1"],
            &["169.254.169.254"],
            &["fd00::1"],
            &["::ffff:127.0.0.1"],
            // One among public ones is enough: which one answers is not decided by us.
            &[PUBLIC, "10.0.0.1"],
            &["10.0.0.1", PUBLIC],
        ] {
            let (result, asked) = addresses(&Reach::Internet, "imap.example.org", private).await;
            assert!(matches!(result, Err(NetError::NotPublic)), "{private:?}");
            assert_eq!(asked, 1);
            // What the user typed may well be there.
            let (result, _) = addresses(&Reach::Anywhere, "imap.example.org", private).await;
            assert_eq!(result.unwrap().len(), private.len());
        }
    }

    #[tokio::test]
    async fn the_addresses_that_were_looked_at_are_those_that_are_used() {
        let found = [PUBLIC, "2606:2800::1"];
        let (result, asked) = addresses(&Reach::Internet, "imap.example.org", &found).await;
        assert_eq!(result.unwrap(), ["93.184.215.14:993", "[2606:2800::1]:993"]);
        assert_eq!(asked, 1);
    }

    #[tokio::test]
    async fn local_names_from_outside_are_not_asked_for() {
        for name in ["localhost", "router", "nas.local", "mail.localhost"] {
            let (result, asked) = addresses(&Reach::Internet, name, &[PUBLIC]).await;
            assert!(matches!(result, Err(NetError::NotPublic)), "{name}");
            assert_eq!(asked, 0, "{name}");
        }
        for (address, is_allowed) in [(PUBLIC, true), ("10.0.0.1", false), ("::1", false)] {
            let (result, asked) = addresses(&Reach::Internet, address, &[]).await;
            assert_eq!((result.is_ok(), asked), (is_allowed, 0), "{address}");
        }
    }
}
