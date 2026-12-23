//! Where an account's calendars or contacts are, and to which hosts its password may go.
//!
//! **A password goes to a confirmed host and to no other.** Confirmed is what my-mail knows by itself, what the user
//! typed, and what the user agreed to. A server that sends elsewhere, by a redirect or by naming an address in an
//! answer, gets nothing sent there: it ends in [`DavError::OtherHost`], and the user is asked.
//!
//! **iCloud** alone answers with numbered hosts of its own (`p42-caldav.icloud.com`). Asking about each would teach
//! people to agree without reading. So its numbered hosts belong to its two known ones: exactly this form, HTTPS on its
//! own port, and only for an account whose confirmed host is iCloud's. Nothing else is taken for family, not even the
//! same registrable domain: at a provider of web space anybody has a host in it.

use my_mail_net::Host;
use url::Url;

use crate::error::{DavError, OtherHost};
use crate::href::InvalidHref;
use crate::net::is_acceptable;

/// Calendars or contacts: two services, often at two hosts, sometimes with two passwords.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// `CalDAV`.
    Calendars,
    /// `CardDAV`.
    Contacts,
}

impl Kind {
    /// The name of its DNS record.
    pub(crate) const fn record(self) -> &'static str {
        match self {
            Self::Calendars => "_caldavs",
            Self::Contacts => "_carddavs",
        }
    }

    /// Where a web server says where it is (RFC 6764 5).
    pub(crate) const fn well_known(self) -> &'static str {
        match self {
            Self::Calendars => "/.well-known/caldav",
            Self::Contacts => "/.well-known/carddav",
        }
    }
}

/// Who named the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// my-mail knows it.
    Known,
    /// The user typed it.
    Typed,
    /// It is where the account's mail is, which was confirmed before.
    MailServer,
    /// The domain's DNS.
    Dns,
    /// A web server that points to it.
    Website,
}

impl Origin {
    /// Whether somebody else than my-mail and the user named it.
    #[must_use]
    pub const fn is_outside(self) -> bool {
        matches!(self, Self::Dns | Self::Website)
    }
}

/// A service whose host may see the password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    kind: Kind,
    base: Url,
    only_public: bool,
    others: Vec<(Host, u16)>,
}

/// A service somebody else named: the user has to agree before a password is typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unconfirmed {
    service: Service,
    origin: Origin,
    host: Host,
    is_elsewhere: bool,
}

impl Unconfirmed {
    pub(crate) fn new(service: Service, host: Host, origin: Origin, own: &str) -> Self {
        Self {
            is_elsewhere: registrable(host.as_str()) != registrable(own),
            service,
            origin,
            host,
        }
    }

    /// The server, to be shown.
    #[must_use]
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// The part of its name that somebody owns, to be shown larger: `example.co.uk` of `dav.example.co.uk`.
    #[must_use]
    pub fn owner(&self) -> &str {
        registrable(self.host.as_str())
    }

    /// Whether it belongs to somebody else than the address does.
    #[must_use]
    pub const fn is_elsewhere(&self) -> bool {
        self.is_elsewhere
    }

    /// Who named it.
    #[must_use]
    pub const fn origin(&self) -> Origin {
        self.origin
    }

    /// The user agreed.
    #[must_use]
    pub fn confirmed(self) -> Service {
        self.service
    }
}

/// The registrable domain of a host, or the host itself.
fn registrable(host: &str) -> &str {
    psl::domain_str(host).unwrap_or(host)
}

/// The port of an address with `https`.
fn port_of(url: &Url) -> u16 {
    url.port().unwrap_or(443)
}

impl Service {
    /// `None` for an address that can't be one.
    pub(crate) fn new(kind: Kind, base: &Url, only_public: bool) -> Option<Self> {
        let base = clean(base.clone())?;
        let host = Host::new(base.host_str()?).ok()?;
        (!only_public || is_acceptable(&host)).then_some(Self {
            kind,
            base,
            only_public,
            others: Vec::new(),
        })
    }

    /// The service of an account that exists, as it was stored: what [`base`](Self::base),
    /// [`only_public`](Self::only_public) and [`others`](Self::others) gave.
    ///
    /// # Errors
    /// When the text is no address with `https`.
    pub fn of_account(
        kind: Kind,
        base: &str,
        only_public: bool,
        others: Vec<(Host, u16)>,
    ) -> Result<Self, InvalidHref> {
        let url = Url::parse(base).map_err(|_| InvalidHref)?;
        if url.scheme() != "https" {
            return Err(InvalidHref);
        }
        let mut service = Self::new(kind, &url, only_public).ok_or(InvalidHref)?;
        service.others = others;
        Ok(service)
    }

    /// What it has.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// Where it begins, to be stored.
    #[must_use]
    pub fn base(&self) -> &str {
        self.base.as_str()
    }

    pub(crate) const fn base_url(&self) -> &Url {
        &self.base
    }

    /// Whether its name may lead to the public internet only, for as long as the account exists: a stranger named it,
    /// and can change where it leads at any time.
    #[must_use]
    pub const fn only_public(&self) -> bool {
        self.only_public
    }

    /// The further servers the user agreed to.
    #[must_use]
    pub fn others(&self) -> &[(Host, u16)] {
        &self.others
    }

    /// The user agreed that the password goes to this server too.
    #[must_use]
    pub fn allowing(mut self, other: OtherHost) -> Self {
        let OtherHost { host, port } = other;
        if !self.others.contains(&(host.clone(), port)) {
            self.others.push((host, port));
        }
        self
    }

    /// Checks an address that is about to be asked with the password: its host has to be confirmed. It comes back as it
    /// is asked: always with `https`, also when a server behind a proxy believes that it is spoken to without.
    pub(crate) fn check(&self, url: Url) -> Result<(Url, Host), DavError> {
        const NONE: DavError = DavError::BadAnswer(crate::error::BadAnswer::SomethingElse);
        let is_plain = url.scheme() == "http";
        let mut url = clean(url).ok_or(NONE)?;
        let host = Host::new(url.host_str().ok_or(NONE)?).map_err(|_| NONE)?;
        // Agreed to or not: a number leads into the user's own network without any name being looked up.
        if self.only_public && !is_acceptable(&host) {
            return Err(DavError::NotPublic);
        }
        let base_host = self.base.host_str().unwrap_or_default();
        let own = (host.as_str() == base_host).then(|| port_of(&self.base));
        let mut ports = own.into_iter().chain(
            self.others
                .iter()
                .filter(|(other, _)| *other == host)
                .map(|(_, port)| *port),
        );
        if is_plain {
            // A confirmed host, so it is asked where it was confirmed.
            if let Some(port) = ports.next() {
                url.set_port(Some(port)).map_err(|()| NONE)?;
                return Ok((url, host));
            }
            let _ = url.set_port(None);
        } else if ports.any(|port| port == port_of(&url)) {
            return Ok((url, host));
        }
        if url.port().is_none() && is_icloud(base_host) && is_icloud(host.as_str()) {
            return Ok((url, host));
        }
        Err(DavError::OtherHost(OtherHost {
            host,
            port: port_of(&url),
        }))
    }
}

/// An address as it is asked: `https`, a host as [`Host`] writes it, no user in it.
fn clean(mut url: Url) -> Option<Url> {
    if url.scheme() == "http" {
        // The standard port of the one is not that of the other.
        url.set_scheme("https").ok()?;
    }
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = Host::new(url.host_str()?).ok()?;
    url.set_host(Some(host.as_str())).ok()?;
    url.set_fragment(None);
    Some(url)
}

/// `caldav.icloud.com`, `contacts.icloud.com`, their numbered hosts, and the same in China.
fn is_icloud(host: &str) -> bool {
    let Some(name) = host
        .strip_suffix(".icloud.com")
        .or_else(|| host.strip_suffix(".icloud.com.cn"))
    else {
        return false;
    };
    let service = match name.split_once('-') {
        None => name,
        Some((number, service)) => {
            let is_number = number.strip_prefix('p').is_some_and(|digits| {
                (1..=4).contains(&digits.len()) && digits.bytes().all(|byte| byte.is_ascii_digit())
            });
            if !is_number {
                return false;
            }
            service
        }
    };
    matches!(service, "caldav" | "contacts")
}

/// A provider whose servers my-mail knows.
struct Known {
    domains: &'static [&'static str],
    /// Its servers for reading mail: a domain of one's own there is known by them.
    mail: &'static [&'static str],
    calendars: Option<&'static str>,
    contacts: Option<&'static str>,
}

/// Read on 2026-12-23 in the list of tested services of `DAVx⁵` (<https://www.davx5.com/tested-with>), which names the
/// addresses each provider's users need. None of these was asked. Domains that only DNS knows are not here: the look-up
/// finds them, and the user confirms.
///
/// Yahoo's contacts are missing on purpose: the list says that they are no longer offered. Zoho has other regions with
/// other addresses, which their users type.
const KNOWN: [Known; 15] = [
    Known {
        domains: &["icloud.com", "me.com", "mac.com"],
        mail: &["imap.mail.me.com"],
        calendars: Some("https://caldav.icloud.com/"),
        contacts: Some("https://contacts.icloud.com/"),
    },
    Known {
        domains: &["fastmail.com", "fastmail.fm"],
        mail: &["imap.fastmail.com"],
        calendars: Some("https://caldav.fastmail.com/"),
        contacts: Some("https://carddav.fastmail.com/"),
    },
    Known {
        domains: &["yahoo.com"],
        mail: &["imap.mail.yahoo.com"],
        calendars: Some("https://caldav.calendar.yahoo.com/"),
        contacts: None,
    },
    Known {
        domains: &["gmx.net", "gmx.at", "gmx.ch"],
        mail: &["imap.gmx.net"],
        calendars: Some("https://caldav.gmx.net/"),
        contacts: Some("https://carddav.gmx.net/"),
    },
    Known {
        domains: &["gmx.de"],
        mail: &[],
        calendars: Some("https://caldav.gmx.de/"),
        contacts: Some("https://carddav.gmx.de/"),
    },
    Known {
        domains: &["gmx.com"],
        mail: &["imap.gmx.com"],
        calendars: Some("https://caldav.gmx.com/"),
        contacts: Some("https://carddav.gmx.com/"),
    },
    Known {
        domains: &["mail.com"],
        mail: &["imap.mail.com"],
        calendars: Some("https://caldav.mail.com/"),
        contacts: Some("https://carddav.mail.com/"),
    },
    Known {
        domains: &["web.de"],
        mail: &["imap.web.de"],
        calendars: Some("https://caldav.web.de/"),
        contacts: Some("https://carddav.web.de/"),
    },
    Known {
        domains: &["zoho.com", "zohomail.com"],
        mail: &["imap.zoho.com", "imappro.zoho.com"],
        calendars: Some("https://calendar.zoho.com/"),
        contacts: Some("https://contacts.zoho.com/"),
    },
    Known {
        domains: &["zoho.eu", "zohomail.eu"],
        mail: &["imap.zoho.eu", "imappro.zoho.eu"],
        calendars: Some("https://calendar.zoho.eu/"),
        contacts: Some("https://contacts.zoho.eu/"),
    },
    Known {
        domains: &["mailbox.org"],
        mail: &["imap.mailbox.org"],
        calendars: Some("https://dav.mailbox.org/"),
        contacts: Some("https://dav.mailbox.org/"),
    },
    Known {
        domains: &["posteo.de", "posteo.net"],
        mail: &["posteo.de"],
        calendars: Some("https://posteo.de:8443/"),
        contacts: Some("https://posteo.de:8443/"),
    },
    Known {
        domains: &["runbox.com"],
        mail: &["mail.runbox.com"],
        calendars: Some("https://dav.runbox.com/"),
        contacts: Some("https://dav.runbox.com/"),
    },
    Known {
        domains: &["mailfence.com"],
        mail: &["imap.mailfence.com"],
        calendars: Some("https://mailfence.com/"),
        contacts: Some("https://mailfence.com/"),
    },
    Known {
        domains: &["t-online.de", "magenta.de"],
        mail: &["secureimap.t-online.de"],
        calendars: Some("https://spica.t-online.de/"),
        contacts: Some("https://spica.t-online.de/"),
    },
];

/// The service of a provider my-mail knows, by the domain of the address or by where its mail is.
pub(crate) fn known(kind: Kind, domain: &str, mail_server: Option<&Host>) -> Option<Service> {
    let entry = KNOWN.iter().find(|entry| {
        entry.domains.contains(&domain)
            || mail_server.is_some_and(|host| entry.mail.contains(&host.as_str()))
    })?;
    let base = match kind {
        Kind::Calendars => entry.calendars,
        Kind::Contacts => entry.contacts,
    }?;
    Service::new(kind, &Url::parse(base).ok()?, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service(base: &str) -> Service {
        Service::of_account(Kind::Calendars, base, false, Vec::new()).unwrap()
    }

    fn asks(service: &Service, url: &str) -> Result<String, DavError> {
        service
            .check(Url::parse(url).unwrap())
            .map(|(url, _)| url.to_string())
    }

    #[test]
    fn the_password_goes_to_the_confirmed_host_only() {
        let own = service("https://dav.example.org/dav/");
        assert_eq!(
            asks(&own, "https://DAV.example.org./x#y").unwrap(),
            "https://dav.example.org/x"
        );
        for elsewhere in [
            "https://example.org/",
            "https://other.example.org/",
            "https://dav.example.org.evil.example/",
            "https://dav.example.org:8443/",
            "https://127.0.0.1/",
            "https://caldav.icloud.com/",
            "http://evil.example/",
        ] {
            assert!(
                matches!(asks(&own, elsewhere), Err(DavError::OtherHost(_))),
                "{elsewhere}"
            );
        }
        for no_address in [
            "https://ann@dav.example.org/",
            "https://ann:x@dav.example.org/",
            "ftp://dav.example.org/",
            "file:///etc/passwd",
            "data:text/xml,a",
        ] {
            assert!(
                matches!(asks(&own, no_address), Err(DavError::BadAnswer(_))),
                "{no_address}"
            );
        }
    }

    #[test]
    fn a_server_behind_a_proxy_is_asked_with_encryption() {
        let own = service("https://dav.example.org:8443/");
        for url in [
            "http://dav.example.org/x",
            "http://dav.example.org:80/x",
            "http://dav.example.org:5232/x",
            "https://dav.example.org:8443/x",
        ] {
            assert_eq!(
                asks(&own, url).unwrap(),
                "https://dav.example.org:8443/x",
                "{url}"
            );
        }
        assert!(asks(&own, "https://dav.example.org/x").is_err());
    }

    #[test]
    fn what_the_user_agreed_to_counts_exactly() {
        let own = service("https://dav.example.org/");
        let Err(DavError::OtherHost(other)) = asks(&own, "https://store.example.net:444/a") else {
            panic!("another host")
        };
        assert_eq!(
            (other.host().as_str(), other.port()),
            ("store.example.net", 444)
        );
        let own = own.allowing(other.clone()).allowing(other);
        assert_eq!(own.others().len(), 1);
        assert!(asks(&own, "https://store.example.net:444/b").is_ok());
        assert!(asks(&own, "https://store.example.net/b").is_err());
        let stored = Service::of_account(
            own.kind(),
            own.base(),
            own.only_public(),
            own.others().to_vec(),
        );
        assert_eq!(stored.unwrap(), own);
    }

    #[test]
    fn icloud_has_numbered_hosts_and_nobody_else() {
        let icloud = service("https://caldav.icloud.com/");
        for host in [
            "p1-caldav.icloud.com",
            "p42-caldav.icloud.com:443",
            "p123-contacts.icloud.com",
            "contacts.icloud.com",
            "p7-caldav.icloud.com.cn",
        ] {
            assert!(
                asks(&icloud, &format!("https://{host}/1/")).is_ok(),
                "{host}"
            );
        }
        // From one numbered host to another: an account that was moved.
        let moved = service("https://p1-caldav.icloud.com/1/");
        assert!(asks(&moved, "https://p2-caldav.icloud.com/1/").is_ok());
        for host in [
            "p42-caldav.icloud.com:8443",
            "p-caldav.icloud.com",
            "p12345-caldav.icloud.com",
            "p4x-caldav.icloud.com",
            "x42-caldav.icloud.com",
            "p42-caldav.icloud.com.evil.example",
            "p42-caldav.evil.icloud.com",
            "p42-www.icloud.com",
            "www.icloud.com",
            "icloud.com",
            "p42-caldav-icloud.com",
            "evil-p42-caldav.icloud.com",
        ] {
            assert!(
                matches!(
                    asks(&icloud, &format!("https://{host}/1/")),
                    Err(DavError::OtherHost(_))
                ),
                "{host}"
            );
        }
        // The rule is iCloud's own.
        let other = service("https://caldav.example.org/");
        assert!(asks(&other, "https://p42-caldav.icloud.com/").is_err());
        assert!(asks(&other, "https://p42-caldav.example.org/").is_err());
    }

    #[test]
    fn a_stranger_names_public_hosts_only() {
        for base in [
            "https://192.0.2.1/",
            "https://localhost/",
            "https://nas.local/",
        ] {
            let url = Url::parse(base).unwrap();
            assert!(
                Service::new(Kind::Calendars, &url, true).is_none(),
                "{base}"
            );
            assert!(
                Service::new(Kind::Calendars, &url, false).is_some(),
                "{base}"
            );
        }
        for base in ["http://a.org/", "", "/x", "https://a@b.org/"] {
            assert!(
                Service::of_account(Kind::Calendars, base, false, vec![]).is_err(),
                "{base}"
            );
        }
    }

    #[test]
    fn known_providers() {
        let base = |kind, domain: &str, mail: Option<&str>| {
            let mail = mail.map(|host| Host::new(host).unwrap());
            known(kind, domain, mail.as_ref()).map(|service| service.base().to_owned())
        };
        assert_eq!(
            base(Kind::Contacts, "me.com", None).unwrap(),
            "https://contacts.icloud.com/"
        );
        // A domain of one's own there.
        assert_eq!(
            base(Kind::Calendars, "example.org", Some("imap.fastmail.com")).unwrap(),
            "https://caldav.fastmail.com/"
        );
        assert_eq!(base(Kind::Contacts, "yahoo.com", None), None);
        assert_eq!(base(Kind::Calendars, "example.org", None), None);
        // Every line can be used, and no domain is in two of them.
        let mut seen = std::collections::HashSet::new();
        for entry in &KNOWN {
            for domain in entry.domains.iter().chain(entry.mail) {
                assert!(seen.insert(domain) || *domain == "posteo.de", "{domain}");
            }
            for url in [entry.calendars, entry.contacts].into_iter().flatten() {
                let service = service(url);
                assert_eq!(service.base(), url);
                assert!(asks(&service, url).is_ok());
            }
        }
    }

    #[test]
    fn what_is_confirmed_shows_the_owner() {
        let url = Url::parse("https://dav.example.co.uk/").unwrap();
        let service = Service::new(Kind::Calendars, &url, true).unwrap();
        let host = Host::new("dav.example.co.uk").unwrap();
        let own = Unconfirmed::new(
            service.clone(),
            host.clone(),
            Origin::Dns,
            "mail.example.co.uk",
        );
        assert_eq!(own.owner(), "example.co.uk");
        assert!(!own.is_elsewhere());
        assert!(own.origin().is_outside());
        let other = Unconfirmed::new(service.clone(), host, Origin::Website, "other.co.uk");
        assert!(other.is_elsewhere());
        assert_eq!(other.host().as_str(), "dav.example.co.uk");
        assert_eq!(other.confirmed(), service);
    }
}
