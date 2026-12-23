//! Small files from web servers that strangers named: over HTTPS, from the public internet, with limits. No cookies, no
//! word about who asks, and the browser's own files are not touched.

use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use my_mail_net::Host;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{CONTENT_TYPE, LOCATION};
use reqwest::redirect::Policy;
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use url::Url;

use crate::Problem;
use crate::net::{Net, public_name};

/// It says what asks and nothing else.
const USER_AGENT: &str = "my-mail";

/// The HTTP client could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the web client could not be started")]
pub struct NoWebClient;

/// What an answer may be.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rules {
    /// How many redirects are followed, each held to the same rules.
    pub(crate) redirects: usize,
    /// The largest answer.
    pub(crate) size: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct Web {
    client: Client,
    limit: Duration,
    /// The names that were asked for. Any other is the person's own proxy.
    asked: Arc<Mutex<HashSet<String>>>,
    #[cfg(feature = "test-endpoints")]
    is_test: bool,
}

impl Web {
    /// `root` is the one authority a test believes.
    pub(crate) fn new(net: Net, limit: Duration, root: Option<&[u8]>) -> Result<Self, NoWebClient> {
        let asked = Arc::new(Mutex::new(HashSet::new()));
        #[cfg(feature = "test-endpoints")]
        let is_test = net.is_test();
        let mut builder = Client::builder();
        if let Some(root) = root {
            let root = reqwest::Certificate::from_der(root).map_err(|_| NoWebClient)?;
            builder = builder.no_proxy().tls_certs_only([root]);
        }
        let resolver = PublicOnly {
            net,
            asked: Arc::clone(&asked),
        };
        let client = builder
            .user_agent(USER_AGENT)
            .https_only(true)
            .referer(false)
            // Each hop is checked in `follow`.
            .redirect(Policy::none())
            // A packed body could unpack to anything.
            .no_gzip()
            .no_brotli()
            .no_zstd()
            .no_deflate()
            .timeout(limit)
            .dns_resolver(Arc::new(resolver))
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

    /// The file at `url`, redirects and all within the time. `None` if the server says that there is none.
    pub(crate) async fn get(&self, url: Url, rules: Rules) -> Result<Option<Vec<u8>>, Problem> {
        self.in_time(self.follow(url, rules)).await
    }

    /// The answer to a question that has a body.
    pub(crate) async fn post(
        &self,
        url: Url,
        body: Vec<u8>,
        rules: Rules,
    ) -> Result<Vec<u8>, Problem> {
        self.in_time(async {
            let url = self.allowed(url)?;
            let request = self.client.post(url).body(body);
            let request = request.header(CONTENT_TYPE, "application/json");
            let response = send(request).await?;
            match response.status() {
                StatusCode::OK => read(response, rules.size).await,
                status => Err(refusal(status)),
            }
        })
        .await
    }

    async fn in_time<T>(
        &self,
        work: impl Future<Output = Result<T, Problem>>,
    ) -> Result<T, Problem> {
        let done = tokio::time::timeout(self.limit, work).await;
        done.unwrap_or(Err(Problem::NoAnswer))
    }

    async fn follow(&self, mut url: Url, rules: Rules) -> Result<Option<Vec<u8>>, Problem> {
        for _ in 0..=rules.redirects {
            url = self.allowed(url)?;
            let response = send(self.client.get(url.clone())).await?;
            let status = response.status();
            match status {
                StatusCode::OK => return read(response, rules.size).await.map(Some),
                StatusCode::NOT_FOUND | StatusCode::GONE => return Ok(None),
                _ if !status.is_redirection() => return Err(refusal(status)),
                _ => {}
            }
            let target = response.headers().get(LOCATION);
            let target = target.and_then(|target| target.to_str().ok());
            let target = target.and_then(|target| url.join(target).ok());
            url = target.ok_or(Problem::Unexpected)?;
        }
        Err(Problem::Unexpected)
    }

    /// The address with its host in the one form in which it is asked, looked up and compared with the certificate; if it may
    /// be asked at all.
    fn allowed(&self, url: Url) -> Result<Url, Problem> {
        let (host, url) = allowed(url).ok_or(Problem::Unexpected)?;
        #[cfg(feature = "test-endpoints")]
        if !self.is_test {
            my_mail_auth::guard::local_only(&url);
        }
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.insert(host.as_str().to_owned());
        Ok(url)
    }
}

/// HTTPS on its own port, a public name, nobody's user name or password in it.
fn allowed(mut url: Url) -> Option<(Host, Url)> {
    let host = public_name(url.host_str()?)?;
    let is_fine = url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    url.set_host(Some(host.as_str())).ok()?;
    is_fine.then_some((host, url))
}

async fn send(request: RequestBuilder) -> Result<Response, Problem> {
    // The error is not logged: it holds the address.
    request.send().await.map_err(|_| Problem::NoAnswer)
}

fn refusal(status: StatusCode) -> Problem {
    match status {
        StatusCode::TOO_MANY_REQUESTS => Problem::Busy,
        // Also one that asks for a password: nobody is asked for one because of a stranger's server.
        _ => Problem::Unexpected,
    }
}

async fn read(mut response: Response, size: usize) -> Result<Vec<u8>, Problem> {
    let mut bytes = Vec::new();
    while let Some(piece) = response.chunk().await.map_err(|_| Problem::NoAnswer)? {
        if bytes.len() + piece.len() > size {
            return Err(Problem::Unexpected);
        }
        bytes.extend_from_slice(&piece);
    }
    Ok(bytes)
}

/// Leads the names that were asked for to public addresses only. Any other name is the person's own proxy, which may
/// well be in his network.
struct PublicOnly {
    net: Net,
    asked: Arc<Mutex<HashSet<String>>>,
}

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        let net = self.net.clone();
        let asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        let is_asked = asked.contains(name.as_str());
        drop(asked);
        Box::pin(async move {
            let found = if is_asked {
                net.public_addresses(&Host::new(name.as_str())?).await?
            } else {
                net.addresses(name.as_str()).await?
            };
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_public_addresses_are_asked() {
        for (url, is_allowed) in [
            ("https://openpgpkey.example.org/a?l=b", true),
            ("http://openpgpkey.example.org/", false),
            ("https://example.org:8443/", false),
            ("https://ann@example.org/", false),
            ("https://:x@example.org/", false),
            ("https://192.0.2.1/", false),
            ("https://[::1]/", false),
            ("https://localhost/", false),
            ("https://nas.local/", false),
            ("file:///etc/passwd", false),
        ] {
            let read = allowed(Url::parse(url).unwrap());
            assert_eq!(read.is_some(), is_allowed, "{url}");
        }
        let (host, url) = allowed(Url::parse("https://A.Example.org./b?c").unwrap()).unwrap();
        assert_eq!(host.as_str(), "a.example.org");
        assert_eq!(url.as_str(), "https://a.example.org/b?c");
    }
}
