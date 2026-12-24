//! Names on the network: the records with which a domain says where its calendars are (RFC 6764), and which addresses
//! a name may lead to.
//!
//! The rules are those of `crates/discover` (`net.rs`), whose text says why: DNS is asked from the name servers the
//! system uses, addresses are looked up by the system itself, and a name a stranger gave leads to the public internet
//! or nowhere.

#[cfg(feature = "test-endpoints")]
use std::collections::HashMap as Ports;
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hickory_resolver::TokioResolver;
use hickory_resolver::config::{ResolveHosts, ResolverOpts};
use hickory_resolver::proto::rr::{Name, RData, RecordType};
use my_mail_model::is_public_address;
use my_mail_net::Host;
use reqwest::dns::{Addrs, Name as WebName, Resolve, Resolving};
use tracing::instrument::WithSubscriber as _;
use tracing::subscriber::NoSubscriber;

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
    /// Nobody answered.
    Silent,
}

/// A network made for a test: every name is asked at `dns`, every address must be on this computer.
#[cfg(feature = "test-endpoints")]
#[derive(Debug, Clone)]
pub struct TestNetwork {
    /// The fake name server.
    pub dns: SocketAddr,
    /// Which port to use in place of another: 443 needs rights.
    pub ports: Ports<u16, u16>,
    /// The one certificate authority that is believed (DER).
    pub root: Vec<u8>,
}

/// The network, or a test's.
#[derive(Debug, Clone, Default)]
pub(crate) struct Net {
    #[cfg(feature = "test-endpoints")]
    test: Option<Arc<TestNetwork>>,
}

impl Net {
    #[cfg(feature = "test-endpoints")]
    pub(crate) fn for_tests(test: TestNetwork) -> Self {
        Self {
            test: Some(Arc::new(test)),
        }
    }

    /// Whether names are answered by a test.
    #[cfg(feature = "test-endpoints")]
    pub(crate) fn is_test(&self) -> bool {
        self.test.is_some()
    }

    /// The one certificate authority a test believes.
    #[cfg_attr(
        not(feature = "test-endpoints"),
        allow(clippy::unused_self, reason = "only tests have their own")
    )]
    pub(crate) fn root(&self) -> Option<&[u8]> {
        #[cfg(feature = "test-endpoints")]
        if let Some(test) = &self.test {
            return Some(&test.root);
        }
        None
    }

    #[cfg_attr(
        not(feature = "test-endpoints"),
        allow(clippy::unused_self, reason = "only tests have other ports")
    )]
    fn port(&self, port: u16) -> Option<u16> {
        #[cfg(feature = "test-endpoints")]
        if let Some(test) = &self.test {
            return test.ports.get(&port).copied();
        }
        let _ = port;
        None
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

    async fn addresses(&self, host: &Host) -> io::Result<Vec<IpAddr>> {
        if let Some(address) = host.address() {
            return Ok(vec![address]);
        }
        #[cfg(feature = "test-endpoints")]
        if self.is_test() {
            let found = self.dns().await.records(host.as_str(), RecordType::A).await;
            let Answer::Found(records) = found else {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            };
            return Ok(records
                .into_iter()
                .filter_map(|record| match record {
                    RData::A(address) => Some(IpAddr::V4(address.0)),
                    _ => None,
                })
                .collect());
        }
        #[cfg(feature = "test-endpoints")]
        my_mail_auth::guard::local_name(host.as_str())?;
        let found = tokio::net::lookup_host((host.as_str(), 0)).await?;
        Ok(found.map(|address| address.ip()).collect())
    }

    #[cfg_attr(
        not(feature = "test-endpoints"),
        allow(clippy::unused_self, reason = "only tests have their own internet")
    )]
    fn is_public(&self, address: IpAddr) -> bool {
        #[cfg(feature = "test-endpoints")]
        if self.is_test() {
            // The fake servers are here, and stand for the internet.
            return address == IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        }
        is_public_address(address)
    }
}

/// Whether a stranger may name this host: a name with a dot that is no address and not local.
pub(crate) fn is_acceptable(host: &Host) -> bool {
    host.address().is_none() && !host.is_local_name()
}

/// Looks names up for the web client, right before it connects, and the client connects to the very addresses given
/// here. A name that was [marked](Names::mark) as a stranger's leads to public addresses only. One nobody marked is
/// the user's own proxy.
#[derive(Clone)]
pub(crate) struct Names {
    net: Net,
    only_public: Arc<Mutex<HashMap<String, bool>>>,
}

/// A stranger's name leads into the user's own network. Found again in the client's error.
#[derive(Debug, thiserror::Error)]
#[error("not on the public internet")]
pub(crate) struct NotPublic;

/// The name leads nowhere.
#[derive(Debug, thiserror::Error)]
#[error("the name was not found")]
pub(crate) struct NotFound;

impl Names {
    pub(crate) fn new(net: Net) -> Self {
        Self {
            net,
            only_public: Arc::default(),
        }
    }

    /// Says before a request where its host may lead.
    pub(crate) fn mark(&self, host: &Host, only_public: bool) {
        self.only_public
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(host.as_str().to_owned(), only_public);
    }
}

impl Resolve for Names {
    fn resolve(&self, name: WebName) -> Resolving {
        let net = self.net.clone();
        let only_public = self
            .only_public
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name.as_str())
            .copied()
            .unwrap_or(false);
        Box::pin(async move {
            let host = Host::new(name.as_str())?;
            let addresses = net.addresses(&host).await.map_err(|_| NotFound)?;
            if addresses.is_empty() {
                return Err(NotFound.into());
            }
            // One private address among public ones refuses them all: which one is used is not decided here.
            if only_public && !addresses.iter().all(|address| net.is_public(*address)) {
                tracing::debug!("a name from outside leads into this network");
                return Err(NotPublic.into());
            }
            // Port 0: the client puts the address's own in its place. A test has another.
            let port = net.port(443).unwrap_or(0);
            let addresses = addresses
                .into_iter()
                .map(move |address| SocketAddr::new(address, port));
            Ok(Box::new(addresses) as Addrs)
        })
    }
}

fn set_options(options: &mut ResolverOpts) {
    options.timeout = DNS_TIMEOUT;
    options.attempts = DNS_ATTEMPTS;
    options.cache_size = 0;
    options.use_hosts_file = ResolveHosts::Never;
}

/// The questions to DNS. A question is always the whole name; the system's search list is never used.
pub(crate) struct Dns(Option<TokioResolver>);

/// Where a domain says that a service is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Named {
    pub(crate) host: Host,
    pub(crate) port: u16,
    /// Where to begin there (`path=` of its TXT record).
    pub(crate) path: Option<String>,
}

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

    /// The best server the domain names for `_caldavs` or `_carddavs`. The records of those without encryption are not
    /// asked for.
    pub(crate) async fn service(&self, service: &str, domain: &str) -> Answer<Named> {
        let name = format!("{service}._tcp.{domain}");
        let (servers, texts) = tokio::join!(
            self.records(&name, RecordType::SRV),
            self.records(&name, RecordType::TXT)
        );
        let servers = match servers {
            Answer::Found(servers) => servers,
            Answer::None => return Answer::None,
            Answer::Silent => return Answer::Silent,
        };
        let best = servers
            .into_iter()
            .filter_map(|record| match record {
                RData::SRV(srv) => Some(srv),
                _ => None,
            })
            // A target of `.` says that the service is not there, port 0 is none.
            .filter(|srv| srv.port != 0)
            .filter_map(|srv| {
                let host = Host::new(&srv.target.to_ascii()).ok()?;
                is_acceptable(&host).then_some((
                    (srv.priority, u16::MAX - srv.weight),
                    host,
                    srv.port,
                ))
            })
            // The weight is for spreading many clients; one account keeps one server.
            .min_by_key(|(order, _, _)| *order);
        let Some((_, host, port)) = best else {
            return Answer::None;
        };
        let path = match texts {
            Answer::Found(texts) => texts.iter().find_map(|record| match record {
                RData::TXT(text) => text.txt_data.iter().find_map(|part| path_of(part)),
                _ => None,
            }),
            _ => None,
        };
        Answer::Found(Named { host, port, path })
    }
}

/// `path=/dav` of a TXT record. Only a path: whatever would lead to another host is none.
fn path_of(part: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(part).ok()?;
    let (name, path) = text.split_once('=')?;
    let is_path = name.eq_ignore_ascii_case("path")
        && path.starts_with('/')
        && !path.starts_with("//")
        && path.len() <= 255
        && !path.contains(['\\', '?', '#'])
        && path.bytes().all(|byte| byte.is_ascii_graphic());
    is_path.then(|| path.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_path_is_taken_from_a_text_record() {
        assert_eq!(path_of(b"path=/caldav"), Some("/caldav".to_owned()));
        assert_eq!(path_of(b"PATH=/"), Some("/".to_owned()));
        for text in [
            &b"path="[..],
            b"path=caldav",
            b"path=//evil.example",
            b"path=/\\evil.example",
            b"path=/a b",
            b"path=/?x",
            b"v=spf1",
            b"\xff",
        ] {
            assert_eq!(path_of(text), None, "{text:?}");
        }
    }

    #[tokio::test]
    async fn without_a_test_network_the_rule_is_the_public_internet() {
        let net = Net::default();
        for (address, is_public) in [
            ("127.0.0.1", false),
            ("10.0.0.1", false),
            ("::1", false),
            ("93.184.215.14", true),
        ] {
            assert_eq!(net.is_public(address.parse().unwrap()), is_public);
        }
        let host = Host::new("192.0.2.1").unwrap();
        assert_eq!(net.addresses(&host).await.unwrap().len(), 1);
    }
}
