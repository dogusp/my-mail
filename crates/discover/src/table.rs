//! The table of providers inside my-mail: Thunderbird's database, reduced to what is used
//! (`table/README.md`), and the ways to look something up in it.

use my_mail_net::Host;

use crate::address::{Address, Domain, split_host};
use crate::provider::Provider;
use crate::settings::{Encryption, Origin, Server, Settings, Way};

mod thunderbird {
    use super::Encryption::{StartTls, Tls};
    use super::{Entry, Place};

    include!("../table/thunderbird.rs");
}

/// A provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) name: &'static str,
    pub(crate) incoming: Place,
    pub(crate) outgoing: Place,
    pub(crate) turn_on: Option<&'static str>,
}

/// A server, with the template of its user name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) host: &'static str,
    pub(crate) port: u16,
    pub(crate) encryption: Encryption,
    pub(crate) user: &'static str,
}

impl Place {
    fn server(self, address: &Address) -> Option<Server> {
        let way = Way {
            port: self.port,
            encryption: self.encryption,
        };
        // Every host of the table is one; a test reads them all.
        Some(Server::new(
            Host::new(self.host).ok()?,
            way,
            address.fill(self.user),
        ))
    }
}

impl Entry {
    /// The settings for an address, with our own corrections.
    pub(crate) fn settings(&self, address: &Address, origin: Origin) -> Option<Settings> {
        let mut settings = Settings {
            provider: Provider::of_entry(self),
            name: Some(self.name),
            origin,
            incoming: self.incoming.server(address)?,
            outgoing: self.outgoing.server(address)?,
            turn_on: self.turn_on,
        };
        let is_own_domain = by_domain(address.domain()).is_some();
        match settings.provider {
            // Apple: the part before the `@` first, the full address if that fails. The user of a
            // domain of their own has another name there, which only they know.
            Some(Provider::ICloud) if is_own_domain => {
                settings.incoming.other_user = Some(address.for_sign_in());
            }
            Some(Provider::ICloud) => {
                settings.incoming.user = None;
                settings.outgoing.user = None;
            }
            // Organisations have servers of their own in each region.
            Some(Provider::Zoho) if !is_own_domain => {
                for (server, (from, to)) in [
                    (&mut settings.incoming, ZOHO_INCOMING),
                    (&mut settings.outgoing, ZOHO_OUTGOING),
                ] {
                    if let Some(rest) = server.host.as_str().strip_prefix(from) {
                        server.host = Host::new(&format!("{to}{rest}")).ok()?;
                    }
                }
            }
            _ => {}
        }
        Some(settings)
    }
}

/// How the table names Zoho's servers, and how an organisation's are named.
const ZOHO_INCOMING: (&str, &str) = ("imap.", "imappro.");
const ZOHO_OUTGOING: (&str, &str) = ("smtp.", "smtppro.");

fn find(domain: &str) -> Option<&'static Entry> {
    let at = thunderbird::DOMAINS
        .binary_search_by_key(&domain, |(name, _)| name)
        .ok()?;
    thunderbird::ENTRIES.get(usize::from(thunderbird::DOMAINS[at].1))
}

/// The entry that names this very domain.
pub(crate) fn by_domain(domain: &Domain) -> Option<&'static Entry> {
    find(domain.as_str())
}

/// The entry of the provider a mail server (MX) belongs to: the server's own name, then each domain
/// above it, down to the registrable one.
pub(crate) fn by_mail_server(host: &Host) -> Option<&'static Entry> {
    if host.address().is_some() {
        return None;
    }
    let registrable = split_host(host).1;
    let mut name = host.as_str();
    loop {
        if let Some(entry) = find(name) {
            return Some(entry);
        }
        if name.len() <= registrable.len() {
            return None;
        }
        name = name.split_once('.')?.1;
    }
}

/// The entry with exactly these two servers, or with those Zoho has for organisations
/// ([`Entry::settings`]).
pub(crate) fn by_pair(incoming: &str, outgoing: &str) -> Option<&'static Entry> {
    let is_named = |host: &str, (from, to): (&str, &str), shown: &str| {
        let rest = host.strip_prefix(from);
        rest.is_some() && rest == shown.strip_prefix(to)
    };
    thunderbird::ENTRIES.iter().find(|entry| {
        let (ours, theirs) = (entry.incoming.host, entry.outgoing.host);
        (ours == incoming && theirs == outgoing)
            || (Provider::of_entry(entry) == Some(Provider::Zoho)
                && is_named(ours, ZOHO_INCOMING, incoming)
                && is_named(theirs, ZOHO_OUTGOING, outgoing))
    })
}

/// The entry with this incoming server.
pub(crate) fn by_incoming_host(host: &str) -> Option<&'static Entry> {
    thunderbird::ENTRIES
        .iter()
        .find(|entry| entry.incoming.host == host)
}

/// What `examples/table.rs` makes the file with.
#[cfg(feature = "table-tool")]
#[doc(hidden)]
pub mod tool {
    use std::collections::BTreeMap;
    use std::fmt::Write as _;

    use my_mail_net::Host;

    use crate::address::{Address, Domain};
    use crate::autoconfig::{self, File, FileServer};
    use crate::provider::Provider;
    use crate::settings::Encryption;

    fn is_usable(server: &FileServer, domain: &str, is_microsoft: bool) -> bool {
        let Ok(ann) = Address::new(&format!("ann@{domain}")) else {
            return false;
        };
        Host::new(&server.host).is_ok_and(|host| host.address().is_none())
            && ann.fill(&server.user).is_some()
            // Microsoft's servers take no password; the entry is kept to know its domains by.
            && (server.password || is_microsoft)
    }

    fn best(servers: &[FileServer], domain: &str, is_microsoft: bool) -> Option<FileServer> {
        servers
            .iter()
            .map(|server| FileServer {
                host: server
                    .host
                    .replace("%EMAILDOMAIN%", domain)
                    .to_ascii_lowercase(),
                ..server.clone()
            })
            .find(|server| is_usable(server, domain, is_microsoft))
    }

    fn place(server: &FileServer) -> String {
        format!(
            "Place {{ host: {:?}, port: {}, encryption: {}, user: {:?} }}",
            server.host,
            server.way.port,
            match server.way.encryption {
                Encryption::Tls => "Tls",
                Encryption::StartTls => "StartTls",
            },
            server.user,
        )
    }

    /// Reduces the files (name and content, sorted by name) to the source of the table, without its
    /// heading, and says which files have nothing for my-mail.
    ///
    /// # Errors
    ///
    /// The name of a file that cannot be read, or of a domain two entries claim.
    pub fn reduce(files: &[(String, Vec<u8>)]) -> Result<(String, Vec<String>), String> {
        let mut entries: Vec<String> = Vec::new();
        let mut domains: BTreeMap<String, usize> = BTreeMap::new();
        let mut left_out = Vec::new();
        for (file_name, bytes) in files {
            let file: File =
                autoconfig::read(bytes).map_err(|error| format!("{file_name}: {error}"))?;
            let mut kept = false;
            let is_microsoft = file
                .incoming
                .iter()
                .any(|server| Provider::is_microsoft(&server.host));
            for domain in &file.domains {
                let domain = Domain::new(domain)
                    .ok_or_else(|| format!("{file_name}: a domain that is none: {domain}"))?;
                let domain = domain.as_str();
                let (Some(incoming), Some(outgoing)) = (
                    best(&file.incoming, domain, is_microsoft),
                    best(&file.outgoing, domain, is_microsoft),
                ) else {
                    continue;
                };
                kept = true;
                let name = [&file.short_name, &file.name, &file.id]
                    .into_iter()
                    .find(|name| !name.is_empty() && !name.contains('%'))
                    .map_or(domain, String::as_str);
                let turn_on = file
                    .turn_on
                    .starts_with("https://")
                    .then_some(&file.turn_on);
                let entry = format!(
                    "    // {file_name}\n    Entry {{\n        name: {name:?},\n        incoming: {},\n        \
                     outgoing: {},\n        turn_on: {turn_on:?},\n    }},\n",
                    place(&incoming),
                    place(&outgoing),
                );
                let at = entries.iter().position(|known| *known == entry);
                let at = at.unwrap_or_else(|| {
                    entries.push(entry);
                    entries.len() - 1
                });
                if domains
                    .insert(domain.to_owned(), at)
                    .is_some_and(|other| other != at)
                {
                    return Err(format!("{file_name}: {domain} has two entries"));
                }
            }
            if !kept {
                left_out.push(file_name.clone());
            }
        }
        let mut source = format!(
            "pub(super) static ENTRIES: &[Entry] = &[\n{}];\n\n",
            entries.concat()
        );
        source.push_str(
            "/// Sorted, for a binary search.\npub(super) static DOMAINS: &[(&str, u16)] = &[\n",
        );
        for (domain, at) in &domains {
            // Writing into a `String` cannot fail.
            let _ = writeln!(source, "    ({domain:?}, {at}),");
        }
        source.push_str("];\n");
        Ok((source, left_out))
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;

    use sha2::{Digest, Sha256};

    use super::*;

    const FILE: &str = include_str!("../table/thunderbird.rs");

    /// The second check is `table/update.sh --check`, which makes the file again from its source.
    #[test]
    fn the_file_is_as_it_was_generated() {
        let (heading, contents) = FILE.split_once("\n\n").unwrap();
        let digest = Sha256::digest(contents.as_bytes());
        let digest = digest.iter().fold(String::new(), |mut text, byte| {
            // Writing into a `String` cannot fail.
            let _ = write!(text, "{byte:02x}");
            text
        });
        assert!(
            heading.contains(&format!("// SHA-256 of what follows: {digest}")),
            "edited by hand? Change table/update.sh or src/table.rs and make it again"
        );
        assert!(heading.contains("Mozilla Public"), "the licence is named");
        let commit = include_str!("../table/COMMIT").trim();
        assert!(
            commit.len() == 40 && heading.contains(commit),
            "the source is named"
        );
    }

    #[test]
    fn every_entry_is_sound() {
        let ann = Address::new("ann@example.org").unwrap();
        assert!(thunderbird::ENTRIES.len() > 100);
        for entry in thunderbird::ENTRIES {
            assert_ne!(entry.name, "");
            for place in [entry.incoming, entry.outgoing] {
                let server = place.server(&ann).unwrap();
                assert!(server.host.address().is_none() && server.host.as_str() == place.host);
                assert!(place.port != 0);
                assert!(ann.fill(place.user).is_some(), "{}", place.user);
            }
            assert!(entry.turn_on.is_none_or(|url| url.starts_with("https://")));
            assert!(entry.settings(&ann, Origin::Table).is_some());
        }
        for pair in thunderbird::DOMAINS.windows(2) {
            assert!(pair[0].0 < pair[1].0, "sorted, each once: {}", pair[1].0);
        }
        for (domain, at) in thunderbird::DOMAINS {
            assert_eq!(Domain::new(domain).unwrap().as_str(), *domain);
            assert!(usize::from(*at) < thunderbird::ENTRIES.len());
        }
    }

    fn at(address: &str) -> Option<Settings> {
        let address = Address::new(address).unwrap();
        by_domain(address.domain())?.settings(&address, Origin::Table)
    }

    #[test]
    fn well_known_domains_are_known() {
        for (address, provider) in [
            ("a@gmail.com", Some(Provider::Google)),
            ("a@umich.edu", Some(Provider::Google)),
            ("a@outlook.com", Some(Provider::Microsoft)),
            ("a@hotmail.co.uk", Some(Provider::Microsoft)),
            ("a@example.onmicrosoft.com", None),
            ("a@yahoo.co.uk", Some(Provider::Yahoo)),
            ("a@aol.com", Some(Provider::Aol)),
            ("a@icloud.com", Some(Provider::ICloud)),
            ("a@gmx.de", Some(Provider::Gmx)),
            ("a@gmx.com", Some(Provider::GmxCom)),
            ("a@web.de", Some(Provider::WebDe)),
            ("a@zoho.eu", Some(Provider::Zoho)),
            ("a@ya.ru", Some(Provider::Yandex)),
            ("a@posteo.de", None),
        ] {
            assert_eq!(
                at(address).and_then(|found| found.provider),
                provider,
                "{address}"
            );
        }
        let posteo = at("ann@posteo.de").unwrap();
        assert_eq!(posteo.name, Some("Posteo"));
        assert_eq!(posteo.incoming.way, Way::tls(993));
        assert_eq!(posteo.incoming.user.as_deref(), Some("ann@posteo.de"));
        // The host is made from the address's domain.
        assert_eq!(
            at("a@inbox.lt").unwrap().incoming.host.as_str(),
            "mail.inbox.lt"
        );
        assert!(at("ann@gmx.de").unwrap().turn_on.is_some());
        assert_eq!(at("a@example.org"), None);
    }

    #[test]
    fn mail_servers_are_known_by_the_domains_above_them() {
        let provider = |host: &str| {
            let entry = by_mail_server(&Host::new(host).unwrap())?;
            Provider::of_entry(entry)
        };
        for (host, expected) in [
            ("aspmx.l.google.com", Some(Provider::Google)),
            (
                "example-org.mail.protection.outlook.com",
                Some(Provider::Microsoft),
            ),
            ("example-org.a-v1.mx.microsoft", Some(Provider::Microsoft)),
            ("in1-smtp.messagingengine.com", Some(Provider::Fastmail)),
            ("mta5.am0.yahoodns.net", Some(Provider::Yahoo)),
            ("mx-aol.mail.gm0.yahoodns.net", Some(Provider::Aol)),
            ("mx.zoho.eu", Some(Provider::Zoho)),
            ("mx01.mail.icloud.com", Some(Provider::ICloud)),
            ("mx.google.com.evil.example", None),
            ("mail.example.org", None),
            ("192.0.2.1", None),
        ] {
            assert_eq!(provider(host), expected, "{host}");
        }
    }

    #[test]
    fn our_own_corrections() {
        let icloud = at("ann@me.com").unwrap();
        assert_eq!(icloud.incoming.user.as_deref(), Some("ann"));
        assert_eq!(icloud.incoming.other_user.as_deref(), Some("ann@me.com"));
        assert_eq!(icloud.outgoing.user.as_deref(), Some("ann@me.com"));
        assert_eq!(icloud.outgoing.other_user, None);

        let own = Address::new("ann@example.org").unwrap();
        let by_server = |host: &str| {
            by_mail_server(&Host::new(host).unwrap())
                .unwrap()
                .settings(&own, Origin::MailServer)
                .unwrap()
        };
        let icloud = by_server("mx01.mail.icloud.com");
        assert_eq!((icloud.incoming.user, icloud.outgoing.user), (None, None));
        let zoho = by_server("mx.zoho.eu");
        assert_eq!(zoho.incoming.host.as_str(), "imappro.zoho.eu");
        assert_eq!(zoho.outgoing.host.as_str(), "smtppro.zoho.eu");
        assert_eq!(zoho.provider, Some(Provider::Zoho));
        assert_eq!(
            at("a@zoho.eu").unwrap().incoming.host.as_str(),
            "imap.zoho.eu"
        );
    }
}
