//! Names on the network: whether one exists, and which addresses a stranger's name may lead my-mail to.
//!
//! The first is asked with `hickory-resolver` from the name servers the system uses, as the system itself does not tell
//! "there is no such name" from "nobody answered". Addresses are looked up by the system, so that `/etc/hosts` and VPNs
//! count. A name with one address in the person's own network leads nowhere: servers there answer to whoever is inside.

use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use hickory_resolver::TokioResolver;
use hickory_resolver::config::{ResolveHosts, ResolverOpts};
use hickory_resolver::proto::rr::{Name, RecordType};
use my_mail_model::is_public_address;
use my_mail_net::Host;
use tracing::instrument::WithSubscriber as _;
use tracing::subscriber::NoSubscriber;

/// How long one question may take, and how often it is asked.
const DNS_TIMEOUT: Duration = Duration::from_secs(2);
const DNS_ATTEMPTS: usize = 2;

/// Whether a name has an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exists {
    Yes,
    /// There is no such name, or it has no address. Who has a name for everything puts an empty one here so that his
    /// directory is not looked for at it (section 3.1 of the draft).
    No,
    /// Nobody answered.
    Unknown,
}

/// A network made for a test: names are asked at `dns`, and all of them are on this computer.
#[cfg(feature = "test-endpoints")]
#[derive(Debug, Clone)]
pub struct TestNetwork {
    /// The fake name server.
    pub dns: SocketAddr,
    /// The fake web server for all names.
    pub web: SocketAddr,
    /// Names that lead into the person's own network.
    pub private: Vec<String>,
    /// The one certificate authority that is believed (DER).
    pub root: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Net {
    #[cfg(feature = "test-endpoints")]
    test: Option<std::sync::Arc<TestNetwork>>,
}

/// Why a name leads nowhere my-mail goes.
#[derive(Debug, thiserror::Error)]
#[error("not on the public internet")]
pub(crate) struct NotPublic;

impl Net {
    #[cfg(feature = "test-endpoints")]
    pub(crate) fn for_tests(test: TestNetwork) -> Self {
        Self {
            test: Some(std::sync::Arc::new(test)),
        }
    }

    #[cfg(feature = "test-endpoints")]
    pub(crate) fn is_test(&self) -> bool {
        self.test.is_some()
    }

    /// Reads the system's name servers anew each time: networks change.
    async fn resolver(&self) -> Option<TokioResolver> {
        #[cfg(feature = "test-endpoints")]
        if let Some(test) = &self.test {
            return at(test.dns);
        }
        #[cfg(feature = "test-endpoints")]
        my_mail_auth::guard::no_system_dns();
        // It reads a file, or asks the system.
        let read = tokio::task::spawn_blocking(|| {
            tracing::subscriber::with_default(NoSubscriber::default(), || {
                let mut builder = TokioResolver::builder_tokio().ok()?;
                set_options(builder.options_mut());
                builder.build().ok()
            })
        });
        read.await.ok().flatten()
    }

    pub(crate) async fn exists(&self, host: &Host) -> Exists {
        let (Some(resolver), Ok(mut name)) =
            (self.resolver().await, Name::from_ascii(host.as_str()))
        else {
            return Exists::Unknown;
        };
        // The whole name: the system's search list is never used.
        name.set_fqdn(true);
        let ask = async |kind| {
            // The resolver logs the names it asks for; a domain can name a person.
            let answer = resolver.lookup(name.clone(), kind);
            match answer.with_subscriber(NoSubscriber::default()).await {
                Ok(found) => {
                    let mut all = found.answers().iter();
                    if all.any(|one| one.data.record_type() == kind) {
                        Exists::Yes
                    } else {
                        Exists::No
                    }
                }
                Err(error) if error.is_nx_domain() || error.is_no_records_found() => Exists::No,
                Err(_) => Exists::Unknown,
            }
        };
        match tokio::join!(ask(RecordType::A), ask(RecordType::AAAA)) {
            (Exists::Yes, _) | (_, Exists::Yes) => Exists::Yes,
            (Exists::No, Exists::No) => Exists::No,
            _ => Exists::Unknown,
        }
    }

    /// The addresses of a name a stranger gave, if every one of them is on the public internet. Which of them is used is not
    /// decided here, so one private address spoils all.
    pub(crate) async fn public_addresses(&self, host: &Host) -> Result<Vec<SocketAddr>, NotPublic> {
        let found = self.addresses(host.as_str()).await.unwrap_or_default();
        let is_public = |one: &SocketAddr| self.is_public(host, one.ip());
        let is_good = !found.is_empty() && found.iter().all(is_public);
        is_good.then_some(found).ok_or(NotPublic)
    }

    /// The addresses of any name. Port 0: whoever connects puts the right one there.
    pub(crate) async fn addresses(&self, name: &str) -> io::Result<Vec<SocketAddr>> {
        #[cfg(feature = "test-endpoints")]
        if let Some(test) = &self.test {
            return Ok(vec![test.web]);
        }
        #[cfg(feature = "test-endpoints")]
        my_mail_auth::guard::local_name(name)?;
        Ok(tokio::net::lookup_host((name, 0)).await?.collect())
    }

    #[cfg_attr(
        not(feature = "test-endpoints"),
        allow(
            clippy::unused_self,
            unused_variables,
            reason = "only tests have their own internet"
        )
    )]
    fn is_public(&self, host: &Host, address: IpAddr) -> bool {
        #[cfg(feature = "test-endpoints")]
        if let Some(test) = &self.test {
            return !test.private.iter().any(|one| one == host.as_str());
        }
        is_public_address(address)
    }
}

fn set_options(options: &mut ResolverOpts) {
    options.timeout = DNS_TIMEOUT;
    options.attempts = DNS_ATTEMPTS;
    options.cache_size = 0;
    options.use_hosts_file = ResolveHosts::Never;
}

#[cfg(feature = "test-endpoints")]
fn at(address: SocketAddr) -> Option<TokioResolver> {
    use hickory_resolver::config::{NameServerConfig, ResolverConfig};
    use hickory_resolver::net::runtime::TokioRuntimeProvider;

    let mut server = NameServerConfig::udp_and_tcp(address.ip());
    for connection in &mut server.connections {
        connection.port = address.port();
    }
    let config = ResolverConfig::from_parts(None, Vec::new(), vec![server]);
    let mut builder = TokioResolver::builder_with_config(config, TokioRuntimeProvider::default());
    set_options(builder.options_mut());
    builder.options_mut().timeout = Duration::from_millis(300);
    builder.build().ok()
}

/// A name that can be a server on the internet: with a dot, no address, and none that is used inside of networks.
pub(crate) fn public_name(name: &str) -> Option<Host> {
    let host = Host::new(name).ok()?;
    (host.address().is_none() && !host.is_local_name()).then_some(host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_names_are_not_asked() {
        for (name, is_public) in [
            ("example.org", true),
            ("openpgpkey.example.org", true),
            ("localhost", false),
            ("router", false),
            ("nas.local", false),
            ("mail.lan", false),
            ("192.0.2.1", false),
            ("93.184.215.14", false),
            ("::1", false),
        ] {
            assert_eq!(public_name(name).is_some(), is_public, "{name}");
        }
    }

    #[tokio::test]
    async fn this_computer_is_not_the_internet() {
        let net = Net::default();
        // The system knows it without asking anybody.
        let host = Host::new("localhost").unwrap();
        assert!(net.public_addresses(&host).await.is_err());
    }
}
