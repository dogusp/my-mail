//! The settings of an account: two servers, where they came from, and what the user has to
//! confirm before a password is typed.

use std::fmt;

use my_mail_imap::ImapServer;
pub use my_mail_model::{Encryption, Origin};
use my_mail_net::{Host, Reach, Trust};
use my_mail_smtp as smtp;

use crate::address::{Domain, same_domain, split_host};
use crate::provider::Provider;

/// One of the two servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// Incoming mail (IMAP).
    Incoming,
    /// Outgoing mail (SMTP).
    Outgoing,
}

/// A port and its encryption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Way {
    /// The port.
    pub port: u16,
    /// How it is encrypted.
    pub encryption: Encryption,
}

impl Way {
    pub(crate) const fn tls(port: u16) -> Self {
        Self {
            port,
            encryption: Encryption::Tls,
        }
    }

    pub(crate) const fn start_tls(port: u16) -> Self {
        Self {
            port,
            encryption: Encryption::StartTls,
        }
    }
}

/// A mail server as it is set up. `Debug` shows neither its name nor the user's.
#[derive(Clone, PartialEq, Eq)]
pub struct Server {
    /// Its name.
    pub host: Host,
    /// Its port and encryption.
    pub way: Way,
    /// Whom to believe: the system, or the one certificate the user confirmed for a program on
    /// this computer.
    pub trust: Trust,
    /// The user name; `None` when only the user knows it and has to type it.
    pub user: Option<String>,
    /// A second user name, tried once when the first is refused (iCloud wants either form).
    pub other_user: Option<String>,
}

impl Server {
    /// A server the system's certificates vouch for.
    #[must_use]
    pub fn new(host: Host, way: Way, user: Option<String>) -> Self {
        Self {
            host,
            way,
            trust: Trust::System,
            user,
            other_user: None,
        }
    }
}

impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Server")
            .field("way", &self.way)
            .field("user", &self.user.as_ref().map(|_| "[hidden]"))
            .finish_non_exhaustive()
    }
}

/// What the user confirms before a password is typed: who says so, and whose servers they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirm {
    /// The domains the servers are in, in the order incoming, outgoing; one when both are the same.
    /// The password goes there.
    pub places: Vec<Domain>,
    /// Whether one of them is outside the address's own domain.
    pub is_elsewhere: bool,
}

/// Both servers of an account. Who said so cannot be changed, and neither can the servers: other
/// servers are other settings ([`Settings::typed`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub(crate) provider: Option<Provider>,
    pub(crate) name: Option<&'static str>,
    pub(crate) origin: Origin,
    pub(crate) incoming: Server,
    pub(crate) outgoing: Server,
    pub(crate) turn_on: Option<&'static str>,
}

/// Settings a password may be typed for: my-mail knows the servers, the user typed them, or the user
/// confirmed them. [`Discoverer::sign_in`](crate::Discoverer::sign_in) takes nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready(Settings);

/// Settings from outside, which the user has to confirm before a password is typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unconfirmed {
    settings: Settings,
    confirm: Confirm,
}

impl Unconfirmed {
    /// What to ask the user.
    #[must_use]
    pub fn confirm(&self) -> &Confirm {
        &self.confirm
    }

    /// The settings, to be shown.
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The user said that these are their servers. Only for that button.
    #[must_use]
    pub fn confirmed(self) -> Ready {
        Ready(self.settings)
    }
}

impl std::ops::Deref for Ready {
    type Target = Settings;

    fn deref(&self) -> &Settings {
        &self.0
    }
}

impl Ready {
    /// The settings of an account that was added before, and confirmed then. `origin` is the one it was
    /// added with, which is kept with the account: servers a stranger named stay bound to the
    /// internet ([`Settings::imap_server`]).
    #[must_use]
    pub fn of_account(incoming: Server, outgoing: Server, origin: Origin) -> Self {
        Self(Settings {
            origin,
            ..Settings::typed(incoming, outgoing)
        })
    }

    /// As [`Settings::with_user`].
    #[must_use]
    pub fn with_user(self, side: Side, user: String) -> Self {
        Self(self.0.with_user(side, user))
    }

    /// The same with the name a server's certificate proves instead of the one that was entered
    /// ([`Problem::OtherName`](crate::Problem::OtherName)). Where the settings came from stays, so a stranger's stay bound to
    /// the internet. A name outside the server's own domain changes nothing: nobody offers one.
    #[must_use]
    pub fn with_offered(mut self, side: Side, host: Host) -> Self {
        let server = self.0.server_mut(side);
        if same_domain(&server.host, &host) {
            server.host = host;
        }
        self
    }

    /// As [`Settings::with_trust`].
    #[must_use]
    pub fn with_trust(self, side: Side, trust: Trust) -> Self {
        Self(self.0.with_trust(side, trust))
    }
}

impl Settings {
    /// Settings the user typed or changed. A provider is recognised by its two servers, so that its
    /// help and its errors stay the same. Those of an account that is there already are
    /// [`Ready::of_account`].
    #[must_use]
    pub fn typed(incoming: Server, outgoing: Server) -> Self {
        Self {
            provider: Provider::of_pair(incoming.host.as_str(), outgoing.host.as_str()),
            name: None,
            origin: Origin::Typed,
            incoming,
            outgoing,
            turn_on: None,
        }
    }

    /// For tests: as if `origin` had said so about a server of `provider`.
    #[cfg(feature = "test-endpoints")]
    #[must_use]
    pub fn pretend(mut self, origin: Origin, provider: Option<Provider>) -> Self {
        self.origin = origin;
        self.provider = provider;
        self
    }

    /// The provider my-mail knows more about: its kind of sign-in, its help, its oddities.
    #[must_use]
    pub fn provider(&self) -> Option<Provider> {
        self.provider
    }

    /// A name for the provider from the table, such as `Posteo`.
    #[must_use]
    pub fn name(&self) -> Option<&'static str> {
        self.name
    }

    /// Where the settings came from.
    #[must_use]
    pub fn origin(&self) -> Origin {
        self.origin
    }

    /// Incoming mail.
    #[must_use]
    pub fn incoming(&self) -> &Server {
        &self.incoming
    }

    /// Outgoing mail.
    #[must_use]
    pub fn outgoing(&self) -> &Server {
        &self.outgoing
    }

    /// The provider's page about turning on access for mail apps, when it has to be turned on first.
    #[must_use]
    pub fn turn_on(&self) -> Option<&'static str> {
        self.turn_on
    }

    /// With the user name for one server, which the user typed.
    #[must_use]
    pub fn with_user(mut self, side: Side, user: String) -> Self {
        self.server_mut(side).user = Some(user);
        self
    }

    /// With the certificate the user confirmed for a program on this computer
    /// ([`Problem::LocalProgram`](crate::Problem::LocalProgram)). For any other server it counts for
    /// nothing.
    #[must_use]
    pub fn with_trust(mut self, side: Side, trust: Trust) -> Self {
        self.server_mut(side).trust = trust;
        self
    }

    /// Whether a password may be typed for these settings; if not, what the user has to confirm
    /// first. `own` is the domain of the user's address.
    ///
    /// # Errors
    ///
    /// [`Unconfirmed`], which becomes [`Ready`] by the user's word.
    pub fn ready(self, own: &Domain) -> Result<Ready, Box<Unconfirmed>> {
        match self.to_confirm(own) {
            None => Ok(Ready(self)),
            Some(confirm) => Err(Box::new(Unconfirmed {
                settings: self,
                confirm,
            })),
        }
    }

    /// Whether the user said that this server is a program on their own computer, by typing
    /// `localhost` or an address of it (or choosing Proton's Bridge). A name that only leads here is
    /// none, and nothing from outside is.
    pub(crate) fn is_on_this_computer(&self, server: &Server) -> bool {
        !self.origin.is_outside() && server.host.is_this_computer()
    }

    /// Where a server's name may lead at any later time. A stranger's stays bound to the internet for
    /// as long as the account exists: whoever owns the name can change where it leads whenever they
    /// like.
    fn reach(&self) -> Reach {
        if self.origin.is_outside() {
            Reach::Internet
        } else {
            Reach::Anywhere
        }
    }

    /// Whom to believe: a confirmed certificate counts for a program on this computer alone.
    pub(crate) fn trust_in(&self, server: &Server) -> Trust {
        if self.is_on_this_computer(server) {
            server.trust
        } else {
            Trust::System
        }
    }

    /// The incoming server for the connections of the account, now and later: with the addresses its
    /// name may lead to and the certificate that counts. Accounts are connected with this one, never
    /// with one put together from the name alone.
    #[must_use]
    pub fn imap_server(&self) -> ImapServer {
        self.as_imap(&self.incoming)
    }

    /// The outgoing server, as [`imap_server`](Self::imap_server).
    #[must_use]
    pub fn smtp_server(&self) -> smtp::Server {
        self.as_smtp(&self.outgoing)
    }

    pub(crate) fn as_imap(&self, server: &Server) -> ImapServer {
        let security = match server.way.encryption {
            Encryption::Tls => my_mail_imap::Security::Implicit,
            Encryption::StartTls => my_mail_imap::Security::StartTls,
        };
        let mut target = ImapServer::new(server.host.clone(), server.way.port, security);
        target.reach = self.reach();
        target.trust = self.trust_in(server);
        target
    }

    pub(crate) fn as_smtp(&self, server: &Server) -> smtp::Server {
        smtp::Server {
            host: server.host.clone(),
            port: server.way.port,
            security: match server.way.encryption {
                Encryption::Tls => smtp::Security::Tls,
                Encryption::StartTls => smtp::Security::StartTls,
            },
            reach: self.reach(),
            trust: self.trust_in(server),
        }
    }

    /// What has to be confirmed before a password is typed. `None` for what my-mail knows or the
    /// user typed, and for Google, whose own card says where the password goes.
    #[must_use]
    pub fn to_confirm(&self, own: &Domain) -> Option<Confirm> {
        if !self.origin.is_outside() || self.provider == Some(Provider::Google) {
            return None;
        }
        let mut places: Vec<Domain> = Vec::new();
        for server in [&self.incoming, &self.outgoing] {
            // What comes from outside never holds an address, only names (`net::acceptable`).
            if let Some(place) = Domain::new(split_host(&server.host).1)
                && !places.contains(&place)
            {
                places.push(place);
            }
        }
        let is_elsewhere = places
            .iter()
            .any(|place| place.as_str() != own.registrable());
        Some(Confirm {
            places,
            is_elsewhere,
        })
    }

    /// One of the two servers.
    #[must_use]
    pub fn server(&self, side: Side) -> &Server {
        match side {
            Side::Incoming => &self.incoming,
            Side::Outgoing => &self.outgoing,
        }
    }

    fn server_mut(&mut self, side: Side) -> &mut Server {
        match side {
            Side::Incoming => &mut self.incoming,
            Side::Outgoing => &mut self.outgoing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(host: &str) -> Server {
        Server::new(
            Host::new(host).unwrap(),
            Way::tls(993),
            Some("ann".to_owned()),
        )
    }

    #[test]
    fn what_comes_from_outside_is_confirmed() {
        let own = Domain::new("example.org").unwrap();
        let mut settings = Settings::typed(server("imap.example.net"), server("smtp.example.net"));
        assert_eq!(settings.to_confirm(&own), None);
        for origin in [
            Origin::MailServer,
            Origin::Dns,
            Origin::Website,
            Origin::Guess,
            Origin::Thunderbird,
        ] {
            settings.origin = origin;
            let confirm = settings.to_confirm(&own).unwrap();
            assert_eq!(confirm.places, [Domain::new("example.net").unwrap()]);
            assert!(confirm.is_elsewhere);
        }
        settings.incoming = server("mail.example.org");
        let confirm = settings.to_confirm(&own).unwrap();
        assert_eq!(confirm.places.len(), 2);
        assert!(confirm.is_elsewhere, "one of the two is enough");
        settings.outgoing = server("smtp.example.org");
        assert!(!settings.to_confirm(&own).unwrap().is_elsewhere);
        settings.provider = Some(Provider::Google);
        assert_eq!(settings.to_confirm(&own), None);
    }

    #[test]
    fn an_offered_name_stays_in_its_domain_and_keeps_the_origin() {
        let settings = Settings::typed(server("imap.example.net"), server("smtp.example.net"));
        let ready = Ready(settings.pretend(Origin::Website, None));
        let host = |name| Host::new(name).unwrap();
        let changed = ready
            .clone()
            .with_offered(Side::Outgoing, host("host7.example.net"));
        assert_eq!(changed.outgoing().host, host("host7.example.net"));
        assert_eq!(changed.incoming(), ready.incoming());
        assert_eq!(changed.origin(), Origin::Website);
        for other in ["host7.example.org", "127.0.0.1"] {
            let same = ready.clone().with_offered(Side::Outgoing, host(other));
            assert_eq!(same, ready, "{other}");
        }
    }

    #[test]
    fn only_the_users_word_makes_settings_from_outside_ready() {
        let own = Domain::new("example.org").unwrap();
        let mut settings = Settings::typed(server("imap.example.net"), server("smtp.example.net"));
        assert_eq!(*settings.clone().ready(&own).unwrap(), settings);
        settings.origin = Origin::Website;
        let asked = settings.clone().ready(&own).unwrap_err();
        assert_eq!(asked.confirm().places.len(), 1);
        assert_eq!(asked.settings(), &settings);
        assert_eq!(*asked.confirmed(), settings);
    }

    #[test]
    fn this_computer_is_only_what_the_user_typed_as_such() {
        for (host, is_here) in [
            ("localhost", true),
            ("127.0.0.1", true),
            ("127.9.9.9", true),
            ("::1", true),
            ("::ffff:127.0.0.1", true),
            ("10.0.0.1", false),
            ("bridge.example.org", false),
            ("localhost.example.org", false),
        ] {
            let mut settings = Settings::typed(server(host), server(host));
            assert_eq!(
                settings.is_on_this_computer(&settings.incoming),
                is_here,
                "{host}"
            );
            settings.origin = Origin::Website;
            assert!(!settings.is_on_this_computer(&settings.incoming), "{host}");
        }
    }

    #[test]
    fn debug_shows_no_names() {
        let settings = Settings::typed(server("imap.example.net"), server("smtp.example.net"));
        let text = format!(
            "{settings:?} {:?}",
            settings.to_confirm(&Domain::new("a.org").unwrap())
        );
        assert!(!text.contains("example") && !text.contains("ann"), "{text}");
    }
}
