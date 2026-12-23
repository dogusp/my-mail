//! Why settings do not work, sorted by the card that says so.

use std::time::Duration;

use my_mail_net::{Fingerprint, Host, ServerText};

use crate::provider::{Provider, SignIn};
use crate::settings::{Side, Way};

/// Why a server cannot be used. Every value has a card or a line of its own in the approved
/// drawings.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Problem {
    /// This computer is offline.
    Offline,
    /// The network asks for a sign-in of its own first (a hotel, a train).
    NetworkSignIn,
    /// There is no server of that name.
    NoSuchServer,
    /// Nothing answers at that port.
    NoAnswer {
        /// The other usual way that does answer: "Port 587 does."
        other: Option<Way>,
    },
    /// The server offers no encrypted connection, so nothing was sent.
    NoEncryption {
        /// The way that is encrypted, if there is one.
        other: Option<Way>,
    },
    /// Something answers, but not as a mail server does at this port and encryption.
    NotAMailServer {
        /// The way that does.
        other: Option<Way>,
    },
    /// The certificate is for another name.
    OtherName {
        /// The name to offer: in the same domain, and it leads to the same server.
        offer: Option<Host>,
        /// Every name in the certificate, for "Details".
        names: Vec<String>,
    },
    /// The certificate has expired or is not valid yet, or this computer's clock is wrong.
    CertificateDate,
    /// Nobody this computer trusts vouches for the server.
    UnknownAuthority {
        /// Who signed the certificate, in its own words.
        signer: Option<String>,
        /// The certificate's fingerprint, for "Details".
        fingerprint: Fingerprint,
    },
    /// A program on this computer made its own certificate: the user compares the fingerprint and may
    /// trust exactly this one ([`my_mail_net::Trust::Pinned`]).
    LocalProgram {
        /// The fingerprint to compare.
        fingerprint: Fingerprint,
    },
    /// It is not the certificate that was confirmed.
    CertificateChanged {
        /// The fingerprint it has now.
        fingerprint: Fingerprint,
    },
    /// Somebody on the way, or the server itself, broke the rules that protect the password.
    Tampered,
    /// The settings came from outside and lead into the user's own network. The user can still type
    /// the server.
    PrivateServer,
    /// The user name or the password is wrong.
    WrongPassword,
    /// It was the usual password, and the provider wants an app password.
    AppPasswordNeeded,
    /// Access for mail apps is switched off.
    MailAppsOff {
        /// Whether the server says so. If not, the password may as well be wrong.
        is_certain: bool,
    },
    /// The account's plan has no access for mail apps.
    PlanWithoutMailApps,
    /// Too many tries: the server wants a pause.
    TooManyTries {
        /// How long, as the server says, or a quarter of an hour.
        wait: Duration,
    },
    /// The server is busy or failing for now, or has too many connections of this user.
    Busy,
    /// The server offers no way to sign in that my-mail knows.
    NoSignInMethod,
    /// The user name is missing, or it or the password has characters no sign-in can carry.
    UnusableSignIn,
    /// The connection broke in the middle, or the server fell silent.
    ConnectionLost,
    /// The server refused for another reason; its words say more.
    Refused,
}

/// A problem with what is shown under "Details". Nothing in it is ever logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    /// What it is.
    pub problem: Problem,
    /// The server's own words. `Debug` hides them.
    pub said: Option<ServerText>,
    /// The technical reason; it names no server and no person.
    pub reason: String,
}

/// Why an account cannot be added yet.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the settings do not work: {}", .incoming.as_ref().or(.outgoing.as_ref()).map_or("", |trouble| &trouble.reason))]
pub struct Failure {
    /// What is wrong with incoming mail.
    pub incoming: Option<Trouble>,
    /// What is wrong with outgoing mail. It can be known while incoming mail fails too: both are
    /// connected to before a password is sent.
    pub outgoing: Option<Trouble>,
    /// Whether the incoming server let the user in: "lets you read but not send".
    pub can_read: bool,
}

impl Failure {
    /// The problem to show first.
    #[must_use]
    pub fn first(&self) -> Option<(Side, &Trouble)> {
        let incoming = self.incoming.as_ref().map(|it| (Side::Incoming, it));
        incoming.or_else(|| self.outgoing.as_ref().map(|it| (Side::Outgoing, it)))
    }
}

/// A server's no to a sign-in.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Refusal<'a> {
    /// IMAP's code in brackets (RFC 5530).
    pub(crate) code: Option<&'a str>,
    /// Whether the server says "not now".
    pub(crate) is_temporary: bool,
    /// Its words. They choose a card, never anything else: a stranger can write them.
    pub(crate) words: &'a str,
}

/// When a server names no time.
const USUAL_WAIT: Duration = Duration::from_mins(15);

const APP_PASSWORD: &[&str] = &[
    "application-specific password",
    "application specific password",
    "app-specific password",
    "app specific password",
    "application password",
    "app password",
];
const TOO_MANY: &[&str] = &[
    "too many",
    "rate limit",
    "try again later",
    "temporarily locked",
    "temporarily blocked",
];
const PLAN: &[&str] = &[
    "your plan",
    "current plan",
    "basic plan",
    "free plan",
    "upgrade your",
    "paid plan",
];
const SWITCHED_OFF: &[&str] = &[
    "not enabled for imap",
    "imap access is disabled",
    "imap is disabled",
    "enable imap",
    "smtp access is disabled",
    "authentication is disabled",
];

impl Refusal<'_> {
    /// What the refusal means. `is_app_password` is whether the password has the form of the
    /// provider's app passwords, when that form is known.
    pub(crate) fn meaning(
        &self,
        provider: Option<Provider>,
        is_app_password: Option<bool>,
    ) -> Problem {
        let words = self.words.to_lowercase();
        let says = |phrases: &[&str]| phrases.iter().any(|phrase| words.contains(phrase));
        let has = |codes: &[&str]| self.code.is_some_and(|code| codes.contains(&code));
        if has(&["LIMIT", "INUSE"]) || (words.contains("connections") && says(TOO_MANY)) {
            return Problem::Busy;
        }
        if says(TOO_MANY) {
            let wait = wait(&words).unwrap_or(USUAL_WAIT);
            return Problem::TooManyTries { wait };
        }
        if says(APP_PASSWORD) {
            return Problem::AppPasswordNeeded;
        }
        let has_plans = provider.is_some_and(Provider::has_plans_without_mail_apps);
        // The password was right, but this door is closed to the user.
        let is_not_allowed = has(&["AUTHORIZATIONFAILED", "CONTACTADMIN", "NOPERM"]);
        if says(PLAN) || (is_not_allowed && has_plans) {
            return Problem::PlanWithoutMailApps;
        }
        if says(SWITCHED_OFF) || is_not_allowed {
            return Problem::MailAppsOff { is_certain: true };
        }
        if self.is_temporary {
            return Problem::Busy;
        }
        let Some(provider) = provider else {
            return Problem::WrongPassword;
        };
        let wants_app_password = matches!(
            provider.sign_in(),
            SignIn::AppPassword | SignIn::AppPasswordOrOwnClient | SignIn::BrowserOrAppPassword
        );
        if wants_app_password && is_app_password == Some(false) {
            Problem::AppPasswordNeeded
        } else if provider.has_a_switch() {
            Problem::MailAppsOff { is_certain: false }
        } else {
            Problem::WrongPassword
        }
    }
}

/// The time in "try again in 10 minutes", between a minute and a day.
fn wait(words: &str) -> Option<Duration> {
    let words: Vec<&str> = words
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(2).find_map(|pair| {
        let number: u64 = pair[0].parse().ok()?;
        let unit = match pair[1] {
            "second" | "seconds" | "sec" => 1,
            "minute" | "minutes" | "min" => 60,
            "hour" | "hours" => 3600,
            _ => return None,
        };
        let seconds = number.saturating_mul(unit).clamp(60, 24 * 3600);
        Some(Duration::from_secs(seconds))
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn meaning(provider: Option<Provider>, code: Option<&str>, words: &str) -> Problem {
        let refusal = Refusal {
            code,
            words,
            is_temporary: false,
        };
        refusal.meaning(provider, None)
    }

    #[test]
    fn refusals_are_told_apart() {
        let minutes = |n| Problem::TooManyTries {
            wait: Duration::from_mins(n),
        };
        let failed = Some("AUTHENTICATIONFAILED");
        let off = |is_certain| Problem::MailAppsOff { is_certain };
        for (provider, code, words, expected) in [
            (
                None,
                failed,
                "Authentication failed.",
                Problem::WrongPassword,
            ),
            (None, None, "", Problem::WrongPassword),
            (
                Some(Provider::Google),
                Some("ALERT"),
                "Application-specific password required: https://support.google.com/x (Failure)",
                Problem::AppPasswordNeeded,
            ),
            (
                None,
                None,
                "5.7.9 Please log in with an APP PASSWORD",
                Problem::AppPasswordNeeded,
            ),
            (Some(Provider::Gmx), failed, "failed", off(false)),
            (Some(Provider::WebDe), None, "no", off(false)),
            (
                Some(Provider::Zoho),
                None,
                "You are yet to enable IMAP for your account",
                off(true),
            ),
            (
                None,
                None,
                "SmtpClientAuthentication is disabled for the Tenant",
                off(true),
            ),
            (None, Some("AUTHORIZATIONFAILED"), "", off(true)),
            (
                Some(Provider::Fastmail),
                Some("CONTACTADMIN"),
                "",
                Problem::PlanWithoutMailApps,
            ),
            (
                None,
                None,
                "IMAP is not in your plan",
                Problem::PlanWithoutMailApps,
            ),
            (None, None, "Too many login attempts", minutes(15)),
            (
                None,
                failed,
                "Too many failures, try again in 10 minutes",
                minutes(10),
            ),
            (None, None, "Rate limit hit; retry in 5 seconds", minutes(1)),
            (
                None,
                None,
                "too many, wait 99999999999999999999 hours",
                minutes(15),
            ),
            (
                None,
                None,
                "too many, wait 9999999999999999999 hours",
                minutes(24 * 60),
            ),
            (None, Some("LIMIT"), "", Problem::Busy),
            (
                None,
                None,
                "Too many simultaneous connections",
                Problem::Busy,
            ),
        ] {
            assert_eq!(
                meaning(provider, code, words),
                expected,
                "{provider:?} {code:?} {words}"
            );
        }
        let not_now = Refusal {
            is_temporary: true,
            ..Refusal::default()
        };
        assert_eq!(not_now.meaning(Some(Provider::Gmx), None), Problem::Busy);
    }

    #[test]
    fn the_usual_password_is_known_by_its_form() {
        let refusal = Refusal::default();
        for provider in [Provider::Yahoo, Provider::Google, Provider::ICloud] {
            assert_eq!(
                refusal.meaning(Some(provider), Some(false)),
                Problem::AppPasswordNeeded
            );
            assert_eq!(
                refusal.meaning(Some(provider), Some(true)),
                Problem::WrongPassword
            );
        }
        assert_eq!(refusal.meaning(None, Some(false)), Problem::WrongPassword);
    }

    proptest! {
        #[test]
        fn any_words_mean_something(words in ".{0,200}", code in proptest::option::of("[A-Z]{0,20}")) {
            let refusal = Refusal { code: code.as_deref(), words: &words, is_temporary: false };
            if let Problem::TooManyTries { wait } = refusal.meaning(None, None) {
                prop_assert!(wait >= Duration::from_mins(1) && wait <= Duration::from_hours(24));
            }
        }
    }
}
