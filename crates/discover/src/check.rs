//! Whether both servers let the user in, and if not, why.
//!
//! Both are connected to and verified before the password is sent to either. A password is shown to a
//! server once; only iCloud, which knows its users by two names, is asked a second time with the other
//! one. Outgoing mail is not tried with a password that incoming mail refused: servers lock accounts.
//!
//! When a server cannot be used, the other usual ways are tried without any password, so that the card
//! can say "Port 587 does". Nothing is changed by itself: the user decides.

use std::fmt;
use std::io;
use std::time::Duration;

use futures_util::future::join_all;
use my_mail_imap::{Connection, Greeted, ImapError, Role, ServerReply};
use my_mail_net::sasl::SaslError;
use my_mail_net::{Credential, Host, NetError, Reach, ServerText, Trust};
use my_mail_smtp::{self as smtp, Broken, OpenError, SignInError};
use secrecy::{ExposeSecret, SecretString};
use tokio::time::timeout;

use crate::address::same_domain;
use crate::discoverer::{Discoverer, Network};
use crate::net::{Answer, Unreachable};
use crate::problem::{Failure, Problem, Refusal, Trouble};
use crate::provider::{Provider, SignIn};
use crate::settings::{Encryption, Origin, Ready, Server, Settings, Side, Way};

/// What signs the user in. `Debug` does not show it.
#[derive(Clone)]
pub enum Secret {
    /// A password or an app password.
    Password(SecretString),
    /// An OAuth access token (Fastmail).
    Token(SecretString),
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Password(_) => "Password([hidden])",
            Self::Token(_) => "Token([hidden])",
        })
    }
}

/// What has been reached, for the card that counts the steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Progress {
    /// The connection is encrypted and the server is the right one.
    Encrypted(Side),
    /// The server let the user in.
    SignedIn(Side),
}

/// Both servers let the user in: the account may be kept.
#[derive(Debug)]
pub struct SignedIn {
    /// The connection to the incoming server, signed in: the folders and their roles come next.
    pub connection: Connection,
    /// The user name it took.
    pub incoming_user: String,
    /// The user name the outgoing server took.
    pub outgoing_user: String,
    /// The largest message the outgoing server takes, when it says so.
    pub max_message_len: Option<u64>,
}

/// Why there is no greeted server.
pub(crate) enum Stop {
    Net(NetError),
    /// A stranger named it, and it is on the user's own network.
    Private,
    /// No answer in the time a person waits.
    Late,
    /// The connection was made and broke.
    Lost(String),
    /// Something else than a mail server.
    NotMail(String),
    /// The server does not want to talk.
    Refused {
        is_temporary: bool,
        said: Option<ServerText>,
        reason: String,
    },
}

impl From<ImapError> for Stop {
    fn from(error: ImapError) -> Self {
        let reason = error.to_string();
        match error {
            ImapError::Net(error) => Self::Net(error),
            ImapError::Timeout => Self::Late,
            ImapError::NotImap | ImapError::Protocol(_) => Self::NotMail(reason),
            ImapError::TooManyConnections(reply) | ImapError::Unavailable(reply) => Self::Refused {
                is_temporary: true,
                said: Some(reply.text().clone()),
                reason,
            },
            ImapError::Closed(Some(reply)) | ImapError::Refused(reply) => Self::Refused {
                is_temporary: false,
                said: Some(reply.text().clone()),
                reason,
            },
            _ => Self::Lost(reason),
        }
    }
}

impl From<OpenError> for Stop {
    fn from(error: OpenError) -> Self {
        let reason = error.to_string();
        match error {
            OpenError::Net(error) => Self::Net(error),
            OpenError::Refused { reply, .. } | OpenError::Broken(Broken::Goodbye(reply)) => {
                Self::Refused {
                    is_temporary: reply.is_temporary(),
                    said: Some(reply.text().clone()),
                    reason,
                }
            }
            OpenError::Broken(Broken::Timeout) => Self::Late,
            OpenError::Broken(Broken::BadAnswer(_)) => Self::NotMail(reason),
            _ => Self::Lost(reason),
        }
    }
}

/// Whether this says that a server is there, with a certificate that has to be talked about.
fn is_about_the_certificate(error: &NetError) -> bool {
    matches!(
        error,
        NetError::WrongName { .. }
            | NetError::CertificateDate
            | NetError::Untrusted(_)
            | NetError::PinChanged { .. }
    )
}

impl Discoverer {
    /// Connects to both servers and signs in to both. Nothing is saved here, and nothing is tried again.
    ///
    /// `outgoing` is the second secret when the user typed one. `progress` is told of every step
    /// that was reached. Settings that come from outside become [`Ready`] by the user's word alone
    /// ([`Settings::ready`]).
    ///
    /// # Errors
    ///
    /// [`Failure`], with a [`Problem`] for each server that has one.
    pub async fn sign_in(
        &self,
        settings: &Ready,
        incoming: &Secret,
        outgoing: Option<&Secret>,
        network: Network,
        mut progress: impl FnMut(Progress) + Send,
    ) -> Result<SignedIn, Box<Failure>> {
        let provider = settings.provider;
        let read = Self::credential(&settings.incoming, incoming, provider);
        let send = Self::credential(&settings.outgoing, outgoing.unwrap_or(incoming), provider);
        let (read, send) = match (read, send) {
            (Some(read), Some(send)) => (read, send),
            (read, send) => {
                return Err(Box::new(Failure {
                    incoming: read.is_none().then(unusable),
                    outgoing: send.is_none().then(unusable),
                    can_read: false,
                }));
            }
        };

        let (receiver, sender) = tokio::join!(
            self.open_incoming(settings, &settings.incoming, self.limits.open),
            self.open_outgoing(settings, &settings.outgoing, self.limits.open)
        );
        let (receiver, sender) = match (receiver, sender) {
            (Ok(receiver), Ok(sender)) => {
                progress(Progress::Encrypted(Side::Incoming));
                progress(Progress::Encrypted(Side::Outgoing));
                (receiver, sender)
            }
            (receiver, sender) => {
                if receiver.is_ok() {
                    progress(Progress::Encrypted(Side::Incoming));
                }
                let (incoming, outgoing) = tokio::join!(
                    self.explain(settings, Side::Incoming, network, receiver.err()),
                    self.explain(settings, Side::Outgoing, network, sender.err())
                );
                return Err(Box::new(Failure {
                    incoming,
                    outgoing,
                    can_read: false,
                }));
            }
        };

        let (connection, incoming_user) = match self.read_with(settings, receiver, read).await {
            Ok(signed_in) => signed_in,
            Err(trouble) => {
                sender.quit().await;
                return Err(Box::new(Failure {
                    incoming: Some(trouble),
                    outgoing: None,
                    can_read: false,
                }));
            }
        };
        progress(Progress::SignedIn(Side::Incoming));

        let max_message_len = sender.capabilities().max_message_len();
        let outgoing_user = send.user().to_owned();
        let form = form(provider, &send);
        let result = match timeout(self.limits.sign_in, sender.sign_in(send)).await {
            Ok(Ok(sender)) => {
                sender.quit().await;
                Ok(())
            }
            Ok(Err(error)) => Err(refused_outgoing(&error, provider, form)),
            Err(_) => Err(silent()),
        };
        if let Err(trouble) = result {
            return Err(Box::new(Failure {
                incoming: None,
                outgoing: Some(trouble),
                can_read: true,
            }));
        }
        progress(Progress::SignedIn(Side::Outgoing));
        tracing::debug!("both servers let the user in");
        Ok(SignedIn {
            connection,
            incoming_user,
            outgoing_user,
            max_message_len,
        })
    }

    /// Reads the folders over the connection that let the user in, and closes it: the account works only when they can be read.
    /// The answer is whether the server says which are for sent mail, drafts, deleted mail and junk; if not, the user is
    /// asked. An archive alone is no reason to ask: few servers name one.
    ///
    /// # Errors
    ///
    /// [`Failure`] of the incoming server.
    pub async fn folders(&self, signed_in: SignedIn) -> Result<bool, Box<Failure>> {
        let mut connection = signed_in.connection;
        let failed = |trouble| {
            Box::new(Failure {
                incoming: Some(trouble),
                outgoing: None,
                can_read: false,
            })
        };
        let folders = match timeout(self.limits.sign_in, connection.folders()).await {
            Ok(Ok(folders)) => folders,
            Ok(Err(error)) => return Err(failed(refused_incoming(&error, None, None))),
            Err(_) => return Err(failed(silent())),
        };
        connection.close().await;
        if !folders.iter().any(|folder| folder.name.is_inbox()) {
            return Err(failed(Trouble {
                problem: Problem::Refused,
                said: None,
                reason: "the server lists no inbox".to_owned(),
            }));
        }
        let wanted = [Role::Sent, Role::Drafts, Role::Trash, Role::Junk];
        Ok(wanted
            .iter()
            .all(|role| folders.iter().any(|folder| folder.role == Some(*role))))
    }

    /// Whether one of the servers can be used, up to its encrypted greeting. No password is needed and
    /// nothing about the user is said.
    ///
    /// # Errors
    ///
    /// The [`Trouble`] with it.
    pub async fn reach(
        &self,
        settings: &Settings,
        side: Side,
        network: Network,
    ) -> Result<(), Trouble> {
        let server = settings.server(side);
        let stop = self
            .open(settings, side, server, self.limits.open)
            .await
            .err();
        match self.explain(settings, side, network, stop).await {
            Some(trouble) => Err(trouble),
            None => Ok(()),
        }
    }

    fn credential(
        server: &Server,
        secret: &Secret,
        provider: Option<Provider>,
    ) -> Option<Credential> {
        let user = server.user.as_deref()?;
        match secret {
            Secret::Password(password) => {
                let password = match provider {
                    Some(provider) => provider.tidy_password(password.clone()),
                    None => password.clone(),
                };
                Credential::password(user, password).ok()
            }
            // Only a provider that gave one takes it; anybody else would only learn it.
            Secret::Token(token) => (provider?.sign_in() == SignIn::BrowserOrAppPassword)
                .then(|| Credential::bearer(user, token.clone()).ok())
                .flatten(),
        }
    }

    /// Signs in to the incoming server, with the second user name if there is one and the first was
    /// refused.
    async fn read_with(
        &self,
        settings: &Settings,
        greeted: Greeted,
        credential: Credential,
    ) -> Result<(Connection, String), Trouble> {
        let provider = settings.provider;
        let form = form(provider, &credential);
        let first = self.enter(greeted, &credential, provider, form).await;
        let other_user = settings.incoming.other_user.as_deref();
        match (first, other_user) {
            (Ok(connection), _) => Ok((connection, credential.user().to_owned())),
            // Only when the name may be what is wrong: a password of another form is wrong for both.
            (Err(trouble), Some(user)) if trouble.problem == Problem::WrongPassword => {
                let other = match &credential {
                    Credential::Password { password, .. } => {
                        Credential::password(user, password.clone())
                    }
                    Credential::Bearer { token, .. } => Credential::bearer(user, token.clone()),
                };
                let again = self
                    .open_incoming(settings, &settings.incoming, self.limits.open)
                    .await;
                let (Ok(other), Ok(greeted)) = (other, again) else {
                    return Err(trouble);
                };
                let connection = self.enter(greeted, &other, provider, form).await?;
                Ok((connection, user.to_owned()))
            }
            (Err(trouble), _) => Err(trouble),
        }
    }

    async fn enter(
        &self,
        greeted: Greeted,
        credential: &Credential,
        provider: Option<Provider>,
        form: Option<bool>,
    ) -> Result<Connection, Trouble> {
        match timeout(self.limits.sign_in, greeted.sign_in(credential)).await {
            Ok(Ok(connection)) => Ok(connection),
            Ok(Err(error)) => Err(refused_incoming(&error, provider, form)),
            Err(_) => Err(silent()),
        }
    }

    async fn open(
        &self,
        settings: &Settings,
        side: Side,
        server: &Server,
        limit: Duration,
    ) -> Result<(), Stop> {
        match side {
            Side::Incoming => self.open_incoming(settings, server, limit).await.map(drop),
            Side::Outgoing => {
                let connection = self.open_outgoing(settings, server, limit).await?;
                connection.quit().await;
                Ok(())
            }
        }
    }

    async fn open_incoming(
        &self,
        settings: &Settings,
        server: &Server,
        limit: Duration,
    ) -> Result<Greeted, Stop> {
        let mut target = settings.as_imap(server);
        target.reach = self.way_to(server, target.reach).await?;
        target.port = self.net.port(target.port);
        match timeout(limit, Greeted::connect(&target, &self.tls)).await {
            Ok(result) => Ok(result?),
            Err(_) => Err(Stop::Late),
        }
    }

    async fn open_outgoing(
        &self,
        settings: &Settings,
        server: &Server,
        limit: Duration,
    ) -> Result<smtp::Connection, Stop> {
        let mut target = settings.as_smtp(server);
        target.reach = self.way_to(server, target.reach).await?;
        target.port = self.net.port(target.port);
        match timeout(limit, smtp::Connection::open(&self.tls, &target)).await {
            Ok(result) => Ok(result?),
            Err(_) => Err(Stop::Late),
        }
    }

    /// [`allow`](Self::allow), and in a test nowhere but to what the test's own name server says, also for names my-mail knows
    /// and those that are typed: no test ever reaches a real server.
    async fn way_to(&self, server: &Server, reach: Reach) -> Result<Reach, Stop> {
        let allowed = self.allow(server, reach).await?;
        #[cfg(feature = "test-endpoints")]
        if let Some(addresses) = self.net.test_addresses(&server.host).await {
            if addresses.is_empty() {
                return Err(Stop::Net(NetError::Lookup(io::ErrorKind::NotFound.into())));
            }
            return Ok(Reach::Checked(addresses));
        }
        Ok(allowed)
    }

    /// The addresses this one connection may go to. A stranger's settings lead to the public internet
    /// only, looked at once more right before, because the name can lead elsewhere by now; the
    /// connection then goes to the addresses that were looked at and does not ask for the name
    /// again. What the user types may well be in their own network.
    pub(crate) async fn allow(&self, server: &Server, reach: Reach) -> Result<Reach, Stop> {
        if reach != Reach::Internet {
            return Ok(reach);
        }
        match self.net.public_addresses(&server.host).await {
            Ok(addresses) => Ok(Reach::Checked(addresses)),
            Err(Unreachable::Private) => Err(Stop::Private),
            Err(Unreachable::NoAddress) => {
                Err(Stop::Net(NetError::Lookup(io::ErrorKind::NotFound.into())))
            }
        }
    }

    /// Finds out what a failure to connect means.
    pub(crate) async fn explain(
        &self,
        settings: &Settings,
        side: Side,
        network: Network,
        stop: Option<Stop>,
    ) -> Option<Trouble> {
        let stop = stop?;
        let server = settings.server(side);
        let (problem, said, reason) = match stop {
            Stop::Net(error) => {
                let reason = error.to_string();
                (
                    self.of_net(settings, side, network, error).await,
                    None,
                    reason,
                )
            }
            Stop::Private => (
                Problem::PrivateServer,
                None,
                "the server is not on the public internet".to_owned(),
            ),
            Stop::Late => (
                Problem::NoAnswer {
                    other: self.other_way(settings, side).await,
                },
                None,
                NetError::Timeout.to_string(),
            ),
            Stop::Lost(reason) => {
                let problem = match self.other_way(settings, side).await {
                    None => Problem::ConnectionLost,
                    other => Problem::NotAMailServer { other },
                };
                (problem, None, reason)
            }
            Stop::NotMail(reason) => (
                Problem::NotAMailServer {
                    other: self.other_way(settings, side).await,
                },
                None,
                reason,
            ),
            Stop::Refused {
                is_temporary,
                said,
                reason,
            } => {
                let words = said.as_ref().map_or("", ServerText::for_user);
                let refusal = Refusal {
                    code: None,
                    is_temporary,
                    words,
                };
                // Only what a server says before any sign-in can mean; there is no password yet.
                let problem = match refusal.meaning(None, None) {
                    Problem::WrongPassword => Problem::Refused,
                    other => other,
                };
                (problem, said, reason)
            }
        };
        let problem = if self.is_a_portal(settings, server, network, &problem).await {
            Problem::NetworkSignIn
        } else {
            problem
        };
        tracing::debug!(?side, "a server cannot be used");
        Some(Trouble {
            problem,
            said,
            reason,
        })
    }

    async fn of_net(
        &self,
        settings: &Settings,
        side: Side,
        network: Network,
        error: NetError,
    ) -> Problem {
        let server = settings.server(side);
        match error {
            _ if network == Network::Offline && error.is_offline() => Problem::Offline,
            NetError::Unreachable(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NetworkUnreachable | io::ErrorKind::NetworkDown
                ) =>
            {
                Problem::Offline
            }
            NetError::Lookup(_) => match self.net.dns().await.exists(&server.host).await {
                Answer::None => Problem::NoSuchServer,
                Answer::Silent => Problem::Offline,
                // The name is there, and leads nowhere from here.
                Answer::Found(()) => Problem::NoAnswer { other: None },
            },
            NetError::Unreachable(_) | NetError::Timeout => Problem::NoAnswer {
                other: self.other_way(settings, side).await,
            },
            NetError::Broken(_) => match self.other_way(settings, side).await {
                None => Problem::ConnectionLost,
                other => Problem::NotAMailServer { other },
            },
            NetError::Handshake(_) => Problem::NotAMailServer {
                other: self.other_way(settings, side).await,
            },
            NetError::NoStartTls => Problem::NoEncryption {
                other: self.other_way(settings, side).await,
            },
            NetError::WrongName { names } => Problem::OtherName {
                offer: self.offer(&server.host, &names).await,
                names,
            },
            NetError::CertificateDate => Problem::CertificateDate,
            NetError::Untrusted(untrusted)
                if untrusted.can_pin && settings.is_on_this_computer(server) =>
            {
                Problem::LocalProgram {
                    fingerprint: untrusted.fingerprint,
                }
            }
            NetError::Untrusted(untrusted) => {
                let addresses = if settings.origin.is_outside() {
                    let addresses = self.net.public_addresses(&server.host).await;
                    addresses.unwrap_or_default()
                } else {
                    let addresses = self.net.addresses_of(&server.host).await;
                    self.net.may_connect(addresses)
                };
                let port = self.net.port(server.way.port);
                let signer = self
                    .looker
                    .signer(
                        &server.host,
                        &addresses,
                        port,
                        (side, server.way),
                        self.limits.look,
                    )
                    .await;
                Problem::UnknownAuthority {
                    signer,
                    fingerprint: untrusted.fingerprint,
                }
            }
            NetError::PinChanged { fingerprint } => Problem::CertificateChanged { fingerprint },
            NetError::Injected => Problem::Tampered,
            NetError::NotPublic => Problem::PrivateServer,
            // A pin for a server elsewhere, no trusted certificates, or a kind this crate does not know.
            _ => Problem::Refused,
        }
    }

    /// The first usual way of this server that works, other than the one that was tried. No password is
    /// sent.
    async fn other_way(&self, settings: &Settings, side: Side) -> Option<Way> {
        let server = settings.server(side);
        let used = server.way;
        let is_here = settings.is_on_this_computer(server);
        let turned = Way {
            port: used.port,
            encryption: match used.encryption {
                Encryption::Tls => Encryption::StartTls,
                Encryption::StartTls => Encryption::Tls,
            },
        };
        let (usual, local) = match side {
            Side::Incoming => ([Way::tls(993), Way::start_tls(143)], Way::start_tls(1143)),
            Side::Outgoing => ([Way::tls(465), Way::start_tls(587)], Way::start_tls(1025)),
        };
        let mut ways = usual.to_vec();
        if is_here {
            ways.push(local);
        }
        if !ways.contains(&turned) {
            ways.push(turned);
        }
        ways.retain(|way| *way != used);
        let tries = ways.into_iter().map(|way| async move {
            let server = Server {
                way,
                // The certificate may be another; who it belongs to is asked when the way is used.
                trust: Trust::System,
                ..server.clone()
            };
            let result = self.open(settings, side, &server, self.limits.look).await;
            match result {
                Ok(()) => Some(way),
                Err(Stop::Net(error)) if is_about_the_certificate(&error) => Some(way),
                Err(_) => None,
            }
        });
        // All at once; the best of those that answer counts, not the fastest.
        join_all(tries).await.into_iter().flatten().next()
    }

    /// The name in a certificate that may be offered: a whole name in the domain the user typed, that
    /// leads to the very server that showed it.
    async fn offer(&self, entered: &Host, names: &[String]) -> Option<Host> {
        const MOST: usize = 5;
        let addresses = self.net.addresses_of(entered).await;
        let candidates = names
            .iter()
            .filter_map(|name| Host::new(name).ok())
            .filter(|name| name != entered && same_domain(name, entered))
            .take(MOST);
        for candidate in candidates {
            let theirs = self.net.addresses_of(&candidate).await;
            if theirs.iter().any(|address| addresses.contains(address)) {
                return Some(candidate);
            }
        }
        None
    }

    /// Whether a network that wants a sign-in of its own is the likely reason: the desktop says so,
    /// or a server my-mail knows well has another's certificate or an address in this very network.
    async fn is_a_portal(
        &self,
        settings: &Settings,
        server: &Server,
        network: Network,
        problem: &Problem,
    ) -> bool {
        let is_about_the_network = match problem {
            Problem::Offline
            | Problem::NoSuchServer
            | Problem::NoAnswer { other: None }
            | Problem::NoEncryption { other: None }
            | Problem::NotAMailServer { other: None }
            | Problem::OtherName { .. }
            | Problem::CertificateDate
            | Problem::UnknownAuthority { .. }
            | Problem::ConnectionLost => true,
            // What the user or a stranger named can well be here.
            Problem::PrivateServer => settings.origin == Origin::MailServer,
            _ => false,
        };
        if !is_about_the_network {
            return false;
        }
        if network == Network::AsksForSignIn {
            return true;
        }
        let is_well_known = matches!(settings.origin, Origin::Table | Origin::MailServer)
            || Provider::of_pair(
                settings.incoming.host.as_str(),
                settings.outgoing.host.as_str(),
            )
            .is_some();
        is_well_known
            && server.host.address().is_none()
            && (matches!(problem, Problem::OtherName { .. })
                || self.net.public_addresses(&server.host).await == Err(Unreachable::Private))
    }
}

fn unusable() -> Trouble {
    Trouble {
        problem: Problem::UnusableSignIn,
        said: None,
        reason: "the user name or the password cannot be used".to_owned(),
    }
}

/// The server took the password and said nothing more.
fn silent() -> Trouble {
    Trouble {
        problem: Problem::ConnectionLost,
        said: None,
        reason: NetError::Timeout.to_string(),
    }
}

/// Whether the password has the form of the provider's app passwords.
fn form(provider: Option<Provider>, credential: &Credential) -> Option<bool> {
    match credential {
        Credential::Password { password, .. } => {
            provider?.is_app_password(password.expose_secret())
        }
        Credential::Bearer { .. } => None,
    }
}

fn refused_incoming(error: &ImapError, provider: Option<Provider>, form: Option<bool>) -> Trouble {
    let refusal = |reply: &ServerReply, is_temporary| {
        let refusal = Refusal {
            code: reply.code(),
            is_temporary,
            words: reply.text().for_user(),
        };
        (refusal.meaning(provider, form), Some(reply.text().clone()))
    };
    let (problem, said) = match error {
        ImapError::SignInRefused(reply) => refusal(reply, false),
        ImapError::TooManyConnections(reply)
        | ImapError::Unavailable(reply)
        | ImapError::Closed(Some(reply)) => refusal(reply, true),
        ImapError::Refused(reply) => match refusal(reply, false) {
            // `BAD` is about the command, not about the password.
            (Problem::WrongPassword, said) => (Problem::Refused, said),
            other => other,
        },
        ImapError::NoMechanism => (Problem::NoSignInMethod, None),
        ImapError::UnusableCredential(_) | ImapError::InvalidInput(_) => {
            (Problem::UnusableSignIn, None)
        }
        ImapError::Sasl(error) => (of_sasl(error), None),
        ImapError::Closed(None) | ImapError::Broken(_) | ImapError::Timeout => {
            (Problem::ConnectionLost, None)
        }
        _ => (Problem::Refused, None),
    };
    Trouble {
        problem,
        said,
        reason: error.to_string(),
    }
}

fn refused_outgoing(
    error: &SignInError,
    provider: Option<Provider>,
    form: Option<bool>,
) -> Trouble {
    let refusal = |reply: &smtp::Reply| {
        let refusal = Refusal {
            code: None,
            is_temporary: reply.is_temporary(),
            words: reply.text().for_user(),
        };
        (refusal.meaning(provider, form), Some(reply.text().clone()))
    };
    let (problem, said) = match error {
        SignInError::Refused(reply) => match refusal(reply) {
            // 535 is about the name and the password, 534 about the kind of password; the other
            // permanent codes are not.
            (Problem::WrongPassword, said) if !matches!(reply.code(), 530 | 534 | 535) => {
                (Problem::Refused, said)
            }
            other => other,
        },
        SignInError::Broken(Broken::Goodbye(reply)) => match refusal(reply) {
            (Problem::WrongPassword, said) => (Problem::Refused, said),
            other => other,
        },
        SignInError::NoMechanism => (Problem::NoSignInMethod, None),
        SignInError::Sasl(error) => (of_sasl(error), None),
        SignInError::Broken(Broken::BadAnswer(_)) => (Problem::Refused, None),
        SignInError::Broken(_) => (Problem::ConnectionLost, None),
        _ => (Problem::Refused, None),
    };
    Trouble {
        problem,
        said,
        reason: error.to_string(),
    }
}

fn of_sasl(error: &SaslError) -> Problem {
    match error {
        // It could not show that it knows the password: perhaps not the user's server at all.
        SaslError::ServerNotProven => Problem::Tampered,
        SaslError::WrongCredential => Problem::UnusableSignIn,
        _ => Problem::Refused,
    }
}
