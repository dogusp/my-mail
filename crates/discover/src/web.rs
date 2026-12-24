//! One small file from a web server a stranger named: over HTTPS, from the public internet, with
//! limits. The address asked for holds the domain and nothing about the user.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use my_mail_net::Host;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::LOCATION;
use reqwest::redirect::Policy;
use url::Url;

use crate::autoconfig::MAX_FILE;
use crate::net::{Net, is_acceptable};

/// How many redirects are followed, each held to the same rules.
const MAX_REDIRECTS: usize = 3;
/// It says what asks and nothing else.
const USER_AGENT: &str = "my-mail";

/// Why there is no file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NoFile {
    /// The server answered, and there is none that can be used.
    #[error("the server has no such file")]
    NotThere,
    /// No server, no connection, or none that is secure.
    #[error("no secure answer")]
    NoAnswer,
}

#[derive(Debug, Clone)]
pub(crate) struct Web {
    client: reqwest::Client,
    limit: Duration,
    asked: Arc<Mutex<HashSet<String>>>,
    #[cfg(feature = "test-endpoints")]
    is_test: bool,
}

/// The HTTP client could not be made.
#[derive(Debug, thiserror::Error)]
#[error("the web client could not be started")]
pub struct NoWebClient;

/// One small file at an address that my-mail itself knows: over HTTPS, with the limits and the checks a settings file has.
/// The request says "my-mail" and nothing else.
#[derive(Debug, Clone)]
pub struct SmallFile(Web);

impl SmallFile {
    /// Reads the system's certificates. `limit` is for the whole file, redirects and all.
    ///
    /// # Errors
    ///
    /// [`NoWebClient`] when no client can be made.
    pub async fn load(limit: Duration) -> Result<Self, NoWebClient> {
        Self::with(Net::default(), limit, None).await
    }

    /// One that sees only the network a test made.
    ///
    /// # Errors
    ///
    /// [`NoWebClient`] when the test's certificate is none.
    #[cfg(feature = "test-endpoints")]
    pub async fn for_tests(
        network: crate::net::TestNetwork,
        limit: Duration,
    ) -> Result<Self, NoWebClient> {
        let root = network.root.clone();
        Self::with(Net::for_tests(network), limit, Some(root)).await
    }

    async fn with(net: Net, limit: Duration, root: Option<Vec<u8>>) -> Result<Self, NoWebClient> {
        tokio::task::spawn_blocking(move || Web::new(net, limit, root.as_deref()).map(Self))
            .await
            .unwrap_or(Err(NoWebClient))
    }

    /// The file at `url`.
    ///
    /// # Errors
    ///
    /// [`NoFile`]: there is none, or nobody answered.
    pub async fn get(&self, url: &str) -> Result<Vec<u8>, NoFile> {
        self.0.fetch(url).await
    }
}

impl Web {
    /// `root` is the one authority a test believes. It reads the system's certificates, so it is
    /// called where blocking is allowed.
    pub(crate) fn new(net: Net, limit: Duration, root: Option<&[u8]>) -> Result<Self, NoWebClient> {
        let asked = Arc::new(Mutex::new(HashSet::new()));
        #[cfg(feature = "test-endpoints")]
        let is_test = net.is_test();
        let mut builder = reqwest::Client::builder();
        if let Some(root) = root {
            let root = reqwest::Certificate::from_der(root).map_err(|_| NoWebClient)?;
            builder = builder.no_proxy().tls_certs_only([root]);
        }
        let client = builder
            .user_agent(USER_AGENT)
            .https_only(true)
            .referer(false)
            // Each hop is checked in `fetch`.
            .redirect(Policy::none())
            // A packed body could unpack to anything.
            .no_gzip()
            .no_brotli()
            .no_zstd()
            .no_deflate()
            .timeout(limit)
            .dns_resolver(Arc::new(PublicOnly {
                net,
                asked: Arc::clone(&asked),
            }))
            .build()
            .map_err(|_| NoWebClient)?;
        Ok(Self {
            client,
            limit,
            asked,
            #[cfg(feature = "test-endpoints")]
            is_test,
        })
    }

    /// The file at `url`, redirects and all within the time for one file.
    pub(crate) async fn fetch(&self, url: &str) -> Result<Vec<u8>, NoFile> {
        tokio::time::timeout(self.limit, self.follow(url))
            .await
            .unwrap_or(Err(NoFile::NoAnswer))
    }

    async fn follow(&self, url: &str) -> Result<Vec<u8>, NoFile> {
        let mut url = Url::parse(url).map_err(|_| NoFile::NotThere)?;
        for _ in 0..=MAX_REDIRECTS {
            let (host, at) = allowed(url).ok_or(NoFile::NotThere)?;
            url = at;
            let response = self.ask(&host, &url).await?;
            let status = response.status();
            if status.is_success() {
                return read(response).await;
            }
            if !status.is_redirection() {
                return Err(NoFile::NotThere);
            }
            url = response
                .headers()
                .get(LOCATION)
                .and_then(|location| location.to_str().ok())
                .and_then(|location| url.join(location).ok())
                .ok_or(NoFile::NotThere)?;
        }
        Err(NoFile::NotThere)
    }

    async fn ask(&self, host: &Host, url: &Url) -> Result<reqwest::Response, NoFile> {
        #[cfg(feature = "test-endpoints")]
        if !self.is_test {
            my_mail_auth::guard::local_only(url);
        }
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(host.as_str().to_owned());
        // The error is not logged: it holds the address.
        self.client
            .get(url.clone())
            .send()
            .await
            .map_err(|_| NoFile::NoAnswer)
    }
}

/// An address that may be asked, with its host: HTTPS on its own port, a public name, no user in it.
///
/// The host is written into it as [`Host`] writes it, without a dot at its end. This is the one place
/// where a name is made uniform: from here on the address that is asked, the names whose addresses are
/// checked ([`PublicOnly`]) and the name the certificate is for are the same text.
fn allowed(mut url: Url) -> Option<(Host, Url)> {
    let host = Host::new(url.host_str()?).ok()?;
    let is_fine = url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && is_acceptable(&host);
    url.set_host(Some(host.as_str())).ok()?;
    is_fine.then_some((host, url))
}

async fn read(mut response: reqwest::Response) -> Result<Vec<u8>, NoFile> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| NoFile::NoAnswer)? {
        if bytes.len() + chunk.len() > MAX_FILE {
            return Err(NoFile::NotThere);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

/// Leads the names that were asked for to public addresses only. Any other name is the user's own
/// proxy, which may well be on their network.
struct PublicOnly {
    net: Net,
    asked: Arc<Mutex<HashSet<String>>>,
}

#[derive(Debug, thiserror::Error)]
#[error("not on the public internet")]
struct NotPublic;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        let net = self.net.clone();
        let is_asked = self
            .asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(name.as_str());
        Box::pin(async move {
            let host = Host::new(name.as_str())?;
            let addresses = if is_asked {
                net.public_addresses(&host).await.map_err(|_| NotPublic)?
            } else {
                net.addresses_of(&host).await
            };
            // Port 0: the client puts the address's own in its place. A test has another.
            let port = match net.port(443) {
                443 => 0,
                other => other,
            };
            let addresses = addresses
                .into_iter()
                .map(move |address| SocketAddr::new(address, port));
            Ok(Box::new(addresses) as Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_public_addresses_are_asked() {
        for (url, is_allowed) in [
            ("https://autoconfig.example.org/mail/config-v1.1.xml", true),
            ("http://autoconfig.example.org/", false),
            ("https://autoconfig.example.org:8443/", false),
            ("https://ann@example.org/", false),
            ("https://:x@example.org/", false),
            ("https://192.0.2.1/", false),
            ("https://93.184.215.14/", false),
            ("https://[::1]/", false),
            ("https://localhost/", false),
            ("https://router/", false),
            ("https://nas.local/", false),
            ("file:///etc/passwd", false),
        ] {
            assert_eq!(
                allowed(Url::parse(url).unwrap()).is_some(),
                is_allowed,
                "{url}"
            );
        }
        let (host, url) = allowed(Url::parse("https://A.Example.org./b?c").unwrap()).unwrap();
        assert_eq!(host.as_str(), "a.example.org");
        assert_eq!(url.as_str(), "https://a.example.org/b?c");
    }
}
