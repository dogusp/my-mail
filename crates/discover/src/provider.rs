//! The providers my-mail knows more about than their servers: how one signs in there, what the card
//! says about it, and what a refusal means.
//!
//! The words were read on the providers' own help pages on 2026-12-23
//! (`target/design/accounts/decisions.md`); the owner approved the cards.

use my_mail_net::Host;
use secrecy::{ExposeSecret, SecretString};

use crate::address::{Address, Domain};
use crate::settings::{Origin, Server, Settings, Way};
use crate::table;

/// A provider with a card or oddities of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Provider {
    /// Microsoft 365 and Outlook.com: through Microsoft Graph, never IMAP.
    Microsoft,
    /// Gmail and Google Workspace.
    Google,
    /// Yahoo.
    Yahoo,
    /// AOL.
    Aol,
    /// Apple's iCloud.
    ICloud,
    /// Fastmail.
    Fastmail,
    /// GMX in German-speaking countries.
    Gmx,
    /// GMX elsewhere (`gmx.com`).
    GmxCom,
    /// Web.de.
    WebDe,
    /// Proton, through its Bridge on this computer.
    ProtonBridge,
    /// Zoho Mail.
    Zoho,
    /// Yandex Mail.
    Yandex,
}

/// How one signs in at a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SignIn {
    /// In the browser only (Microsoft).
    Browser,
    /// In the browser; an app password is the second way (Fastmail).
    BrowserOrAppPassword,
    /// An app password, or the user's own client in the browser (Google).
    AppPasswordOrOwnClient,
    /// An app password; the usual one is always refused.
    AppPassword,
    /// The usual password; an app password with two-factor sign-in.
    Password,
    /// The password that a program on this computer shows (Proton Mail Bridge).
    LocalProgram,
}

/// One numbered step of a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    /// What to do.
    pub text: &'static str,
    /// A second, quieter line.
    pub more: Option<&'static str>,
    /// The page its button opens.
    pub open: Option<&'static str>,
}

/// What a provider's card says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Help {
    /// The title.
    pub title: &'static str,
    /// Why this is needed.
    pub why: &'static str,
    /// The steps; the last one is the password field.
    pub steps: &'static [Step],
    /// The field's label.
    pub label: &'static str,
    /// What stands in the empty field.
    pub hint: &'static str,
    /// The line below.
    pub note: &'static str,
}

const fn step(text: &'static str, more: Option<&'static str>, open: Option<&'static str>) -> Step {
    Step { text, more, open }
}

const GOOGLE: Help = Help {
    title: "Gmail needs an app password",
    why: "It is a password for my-mail alone. Your own Google password stays between you and Google.",
    steps: &[
        step(
            "Open Google’s app password page",
            Some("Sign in with the same Gmail address if it asks."),
            Some("https://myaccount.google.com/apppasswords"),
        ),
        step("Type the name my-mail and press Create", None, None),
        step("Copy the 16 letters and paste them here", None, None),
    ],
    label: "App password",
    hint: "•••• •••• •••• ••••",
    note: "No such page? Turn on 2-Step Verification first. With a work account or Advanced Protection \
           there may be none: use your own Google client.",
};

const YAHOO: Help = Help {
    title: "Yahoo needs an app password",
    why: "It is a password for my-mail alone, and you can take it back at Yahoo whenever you like.",
    steps: &[
        step(
            "Open Yahoo’s Account Security page",
            Some("In the browser you usually read your mail with."),
            Some("https://login.yahoo.com/account/security"),
        ),
        step(
            "Under External connections, press Create app password",
            Some("Name it my-mail, then press Generate password."),
            None,
        ),
        step("Copy it and paste it here", None, None),
    ],
    label: "App password",
    hint: "16 letters, spaces don’t matter",
    note: "Yahoo doesn’t offer it to every account, and sometimes only after some days in the same \
           browser. my-mail can’t change that.",
};

const AOL: Help = Help {
    title: "AOL needs an app password",
    why: "It is a password for my-mail alone, and you can take it back at AOL whenever you like.",
    steps: &[
        step(
            "Open AOL’s Account Security page",
            Some("In the browser you usually read your mail with."),
            Some("https://login.aol.com/account/security"),
        ),
        step(
            "Under External connections, press Create app password",
            Some("Name it my-mail, then press Generate password."),
            None,
        ),
        step("Copy it and paste it here", None, None),
    ],
    label: "App password",
    hint: "16 letters, spaces don’t matter",
    note: "AOL doesn’t offer it to every account, and sometimes only after some days in the same \
           browser. my-mail can’t change that.",
};

const ICLOUD: Help = Help {
    title: "iCloud needs an app-specific password",
    why: "It is a password for my-mail alone. Apple gives one only with two-factor authentication turned \
          on.",
    steps: &[
        step(
            "Open your Apple Account",
            Some("account.apple.com"),
            Some("https://account.apple.com"),
        ),
        step(
            "Go to Sign-In and Security, then App-Specific Passwords",
            Some("Generate one and name it my-mail."),
            None,
        ),
        step("Copy it and paste it here", None, None),
    ],
    label: "App-specific password",
    hint: "xxxx-xxxx-xxxx-xxxx",
    note: "Changing your Apple password ends all of these. my-mail then asks for a new one.",
};

const GMX: Help = Help {
    title: "Allow my-mail at GMX first",
    why: "GMX keeps access for mail apps switched off until you allow it. This is done once.",
    steps: &[
        step(
            "Open your GMX mailbox",
            Some("Go to E-Mail-Einstellungen, then POP3/IMAP."),
            Some("https://www.gmx.net"),
        ),
        step("Turn on “POP3- und IMAP-Zugriff erlauben”", None, None),
        step(
            "Type your GMX password here",
            Some("With two-factor sign-in, make an application-specific password at GMX instead."),
            None,
        ),
    ],
    label: "Password",
    hint: "Your GMX password",
    note: "GMX turns it off again when no app has used it for a long time.",
};

const GMX_COM: Help = Help {
    title: "Allow my-mail at GMX first",
    why: "GMX keeps access for mail apps switched off until you allow it. This is done once.",
    steps: &[
        step(
            "Open your GMX mailbox",
            Some("Go to its e-mail settings, then POP3 & IMAP."),
            Some("https://www.gmx.com"),
        ),
        step("Turn on access through POP3 and IMAP", None, None),
        step(
            "Type your GMX password here",
            Some("With two-factor sign-in, make an application-specific password at GMX instead."),
            None,
        ),
    ],
    label: "Password",
    hint: "Your GMX password",
    note: "GMX turns it off again when no app has used it for a long time.",
};

const WEB_DE: Help = Help {
    title: "Allow my-mail at WEB.DE first",
    why: "WEB.DE keeps access for mail apps switched off until you allow it. This is done once.",
    steps: &[
        step(
            "Open your WEB.DE mailbox",
            Some("Go to E-Mail-Einstellungen, then POP3/IMAP."),
            Some("https://web.de"),
        ),
        step("Turn on “POP3- und IMAP-Zugriff erlauben”", None, None),
        step(
            "Type your WEB.DE password here",
            Some(
                "With two-factor sign-in, make an application-specific password at WEB.DE instead.",
            ),
            None,
        ),
    ],
    label: "Password",
    hint: "Your WEB.DE password",
    note: "WEB.DE turns it off again when no app has used it for a long time.",
};

/// Domains that Thunderbird's table lacks. Every other domain of these two is found by its mail
/// server.
const OWN_DOMAINS: &[(&str, Provider)] = &[
    ("fastmail.com", Provider::Fastmail),
    ("fastmail.fm", Provider::Fastmail),
    ("pm.me", Provider::ProtonBridge),
    ("proton.me", Provider::ProtonBridge),
    ("protonmail.ch", Provider::ProtonBridge),
    ("protonmail.com", Provider::ProtonBridge),
];

/// The ports Bridge starts with; it shows them in its window, and the user can change them there.
const BRIDGE_INCOMING: Way = Way::start_tls(1143);
const BRIDGE_OUTGOING: Way = Way::start_tls(1025);

impl Provider {
    /// Its name for the user.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Microsoft => "Microsoft",
            Self::Google => "Gmail",
            Self::Yahoo => "Yahoo",
            Self::Aol => "AOL",
            Self::ICloud => "iCloud",
            Self::Fastmail => "Fastmail",
            Self::Gmx | Self::GmxCom => "GMX",
            Self::WebDe => "WEB.DE",
            Self::ProtonBridge => "Proton Mail Bridge",
            Self::Zoho => "Zoho Mail",
            Self::Yandex => "Yandex Mail",
        }
    }

    /// How one signs in there.
    #[must_use]
    pub fn sign_in(self) -> SignIn {
        match self {
            Self::Microsoft => SignIn::Browser,
            Self::Fastmail => SignIn::BrowserOrAppPassword,
            Self::Google => SignIn::AppPasswordOrOwnClient,
            Self::Yahoo | Self::Aol | Self::ICloud | Self::Yandex => SignIn::AppPassword,
            Self::Gmx | Self::GmxCom | Self::WebDe | Self::Zoho => SignIn::Password,
            Self::ProtonBridge => SignIn::LocalProgram,
        }
    }

    /// What its card says, when it has one.
    #[must_use]
    pub fn help(self) -> Option<&'static Help> {
        match self {
            Self::Google => Some(&GOOGLE),
            Self::Yahoo => Some(&YAHOO),
            Self::Aol => Some(&AOL),
            Self::ICloud => Some(&ICLOUD),
            Self::Gmx => Some(&GMX),
            Self::GmxCom => Some(&GMX_COM),
            Self::WebDe => Some(&WEB_DE),
            Self::Microsoft | Self::Fastmail | Self::ProtonBridge | Self::Zoho | Self::Yandex => {
                None
            }
        }
    }

    /// Whether access for mail apps is off until the user turns it on, so that a refusal may mean
    /// that as well as a wrong password.
    pub(crate) fn has_a_switch(self) -> bool {
        matches!(
            self,
            Self::Gmx | Self::GmxCom | Self::WebDe | Self::Zoho | Self::Yandex
        )
    }

    /// Whether some of its plans have no IMAP.
    pub(crate) fn has_plans_without_mail_apps(self) -> bool {
        matches!(self, Self::Fastmail | Self::Zoho)
    }

    /// Whether a password has the form of the provider's app passwords; `None` when their form is
    /// not known.
    pub(crate) fn is_app_password(self, password: &str) -> Option<bool> {
        let letters = |text: &str| text.bytes().all(|b| b.is_ascii_alphabetic());
        match self {
            Self::Google | Self::Yahoo | Self::Aol => {
                let text: String = password.split_whitespace().collect();
                Some(text.len() == 16 && letters(&text))
            }
            Self::ICloud => {
                let groups: Vec<_> = password.trim().split('-').collect();
                Some(groups.len() == 4 && groups.iter().all(|g| g.len() == 4 && letters(g)))
            }
            _ => None,
        }
    }

    /// The password as it is sent: the spaces an app password is shown with are taken off. Any
    /// other password stays exactly as typed.
    #[must_use]
    pub fn tidy_password(self, password: SecretString) -> SecretString {
        if self.is_app_password(password.expose_secret()) == Some(true) {
            let length = password.expose_secret().len();
            // Made in one piece, so that no copy is left behind while it grows.
            let mut tidy = String::with_capacity(length);
            tidy.extend(password.expose_secret().split_whitespace());
            return SecretString::from(tidy);
        }
        password
    }

    /// The provider whose two servers these are. Only the pairs of the table count, whole: anybody can
    /// name a provider's server and put their own beside it, or register `zoho.<any ending>`.
    pub(crate) fn of_pair(incoming: &str, outgoing: &str) -> Option<Self> {
        table::by_pair(incoming, outgoing).and_then(Self::of_entry)
    }

    /// The provider with this incoming server, for the name of an account that is there already. Who may be trusted with
    /// what is never decided by it.
    #[must_use]
    pub fn of_incoming(host: &str) -> Option<Self> {
        table::by_incoming_host(host).and_then(Self::of_entry)
    }

    /// The provider an entry of the table belongs to.
    pub(crate) fn of_entry(entry: &table::Entry) -> Option<Self> {
        Some(match entry.incoming.host {
            "imap.gmail.com" => Self::Google,
            "imap.mail.yahoo.com" => Self::Yahoo,
            "imap.aol.com" => Self::Aol,
            "imap.mail.me.com" => Self::ICloud,
            "imap.fastmail.com" => Self::Fastmail,
            "imap.gmx.net" => Self::Gmx,
            "imap.gmx.com" => Self::GmxCom,
            "imap.web.de" => Self::WebDe,
            "imap.yandex.com" => Self::Yandex,
            "imap.zoho.com" | "imap.zoho.com.au" | "imap.zoho.eu" | "imap.zoho.in"
            | "imap.zoho.jp" | "imap.zohocloud.ca" => Self::Zoho,
            host if Self::is_microsoft(host) => Self::Microsoft,
            _ => return None,
        })
    }

    /// Whether this incoming server is Microsoft's. No password is ever sent there: it leads to the
    /// sign-in in the browser, whatever stands beside it.
    pub(crate) fn is_microsoft(host: &str) -> bool {
        matches!(
            host,
            "outlook.office365.com" | "imap-mail.outlook.com" | "outlook.office.com"
        )
    }

    /// The entry of the table with its servers.
    fn entry(self) -> Option<&'static table::Entry> {
        let host = match self {
            Self::Microsoft | Self::ProtonBridge => return None,
            Self::Google => "imap.gmail.com",
            Self::Yahoo => "imap.mail.yahoo.com",
            Self::Aol => "imap.aol.com",
            Self::ICloud => "imap.mail.me.com",
            Self::Fastmail => "imap.fastmail.com",
            Self::Gmx => "imap.gmx.net",
            Self::GmxCom => "imap.gmx.com",
            Self::WebDe => "imap.web.de",
            Self::Zoho => "imap.zoho.com",
            Self::Yandex => "imap.yandex.com",
        };
        table::by_incoming_host(host)
    }

    /// The provider's settings for an address, when the user chose the provider or the address is
    /// one of its own. `None` for Microsoft, which has none.
    #[must_use]
    pub fn settings(self, address: &Address) -> Option<Settings> {
        if self == Self::ProtonBridge {
            let host = Host::new("127.0.0.1").ok()?;
            let user = Some(address.for_sign_in());
            let mut settings = Settings::typed(
                Server::new(host.clone(), BRIDGE_INCOMING, user.clone()),
                Server::new(host, BRIDGE_OUTGOING, user),
            );
            settings.provider = Some(self);
            return Some(settings);
        }
        self.entry()?.settings(address, Origin::Typed)
    }

    pub(crate) fn of_domain(domain: &Domain) -> Option<Self> {
        lookup_own(domain.as_str())
    }

    /// The provider a mail server (MX) belongs to that Thunderbird's table does not name.
    pub(crate) fn of_mail_server(host: &Host) -> Option<Self> {
        lookup_own(crate::address::split_host(host).1)
    }
}

fn lookup_own(domain: &str) -> Option<Provider> {
    OWN_DOMAINS
        .iter()
        .find(|(name, _)| *name == domain)
        .map(|(_, provider)| *provider)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Provider; 12] = [
        Provider::Microsoft,
        Provider::Google,
        Provider::Yahoo,
        Provider::Aol,
        Provider::ICloud,
        Provider::Fastmail,
        Provider::Gmx,
        Provider::GmxCom,
        Provider::WebDe,
        Provider::ProtonBridge,
        Provider::Zoho,
        Provider::Yandex,
    ];

    #[test]
    fn every_provider_has_its_servers_and_is_known_by_them() {
        let ann = Address::new("ann@example.org").unwrap();
        for provider in ALL {
            assert_ne!(provider.name(), "");
            let Some(settings) = provider.settings(&ann) else {
                assert_eq!(provider, Provider::Microsoft);
                continue;
            };
            assert_eq!(settings.provider, Some(provider));
            assert_eq!(settings.origin, Origin::Typed);
            assert_eq!(settings.to_confirm(ann.domain()), None);
        }
    }

    /// The servers of `target/plans/imap.md` §1.1, read on the providers' pages.
    #[test]
    fn the_servers_are_those_of_the_providers_pages() {
        let ann = Address::new("ann@example.org").unwrap();
        for (provider, incoming, outgoing, way) in [
            (
                Provider::Google,
                "imap.gmail.com",
                "smtp.gmail.com",
                Way::tls(465),
            ),
            (
                Provider::Yahoo,
                "imap.mail.yahoo.com",
                "smtp.mail.yahoo.com",
                Way::tls(465),
            ),
            (
                Provider::ICloud,
                "imap.mail.me.com",
                "smtp.mail.me.com",
                Way::start_tls(587),
            ),
            (
                Provider::Fastmail,
                "imap.fastmail.com",
                "smtp.fastmail.com",
                Way::tls(465),
            ),
            (Provider::Gmx, "imap.gmx.net", "mail.gmx.net", Way::tls(465)),
            (
                Provider::GmxCom,
                "imap.gmx.com",
                "mail.gmx.com",
                Way::tls(465),
            ),
            (Provider::WebDe, "imap.web.de", "smtp.web.de", Way::tls(465)),
            (
                // An organisation's domain; a user of zoho.com has `imap.` and `smtp.`.
                Provider::Zoho,
                "imappro.zoho.com",
                "smtppro.zoho.com",
                Way::tls(465),
            ),
            (
                Provider::Yandex,
                "imap.yandex.com",
                "smtp.yandex.com",
                Way::tls(465),
            ),
            (
                Provider::ProtonBridge,
                "127.0.0.1",
                "127.0.0.1",
                Way::start_tls(1025),
            ),
        ] {
            let settings = provider.settings(&ann).unwrap();
            assert_eq!(settings.incoming.host.as_str(), incoming);
            if provider != Provider::ProtonBridge {
                assert_eq!(settings.incoming.way, Way::tls(993));
            }
            assert_eq!(settings.outgoing.host.as_str(), outgoing);
            assert_eq!(settings.outgoing.way, way, "{provider:?}");
        }
    }

    #[test]
    fn a_provider_is_known_by_both_its_servers() {
        for (incoming, outgoing, provider) in [
            ("imap.gmail.com", "smtp.gmail.com", Some(Provider::Google)),
            (
                "imap.fastmail.com",
                "smtp.fastmail.com",
                Some(Provider::Fastmail),
            ),
            ("imap.zoho.eu", "smtp.zoho.eu", Some(Provider::Zoho)),
            ("imappro.zoho.eu", "smtppro.zoho.eu", Some(Provider::Zoho)),
            (
                "imap.zohocloud.ca",
                "smtp.zohocloud.ca",
                Some(Provider::Zoho),
            ),
            // Half of one, or halves of two.
            ("imap.gmail.com", "smtp.evil.example", None),
            ("imap.evil.example", "smtp.gmail.com", None),
            ("imap.zoho.eu", "smtp.zoho.com", None),
            ("imappro.zoho.eu", "smtp.zoho.eu", None),
            // Names that look like theirs.
            ("imap.zoho.example", "smtp.zoho.example", None),
            ("imappro.zoho.example", "smtppro.zoho.example", None),
            ("imappro.gmail.com", "smtppro.gmail.com", None),
            // Other names of theirs, which the table does not have.
            ("mail.messagingengine.com", "smtp.evil.example", None),
            ("export.imap.mail.yahoo.com", "smtp.mail.yahoo.com", None),
            ("imap.yandex.ru", "smtp.yandex.ru", None),
            ("127.0.0.1", "127.0.0.1", None),
            ("", "", None),
        ] {
            assert_eq!(
                Provider::of_pair(incoming, outgoing),
                provider,
                "{incoming} {outgoing}"
            );
        }
        let mail = |host| Provider::of_mail_server(&Host::new(host).unwrap());
        assert_eq!(mail("mailsec.protonmail.ch"), Some(Provider::ProtonBridge));
        assert_eq!(mail("protonmail.ch.evil.example"), None);
    }

    #[test]
    fn app_passwords_are_known_by_their_form() {
        for (provider, password, is_one) in [
            (Provider::Google, "abcd efgh ijkl mnop", Some(true)),
            (Provider::Yahoo, "abcdefghijklmnop", Some(true)),
            (Provider::Aol, "abcd efgh ijkl mno1", Some(false)),
            (Provider::Google, "correct horse", Some(false)),
            (Provider::ICloud, " abcd-efgh-ijkl-mnop ", Some(true)),
            (Provider::ICloud, "abcdefghijklmnop", Some(false)),
            (Provider::Gmx, "whatever", None),
        ] {
            assert_eq!(provider.is_app_password(password), is_one, "{password}");
        }
        let tidy = |provider: Provider, password: &str| {
            let tidy = provider.tidy_password(password.to_owned().into());
            tidy.expose_secret().to_owned()
        };
        assert_eq!(
            tidy(Provider::Google, " abcd efgh ijkl mnop"),
            "abcdefghijklmnop"
        );
        assert_eq!(
            tidy(Provider::ICloud, "abcd-efgh-ijkl-mnop\n"),
            "abcd-efgh-ijkl-mnop"
        );
        assert_eq!(tidy(Provider::Google, " my own  "), " my own  ");
        assert_eq!(tidy(Provider::Gmx, " my own  "), " my own  ");
    }

    #[test]
    fn help_leads_to_safe_pages_and_ends_with_the_field() {
        for provider in ALL {
            let Some(help) = provider.help() else {
                continue;
            };
            assert_eq!(help.steps.len(), 3, "{provider:?}");
            assert!(help.steps[0].open.is_some() && help.steps[2].open.is_none());
            for step in help.steps {
                assert!(step.open.is_none_or(|url| url.starts_with("https://")));
            }
            assert!(!help.label.is_empty() && !help.hint.is_empty() && !help.note.is_empty());
        }
    }
}
