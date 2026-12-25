//! The servers of an account, as they are kept: which they are, and who named them. Those for mail, and those for calendars
//! and contacts (`CalDAV`, `CardDAV`) beside them.
//!
//! Who named a server decides where its name may lead for as long as the account exists ([`Origin::is_outside`]), so
//! [`MailServers`] cannot be had without it.

use std::fmt;
use std::num::NonZeroU16;

use crate::identity::{is_login, is_server_name};
use crate::{MailboxLogin, ParseIdentityError};

/// Who named the servers of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// The table inside my-mail knows the address's domain.
    Table,
    /// The table knows the server that takes the domain's mail, as DNS names it (MX).
    MailServer,
    /// The domain's own DNS (SRV, RFC 6186).
    Dns,
    /// The domain's own web server (autoconfig).
    Website,
    /// Servers under the usual names answered in the domain.
    Guess,
    /// Thunderbird's public list, which the user chose to ask.
    Thunderbird,
    /// The user typed them, or chose the provider.
    Typed,
}

impl Origin {
    /// Every one.
    pub const ALL: [Self; 7] = [
        Self::Table,
        Self::MailServer,
        Self::Dns,
        Self::Website,
        Self::Guess,
        Self::Thunderbird,
        Self::Typed,
    ];

    /// Whether somebody on the network said so, who may have lied.
    #[must_use]
    pub const fn is_outside(self) -> bool {
        !matches!(self, Self::Table | Self::Typed)
    }

    /// The name it is stored under.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Table => "table",
            Self::MailServer => "mail_server",
            Self::Dns => "dns",
            Self::Website => "website",
            Self::Guess => "guess",
            Self::Thunderbird => "thunderbird",
            Self::Typed => "typed",
        }
    }

    /// The one stored as `name`. An unknown name is no origin, and never to be taken for one that is trusted.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|one| one.as_str() == name)
    }
}

/// How a connection to a server is encrypted. There is no value for "not at all".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Encryption {
    /// TLS from the first byte.
    Tls,
    /// TLS after `STARTTLS`, without which nothing is said.
    StartTls,
}

impl Encryption {
    /// The name it is stored under.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tls => "tls",
            Self::StartTls => "start_tls",
        }
    }

    /// The one stored as `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Tls, Self::StartTls]
            .into_iter()
            .find(|one| one.as_str() == name)
    }
}

/// One mail server of an account. `Debug` shows neither its name nor the user's.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct MailServer {
    host: String,
    port: NonZeroU16,
    encryption: Encryption,
    login: String,
    pinned: Option<[u8; 32]>,
}

impl MailServer {
    /// The server at `host` (a name in its ASCII form, or an address), signed in to as `login`.
    ///
    /// # Errors
    ///
    /// [`ParseIdentityError::Server`] or [`ParseIdentityError::Login`] when one of them is unusable.
    pub fn new(
        host: &str,
        port: NonZeroU16,
        encryption: Encryption,
        login: &str,
    ) -> Result<Self, ParseIdentityError> {
        if !is_server_name(host) {
            return Err(ParseIdentityError::Server);
        }
        if !is_login(login) {
            return Err(ParseIdentityError::Login);
        }
        Ok(Self {
            host: host.to_ascii_lowercase(),
            port,
            encryption,
            login: login.to_owned(),
            pinned: None,
        })
    }

    /// The same server with the one certificate the user confirmed for a program on this computer: the SHA-256 of its
    /// DER form.
    #[must_use]
    pub fn with_pinned(mut self, fingerprint: Option<[u8; 32]>) -> Self {
        self.pinned = fingerprint;
        self
    }

    /// Its name, in lower case.
    #[must_use]
    pub fn host(&self) -> &str {
        &self.host
    }

    /// Its port.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port.get()
    }

    /// How the connection is encrypted.
    #[must_use]
    pub const fn encryption(&self) -> Encryption {
        self.encryption
    }

    /// The name one signs in with.
    #[must_use]
    pub fn login(&self) -> &str {
        &self.login
    }

    /// The certificate the user confirmed. It counts for a server on this computer alone.
    #[must_use]
    pub const fn pinned(&self) -> Option<&[u8; 32]> {
        self.pinned.as_ref()
    }
}

impl fmt::Debug for MailServer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MailServer")
            .field("port", &self.port)
            .field("encryption", &self.encryption)
            .field("is_pinned", &self.pinned.is_some())
            .finish_non_exhaustive()
    }
}

/// Both servers of an account, and who named them. The origin cannot be changed: servers the user types in the account's
/// settings are new ones, made with [`Origin::Typed`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MailServers {
    incoming: MailServer,
    outgoing: MailServer,
    origin: Origin,
}

impl MailServers {
    /// The servers `origin` named.
    #[must_use]
    pub const fn new(incoming: MailServer, outgoing: MailServer, origin: Origin) -> Self {
        Self {
            incoming,
            outgoing,
            origin,
        }
    }

    /// Where mail is read (IMAP).
    #[must_use]
    pub const fn incoming(&self) -> &MailServer {
        &self.incoming
    }

    /// The mailbox they are for, which is who an account with a password is.
    #[must_use]
    pub fn mailbox(&self) -> MailboxLogin {
        // Both were checked when the server was made.
        MailboxLogin::of_server(&self.incoming)
    }

    /// Where mail is sent (SMTP).
    #[must_use]
    pub const fn outgoing(&self) -> &MailServer {
        &self.outgoing
    }

    /// Who named them.
    #[must_use]
    pub const fn origin(&self) -> Origin {
        self.origin
    }
}

/// Who named the server of an account's calendars or contacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DavOrigin {
    /// my-mail knows it.
    Known,
    /// The user typed it.
    Typed,
    /// It is where the account's mail is. Whether its name can be trusted is what was true of the mail server.
    MailServer,
    /// The domain's DNS.
    Dns,
    /// A web server that points to it.
    Website,
}

impl DavOrigin {
    /// Every one.
    pub const ALL: [Self; 5] = [
        Self::Known,
        Self::Typed,
        Self::MailServer,
        Self::Dns,
        Self::Website,
    ];

    /// Whether somebody on the network said so, who may have lied.
    #[must_use]
    pub const fn is_outside(self) -> bool {
        matches!(self, Self::Dns | Self::Website)
    }

    /// The name it is stored under.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Known => "known",
            Self::Typed => "typed",
            Self::MailServer => "mail_server",
            Self::Dns => "dns",
            Self::Website => "website",
        }
    }

    /// The one stored as `name`. An unknown name is no origin, and never to be taken for one that is trusted.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|one| one.as_str() == name)
    }
}

/// The longest address of a calendar or contacts server.
pub const MAX_DAV_ADDRESS_LEN: usize = 2048;

/// Whether `text` is an address with `https` that names a server and nothing secret: no user or password in it, and no
/// query, in which some services put a key.
fn is_dav_address(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or_default();
    text.len() <= MAX_DAV_ADDRESS_LEN
        && text
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'?' | b'#' | b'\\'))
        && !authority.is_empty()
        && authority.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':' | b'[' | b']')
        })
}

/// The server of an account's calendars or of its contacts. `Debug` shows neither its name nor the user's.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct DavServer {
    address: String,
    login: String,
    origin: DavOrigin,
    only_public: bool,
    own_password: bool,
    others: Vec<(String, NonZeroU16)>,
}

impl DavServer {
    /// The server at `address`, as it was confirmed, signed in to as `login`. One that somebody outside named may lead to
    /// the public internet only ([`Self::only_public`]).
    ///
    /// # Errors
    ///
    /// [`ParseIdentityError::Server`] when the address is none with `https`, or has a user, a password or a query in it;
    /// [`ParseIdentityError::Login`] when the login is unusable.
    pub fn new(address: &str, login: &str, origin: DavOrigin) -> Result<Self, ParseIdentityError> {
        if !is_dav_address(address) {
            return Err(ParseIdentityError::Server);
        }
        if !is_login(login) {
            return Err(ParseIdentityError::Login);
        }
        Ok(Self {
            address: address.to_owned(),
            login: login.to_owned(),
            origin,
            only_public: origin.is_outside(),
            own_password: false,
            others: Vec::new(),
        })
    }

    /// The same server, whose name may lead to the public internet only when `only_public` says so: for one that is where the
    /// mail is, what is true of the mail server. It is never lifted from a server somebody outside named.
    #[must_use]
    pub const fn with_only_public(mut self, only_public: bool) -> Self {
        self.only_public = only_public || self.origin.is_outside();
        self
    }

    /// The same server, and whether a password of its own signs in there, not that of the mail. The password itself is in the
    /// keyring; this is for the words about it.
    #[must_use]
    pub const fn with_own_password(mut self, own_password: bool) -> Self {
        self.own_password = own_password;
        self
    }

    /// The same server with the further hosts and ports the user agreed to send the password to.
    ///
    /// # Errors
    ///
    /// [`ParseIdentityError::Server`] when one is no name of a server.
    pub fn with_others(
        mut self,
        others: impl IntoIterator<Item = (String, NonZeroU16)>,
    ) -> Result<Self, ParseIdentityError> {
        self.others = others
            .into_iter()
            .map(|(host, port)| (host.to_ascii_lowercase(), port))
            .collect();
        self.others.sort_unstable();
        self.others.dedup();
        if self.others.iter().all(|(host, _)| is_server_name(host)) {
            Ok(self)
        } else {
            Err(ParseIdentityError::Server)
        }
    }

    /// Where it begins.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The name one signs in with.
    #[must_use]
    pub fn login(&self) -> &str {
        &self.login
    }

    /// Who named it.
    #[must_use]
    pub const fn origin(&self) -> DavOrigin {
        self.origin
    }

    /// Whether its name may lead to the public internet only, for as long as the account exists.
    #[must_use]
    pub const fn only_public(&self) -> bool {
        self.only_public
    }

    /// Whether a password of its own signs in there.
    #[must_use]
    pub const fn own_password(&self) -> bool {
        self.own_password
    }

    /// The further servers the user agreed to, sorted.
    #[must_use]
    pub fn others(&self) -> &[(String, NonZeroU16)] {
        &self.others
    }
}

impl fmt::Debug for DavServer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("DavServer")
            .field("origin", &self.origin)
            .field("only_public", &self.only_public)
            .field("others", &self.others.len())
            .finish_non_exhaustive()
    }
}

/// Where the calendars and the contacts of an account with mail servers are, each if there are any.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct DavServers {
    /// The calendars (`CalDAV`).
    pub calendars: Option<DavServer>,
    /// The contacts (`CardDAV`).
    pub contacts: Option<DavServer>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(host: &str, login: &str) -> Result<MailServer, ParseIdentityError> {
        MailServer::new(host, NonZeroU16::new(993).unwrap(), Encryption::Tls, login)
    }

    #[test]
    fn only_the_table_and_the_user_are_not_outside() {
        let inside: Vec<_> = Origin::ALL
            .into_iter()
            .filter(|o| !o.is_outside())
            .collect();
        assert_eq!(inside, [Origin::Table, Origin::Typed]);
    }

    #[test]
    fn stored_names_come_back_and_others_are_nothing() {
        for origin in Origin::ALL {
            assert_eq!(Origin::from_name(origin.as_str()), Some(origin));
        }
        for encryption in [Encryption::Tls, Encryption::StartTls] {
            assert_eq!(Encryption::from_name(encryption.as_str()), Some(encryption));
        }
        assert_eq!(Origin::from_name("Typed"), None);
        assert_eq!(Encryption::from_name("none"), None);
    }

    #[test]
    fn a_server_is_kept_as_it_was_given() {
        let plain = server("IMAP.example.com", "Ann").unwrap();
        assert_eq!((plain.host(), plain.login()), ("imap.example.com", "Ann"));
        assert_eq!((plain.port(), plain.encryption()), (993, Encryption::Tls));
        assert_eq!(plain.pinned(), None);
        let pinned = plain.clone().with_pinned(Some([7; 32]));
        assert_eq!(pinned.pinned(), Some(&[7; 32]));
        let both = MailServers::new(plain.clone(), pinned.clone(), Origin::Dns);
        assert_eq!((both.incoming(), both.outgoing()), (&plain, &pinned));
        assert_eq!(both.origin(), Origin::Dns);
        let shown = format!("{both:?}");
        assert!(
            !shown.contains("example") && !shown.contains("Ann"),
            "{shown}"
        );
    }

    #[test]
    fn unusable_names_are_refused() {
        assert_eq!(server("", "ann"), Err(ParseIdentityError::Server));
        assert_eq!(server("a/b", "ann"), Err(ParseIdentityError::Server));
        assert_eq!(server("a", ""), Err(ParseIdentityError::Login));
        assert_eq!(server("a", "a\0"), Err(ParseIdentityError::Login));
    }

    #[test]
    fn a_calendar_server_somebody_outside_named_stays_public() {
        for origin in DavOrigin::ALL {
            assert_eq!(DavOrigin::from_name(origin.as_str()), Some(origin));
            let server = DavServer::new("https://dav.example.com/", "ann", origin).unwrap();
            assert_eq!(server.only_public(), origin.is_outside());
            assert!(server.clone().with_only_public(true).only_public());
            assert_eq!(
                server.with_only_public(false).only_public(),
                origin.is_outside()
            );
        }
        assert_eq!(DavOrigin::from_name("table"), None);
    }

    #[test]
    fn an_address_has_no_place_for_a_secret() {
        let new = |address: &str| DavServer::new(address, "ann", DavOrigin::Typed);
        for good in [
            "https://dav.example.com",
            "https://dav.example.com:8443/remote.php/dav/@ann/",
            "https://[2001:db8::1]:8443/",
        ] {
            assert_eq!(new(good).unwrap().address(), good);
        }
        for bad in [
            "",
            "https://",
            "https:///path",
            "http://dav.example.com/",
            "https://ann:secret@dav.example.com/",
            "https://ann@dav.example.com/",
            "https://dav.example.com/?key=1",
            "https://dav.example.com?key=1",
            "https://dav.example.com/#a",
            "https://dav.example.com\\@example.net/",
            "https://dav.example.com/a b",
            &format!(
                "https://dav.example.com/{}",
                "a".repeat(MAX_DAV_ADDRESS_LEN)
            ),
        ] {
            assert_eq!(new(bad), Err(ParseIdentityError::Server), "{bad}");
        }
        assert_eq!(
            DavServer::new("https://dav.example.com/", "", DavOrigin::Typed),
            Err(ParseIdentityError::Login)
        );
    }

    #[test]
    fn other_hosts_are_names_and_there_once() {
        let port = NonZeroU16::new(443).unwrap();
        let server = DavServer::new("https://dav.example.com/", "ann", DavOrigin::Dns).unwrap();
        let hosts = ["b.example.com", "A.example.com", "a.example.com"];
        let with = server
            .clone()
            .with_others(hosts.map(|host| (host.to_owned(), port)))
            .unwrap();
        assert_eq!(
            with.others(),
            ["a.example.com", "b.example.com"].map(|host| (host.to_owned(), port))
        );
        let shown = format!("{with:?}");
        assert!(
            !shown.contains("example") && !shown.contains("ann"),
            "{shown}"
        );
        assert_eq!(
            server.with_others([("a/b".to_owned(), port)]),
            Err(ParseIdentityError::Server)
        );
    }
}
