//! From an address, or from what the user typed, to the service (RFC 6764), without a password.
//!
//! | Step | What is asked | Who learns what |
//! | --- | --- | --- |
//! | 1. The providers my-mail knows | nothing | nobody |
//! | 2. SRV and TXT | DNS | the resolver learns the domain |
//! | 3. `/.well-known/caldav` | the domain's own web server | that somebody wants a calendar |
//! | 4. The same | the server the account's mail is at | the same |
//!
//! No step sends the address or the password. What a stranger named counts only when its name leads to the public
//! internet, and the user confirms it ([`Unconfirmed`]) before a password goes there.

use std::time::Duration;

use my_mail_net::Host;
use url::Url;

use crate::error::{Certificate, DavError, Network, Result};
use crate::http::{Call, Http, Limits};
use crate::net::{Answer, Net, is_acceptable};
use crate::service::{Kind, Origin, Service, Unconfirmed, known};
use crate::xml;

/// How many redirects are followed, each held to the same rules.
const MAX_REDIRECTS: usize = 5;

/// Where servers are when nobody says so: Nextcloud, Baïkal, `SOGo`, Stalwart, Synology and others.
const fn usual(kind: Kind) -> [&'static str; 6] {
    let own = match kind {
        Kind::Calendars => "/caldav/",
        Kind::Contacts => "/carddav/",
    };
    [
        "/remote.php/dav/",
        "/dav.php/",
        "/SOGo/dav/",
        "/dav/",
        own,
        "/",
    ]
}

/// A service that was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// The password may be used there.
    Ready(Service),
    /// The user has to confirm it first.
    Confirm(Unconfirmed),
}

/// Why none was found.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NotFound {
    /// Nobody names one, and nobody answers as one.
    #[error("no calendar or contacts server was found")]
    Nothing,
    /// Neither DNS nor any server answered.
    #[error("nobody answered")]
    Offline,
    /// One was named that leads into the user's own network. A stranger could have named it, so it is not used; the user
    /// can type it.
    #[error("the server is in this network")]
    Private(Host),
    /// It is there and could not prove who it is.
    #[error(transparent)]
    Certificate(#[from] Certificate),
    /// What was typed is no address of a server.
    #[error("this is no address of a server")]
    NoAddress,
    /// What was typed begins with `http:`. Nothing is used without encryption.
    #[error("the server has to be reached with encryption")]
    NoEncryption,
}

/// Looks services up. Cheap to clone.
#[derive(Clone)]
pub struct Finder {
    net: Net,
    http: Http,
}

impl std::fmt::Debug for Finder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Finder")
    }
}

/// What answers at an address.
enum Look {
    /// A server of the kind that is looked for, here.
    There(Url),
    /// Something else, or nothing.
    Other,
    Silent,
    Private(Host),
    Untrusted(Certificate),
}

fn limits() -> Limits {
    Limits {
        connect: Duration::from_secs(8),
        silence: Duration::from_secs(12),
        request: Duration::from_secs(15),
        answer: 256 * 1024,
        ..Limits::default()
    }
}

/// What the steps said that did not find anything, the most useful first.
#[derive(Default)]
struct Left {
    private: Option<Host>,
    certificate: Option<Certificate>,
    has_answer: bool,
}

impl Left {
    fn note(&mut self, look: Look) -> Option<Url> {
        match look {
            Look::There(url) => return Some(url),
            Look::Other => self.has_answer = true,
            Look::Silent => {}
            Look::Private(host) => {
                self.private.get_or_insert(host);
            }
            Look::Untrusted(certificate) => {
                self.certificate.get_or_insert(certificate);
            }
        }
        None
    }

    fn result(self) -> NotFound {
        if let Some(host) = self.private {
            NotFound::Private(host)
        } else if let Some(certificate) = self.certificate {
            NotFound::Certificate(certificate)
        } else if self.has_answer {
            NotFound::Nothing
        } else {
            NotFound::Offline
        }
    }
}

impl Finder {
    /// Reads the certificates this computer trusts.
    ///
    /// # Errors
    /// [`DavError::NoClient`].
    pub async fn load() -> Result<Self> {
        Self::over(Net::default()).await
    }

    /// The same over a network of a test's own.
    ///
    /// # Errors
    /// [`DavError::NoClient`].
    #[cfg(feature = "test-endpoints")]
    pub async fn for_tests(network: crate::net::TestNetwork) -> Result<Self> {
        Self::over(Net::for_tests(network)).await
    }

    async fn over(net: Net) -> Result<Self> {
        Ok(Self {
            http: Http::load(net.clone(), limits()).await?,
            net,
        })
    }

    /// Looks up where the calendars or contacts of an address are. `domain` is its domain, `mail_server` where its mail
    /// is read and whether that name may lead to the public internet only: a server the user confirmed.
    ///
    /// # Errors
    /// Why there is none.
    pub async fn find(
        &self,
        kind: Kind,
        domain: &str,
        mail_server: Option<(&Host, bool)>,
    ) -> std::result::Result<Found, NotFound> {
        let domain = Host::new(domain)
            .ok()
            .filter(is_acceptable)
            .ok_or(NotFound::NoAddress)?;
        if let Some(service) = known(
            kind,
            domain.as_str(),
            mail_server.as_ref().map(|(host, _)| *host),
        ) {
            return Ok(Found::Ready(service));
        }
        let mut left = Left::default();
        match self
            .net
            .dns()
            .await
            .service(kind.record(), domain.as_str())
            .await
        {
            Answer::Found(named) => {
                left.has_answer = true;
                let path = named.path.as_deref().unwrap_or(kind.well_known());
                if let Some(url) = address(&named.host, named.port, path)
                    && let Some(at) = left.note(self.look(url, true).await)
                    && let Some(found) = confirm(kind, &at, Origin::Dns, domain.as_str())
                {
                    return Ok(found);
                }
            }
            Answer::None => left.has_answer = true,
            Answer::Silent => {}
        }
        let own = address(&domain, 443, kind.well_known());
        let mail = mail_server
            .filter(|(host, _)| host.as_str() != domain.as_str())
            .and_then(|(host, only_public)| {
                Some((only_public, address(host, 443, kind.well_known())?))
            });
        let (own, mail_look) = tokio::join!(
            async {
                match own {
                    Some(url) => self.look(url, true).await,
                    None => Look::Other,
                }
            },
            async {
                match &mail {
                    Some((only_public, url)) => Some(self.look(url.clone(), *only_public).await),
                    None => None,
                }
            }
        );
        // The mail server was confirmed; what it says about itself needs no second question, so it comes first.
        if let (Some(look), Some((host, only_public))) = (mail_look, mail_server)
            && let Some(at) = left.note(look)
        {
            let found = if at.host_str() == Some(host.as_str()) {
                Service::new(kind, &at, only_public).map(Found::Ready)
            } else {
                confirm(kind, &at, Origin::Website, domain.as_str())
            };
            if let Some(found) = found {
                return Ok(found);
            }
        }
        if let Some(at) = left.note(own)
            && let Some(found) = confirm(kind, &at, Origin::Website, domain.as_str())
        {
            return Ok(found);
        }
        Err(left.result())
    }

    /// Finds the service at a server the user typed: its name, or the address its page shows.
    ///
    /// # Errors
    /// Why there is none.
    pub async fn typed(&self, kind: Kind, text: &str) -> std::result::Result<Found, NotFound> {
        let text = text.trim();
        let lower = text.to_ascii_lowercase();
        if lower.starts_with("http:") {
            return Err(NotFound::NoEncryption);
        }
        let text = if lower.starts_with("https:") {
            text.to_owned()
        } else if text.contains("://") || text.is_empty() {
            return Err(NotFound::NoAddress);
        } else {
            format!("https://{text}")
        };
        let base = Url::parse(&text).map_err(|_| NotFound::NoAddress)?;
        // Without a user in it: that is another field.
        let service = Service::new(kind, &base, false).ok_or(NotFound::NoAddress)?;
        let base = service.base_url();
        let mut places = Vec::new();
        if base.path() != "/" {
            places.push(base.clone());
        }
        for path in [kind.well_known()].into_iter().chain(usual(kind)) {
            let mut url = base.clone();
            url.set_query(None);
            url.set_path(path);
            places.push(url);
        }
        let mut left = Left::default();
        for place in places {
            let look = self.look(place, false).await;
            // Nobody answers there, or not as they should: another path helps nothing.
            let is_over = matches!(look, Look::Silent | Look::Untrusted(_));
            if let Some(at) = left.note(look) {
                let is_here = at.host_str() == base.host_str()
                    && at.port_or_known_default() == base.port_or_known_default();
                let found = if is_here {
                    Service::new(kind, &at, false).map(Found::Ready)
                } else {
                    confirm(
                        kind,
                        &at,
                        Origin::Website,
                        base.host_str().unwrap_or_default(),
                    )
                };
                if let Some(found) = found {
                    return Ok(found);
                }
            }
            if is_over {
                break;
            }
        }
        Err(left.result())
    }

    /// Asks an address, without a sign-in, whether it is the kind of server that is looked for, and follows where it
    /// points. `401` counts: such a server wants to know who asks.
    async fn look(&self, url: Url, only_public: bool) -> Look {
        let mut url = url;
        let mut only_public = only_public;
        for _ in 0..=MAX_REDIRECTS {
            let Some(host) = url.host_str().and_then(|host| Host::new(host).ok()) else {
                return Look::Other;
            };
            if only_public && !is_acceptable(&host) {
                return Look::Private(host);
            }
            let call = Call::new("PROPFIND", &url).depth("0").xml(xml::document(
                "D:propfind",
                "<D:prop><D:current-user-principal/></D:prop>",
            ));
            let answer = match self.http.send(call, &host, only_public).await {
                Ok(answer) => answer,
                Err(failure) => {
                    return match failure.error {
                        DavError::NotPublic => Look::Private(host),
                        DavError::Certificate(certificate) => Look::Untrusted(certificate),
                        DavError::Offline(
                            Network::Lookup | Network::Unreachable | Network::Timeout,
                        ) => Look::Silent,
                        _ => Look::Other,
                    };
                }
            };
            match answer.status {
                207 | 401 => return Look::There(url),
                301 | 302 | 303 | 307 | 308 => {
                    let Some(mut next) = answer
                        .header("location")
                        .and_then(|location| url.join(location).ok())
                    else {
                        return Look::Other;
                    };
                    let is_same_host = next.host_str() == url.host_str();
                    // A server behind a proxy believes that it is spoken to without encryption.
                    if next.scheme() == "http"
                        && is_same_host
                        && (next.set_scheme("https").is_err() || next.set_port(url.port()).is_err())
                    {
                        return Look::Other;
                    }
                    if next.scheme() != "https"
                        || !next.username().is_empty()
                        || next.password().is_some()
                    {
                        return Look::Other;
                    }
                    // From here on a stranger's word leads.
                    only_public |= !is_same_host;
                    url = next;
                }
                _ => return Look::Other,
            }
        }
        Look::Other
    }
}

fn address(host: &Host, port: u16, path: &str) -> Option<Url> {
    let mut url = Url::parse(&format!("https://{}/", host.as_str())).ok()?;
    url.set_port(Some(port)).ok()?;
    url.set_path(path);
    Some(url)
}

/// A service a stranger named.
fn confirm(kind: Kind, at: &Url, origin: Origin, own: &str) -> Option<Found> {
    let service = Service::new(kind, at, true)?;
    let host = Host::new(at.host_str()?).ok()?;
    Some(Found::Confirm(Unconfirmed::new(service, host, origin, own)))
}
