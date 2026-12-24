//! Names on the network: which records a domain has, and which addresses a stranger's name may lead
//! my-mail to.
//!
//! MX and SRV records are asked with `hickory-resolver`, from the name servers the system uses:
//! `/etc/resolv.conf` on Linux, which Flatpak hands into its sandbox and keeps up to date (with
//! systemd-resolved it names the stub on this computer), the network adapters' on Windows, the system
//! configuration's on macOS. Addresses are looked up by the system itself, so that `/etc/hosts` and
//! VPNs count. The configuration is read anew for each lookup: networks change.
//!
//! Answers are a stranger's: only names that can be hosts are kept, at most ten a question, and
//! nothing on the user's own network is ever reached because of them ([`Net::public_addresses`]).

#[cfg(feature = "test-endpoints")]
use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
#[cfg(feature = "test-endpoints")]
use std::net::Ipv4Addr;
#[cfg(feature = "test-endpoints")]
use std::net::SocketAddr;
use std::time::Duration;

use hickory_resolver::TokioResolver;
use hickory_resolver::config::{ResolveHosts, ResolverOpts};
use hickory_resolver::proto::rr::{Name, RData, RecordType};
use my_mail_model::is_public_address;
use my_mail_net::Host;
use tracing::instrument::WithSubscriber as _;
use tracing::subscriber::NoSubscriber;

use crate::address::Domain;
use crate::settings::{Encryption, Way};

/// How long one question may take, and how often it is asked.
const DNS_TIMEOUT: Duration = Duration::from_secs(2);
const DNS_ATTEMPTS: usize = 2;
/// The most records of one answer that are looked at.
const MAX_RECORDS: usize = 10;

/// What DNS says to a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer<T> {
    Found(T),
    /// There is no such name or record.
    None,
    /// Nobody answered, or not in a way that can be used.
    Silent,
}

/// Why a name leads nowhere my-mail goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unreachable {
    NoAddress,
    /// It leads, or one of its addresses does, to this computer or the user's own network.
    Private,
}

/// A network made for a test: every name is asked at `dns`, every address must be on this computer.
#[cfg(feature = "test-endpoints")]
#[derive(Debug, Clone)]
pub struct TestNetwork {
    /// The fake name server.
    pub dns: SocketAddr,
    /// Which port to use in place of another: 443, 993 and the others need rights.
    pub ports: HashMap<u16, u16>,
    /// The one certificate authority that is believed (DER).
    pub root: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Net {
    #[cfg(feature = "test-endpoints")]
    test: Option<std::sync::Arc<TestNetwork>>,
}

impl Net {
    #[cfg(feature = "test-endpoints")]
    pub(crate) fn for_tests(test: TestNetwork) -> Self {
        Self {
            test: Some(std::sync::Arc::new(test)),
        }
    }

    /// Whether names are answered by a test.
    #[cfg(feature = "test-endpoints")]
    pub(crate) fn is_test(&self) -> bool {
        self.test.is_some()
    }

    /// The port to connect to: another one in a test.
    #[cfg_attr(
        not(feature = "test-endpoints"),
        allow(clippy::unused_self, reason = "only tests have other ports")
    )]
    pub(crate) fn port(&self, port: u16) -> u16 {
        #[cfg(feature = "test-endpoints")]
        if let Some(test) = &self.test {
            return test.ports.get(&port).copied().unwrap_or(port);
        }
        port
    }

    /// Reads the system's name servers. Without any, every question stays without an answer.
    pub(crate) async fn dns(&self) -> Dns {
        #[cfg(feature = "test-endpoints")]
        if let Some(test) = &self.test {
            return Dns(Dns::at(test.dns));
        }
        #[cfg(feature = "test-endpoints")]
        my_mail_auth::guard::no_system_dns();
        // It reads a file, or asks the system.
        let resolver = tokio::task::spawn_blocking(|| {
            tracing::subscriber::with_default(NoSubscriber::default(), || {
                let mut builder = TokioResolver::builder_tokio().ok()?;
                set_options(builder.options_mut());
                builder.build().ok()
            })
        })
        .await
        .unwrap_or_default();
        if resolver.is_none() {
            tracing::debug!("the system names no name server");
        }
        Dns(resolver)
    }

    async fn addresses(&self, name: &str) -> io::Result<Vec<IpAddr>> {
        #[cfg(feature = "test-endpoints")]
        if self.is_test() {
            let found = self.dns().await.records(name, RecordType::A).await;
            return Ok(match found {
                Answer::Found(records) => records
                    .into_iter()
                    .filter_map(|record| match record {
                        RData::A(address) => Some(IpAddr::V4(address.0)),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            });
        }
        #[cfg(feature = "test-endpoints")]
        my_mail_auth::guard::local_name(name)?;
        let found = tokio::net::lookup_host((name, 0)).await?;
        Ok(found.map(|address| address.ip()).collect())
    }

    #[cfg_attr(
        not(feature = "test-endpoints"),
        allow(
            clippy::unused_self,
            reason = "only tests have an internet of their own"
        )
    )]
    fn is_public(&self, address: IpAddr) -> bool {
        #[cfg(feature = "test-endpoints")]
        if self.is_test() {
            // The fake servers are here, and stand for the internet.
            return address == IpAddr::V4(Ipv4Addr::LOCALHOST);
        }
        is_public_address(address)
    }

    /// Where a test's own name server says that a host is; `None` outside of tests. `localhost` and addresses of this
    /// computer need nobody to say so.
    #[cfg(feature = "test-endpoints")]
    pub(crate) async fn test_addresses(&self, host: &Host) -> Option<Vec<IpAddr>> {
        if !self.is_test() || host.is_this_computer() {
            return None;
        }
        let addresses = self.addresses_of(host).await;
        Some(self.may_connect(addresses))
    }

    /// The addresses that may be connected to: in a test only those on this computer.
    #[cfg_attr(
        not(feature = "test-endpoints"),
        allow(clippy::unused_self, reason = "only tests are kept from connecting")
    )]
    pub(crate) fn may_connect(&self, addresses: Vec<IpAddr>) -> Vec<IpAddr> {
        #[cfg(feature = "test-endpoints")]
        if self.is_test() {
            return addresses.into_iter().filter(IpAddr::is_loopback).collect();
        }
        addresses
    }

    /// The addresses of any host.
    pub(crate) async fn addresses_of(&self, host: &Host) -> Vec<IpAddr> {
        match host.address() {
            Some(address) => vec![address],
            None => self.addresses(host.as_str()).await.unwrap_or_default(),
        }
    }

    /// The addresses of a host a stranger named, if every one of them is on the public internet. One
    /// private address among public ones is refused with them: which one is used is not decided here.
    /// Whoever connects goes to these addresses and does not ask for the name again. The rule is that
    /// of [`Reach::Internet`](my_mail_net::Reach::Internet); names without an address are told apart,
    /// and tests answer them.
    pub(crate) async fn public_addresses(&self, host: &Host) -> Result<Vec<IpAddr>, Unreachable> {
        if host.address().is_some() || host.is_local_name() {
            return Err(Unreachable::Private);
        }
        let addresses = self.addresses_of(host).await;
        if addresses.is_empty() {
            Err(Unreachable::NoAddress)
        } else if addresses.iter().all(|address| self.is_public(*address)) {
            Ok(addresses)
        } else {
            Err(Unreachable::Private)
        }
    }
}

fn set_options(options: &mut ResolverOpts) {
    options.timeout = DNS_TIMEOUT;
    options.attempts = DNS_ATTEMPTS;
    options.cache_size = 0;
    options.use_hosts_file = ResolveHosts::Never;
}

/// A server a domain names in DNS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) host: Host,
    pub(crate) way: Way,
}

/// The questions to DNS. A question is always the whole name; the system's search list is never used.
pub(crate) struct Dns(Option<TokioResolver>);

impl Dns {
    #[cfg(feature = "test-endpoints")]
    fn at(address: SocketAddr) -> Option<TokioResolver> {
        use hickory_resolver::config::{NameServerConfig, ResolverConfig};
        use hickory_resolver::net::runtime::TokioRuntimeProvider;

        let mut server = NameServerConfig::udp_and_tcp(address.ip());
        for connection in &mut server.connections {
            connection.port = address.port();
        }
        let config = ResolverConfig::from_parts(None, Vec::new(), vec![server]);
        let mut builder =
            TokioResolver::builder_with_config(config, TokioRuntimeProvider::default());
        set_options(builder.options_mut());
        builder.options_mut().timeout = Duration::from_millis(500);
        builder.build().ok()
    }

    async fn records(&self, name: &str, kind: RecordType) -> Answer<Vec<RData>> {
        let Some(resolver) = &self.0 else {
            return Answer::Silent;
        };
        let Ok(mut name) = Name::from_ascii(name) else {
            return Answer::None;
        };
        name.set_fqdn(true);
        // The resolver logs the names it asks for; a domain can name a person.
        let answer = resolver
            .lookup(name, kind)
            .with_subscriber(NoSubscriber::default())
            .await;
        match answer {
            Ok(found) => {
                let records: Vec<_> = found
                    .answers()
                    .iter()
                    .filter(|record| record.data.record_type() == kind)
                    .take(MAX_RECORDS)
                    .map(|record| record.data.clone())
                    .collect();
                if records.is_empty() {
                    Answer::None
                } else {
                    Answer::Found(records)
                }
            }
            Err(error) if error.is_nx_domain() || error.is_no_records_found() => Answer::None,
            Err(_) => Answer::Silent,
        }
    }

    /// The servers that take the domain's mail, the preferred ones first.
    pub(crate) async fn mail_servers(&self, domain: &Domain) -> Answer<Vec<Host>> {
        let records = match self.records(domain.as_str(), RecordType::MX).await {
            Answer::Found(records) => records,
            Answer::None => return Answer::None,
            Answer::Silent => return Answer::Silent,
        };
        let mut found: Vec<_> = records
            .into_iter()
            .filter_map(|record| match record {
                RData::MX(mx) => Some((mx.preference, host(&mx.exchange)?)),
                _ => None,
            })
            .collect();
        found.sort_by_key(|(preference, _)| *preference);
        Answer::Found(found.into_iter().map(|(_, host)| host).collect())
    }

    /// The best server the domain names for a service (RFC 6186), such as `_imaps`.
    pub(crate) async fn service(
        &self,
        service: &str,
        encryption: Encryption,
        domain: &Domain,
    ) -> Answer<Named> {
        let name = format!("{service}._tcp.{}", domain.as_str());
        let records = match self.records(&name, RecordType::SRV).await {
            Answer::Found(records) => records,
            Answer::None => return Answer::None,
            Answer::Silent => return Answer::Silent,
        };
        records
            .into_iter()
            .filter_map(|record| match record {
                RData::SRV(srv) => Some(srv),
                _ => None,
            })
            // A target of `.` says that the service is not there, port 0 is none.
            .filter(|srv| srv.port != 0)
            .filter_map(|srv| {
                let way = Way {
                    port: srv.port,
                    encryption,
                };
                let host = host(&srv.target)?;
                Some(((srv.priority, u16::MAX - srv.weight), Named { host, way }))
            })
            // The weight is for spreading many clients; one account keeps one server.
            .min_by_key(|(order, _)| *order)
            .map_or(Answer::None, |(_, named)| Answer::Found(named))
    }

    /// Whether a name exists at all.
    pub(crate) async fn exists(&self, host: &Host) -> Answer<()> {
        let (v4, v6) = tokio::join!(
            self.records(host.as_str(), RecordType::A),
            self.records(host.as_str(), RecordType::AAAA)
        );
        match (v4, v6) {
            (Answer::Found(_), _) | (_, Answer::Found(_)) => Answer::Found(()),
            (Answer::Silent, _) | (_, Answer::Silent) => Answer::Silent,
            (Answer::None, Answer::None) => Answer::None,
        }
    }
}

/// A name from an answer, if it can be a server on the internet.
fn host(name: &Name) -> Option<Host> {
    let host = Host::new(&name.to_ascii()).ok()?;
    is_acceptable(&host).then_some(host)
}

/// Whether a stranger may name this host: a name with a dot that is no address and not local.
pub(crate) fn is_acceptable(host: &Host) -> bool {
    host.address().is_none() && !host.is_local_name()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_names_are_none_a_stranger_may_give() {
        for (text, acceptable) in [
            ("imap.example.org", true),
            ("localhost", false),
            ("router", false),
            ("printer.local", false),
            ("nas.lan", false),
            ("mail.localhost", false),
            ("1.0.0.127.in-addr.arpa", false),
            ("127.0.0.1", false),
            ("::1", false),
        ] {
            assert_eq!(
                is_acceptable(&Host::new(text).unwrap()),
                acceptable,
                "{text}"
            );
        }
        assert_eq!(host(&Name::root()), None);
        assert_eq!(
            host(&Name::from_labels([&b"a b"[..], b"example"]).unwrap()),
            None
        );
    }

    #[tokio::test]
    async fn addresses_and_local_names_are_not_even_looked_up() {
        let net = Net::default();
        for text in ["127.0.0.1", "93.184.215.14", "router", "nas.local"] {
            let host = Host::new(text).unwrap();
            assert_eq!(
                net.public_addresses(&host).await,
                Err(Unreachable::Private),
                "{text}"
            );
        }
        assert_eq!(net.port(993), 993);
    }
}
