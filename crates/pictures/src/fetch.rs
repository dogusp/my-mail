//! Fetching one remote picture the user allowed.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use my_mail_model::is_public_address;
use my_mail_sanitize::remote_picture_url;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{ACCEPT, ACCEPT_LANGUAGE, LOCATION};
use tokio::sync::Semaphore;
use url::Url;

use my_mail_sanitize::{Picture, PictureProblem};

/// The largest file that is read: a photograph from a phone, and far beyond any newsletter.
pub const MAX_PICTURE_BYTES: usize = 20 * 1024 * 1024;

/// How many redirects are followed: link trackers use two or three.
const MAX_REDIRECTS: usize = 5;

/// How many pictures are fetched at once, all messages together.
const AT_ONCE: usize = 8;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// For a whole picture, redirects included.
const TIMEOUT: Duration = Duration::from_secs(30);

/// What a common browser sends on Linux. Servers that refuse unknown programs answer it, and it does
/// not say that my-mail asks.
const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
                          Chrome/140.0.0.0 Safari/537.36";

/// Why there is no picture. Nothing in it names the address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    /// The address, or one it redirects to, is none a picture may come from.
    #[error("the picture's address is not allowed")]
    Address,
    /// The name leads to this computer or the user's own network.
    #[error("the picture's server is not on the public internet")]
    PrivateServer,
    /// More redirects than are followed.
    #[error("the picture's address redirects too often")]
    Redirects,
    /// The server answered with this status.
    #[error("the server answered {0}")]
    Status(u16),
    /// The file is larger than [`MAX_PICTURE_BYTES`].
    #[error("the picture's file is too large")]
    TooLarge,
    /// What came is no picture that is shown.
    #[error(transparent)]
    Picture(#[from] PictureProblem),
    /// It took too long.
    #[error("the server did not answer in time")]
    Timeout,
    /// No connection, or it broke, or its certificate is not trusted.
    #[error("the server could not be reached")]
    Unreachable,
    /// The HTTP client could not be made.
    #[error("the HTTP client could not be started")]
    Client,
}

/// Fetches pictures: each request alone, with nothing kept between them but open connections.
#[derive(Clone, Debug)]
pub struct Fetcher {
    http: reqwest::Client,
    asked: Arc<Asked>,
    turns: Arc<Semaphore>,
}

impl Fetcher {
    /// A fetcher over the system's names, certificates and proxy.
    ///
    /// # Errors
    ///
    /// [`FetchError::Client`] when the HTTP client cannot be made (no usable certificates).
    pub fn new() -> Result<Self, FetchError> {
        Self::with(reqwest::Client::builder(), Names::System)
    }

    /// A fetcher for tests: `names` answers every name, only `server` may be connected to although
    /// it is on this computer, and `certificate` (DER) is the one trusted.
    ///
    /// # Errors
    ///
    /// As [`new`](Self::new).
    #[cfg(feature = "test-endpoints")]
    pub fn for_tests(
        names: HashMap<String, Vec<SocketAddr>>,
        server: SocketAddr,
        certificate: &[u8],
    ) -> Result<Self, FetchError> {
        let certificate =
            reqwest::Certificate::from_der(certificate).map_err(|_| FetchError::Client)?;
        let builder = reqwest::Client::builder()
            .no_proxy()
            .tls_certs_only([certificate]);
        Self::with(builder, Names::Fixed { names, server })
    }

    fn with(builder: reqwest::ClientBuilder, names: Names) -> Result<Self, FetchError> {
        let asked = Arc::new(Asked {
            hosts: Mutex::default(),
            names,
        });
        let http = builder
            .user_agent(USER_AGENT)
            .https_only(true)
            .referer(false)
            // Each hop is checked in `follow`.
            .redirect(reqwest::redirect::Policy::none())
            // A picture is compressed already; a body that says otherwise could unpack to anything.
            .no_gzip()
            .no_brotli()
            .no_zstd()
            .no_deflate()
            .connect_timeout(CONNECT_TIMEOUT)
            .dns_resolver(Arc::new(Resolver(Arc::clone(&asked))))
            .build()
            .map_err(|_| FetchError::Client)?;
        Ok(Self {
            http,
            asked,
            turns: Arc::new(Semaphore::new(AT_ONCE)),
        })
    }

    /// The picture at `url`.
    ///
    /// # Errors
    ///
    /// [`FetchError`]: the address may not be asked, or there is no picture there that is shown.
    pub async fn fetch(&self, url: &str) -> Result<Picture, FetchError> {
        let url = remote_picture_url(url).ok_or(FetchError::Address)?;
        let Ok(_turn) = self.turns.acquire().await else {
            return Err(FetchError::Client);
        };
        let bytes = tokio::time::timeout(TIMEOUT, self.follow(url))
            .await
            .map_err(|_| FetchError::Timeout)??;
        Ok(Picture::read(bytes)?)
    }

    async fn follow(&self, mut url: Url) -> Result<Vec<u8>, FetchError> {
        for _ in 0..=MAX_REDIRECTS {
            let response = self.ask(&url).await?;
            let status = response.status();
            if !status.is_redirection() {
                if !status.is_success() {
                    return Err(FetchError::Status(status.as_u16()));
                }
                return read(response).await;
            }
            let next = response
                .headers()
                .get(LOCATION)
                .and_then(|location| location.to_str().ok())
                .and_then(|location| url.join(location).ok())
                .ok_or(FetchError::Status(status.as_u16()))?;
            url = remote_picture_url(next.as_str()).ok_or(FetchError::Address)?;
        }
        Err(FetchError::Redirects)
    }

    async fn ask(&self, url: &Url) -> Result<reqwest::Response, FetchError> {
        #[cfg(feature = "test-endpoints")]
        if matches!(self.asked.names, Names::System) {
            my_mail_auth::guard::local_only(url);
        }
        let host = url.host_str().ok_or(FetchError::Address)?;
        let _asked = self.asked.for_picture(host);
        match self.send(url).await {
            // A server may close a connection it kept open at the moment it is asked again. That says nothing about the picture.
            Err(error) if !error.is_connect() && problem(&error) == FetchError::Unreachable => {
                self.send(url).await
            }
            result => result,
        }
        .map_err(|error| problem(&error))
    }

    async fn send(&self, url: &Url) -> reqwest::Result<reqwest::Response> {
        self.http
            .get(url.clone())
            .header(
                ACCEPT,
                "image/webp,image/png,image/jpeg,image/gif,*/*;q=0.1",
            )
            .header(ACCEPT_LANGUAGE, "en")
            .send()
            .await
    }
}

async fn read(mut response: reqwest::Response) -> Result<Vec<u8>, FetchError> {
    let announced = response.content_length().unwrap_or(0);
    if announced > MAX_PICTURE_BYTES as u64 {
        return Err(FetchError::TooLarge);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| problem(&error))? {
        if bytes.len() + chunk.len() > MAX_PICTURE_BYTES {
            return Err(FetchError::TooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn problem(error: &reqwest::Error) -> FetchError {
    if error.is_timeout() {
        return FetchError::Timeout;
    }
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        if cause.is::<PrivateServer>() {
            return FetchError::PrivateServer;
        }
        // An `io::Error` hands out what is inside the error it wraps, not that error itself.
        if let Some(inner) = cause
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref)
            && inner.is::<PrivateServer>()
        {
            return FetchError::PrivateServer;
        }
        source = cause.source();
    }
    FetchError::Unreachable
}

/// Who answers names.
#[derive(Debug)]
enum Names {
    System,
    #[cfg(feature = "test-endpoints")]
    Fixed {
        names: HashMap<String, Vec<SocketAddr>>,
        server: SocketAddr,
    },
}

/// A name leads to an address that is not on the public internet.
#[derive(Debug, thiserror::Error)]
#[error("not on the public internet")]
struct PrivateServer;

/// Resolves the names the client connects to. The names of pictures must lead to the public
/// internet: a message could otherwise reach the user's router under a public name. Another name is
/// the user's own proxy, which may well be on their network.
#[derive(Debug)]
struct Asked {
    /// The hosts pictures are being fetched from, and how many from each.
    hosts: Mutex<HashMap<String, usize>>,
    names: Names,
}

impl Asked {
    fn hosts(&self) -> MutexGuard<'_, HashMap<String, usize>> {
        self.hosts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn for_picture(self: &Arc<Self>, host: &str) -> AskedHost {
        *self.hosts().entry(host.to_owned()).or_default() += 1;
        AskedHost {
            asked: Arc::clone(self),
            host: host.to_owned(),
        }
    }

    fn may_connect(&self, address: IpAddr) -> bool {
        #[cfg(feature = "test-endpoints")]
        if let Names::Fixed { server, .. } = &self.names {
            return address == server.ip();
        }
        is_public_address(address)
    }

    async fn look_up(&self, name: &str) -> io::Result<Vec<SocketAddr>> {
        match &self.names {
            #[cfg(feature = "test-endpoints")]
            Names::Fixed { names, .. } => names
                .get(name)
                .cloned()
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound)),
            // Port 0: the client puts the address's own in its place.
            Names::System => {
                #[cfg(feature = "test-endpoints")]
                my_mail_auth::guard::local_name(name)?;
                Ok(tokio::net::lookup_host((name, 0)).await?.collect())
            }
        }
    }
}

/// While it lives, its host is a picture's.
struct AskedHost {
    asked: Arc<Asked>,
    host: String,
}

impl Drop for AskedHost {
    fn drop(&mut self) {
        let mut hosts = self.asked.hosts();
        if let Some(count) = hosts.get_mut(&self.host) {
            *count -= 1;
            if *count == 0 {
                hosts.remove(&self.host);
            }
        }
    }
}

/// [`Asked`] as the client takes it.
struct Resolver(Arc<Asked>);

impl Resolve for Resolver {
    fn resolve(&self, name: Name) -> Resolving {
        let asked = Arc::clone(&self.0);
        Box::pin(async move {
            let host = name.as_str();
            let picture = asked.hosts().contains_key(host);
            let addresses = asked.look_up(host).await?;
            // One private address among public ones is refused with them: which one is used is not
            // decided here.
            if picture
                && !addresses
                    .iter()
                    .all(|address| asked.may_connect(address.ip()))
            {
                return Err(PrivateServer.into());
            }
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}
