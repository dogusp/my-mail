//! One request over HTTPS and its answer, with limits. Nothing is followed and nothing repeated here, and no password
//! is known: that is the caller's.
//!
//! **Why this client and not `crates/mail-net`:** `WebDAV` is HTTP, and connections kept open, HTTP/2 and the proxies of
//! the system are not worth writing a second time. The three things `mail-net` is for are kept: the certificate is
//! checked by the system's rules (there is no way past it), a stranger's name leads to public addresses only, and the
//! connection goes to the very addresses that were looked at ([`Names`]). Behind a proxy the proxy looks names up; then
//! it is its network that counts, and the certificate still is the server's.

use std::error::Error as _;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use my_mail_net::Host;
use reqwest::header::{HeaderMap, HeaderValue};
use reqwest::{Method, StatusCode};
use url::Url;

use crate::error::{BadAnswer, Certificate, DavError, Network, Result};
use crate::net::{Names, Net, NotFound, NotPublic};

/// It says what asks and nothing else.
const USER_AGENT: &str = "my-mail";

/// How long things may take, and how large they may be.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Limits {
    /// Making a connection.
    pub connect: Duration,
    /// Each wait for more of an answer.
    pub silence: Duration,
    /// One request with its answer.
    pub request: Duration,
    /// The largest answer, in bytes.
    pub answer: usize,
    /// How long a request may wait on behalf of a busy server before that is an error.
    pub patience: Duration,
    /// How many requests run at once.
    pub at_once: usize,
    /// How many events or contacts are asked for in one request.
    pub portion: usize,
}

impl Default for Limits {
    /// 15 s to connect; 60 s without a word, since a server makes a long list before it says its first; five minutes
    /// in all; 64 MiB, as much as `crates/ical` reads; half a minute of patience; four requests at once, as for the
    /// other providers; fifty events a request, about what Apple's own programs ask for.
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(15),
            silence: Duration::from_mins(1),
            request: Duration::from_mins(5),
            answer: 64 * 1024 * 1024,
            patience: Duration::from_secs(30),
            at_once: 4,
            portion: 50,
        }
    }
}

/// A request without its sign-in.
#[derive(Clone)]
pub(crate) struct Call {
    pub(crate) method: Method,
    pub(crate) url: Url,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Bytes,
    /// It is about single events or contacts: that the server is "busy" then need not hold for anything else.
    pub(crate) is_lone: bool,
}

impl Call {
    pub(crate) fn new(method: &'static str, url: &Url) -> Self {
        // The names of this crate are valid tokens; `from_bytes` fails on nothing else.
        let method = Method::from_bytes(method.as_bytes()).unwrap_or(Method::GET);
        Self {
            method,
            url: url.clone(),
            headers: HeaderMap::new(),
            body: Bytes::new(),
            is_lone: false,
        }
    }

    /// Says that it is about single events or contacts.
    pub(crate) fn lone(mut self) -> Self {
        self.is_lone = true;
        self
    }

    pub(crate) fn header(mut self, name: &'static str, value: &str) -> Self {
        // One that can be no header is left out. What the request must not be sent without is a condition, below.
        if let Ok(value) = HeaderValue::from_bytes(value.as_bytes()) {
            self.headers.insert(name, value);
        }
        self
    }

    /// Only if it still has this version. `None` when that can't be said: without the condition the request would
    /// overwrite whatever is there, and `*` stands for any version.
    pub(crate) fn if_match(mut self, version: &str) -> Option<Self> {
        let value = HeaderValue::from_str(version).ok()?;
        if value.is_empty() || version == "*" {
            return None;
        }
        self.headers.insert("if-match", value);
        Some(self)
    }

    pub(crate) fn depth(self, depth: &'static str) -> Self {
        self.header("depth", depth)
    }

    pub(crate) fn xml(self, body: String) -> Self {
        self.body(body, "application/xml; charset=utf-8")
    }

    pub(crate) fn body(mut self, body: String, media_type: &str) -> Self {
        self.body = Bytes::from(body);
        self.header("content-type", media_type)
    }
}

/// An answer, whole.
pub(crate) struct Answer {
    pub(crate) status: u16,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Vec<u8>,
    /// Where it came from.
    pub(crate) url: Url,
}

impl Answer {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    pub(crate) fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// Why there is no answer.
#[derive(Debug)]
pub(crate) struct Failure {
    pub(crate) error: DavError,
    /// The server may have received the request.
    pub(crate) was_sent: bool,
}

impl Failure {
    pub(crate) const fn before(error: DavError) -> Self {
        Self {
            error,
            was_sent: false,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Http {
    client: reqwest::Client,
    names: Names,
    limits: Arc<Limits>,
    #[cfg(feature = "test-endpoints")]
    is_test: bool,
}

impl Http {
    /// It reads the system's certificates, so it is called where blocking is allowed.
    fn new(net: Net, limits: Limits) -> Result<Self> {
        #[cfg(feature = "test-endpoints")]
        let is_test = net.is_test();
        let mut builder = reqwest::Client::builder();
        if let Some(root) = net.root() {
            let root = reqwest::Certificate::from_der(root).map_err(|_| DavError::NoClient)?;
            builder = builder.no_proxy().tls_certs_only([root]);
        }
        let names = Names::new(net);
        let client = builder
            .user_agent(USER_AGENT)
            .https_only(true)
            .referer(false)
            // Each hop is checked by the caller.
            .redirect(reqwest::redirect::Policy::none())
            // A packed body could unpack to anything, and servers that pack give the version another name.
            .no_gzip()
            .no_brotli()
            .no_zstd()
            .no_deflate()
            .connect_timeout(limits.connect)
            .read_timeout(limits.silence)
            .timeout(limits.request)
            .pool_idle_timeout(Duration::from_secs(50))
            .dns_resolver(Arc::new(names.clone()))
            .build()
            .map_err(|_| DavError::NoClient)?;
        Ok(Self {
            client,
            names,
            limits: Arc::new(limits),
            #[cfg(feature = "test-endpoints")]
            is_test,
        })
    }

    pub(crate) async fn load(net: Net, limits: Limits) -> Result<Self> {
        tokio::task::spawn_blocking(move || Self::new(net, limits))
            .await
            .map_err(|_| DavError::NoClient)?
    }

    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Sends it once. `host` is that of `call.url`, `only_public` says where its name may lead.
    pub(crate) async fn send(
        &self,
        call: Call,
        host: &Host,
        only_public: bool,
    ) -> std::result::Result<Answer, Failure> {
        #[cfg(feature = "test-endpoints")]
        if !self.is_test {
            my_mail_auth::guard::local_only(&call.url);
        }
        self.names.mark(host, only_public);
        let method = call.method.clone();
        let url = call.url.clone();
        let mut request = self
            .client
            .request(call.method, call.url)
            .headers(call.headers);
        if !call.body.is_empty() {
            request = request.body(call.body);
        }
        // The error holds the address: it is sorted, and never logged.
        let response = request.send().await.map_err(|error| Failure {
            was_sent: !error.is_connect() && !error.is_builder(),
            error: sorted(&error),
        })?;
        let status = response.status();
        tracing::debug!(%method, status = status.as_u16(), "a calendar server answered");
        self.read(response, status, url)
            .await
            .map_err(|error| Failure {
                error,
                was_sent: true,
            })
    }

    async fn read(
        &self,
        mut response: reqwest::Response,
        status: StatusCode,
        url: Url,
    ) -> Result<Answer> {
        let headers = std::mem::take(response.headers_mut());
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|error| sorted(&error))? {
            if body.len() + chunk.len() > self.limits.answer {
                return Err(BadAnswer::TooLarge.into());
            }
            body.extend_from_slice(&chunk);
        }
        Ok(Answer {
            status: status.as_u16(),
            headers,
            body,
            url,
        })
    }
}

/// What an error of the client means. The reason is somewhere below it.
fn sorted(error: &reqwest::Error) -> DavError {
    let mut below = error.source();
    while let Some(cause) = below {
        if cause.is::<NotPublic>() {
            return DavError::NotPublic;
        }
        if cause.is::<NotFound>() {
            return Network::Lookup.into();
        }
        if let Some(tls) = tls_error(cause) {
            return certificate(tls).into();
        }
        below = cause.source();
    }
    if error.is_builder() {
        return DavError::NoClient;
    }
    if error.is_timeout() {
        Network::Timeout.into()
    } else if error.is_connect() {
        Network::Unreachable.into()
    } else {
        Network::Broken.into()
    }
}

/// The TLS library's own error in `error`. An `io::Error` leaves what is directly in it out of the chain of sources, and
/// the client puts one into another; so they are opened here.
fn tls_error<'a>(error: &'a (dyn std::error::Error + 'static)) -> Option<&'a rustls::Error> {
    let mut inner = error;
    loop {
        if let Some(tls) = inner.downcast_ref() {
            return Some(tls);
        }
        inner = inner.downcast_ref::<std::io::Error>()?.get_ref()?;
    }
}

fn certificate(error: &rustls::Error) -> Certificate {
    use rustls::CertificateError as Problem;
    let rustls::Error::InvalidCertificate(problem) = error else {
        return Certificate::Other;
    };
    match problem {
        Problem::NotValidForName | Problem::NotValidForNameContext { .. } => Certificate::WrongName,
        Problem::Expired
        | Problem::ExpiredContext { .. }
        | Problem::NotValidYet
        | Problem::NotValidYetContext { .. } => Certificate::Date,
        _ => Certificate::Untrusted,
    }
}
