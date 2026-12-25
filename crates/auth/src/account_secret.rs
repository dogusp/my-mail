//! What signs one account in: passwords, tokens, and the user's own client at Google.
//!
//! It is one text, kept in one entry of the credential store. An account of Microsoft has a refresh token and nothing
//! else, and then the text is the token, as my-mail always wrote it. Everything else is JSON,
//!
//! ```json
//! {"my_mail": 1, "password": "…", "password_for": "imap.example.org:993 ann", "outgoing_for": "smtp.example.org:465 ann"}
//! ```
//!
//! where `my_mail` counts the versions of the form. A part this version does not know is kept and written back, so an
//! older my-mail takes nothing away from a newer one. Only a change an older version could not live with raises the number;
//! such a text is refused ([`CredentialStoreError::TooNew`]) and not written over.
//!
//! **A password belongs to the server it was given for.** It is kept with that server's name, port and login, and is given out
//! only for the same ([`AccountSecret::for_incoming`], [`AccountSecret::for_outgoing`]): whatever else goes wrong, no other
//! server gets it. The keyring and the database can't be written in one step, so while an account's servers are changed and its
//! entry stays the same one, that holds what signs in at the old ones too; whoever finds that later settles it
//! ([`AccountSecret::settled`]). Which entries have to go is written down in the database and nowhere here.
//!
//! The servers of the calendars and contacts have the incoming server's password or one of their own ([`AccountSecret::for_dav`]).
//! That they have the incoming one's is noted and not the password, so that a new one reaches them too; once the account has
//! another incoming server, they keep the password they had, and the new one never goes there.

use std::collections::BTreeMap;
use std::fmt;

use my_mail_model::{DavServer, DavServers, MailServer, MailServers};
use secrecy::zeroize::Zeroizing;
use secrecy::{ExposeSecret as _, SecretString};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::keyring::CredentialStoreError;
use crate::secret::RefreshToken;

const VERSION: u64 = 1;

/// The user's own OAuth client at Google. Google asks for its secret too, although a desktop program can't keep one.
#[derive(Clone)]
pub struct GoogleClientSecret {
    /// Its id.
    pub id: String,
    /// Its secret, when it has one.
    pub secret: Option<SecretString>,
}

/// The secrets of one account. `Debug` says only which there are.
#[derive(Clone, Default)]
pub struct AccountSecret {
    /// The refresh token of a sign-in in the browser.
    pub refresh: Option<RefreshToken>,
    /// The client that sign-in is for, when it is the user's own.
    pub google_client: Option<GoogleClientSecret>,
    /// The password of the incoming server, and of the outgoing one unless that has its own. An app password counts as
    /// one.
    password: Option<SecretString>,
    /// The incoming server it is for.
    password_for: Option<String>,
    /// The password of the outgoing server, where it is another.
    outgoing_password: Option<SecretString>,
    /// The outgoing server.
    outgoing_for: Option<String>,
    /// The passwords of the calendars' and contacts' servers; `None` for one that has the incoming server's.
    dav: BTreeMap<String, Option<SecretString>>,
    /// What signs in at the servers the account had, while they are being changed.
    before: Option<Box<AccountSecret>>,
    /// Parts a newer my-mail wrote.
    unknown: Map<String, Value>,
}

impl fmt::Debug for AccountSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountSecret")
            .field("refresh", &self.refresh.is_some())
            .field("google_client", &self.google_client.is_some())
            .field("password", &self.password.is_some())
            .field("outgoing_password", &self.outgoing_password.is_some())
            .field("dav", &self.dav.len())
            .field("before", &self.before.is_some())
            .field("unknown", &self.unknown.len())
            // The servers' lines name the account's login.
            .finish_non_exhaustive()
    }
}

/// The form as it is written.
#[derive(Serialize)]
struct Written<'a> {
    my_mail: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    refresh_token: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    google_client_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    google_client_secret: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    password_for: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outgoing_password: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outgoing_for: Option<&'a str>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    dav: BTreeMap<&'a str, Option<&'a str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<Box<Written<'a>>>,
    #[serde(flatten)]
    unknown: &'a Map<String, Value>,
}

/// The only server a password may go to, and the name it signs in with there.
fn place(server: &MailServer) -> String {
    format!("{}:{} {}", server.host(), server.port(), server.login())
}

/// The same for a server of calendars or contacts: `https://dav.example.org:443 ann`. The path is not in it, as both can be at one
/// server.
fn dav_place(server: &DavServer) -> String {
    let address = server.address();
    let rest = address.strip_prefix("https://").unwrap_or(address);
    let host = rest.split('/').next().unwrap_or_default();
    let after_address = host.rsplit(']').next().unwrap_or_default();
    let port = if after_address.contains(':') {
        ""
    } else {
        ":443"
    };
    let host = host.to_ascii_lowercase();
    format!("https://{host}{port} {}", server.login())
}

fn shown(secret: Option<&SecretString>) -> Option<&str> {
    secret.map(SecretString::expose_secret)
}

impl AccountSecret {
    /// Those of an account at these mail servers. `outgoing` is the outgoing server's password where it is another.
    #[must_use]
    pub fn of_mail(
        servers: &MailServers,
        incoming: SecretString,
        outgoing: Option<SecretString>,
    ) -> Self {
        Self {
            password: Some(incoming),
            password_for: Some(place(servers.incoming())),
            outgoing_password: outgoing,
            outgoing_for: Some(place(servers.outgoing())),
            ..Self::default()
        }
    }

    /// Those of an account of Microsoft.
    #[must_use]
    pub fn of_refresh_token(token: RefreshToken) -> Self {
        Self {
            refresh: Some(token),
            ..Self::default()
        }
    }

    /// The password for this incoming server; `None` when what is kept was given for another one.
    #[must_use]
    pub fn for_incoming(&self, server: &MailServer) -> Option<&SecretString> {
        if self.password_for.as_ref() == Some(&place(server)) {
            return self.password.as_ref();
        }
        self.before.as_ref()?.for_incoming(server)
    }

    /// The same for this outgoing server.
    #[must_use]
    pub fn for_outgoing(&self, server: &MailServer) -> Option<&SecretString> {
        if self.outgoing_for.as_ref() == Some(&place(server)) {
            return self.outgoing_password.as_ref().or(self.password.as_ref());
        }
        self.before.as_ref()?.for_outgoing(server)
    }

    /// The password for this server of calendars or contacts; `None` when there is none for it.
    #[must_use]
    pub fn for_dav(&self, server: &DavServer) -> Option<&SecretString> {
        match self.dav.get(&dav_place(server)) {
            Some(own) => own.as_ref().or(self.password.as_ref()),
            None => self.before.as_ref()?.for_dav(server),
        }
    }

    /// Whether this server of calendars or contacts has a password of its own, not the incoming server's.
    #[must_use]
    pub fn has_own_for(&self, server: &DavServer) -> bool {
        matches!(self.dav.get(&dav_place(server)), Some(Some(_)))
    }

    /// Notes what signs in at `server`: a password of its own, or `None` for the incoming server's. Servers that are neither this
    /// one nor among `servers` lose theirs.
    #[must_use]
    pub fn with_dav(
        self,
        servers: &DavServers,
        server: &DavServer,
        own: Option<SecretString>,
    ) -> Self {
        let mut secret = self.with_dav_of(servers);
        secret.dav.insert(dav_place(server), own);
        secret
    }

    /// How many servers of calendars and contacts have one.
    #[must_use]
    pub fn dav_count(&self) -> usize {
        self.dav.len()
    }

    /// Forgets what signs in at servers of calendars and contacts that are not among `servers`.
    #[must_use]
    pub fn with_dav_of(mut self, servers: &DavServers) -> Self {
        let has: Vec<String> = [&servers.calendars, &servers.contacts]
            .into_iter()
            .flatten()
            .map(dav_place)
            .collect();
        self.dav.retain(|place, _| has.contains(place));
        self
    }

    /// Whether outgoing mail has a password of its own.
    #[must_use]
    pub const fn has_outgoing(&self) -> bool {
        self.outgoing_password.is_some()
    }

    /// Whether it was given for both of these servers.
    #[must_use]
    pub fn fits(&self, servers: &MailServers) -> bool {
        self.password_for.as_ref() == Some(&place(servers.incoming()))
            && self.outgoing_for.as_ref() == Some(&place(servers.outgoing()))
    }

    /// Takes over what the mail servers have no part in: what the account signs in with elsewhere, and what this version
    /// doesn't know.
    #[must_use]
    pub fn with_the_rest_of(mut self, before: &Self) -> Self {
        self.refresh = self.refresh.or_else(|| before.refresh.clone());
        let client = &before.google_client;
        self.google_client = self.google_client.or_else(|| client.clone());
        let same_server = self.password_for == before.password_for;
        for (place, own) in &before.dav {
            // The new server's password is nothing for them.
            let own = match own {
                None if !same_server => before.password.clone(),
                own => own.clone(),
            };
            self.dav.entry(place.clone()).or_insert(own);
        }
        self.keeping_unknown(before.clone())
    }

    /// These secrets, for the time in which the account may still have the servers of `before`.
    #[must_use]
    pub fn instead_of(mut self, before: Self) -> Self {
        self.before = Some(Box::new(before.without_change()));
        self
    }

    /// Whether a change of the servers did not end: my-mail was stopped in the middle of it.
    #[must_use]
    pub const fn is_unsettled(&self) -> bool {
        self.before.is_some()
    }

    /// Those that are right for the servers the account has: the new ones, or those from before.
    #[must_use]
    pub fn settled(self, servers: &MailServers) -> Self {
        if self.fits(servers) {
            return self.without_change();
        }
        match self.before {
            Some(before) if before.fits(servers) => *before,
            before => Self { before, ..self }.without_change(),
        }
    }

    fn without_change(mut self) -> Self {
        self.before = None;
        self
    }

    /// These secrets, with the parts that only `before` has and this version doesn't know.
    pub(crate) fn keeping_unknown(&self, before: Self) -> Self {
        let mut kept = self.clone();
        for (name, part) in before.unknown {
            kept.unknown.entry(name).or_insert(part);
        }
        kept
    }

    fn has_more_than_a_token(&self) -> bool {
        self.google_client.is_some()
            || self.password.is_some()
            || self.outgoing_password.is_some()
            || !self.dav.is_empty()
            || self.is_unsettled()
            || !self.unknown.is_empty()
    }

    fn written(&self) -> Written<'_> {
        let client = self.google_client.as_ref();
        Written {
            my_mail: VERSION,
            refresh_token: self.refresh.as_ref().map(RefreshToken::expose_secret),
            google_client_id: client.map(|client| client.id.as_str()),
            google_client_secret: shown(client.and_then(|client| client.secret.as_ref())),
            password: shown(self.password.as_ref()),
            password_for: self.password_for.as_deref(),
            outgoing_password: shown(self.outgoing_password.as_ref()),
            outgoing_for: self.outgoing_for.as_deref(),
            dav: self
                .dav
                .iter()
                .map(|(place, own)| (place.as_str(), shown(own.as_ref())))
                .collect(),
            before: self
                .before
                .as_ref()
                .map(|before| Box::new(before.written())),
            unknown: &self.unknown,
        }
    }

    /// The text to keep.
    pub(crate) fn to_text(&self) -> Result<Zeroizing<String>, serde_json::Error> {
        if let Some(token) = &self.refresh
            && !self.has_more_than_a_token()
            && !token.expose_secret().starts_with('{')
        {
            return Ok(Zeroizing::new(token.expose_secret().to_owned()));
        }
        // Made large enough at once: growing would leave copies of the secrets behind.
        let mut text = Zeroizing::new(Vec::with_capacity(16 * 1024));
        serde_json::to_writer(&mut *text, &self.written())?;
        // serde_json writes UTF-8.
        Ok(Zeroizing::new(String::from_utf8_lossy(&text).into_owned()))
    }

    /// The secrets in a text [`Self::to_text`] wrote.
    pub(crate) fn from_text(text: &str) -> Result<Self, CredentialStoreError> {
        const CORRUPT: CredentialStoreError = CredentialStoreError::Corrupt;
        if !text.starts_with('{') {
            return Ok(Self::of_refresh_token(RefreshToken::new(text.to_owned())));
        }
        let parts: Map<String, Value> = serde_json::from_str(text).map_err(|_| CORRUPT)?;
        Self::from_parts(parts, true)
    }

    fn from_parts(
        mut parts: Map<String, Value>,
        may_have_before: bool,
    ) -> Result<Self, CredentialStoreError> {
        const CORRUPT: CredentialStoreError = CredentialStoreError::Corrupt;
        let version = parts.remove("my_mail").and_then(|version| version.as_u64());
        match version {
            Some(0) | None => return Err(CORRUPT),
            Some(version) if version > VERSION => return Err(CredentialStoreError::TooNew),
            Some(_) => {}
        }
        let before = match parts.remove("before") {
            None => None,
            // One change at a time: there is nothing before that.
            Some(Value::Object(before)) if may_have_before => {
                Some(Box::new(Self::from_parts(before, false)?))
            }
            Some(_) => return Err(CORRUPT),
        };
        let dav = match parts.remove("dav") {
            None => BTreeMap::new(),
            Some(dav) => {
                let dav: BTreeMap<String, Option<String>> =
                    serde_json::from_value(dav).map_err(|_| CORRUPT)?;
                dav.into_iter()
                    .map(|(place, own)| (place, own.map(SecretString::from)))
                    .collect()
            }
        };
        let mut take = |name: &str| match parts.remove(name) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text)),
            Some(_) => Err(CORRUPT),
        };
        let refresh = take("refresh_token")?.map(RefreshToken::new);
        let client_id = take("google_client_id")?;
        let client_secret = take("google_client_secret")?.map(SecretString::from);
        let secret = Self {
            refresh,
            google_client: client_id.map(|id| GoogleClientSecret {
                id,
                secret: client_secret,
            }),
            password: take("password")?.map(SecretString::from),
            password_for: take("password_for")?,
            outgoing_password: take("outgoing_password")?.map(SecretString::from),
            outgoing_for: take("outgoing_for")?,
            dav,
            before,
            unknown: parts,
        };
        if secret.refresh.is_none() && !secret.has_more_than_a_token() {
            return Err(CORRUPT);
        }
        Ok(secret)
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::{DavOrigin, Encryption, Origin};
    use proptest::prelude::*;

    use super::*;

    fn server(host: &str, port: u16) -> MailServer {
        let port = std::num::NonZeroU16::new(port).unwrap();
        MailServer::new(host, port, Encryption::Tls, "ann").unwrap()
    }

    fn servers() -> MailServers {
        let (incoming, outgoing) = (
            server("imap.example.org", 993),
            server("smtp.example.org", 465),
        );
        MailServers::new(incoming, outgoing, Origin::Typed)
    }

    fn of_password(password: &str) -> AccountSecret {
        AccountSecret::of_mail(&servers(), password.into(), None)
    }

    fn dav(address: &str) -> DavServer {
        DavServer::new(address, "ann", DavOrigin::Typed).unwrap()
    }

    fn calendars(server: &DavServer) -> DavServers {
        DavServers {
            calendars: Some(server.clone()),
            contacts: None,
        }
    }

    fn at<'a>(secret: &'a AccountSecret, server: &DavServer) -> Option<&'a str> {
        shown(secret.for_dav(server))
    }

    fn both<'a>(secret: &'a AccountSecret, servers: &MailServers) -> [Option<&'a str>; 2] {
        [
            shown(secret.for_incoming(servers.incoming())),
            shown(secret.for_outgoing(servers.outgoing())),
        ]
    }

    fn again(secret: &AccountSecret) -> AccountSecret {
        AccountSecret::from_text(&secret.to_text().unwrap()).unwrap()
    }

    #[test]
    fn a_refresh_token_alone_is_kept_as_it_always_was() {
        let secret = AccountSecret::of_refresh_token(RefreshToken::new("M.C5_x".to_owned()));
        assert_eq!(*secret.to_text().unwrap(), "M.C5_x");
        let read = AccountSecret::from_text("M.C5_x").unwrap();
        assert_eq!(read.refresh.unwrap().expose_secret(), "M.C5_x");
        // One that looks like the other form is not taken for it.
        let odd = AccountSecret::of_refresh_token(RefreshToken::new("{\"my_mail\":9}".to_owned()));
        assert_eq!(
            again(&odd).refresh.unwrap().expose_secret(),
            "{\"my_mail\":9}"
        );
    }

    #[test]
    fn every_part_comes_back() {
        let mut secret = of_password("p w\"\u{e4}");
        assert_eq!(shown(again(&secret).password.as_ref()), Some("p w\"\u{e4}"));
        assert_eq!(both(&again(&secret), &servers()), [Some("p w\"\u{e4}"); 2]);
        assert!(!secret.has_outgoing());
        secret.outgoing_password = Some("out".into());
        let own = dav("https://dav.example.org/x/");
        secret = secret.with_dav(&DavServers::default(), &own, Some("dav".into()));
        secret.refresh = Some(RefreshToken::new("1//token".to_owned()));
        secret.google_client = Some(GoogleClientSecret {
            id: "1-a.apps.googleusercontent.com".to_owned(),
            secret: Some("made up".into()),
        });
        let read = again(&secret);
        assert_eq!(both(&read, &servers()), [Some("p w\"\u{e4}"), Some("out")]);
        assert!(read.has_outgoing());
        assert_eq!(at(&read, &own), Some("dav"));
        assert_eq!(read.refresh.as_ref().unwrap().expose_secret(), "1//token");
        let client = read.google_client.as_ref().unwrap();
        assert_eq!(client.id, "1-a.apps.googleusercontent.com");
        assert_eq!(shown(client.secret.as_ref()), Some("made up"));
        assert_eq!(
            format!("{read:?}"),
            "AccountSecret { refresh: true, google_client: true, password: true, outgoing_password: true, \
             dav: 1, before: false, unknown: 0, .. }"
        );
    }

    #[test]
    fn a_password_is_given_for_its_own_server_only() {
        let mut own = of_password("in");
        own.outgoing_password = Some("out".into());
        for (secret, outgoing) in [(of_password("in"), "in"), (own, "out")] {
            let secret = again(&secret);
            assert_eq!(both(&secret, &servers()), [Some("in"), Some(outgoing)]);
            assert!(secret.fits(&servers()));
            let ann = |host: &str, port| server(host, port);
            let bob = MailServer::new(
                "imap.example.org",
                std::num::NonZeroU16::new(993).unwrap(),
                Encryption::Tls,
                "bob",
            );
            for other in [
                ann("imap.example.org", 143),
                ann("imap.example.net", 993),
                // Each is for one of the two.
                ann("smtp.example.org", 465),
                bob.unwrap(),
            ] {
                assert!(secret.for_incoming(&other).is_none(), "{other:?}");
            }
            assert!(secret.for_outgoing(servers().incoming()).is_none());
        }
        // One that nobody knows the server of goes nowhere.
        let lost = AccountSecret::from_text(r#"{"my_mail":1,"password":"p"}"#).unwrap();
        assert_eq!(both(&lost, &servers()), [None, None]);
        assert!(!lost.fits(&servers()));
    }

    #[test]
    fn a_change_that_did_not_end_has_the_right_one_either_way() {
        let old = servers();
        let new = MailServers::new(
            server("imap.example.org", 993),
            server("smtp.example.net", 465),
            Origin::Typed,
        );
        let mut before = of_password("old");
        let own = dav("https://dav.example.org/");
        before = before.with_dav(&DavServers::default(), &own, Some("dav".into()));
        let after = AccountSecret::of_mail(&new, "old".into(), Some("new".into()))
            .with_the_rest_of(&before)
            .instead_of(before.clone().instead_of(of_password("older")));
        let kept = again(&after);
        assert!(kept.is_unsettled());
        assert_eq!(both(&kept, &old), [Some("old"), Some("old")]);
        assert_eq!(both(&kept, &new), [Some("old"), Some("new")]);
        for (servers, expected) in [(&old, "old"), (&new, "new")] {
            let settled = again(&kept.clone().settled(servers));
            assert!(!settled.is_unsettled());
            assert!(settled.fits(servers));
            assert_eq!(both(&settled, servers)[1], Some(expected));
            assert_eq!(at(&settled, &own), Some("dav"));
        }
        // Neither fits: nobody gets anything.
        let third = MailServers::new(
            server("mail.example.com", 993),
            server("mail.example.com", 465),
            Origin::Typed,
        );
        let settled = kept.settled(&third);
        assert!(!settled.is_unsettled());
        assert_eq!(both(&settled, &third), [None, None]);
    }

    #[test]
    fn calendars_have_a_password_of_their_server_only() {
        let here = dav("https://Dav.example.org/calendars/");
        let own = of_password("in").with_dav(&DavServers::default(), &here, Some("dav".into()));
        for same in ["https://dav.example.org/", "https://dav.example.org:443/x"] {
            assert_eq!(at(&again(&own), &dav(same)), Some("dav"), "{same}");
        }
        let bob = DavServer::new("https://dav.example.org/", "bob", DavOrigin::Typed).unwrap();
        for other in [
            dav("https://dav.example.org:8443/"),
            dav("https://dav.example.net/"),
            dav("https://[2001:db8::1]/"),
            bob,
        ] {
            assert_eq!(at(&own, &other), None, "{other:?}");
        }
        assert_eq!(both(&own, &servers()), [Some("in"); 2]);
        // An address that is a number: with a port and without.
        let number = dav("https://[2001:db8::1]/");
        let there = of_password("in").with_dav(&DavServers::default(), &number, None);
        assert_eq!(at(&there, &dav("https://[2001:db8::1]:443/")), Some("in"));
        assert_eq!(at(&there, &dav("https://[2001:db8::1]:8443/")), None);
        // Another one in its place, and none.
        let new = dav("https://dav.example.net/");
        let moved = own.clone().with_dav(&calendars(&new), &new, None);
        assert_eq!([at(&moved, &here), at(&moved, &new)], [None, Some("in")]);
        let beside = own.clone().with_dav(&calendars(&here), &new, None);
        assert_eq!(
            [at(&beside, &here), at(&beside, &new)],
            [Some("dav"), Some("in")]
        );
        let none = own.with_dav_of(&DavServers::default());
        assert_eq!(at(&again(&none), &here), None);
    }

    #[test]
    fn a_new_password_reaches_the_calendars_but_never_that_of_another_server() {
        let calendar = dav("https://dav.example.org/");
        let before = of_password("old").with_dav(&DavServers::default(), &calendar, None);
        let renewed = of_password("new").with_the_rest_of(&before);
        assert_eq!(at(&again(&renewed), &calendar), Some("new"));
        assert!(!renewed.has_own_for(&calendar));
        let elsewhere = MailServers::new(
            server("imap.example.net", 993),
            server("smtp.example.net", 465),
            Origin::Typed,
        );
        let changed =
            AccountSecret::of_mail(&elsewhere, "new".into(), None).with_the_rest_of(&before);
        assert_eq!(at(&again(&changed), &calendar), Some("old"));
        // Stopped in the middle, whichever servers the account has.
        let kept = again(&changed.instead_of(before));
        for servers in [servers(), elsewhere] {
            assert_eq!(at(&kept.clone().settled(&servers), &calendar), Some("old"));
        }
    }

    #[test]
    fn the_own_client_stays_when_only_the_token_is_new() {
        let client = |id: &str| {
            Some(GoogleClientSecret {
                id: id.to_owned(),
                secret: Some("made up".into()),
            })
        };
        let mut before = AccountSecret::of_refresh_token(RefreshToken::new("old".to_owned()));
        before.google_client = client("1-a");
        let new = AccountSecret::of_refresh_token(RefreshToken::new("new".to_owned()));
        let kept = again(&new.clone().with_the_rest_of(&before));
        assert_eq!(kept.google_client.unwrap().id, "1-a");
        assert_eq!(kept.refresh.unwrap().expose_secret(), "new");
        // Another client takes its place.
        let mut other = new;
        other.google_client = client("2-b");
        let kept = again(&other.with_the_rest_of(&before));
        assert_eq!(kept.google_client.unwrap().id, "2-b");
    }

    #[test]
    fn what_a_newer_version_added_is_written_back() {
        let text = r#"{"my_mail":1,"password":"p","passkey":{"a":[1]}}"#;
        let mut secret = AccountSecret::from_text(text).unwrap();
        secret.password = Some("q".into());
        let written: Value = serde_json::from_str(&secret.to_text().unwrap()).unwrap();
        assert_eq!(written["passkey"]["a"][0], 1);
        assert_eq!(written["password"], "q");
        // Also when the secrets are new and not those that were read.
        let new = of_password("r");
        let before = AccountSecret::from_text(text).unwrap();
        let written = new.keeping_unknown(before).to_text().unwrap();
        let written: Value = serde_json::from_str(&written).unwrap();
        assert_eq!(written["passkey"]["a"][0], 1);
        assert_eq!(written["password"], "r");
    }

    #[test]
    fn what_cannot_be_used_says_why() {
        for (text, is_new) in [
            (r#"{"my_mail":2,"password":"p"}"#, true),
            ("{", false),
            ("{}", false),
            (r#"{"my_mail":1}"#, false),
            (r#"{"my_mail":0,"password":"p"}"#, false),
            (r#"{"my_mail":"1","password":"p"}"#, false),
            (r#"{"my_mail":1,"password":7}"#, false),
            (r#"{"my_mail":1,"password":"p","dav":7}"#, false),
            (r#"{"my_mail":1,"password":"p","dav":{"x":7}}"#, false),
            (r#"{"my_mail":1,"password":"p","before":{}}"#, false),
            (r#"{"my_mail":1,"password":"p","before":7}"#, false),
            (
                r#"{"my_mail":1,"password":"p","before":{"my_mail":1,"password":"p","before":{"my_mail":1,"password":"p"}}}"#,
                false,
            ),
        ] {
            let error = AccountSecret::from_text(text).unwrap_err();
            assert_eq!(
                matches!(error, CredentialStoreError::TooNew),
                is_new,
                "{text}"
            );
            assert_eq!(
                matches!(error, CredentialStoreError::Corrupt),
                !is_new,
                "{text}"
            );
        }
    }

    proptest! {
        #[test]
        fn any_password_comes_back(password in "\\PC{1,60}", outgoing in proptest::option::of("\\PC{1,60}")) {
            let mut secret = of_password(&password);
            secret.outgoing_password = outgoing.clone().map(SecretString::from);
            let read = again(&secret);
            prop_assert_eq!(shown(read.password.as_ref()), Some(password.as_str()));
            prop_assert_eq!(shown(read.outgoing_password.as_ref()), outgoing.as_deref());
        }
    }
}
