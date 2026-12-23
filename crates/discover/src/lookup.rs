//! From an address to its settings: the table inside my-mail, then the domain itself.
//!
//! | Step | What is asked | Who learns what |
//! | --- | --- | --- |
//! | 1. The table | nothing | nobody |
//! | 2. MX | DNS | the resolver learns the domain, as with any mail |
//! | 3. SRV (RFC 6186) | DNS | the same |
//! | 4. Autoconfig | the domain's own web server, over HTTPS | that somebody wants its mail settings |
//! | 5. The usual names | the domain's own servers, a TLS handshake | the same |
//! | 6. Thunderbird's list | a third party, over HTTPS | the domain; only when the user presses the button |
//!
//! No step sends the address. Plain HTTP and Exchange's autodiscover are never used. What a step
//! finds counts only when both servers have public names that lead to public addresses.

use my_mail_net::Host;

use crate::address::{Address, Domain};
use crate::autoconfig::{self, FileServer};
use crate::discoverer::{Discoverer, Network};
use crate::net::{Answer, Dns, Named, Unreachable, is_acceptable};
use crate::provider::Provider;
use crate::settings::{Encryption, Origin, Server, Settings, Side, Way};
use crate::table::{self, Entry};
use crate::web::NoFile;

/// Thunderbird's list, by domain.
const THUNDERBIRD: &str = "https://v1.ispdb.net/";

/// What is known about an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// A Microsoft address: its sign-in is in the browser, and there are no servers to set up.
    Microsoft,
    /// Both servers. [`Settings::ready`] says whether the user has to confirm them first.
    Found(Box<Settings>),
    /// Nothing.
    NotFound(Box<NotFound>),
}

/// Why nothing was found, and what can be filled in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NotFound {
    /// What stands in the way, when it is the network and not the domain.
    pub obstacle: Option<Obstacle>,
    /// Servers that were named and lead into the user's own network. They are not used: a stranger could
    /// have named them. In an office or over a VPN they can be the company's own, so the user is told
    /// and can type them.
    pub private: Private,
    /// One half that was found, for the fields. It comes from outside.
    pub incoming: Option<Server>,
    /// The other.
    pub outgoing: Option<Server>,
}

/// Names that are shown to the user and never connected to because of the look-up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Private {
    /// Of incoming mail.
    pub incoming: Option<Server>,
    /// Of outgoing mail.
    pub outgoing: Option<Server>,
}

impl Private {
    /// Whether none was named.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.incoming.is_none() && self.outgoing.is_none()
    }
}

/// What stands between this computer and the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Obstacle {
    /// This computer is offline: neither DNS nor any server answered.
    Offline,
    /// The network asks for a sign-in of its own first.
    NetworkSignIn,
}

impl Outcome {
    fn of(settings: Settings) -> Self {
        if settings.provider == Some(Provider::Microsoft) {
            Self::Microsoft
        } else {
            Self::Found(Box::new(settings))
        }
    }
}

/// What the steps after the table found of one source.
#[derive(Default)]
struct Halves {
    incoming: Option<Server>,
    outgoing: Option<Server>,
}

impl Discoverer {
    /// Looks an address up, first in the table inside the app, then at the domain itself, without
    /// Thunderbird's list.
    /// To be called when the user goes on, never while they type.
    pub async fn look_up(&self, address: &Address, network: Network) -> Outcome {
        let domain = address.domain();
        if let Some(settings) = known(address) {
            tracing::debug!("the table knows the domain");
            return Outcome::of(settings);
        }
        if let Some(obstacle) = obstacle(network) {
            return Outcome::NotFound(Box::new(NotFound {
                obstacle: Some(obstacle),
                ..NotFound::default()
            }));
        }
        let dns = self.net.dns().await;
        let mail_servers = dns.mail_servers(domain).await;
        if let Answer::Found(hosts) = &mail_servers
            && let Some(settings) = hosts.iter().find_map(|host| by_mail_server(host, address))
        {
            tracing::debug!("the table knows the domain's mail server");
            return Outcome::of(settings);
        }

        let mut is_silent = mail_servers == Answer::Silent;
        let mut left = NotFound::default();
        let ((services, services_silent), (file, file_silent)) =
            tokio::join!(self.services(&dns, address), self.own_file(address));
        is_silent &= services_silent && file_silent;
        for (origin, halves) in [(Origin::Dns, services), (Origin::Website, file)] {
            if let Some(outcome) = self.settle(address, origin, halves, &mut left).await {
                return outcome;
            }
        }
        if is_silent {
            left.obstacle = Some(Obstacle::Offline);
            return Outcome::NotFound(Box::new(left));
        }
        let guess = self.usual_names(address).await;
        if let Some(outcome) = self.settle(address, Origin::Guess, guess, &mut left).await {
            return outcome;
        }
        tracing::debug!("no settings were found");
        Outcome::NotFound(Box::new(left))
    }

    /// Asks Thunderbird's public list. Its server learns the domain and this computer's internet
    /// address, so only the user's own button may call it.
    pub async fn ask_thunderbird(&self, address: &Address, network: Network) -> Outcome {
        let mut left = NotFound {
            obstacle: obstacle(network),
            ..NotFound::default()
        };
        if left.obstacle.is_some() {
            return Outcome::NotFound(Box::new(left));
        }
        let url = format!("{THUNDERBIRD}{}", address.domain().as_str());
        let halves = match self.web.fetch(&url).await {
            Ok(bytes) => read_file(&bytes, address),
            Err(NoFile::NotThere) => Halves::default(),
            Err(NoFile::NoAnswer) => {
                left.obstacle = Some(Obstacle::Offline);
                Halves::default()
            }
        };
        match self
            .settle(address, Origin::Thunderbird, halves, &mut left)
            .await
        {
            Some(outcome) => outcome,
            None => Outcome::NotFound(Box::new(left)),
        }
    }

    /// Makes an outcome of two halves that both lead to the public internet. Otherwise what is usable
    /// is kept for the fields.
    async fn settle(
        &self,
        address: &Address,
        origin: Origin,
        halves: Halves,
        left: &mut NotFound,
    ) -> Option<Outcome> {
        let private = &mut left.private;
        let (incoming, outgoing) = tokio::join!(
            self.if_public(halves.incoming, &mut private.incoming),
            self.if_public(halves.outgoing, &mut private.outgoing)
        );
        match (incoming, outgoing) {
            (Some(incoming), Some(outgoing)) => {
                tracing::debug!(?origin, "settings were found");
                Some(Outcome::of(recognised(address, origin, incoming, outgoing)))
            }
            (incoming, outgoing) => {
                left.incoming = left.incoming.take().or(incoming);
                left.outgoing = left.outgoing.take().or(outgoing);
                None
            }
        }
    }

    /// The server, if its name leads to the internet. One that leads into this network is remembered in
    /// `private`; the first one named counts.
    async fn if_public(
        &self,
        server: Option<Server>,
        private: &mut Option<Server>,
    ) -> Option<Server> {
        let server = server?;
        match self.net.public_addresses(&server.host).await {
            Ok(_) => Some(server),
            Err(why) => {
                tracing::debug!(?why, "a server that was named is not used");
                if why == Unreachable::Private {
                    private.get_or_insert(server);
                }
                None
            }
        }
    }

    /// The services the domain names in DNS, and whether nobody answered.
    async fn services(&self, dns: &Dns, address: &Address) -> (Halves, bool) {
        let domain = address.domain();
        let (imaps, imap, submissions, submission) = tokio::join!(
            dns.service("_imaps", Encryption::Tls, domain),
            dns.service("_imap", Encryption::StartTls, domain),
            dns.service("_submissions", Encryption::Tls, domain),
            dns.service("_submission", Encryption::StartTls, domain),
        );
        let is_silent = [&imaps, &imap, &submissions, &submission]
            .iter()
            .all(|answer| **answer == Answer::Silent);
        // Encryption from the start is preferred (RFC 8314).
        let server = |first: Answer<Named>, second: Answer<Named>| match (first, second) {
            (Answer::Found(named), _) | (_, Answer::Found(named)) => Some(Server::new(
                named.host,
                named.way,
                Some(address.for_sign_in()),
            )),
            _ => None,
        };
        let halves = Halves {
            incoming: server(imaps, imap),
            outgoing: server(submissions, submission),
        };
        (halves, is_silent)
    }

    /// The domain's own settings file, and whether nobody answered.
    async fn own_file(&self, address: &Address) -> (Halves, bool) {
        let domain = address.domain().as_str();
        let first = format!("https://autoconfig.{domain}/mail/config-v1.1.xml");
        let second = format!("https://{domain}/.well-known/autoconfig/mail/config-v1.1.xml");
        let (first, second) = tokio::join!(self.web.fetch(&first), self.web.fetch(&second));
        let is_silent = matches!(
            (&first, &second),
            (Err(NoFile::NoAnswer), Err(NoFile::NoAnswer))
        );
        let mut best = Halves::default();
        for bytes in [first, second].into_iter().flatten() {
            let halves = read_file(&bytes, address);
            if halves.incoming.is_some() && halves.outgoing.is_some() {
                return (halves, false);
            }
            if best.incoming.is_none() && best.outgoing.is_none() {
                best = halves;
            }
        }
        (best, is_silent)
    }

    /// Mail servers under the names most domains use. A handshake and the server's greeting; nothing is
    /// said to them.
    async fn usual_names(&self, address: &Address) -> Halves {
        let domain = address.domain();
        let look = |name: &'static str, side: Side, port: u16| async move {
            let host = Host::new(&format!("{name}.{}", domain.as_str())).ok()?;
            let addresses = self.net.public_addresses(&host).await.ok()?;
            let answers = self
                .looker
                .greets(
                    &host,
                    &addresses,
                    self.net.port(port),
                    side,
                    self.limits.look,
                )
                .await;
            answers.then(|| Server::new(host, Way::tls(port), Some(address.for_sign_in())))
        };
        let (imap, mail_in, smtp, mail_out) = tokio::join!(
            look("imap", Side::Incoming, 993),
            look("mail", Side::Incoming, 993),
            look("smtp", Side::Outgoing, 465),
            look("mail", Side::Outgoing, 465),
        );
        Halves {
            incoming: imap.or(mail_in),
            outgoing: smtp.or(mail_out),
        }
    }
}

fn obstacle(network: Network) -> Option<Obstacle> {
    match network {
        Network::Offline => Some(Obstacle::Offline),
        Network::AsksForSignIn => Some(Obstacle::NetworkSignIn),
        Network::Unknown | Network::Online => None,
    }
}

/// What my-mail knows without asking anybody.
fn known(address: &Address) -> Option<Settings> {
    let domain: &Domain = address.domain();
    let mut settings = match Provider::of_domain(domain) {
        Some(provider) => provider.settings(address)?,
        None => table::by_domain(domain)?.settings(address, Origin::Table)?,
    };
    settings.origin = Origin::Table;
    Some(settings)
}

/// The provider whose server takes the domain's mail.
fn by_mail_server(host: &Host, address: &Address) -> Option<Settings> {
    let mut settings = match table::by_mail_server(host) {
        Some(entry) => entry.settings(address, Origin::MailServer)?,
        None => Provider::of_mail_server(host)?.settings(address)?,
    };
    // Proton's Bridge is on this computer: nothing a stranger could have forged is in its settings.
    settings.origin = if settings.provider == Some(Provider::ProtonBridge) {
        Origin::Table
    } else {
        Origin::MailServer
    };
    Some(settings)
}

/// Settings from outside. When the incoming server is one of a provider my-mail knows, that provider's
/// own settings are taken whole: a file could name Google's server for reading and a stranger's for
/// sending. Any other pair stays as found and has no name; what is confirmed shows the domains of
/// both.
fn recognised(address: &Address, origin: Origin, incoming: Server, outgoing: Server) -> Settings {
    let entry: Option<&Entry> = table::by_pair(incoming.host.as_str(), outgoing.host.as_str())
        .or_else(|| table::by_incoming_host(incoming.host.as_str()))
        .filter(|entry| Provider::of_entry(entry).is_some());
    if let Some(settings) = entry.and_then(|entry| entry.settings(address, origin)) {
        return settings;
    }
    Settings {
        // Microsoft has names of its own that the table lacks; all lead to the browser.
        provider: Provider::is_microsoft(incoming.host.as_str()).then_some(Provider::Microsoft),
        name: None,
        origin,
        incoming,
        outgoing,
        // A stranger's link is not shown.
        turn_on: None,
    }
}

/// The usable servers of a settings file.
fn read_file(bytes: &[u8], address: &Address) -> Halves {
    let Ok(file) = autoconfig::read(bytes) else {
        tracing::debug!("a settings file could not be read");
        return Halves::default();
    };
    let server = |servers: Vec<FileServer>| {
        servers.into_iter().find_map(|server| {
            let host = server
                .host
                .replace("%EMAILDOMAIN%", address.domain().as_str());
            let host = Host::new(&host).ok().filter(is_acceptable)?;
            // Microsoft's servers take no password; they are kept because its sign-in is another.
            let is_usable = server.password || Provider::is_microsoft(host.as_str());
            is_usable.then(|| Server::new(host, server.way, address.fill(&server.user)))
        })
    };
    Halves {
        incoming: server(file.incoming),
        outgoing: server(file.outgoing),
    }
}

/// Both servers of a file, for the fuzz target.
#[cfg(feature = "fuzzing")]
pub(crate) fn servers_of(bytes: &[u8], address: &Address) -> impl Iterator<Item = Server> {
    let halves = read_file(bytes, address);
    halves.incoming.into_iter().chain(halves.outgoing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str) -> Address {
        Address::new(text).unwrap()
    }

    #[test]
    fn known_domains_need_nobody() {
        assert_eq!(known(&address("a@example.org")), None);
        let provider = |text: &str| known(&address(text)).unwrap().provider;
        assert_eq!(provider("a@fastmail.fm"), Some(Provider::Fastmail));
        assert_eq!(provider("a@proton.me"), Some(Provider::ProtonBridge));
        assert_eq!(provider("a@outlook.com"), Some(Provider::Microsoft));
        assert_eq!(
            known(&address("a@fastmail.fm")).unwrap().origin,
            Origin::Table
        );
    }

    #[test]
    fn a_known_provider_is_taken_whole() {
        let ann = address("ann@example.org");
        let server = |host: &str| Server::new(Host::new(host).unwrap(), Way::tls(993), None);
        let settings = recognised(
            &ann,
            Origin::Website,
            server("imap.gmail.com"),
            server("smtp.evil.example"),
        );
        assert_eq!(settings.outgoing.host.as_str(), "smtp.gmail.com");
        assert_eq!(settings.to_confirm(ann.domain()), None);
        // The old name has no entry: it stays as found, has no name, and is confirmed.
        let settings = recognised(
            &ann,
            Origin::Website,
            server("imap.googlemail.com"),
            server("smtp.evil.example"),
        );
        assert_eq!(settings.provider, None);
        let confirm = settings.to_confirm(ann.domain()).unwrap();
        let places: Vec<_> = confirm.places.iter().map(Domain::as_str).collect();
        assert_eq!(places, ["googlemail.com", "evil.example"]);
    }

    #[test]
    fn files_give_only_usable_servers() {
        let file = |host: &str, method: &str| {
            format!(
                "<clientConfig><emailProvider><incomingServer type='imap'><hostname>{host}</hostname>\
                 <port>993</port><socketType>SSL</socketType><username>%EMAILLOCALPART%</username>\
                 <authentication>{method}</authentication></incomingServer></emailProvider></clientConfig>"
            )
        };
        let ann = address("ann@example.org");
        let host = |host: &str, method: &str| {
            let halves = read_file(file(host, method).as_bytes(), &ann);
            assert!(halves.outgoing.is_none());
            halves
                .incoming
                .map(|server| server.host.as_str().to_owned())
        };
        let password = "password-cleartext";
        assert_eq!(
            host("mail.%EMAILDOMAIN%", password).as_deref(),
            Some("mail.example.org")
        );
        for bad in [
            "127.0.0.1",
            "93.184.215.14",
            "localhost",
            "nas.local",
            "a b",
            "%X%.org",
        ] {
            assert_eq!(host(bad, password), None, "{bad}");
        }
        assert_eq!(host("imap.example.org", "GSSAPI"), None);
        assert!(host("outlook.office365.com", "OAuth2").is_some());
        assert!(read_file(b"<html>", &ann).incoming.is_none());
    }
}
