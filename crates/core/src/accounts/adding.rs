//! What the interface says and is told while an account is added by its address (`docs/DESIGN.md` §3.32 to 3.34). Every card
//! of the drawings is one [`AddingState`]; the words on it are the interface's own, but for a provider's steps
//! ([`Help`]), which belong to what is known about the provider.
//!
//! Everything here carries addresses, names of servers or passwords, so `Debug` leaves them out.

use std::fmt;
use std::path::PathBuf;

use my_mail_discover::{Address, AddressProblem, Help, Problem, Server, Side, Trouble, split_host};
use my_mail_model::{AccountId, DavServer, DavServers, Encryption};
use my_mail_net::{Fingerprint, Host};
use my_mail_store::Losses;
use secrecy::zeroize::Zeroize as _;
use secrecy::{ExposeSecret as _, SecretString};

use super::view::{AccountSummary, LocalProblem, ParentWindow, SignInAttempt};

/// A password on its way from its field to the core. It is wiped from memory when it is dropped.
#[derive(Clone)]
pub struct TypedPassword(SecretString);

impl TypedPassword {
    /// What stands in the field.
    #[must_use]
    pub fn new(mut text: String) -> Self {
        // Copied into memory of just its size: making `text` itself smaller could leave a copy behind that nobody wipes.
        let password = Self(SecretString::from(text.as_str()));
        text.zeroize();
        password
    }

    pub(crate) fn into_secret(self) -> SecretString {
        self.0
    }

    pub(crate) fn expose(&self) -> &str {
        self.0.expose_secret()
    }

    /// Whether nothing was typed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.expose_secret().is_empty()
    }
}

impl From<SecretString> for TypedPassword {
    fn from(password: SecretString) -> Self {
        Self(password)
    }
}

impl PartialEq for TypedPassword {
    fn eq(&self, other: &Self) -> bool {
        self.0.expose_secret() == other.0.expose_secret()
    }
}

impl Eq for TypedPassword {}

impl fmt::Debug for TypedPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("TypedPassword([hidden])")
    }
}

/// What the user does on the cards. One that does not belong to the card that is shown is ignored: it was pressed just
/// before the card changed.
#[derive(Clone, PartialEq, Eq)]
pub enum AddingCommand {
    /// "Continue" under the address. Replaces whatever sign-in is in progress.
    Start {
        /// The number of the sign-in it becomes when the address is one of Microsoft's: a new one.
        attempt: SignInAttempt,
        /// What was typed.
        address: String,
        /// The window the browser is opened for, if it comes to that.
        window: ParentWindow,
    },
    /// "Enter password" on an account whose password stopped working, or "Sign in again". [`Command::SignInAgain`](crate::Command::SignInAgain)
    /// comes to the same for such an account.
    NewPassword {
        /// The account.
        account: AccountId,
    },
    /// "Servers and password", "Change…", and "Server settings" over the list.
    ChangeServers {
        /// The account.
        account: AccountId,
    },
    /// "Set it up…" on an account at Gmail that has an app password: its mail stays, and it gets the user's own Google client.
    SetUpOwnClient {
        /// The account.
        account: AccountId,
        /// What the user has said yes to losing sight of. Where the account has other servers than these, nothing begins:
        /// [`AddingState::OthersLeave`].
        agreed: Leaving,
    },
    /// "Set it up anyway…", after [`AddingState::OthersLeave`].
    SetUpAnyway,
    /// "Change anyway", after [`AddingState::WouldLose`].
    ChangeAnyway,
    /// "With an app password", then "Continue".
    UseAppPassword,
    /// "With your own Google client", then "Continue"; "use your own Google client" under the app password; "Make a client";
    /// "Change".
    UseOwnClient,
    /// The file Google gives for the client, dropped or chosen.
    ReadClientFile(PathBuf),
    /// "Paste the id and the secret instead", then "Continue".
    PasteClient {
        /// The client's id.
        id: String,
        /// The client's secret.
        secret: TypedPassword,
    },
    /// "Sign in with Google", and "Sign in again" or "Ask Google again" where it failed.
    SignInWithGoogle {
        /// The window the browser is opened for.
        window: ParentWindow,
    },
    /// "Open the page again", while the browser is waited for.
    OpenGooglePage {
        /// The window the browser is opened for.
        window: ParentWindow,
    },
    /// "Ask Google again" for an account that is here and was not allowed everything: the browser opens at once.
    AskGoogleAgain {
        /// The account.
        account: AccountId,
        /// The window the browser is opened for.
        window: ParentWindow,
    },
    /// "Ask": the domain's name goes to Thunderbird's public list.
    AskThunderbird,
    /// "Enter the servers", "Change the servers".
    EnterServers,
    /// The servers as they were typed, with the passwords; "Add account".
    UseServers(Box<TypedServers>),
    /// "Add account" under a password. Where the card asks whether these are the user's servers, this is the yes.
    SignIn {
        /// The servers of the card it was typed on ([`PasswordCard::servers`], [`CheckFailure::servers`]). It goes to no others:
        /// where they changed meanwhile, the card comes again.
        servers: MailServerNames,
        /// What was typed.
        password: TypedPassword,
    },
    /// "Use host7.example.org": the name on the card. One that was not shown is not used.
    UseOfferedName(Host),
    /// "Trust it": the certificate of a program on this computer, by the fingerprint that was shown.
    TrustProgram(Fingerprint),
    /// "Try again": with what was typed, or back at the field where the password was wrong.
    TryAgain,
    /// "Continue" once the keyring is open.
    Continue,
    /// "Cancel", and closing the card.
    Cancel,
}

impl fmt::Debug for AddingCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Start { .. } => "Start",
            Self::NewPassword { .. } => "NewPassword",
            Self::ChangeServers { .. } => "ChangeServers",
            Self::SetUpOwnClient { .. } => "SetUpOwnClient",
            Self::SetUpAnyway => "SetUpAnyway",
            Self::ChangeAnyway => "ChangeAnyway",
            Self::UseAppPassword => "UseAppPassword",
            Self::UseOwnClient => "UseOwnClient",
            Self::ReadClientFile(_) => "ReadClientFile",
            Self::PasteClient { .. } => "PasteClient",
            Self::SignInWithGoogle { .. } => "SignInWithGoogle",
            Self::OpenGooglePage { .. } => "OpenGooglePage",
            Self::AskGoogleAgain { .. } => "AskGoogleAgain",
            Self::AskThunderbird => "AskThunderbird",
            Self::EnterServers => "EnterServers",
            Self::UseServers(_) => "UseServers",
            Self::SignIn { .. } => "SignIn",
            Self::UseOfferedName(_) => "UseOfferedName",
            Self::TrustProgram(_) => "TrustProgram",
            Self::TryAgain => "TryAgain",
            Self::Continue => "Continue",
            Self::Cancel => "Cancel",
        })
    }
}

/// One server as it stands in the fields.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerFields {
    /// Its name.
    pub host: String,
    /// Its port, as typed.
    pub port: String,
    /// How it is encrypted. There is no choice without.
    pub encryption: Encryption,
    /// The user name.
    pub user: String,
}

impl ServerFields {
    /// What is filled in for a server that was found, or the usual ports for one that wasn't.
    pub(crate) fn of(server: Option<&Server>, side: Side, address: &Address) -> Self {
        let usual = match side {
            Side::Incoming => 993,
            Side::Outgoing => 465,
        };
        Self {
            host: server.map_or_else(String::new, |server| server.host.as_str().to_owned()),
            port: server.map_or(usual, |server| server.way.port).to_string(),
            encryption: server.map_or(Encryption::Tls, |server| server.way.encryption),
            user: server
                .and_then(|server| server.user.clone())
                .unwrap_or_else(|| address.for_sign_in()),
        }
    }
}

impl fmt::Debug for ServerFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServerFields")
            .field("port", &self.port)
            .field("encryption", &self.encryption)
            .finish_non_exhaustive()
    }
}

/// "Your mail servers", filled in by the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedServers {
    /// Incoming mail.
    pub incoming: ServerFields,
    /// The password there.
    pub password: TypedPassword,
    /// Outgoing mail. With "Same user name and password" the user name is not looked at.
    pub outgoing: ServerFields,
    /// The password there; `None` with "Same user name and password".
    pub outgoing_password: Option<TypedPassword>,
}

/// Which of the fields of one server can't be right.
#[expect(
    clippy::struct_excessive_bools,
    reason = "one mark for each field, in any mixture"
)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FieldProblems {
    /// The name is none.
    pub host: bool,
    /// The port is none.
    pub port: bool,
    /// The user name is missing.
    pub user: bool,
    /// The password is missing.
    pub password: bool,
}

impl FieldProblems {
    /// Whether all are fine.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        !(self.host || self.port || self.user || self.password)
    }
}

/// A server's name on a card, its registrable domain apart so that it can stand out.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerName {
    /// `imap.` of `imap.example.net`.
    pub before: String,
    /// `example.net`; the whole of an address.
    pub domain: String,
}

impl ServerName {
    pub(crate) fn of(server: &Server) -> Self {
        Self::of_host(&server.host)
    }

    pub(crate) fn of_host(host: &Host) -> Self {
        let (before, domain) = split_host(host);
        Self {
            before: before.to_owned(),
            domain: domain.to_owned(),
        }
    }
}

impl fmt::Debug for ServerName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ServerName([hidden])")
    }
}

/// The servers of the user's own that an account's calendars and contacts come from. They leave the account when it gets the user's own Google
/// client, as Google has its own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Leaving {
    /// Where the calendars are, if they are at one.
    pub calendars: Option<ServerName>,
    /// Where the contacts are.
    pub contacts: Option<ServerName>,
    /// How many stars of these contacts are only on this computer: they go with them.
    pub stars: u32,
}

impl Leaving {
    /// With so many `stars` that are only on this computer.
    pub(crate) fn of(servers: &DavServers, stars: u32) -> Self {
        let name = |server: &DavServer| {
            let url = url::Url::parse(server.address()).ok();
            let host = url.and_then(|url| Host::new(url.host_str()?).ok());
            host.map_or_else(
                // Something is there all the same.
                || ServerName {
                    before: String::new(),
                    domain: server.address().to_owned(),
                },
                |host| ServerName::of_host(&host),
            )
        };
        Self {
            calendars: servers.calendars.as_ref().map(name),
            contacts: servers.contacts.as_ref().map(name),
            stars: if servers.contacts.is_some() { stars } else { 0 },
        }
    }

    /// Whether nothing leaves.
    #[must_use]
    pub const fn is_nothing(&self) -> bool {
        self.calendars.is_none() && self.contacts.is_none()
    }

    /// Whether who agreed to this has agreed to `other` too.
    pub(crate) fn covers(&self, other: &Self) -> bool {
        let covers = |agreed: &Option<ServerName>, there: &Option<ServerName>| {
            there.is_none() || agreed == there
        };
        covers(&self.calendars, &other.calendars)
            && covers(&self.contacts, &other.contacts)
            && self.stars >= other.stars
    }
}

/// The two servers a password is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailServerNames {
    /// Incoming mail.
    pub incoming: ServerName,
    /// Outgoing mail.
    pub outgoing: ServerName,
}

/// The card with a password field.
#[derive(Clone, PartialEq, Eq)]
pub struct PasswordCard {
    /// The address that is added.
    pub address: String,
    /// The account that needs a new password; `None` while one is added.
    pub renews: Option<AccountSummary>,
    /// Where the password goes: the provider's name, or the domain that is said to have the mail.
    pub place: String,
    /// The same by the names of the servers.
    pub servers: MailServerNames,
    /// A provider's own card: its title, its steps, its field.
    pub help: Option<&'static Help>,
    /// The provider's page about turning on access for mail apps, when it has to be turned on first.
    pub turn_on: Option<&'static str>,
    /// "Is this your mail server?": the domain itself says so, which could be forged. `None` when there is nothing to
    /// confirm.
    pub confirm: Option<ConfirmServers>,
}

impl fmt::Debug for PasswordCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PasswordCard")
            .field("has_help", &self.help.is_some())
            .field("asks", &self.confirm.is_some())
            .finish_non_exhaustive()
    }
}

/// What the user confirms by typing the password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmServers {
    /// Incoming mail.
    pub incoming: ServerName,
    /// Outgoing mail.
    pub outgoing: ServerName,
    /// Whether one of them is outside the address's own domain.
    pub is_elsewhere: bool,
}

/// One line of "Checking…".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CheckStep {
    /// Not begun: a dot.
    #[default]
    Waiting,
    /// The spinner.
    Running,
    /// A check.
    Done,
}

/// The four lines of "Checking…".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CheckSteps {
    /// "Encrypted connection": with both servers.
    pub encrypted: CheckStep,
    /// "Incoming mail".
    pub incoming: CheckStep,
    /// "Outgoing mail".
    pub outgoing: CheckStep,
    /// "Your folders".
    pub folders: CheckStep,
}

/// What is wrong with one server.
#[derive(Clone, PartialEq, Eq)]
pub struct ServerTrouble {
    /// The server.
    pub server: ServerName,
    /// The port it was tried at.
    pub port: u16,
    /// Which card or line says it.
    pub problem: Problem,
    /// For "Details" and "Copy details": the server's words, the reason and the time in UTC; never a password.
    pub details: String,
}

impl ServerTrouble {
    pub(crate) fn of(server: &Server, trouble: Trouble) -> Self {
        let mut text = trouble.reason;
        if let Some(said) = &trouble.said {
            text.push_str("\nThe server said: ");
            text.push_str(said.for_user());
        }
        Self {
            server: ServerName::of(server),
            port: server.way.port,
            problem: trouble.problem,
            details: super::failure::with_time(text),
        }
    }
}

impl fmt::Debug for ServerTrouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Of the problem only its kind: it can hold the names in a certificate.
        let problem = format!("{:?}", self.problem);
        let kind = problem.split([' ', '{', '(']).next().unwrap_or_default();
        f.debug_struct("ServerTrouble")
            .field("problem", &kind)
            .finish_non_exhaustive()
    }
}

/// Why the servers did not let the user in. Nothing was kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckFailure {
    /// Which servers were asked.
    pub servers: MailServerNames,
    /// What is wrong with incoming mail.
    pub incoming: Option<ServerTrouble>,
    /// What is wrong with outgoing mail.
    pub outgoing: Option<ServerTrouble>,
    /// Whether incoming mail works.
    pub can_read: bool,
    /// Whether "Try again" goes on with the password that was typed. If not, it leads back to the field: what was typed
    /// was wrong, and isn't kept.
    pub keeps_password: bool,
}

/// Why a client cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientProblem {
    /// "That file isn't a desktop client": it is for a web application.
    WebApplication,
    /// It is the key of a service account.
    ServiceAccount,
    /// It is no file of a client.
    NotAClient,
    /// The file could not be read.
    Unreadable,
    /// What was pasted is no client's id.
    Id,
    /// What was pasted is no client's secret.
    Secret,
}

/// Why the sign-in with the user's own client did not work. The client stays, for the next try.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoogleProblem {
    /// The user said no at Google.
    Declined,
    /// The box for mail was left unticked: there is no account without. [`AddingCommand::SignInWithGoogle`] shows the boxes again.
    MailNotAllowed,
    /// "The Gmail API is still off". The sign-in is kept: [`AddingCommand::TryAgain`] only looks again.
    GmailOff {
        /// The page to turn it on.
        page: String,
    },
    /// Google doesn't take the client: it belongs to another account, was deleted, or its secret is wrong. "Make a client" is
    /// [`AddingCommand::UseOwnClient`].
    ClientRefused {
        /// For "Details".
        details: String,
    },
    /// "Your organisation needs to allow my-mail first".
    NeedsAdmin {
        /// The client's id, for the message to the IT team.
        client_id: String,
    },
    /// Another account signed in than the one it was for. Nothing was changed.
    WrongAccount {
        /// The account it was for.
        expected: AccountSummary,
    },
    /// The account keeps its app password for now ([`AddingCommand::SetUpOwnClient`]): a mail may be on its way, or a change is, and only the
    /// old way in can tell. Nothing was changed; [`AddingCommand::TryAgain`] goes on with the same sign-in.
    NotYet,
    /// The same, as a change to the account's calendars or contacts has not reached the server of the user's own that they are at.
    NotYetAt(ServerName),
    /// Anything else.
    Other {
        /// For "Details".
        details: String,
    },
}

/// What the user left unticked at Google: "Google didn't allow everything".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// The calendar stays empty.
    pub calendar: bool,
    /// Contacts stay empty.
    pub contacts: bool,
    /// The automatic reply can't be changed.
    pub automatic_replies: bool,
}

impl LeftOut {
    /// Whether everything was allowed.
    #[must_use]
    pub const fn is_nothing(self) -> bool {
        !(self.calendar || self.contacts || self.automatic_replies)
    }
}

/// The card that is shown. Sent as [`Event::Adding`](crate::Event::Adding) whenever it changes.
#[derive(Clone, PartialEq, Eq)]
pub enum AddingState {
    /// Nothing is being added (any more).
    Idle,
    /// The line under the address, which stays.
    BadAddress(AddressProblem),
    /// "Looking for the mail settings of example.org…".
    Looking {
        /// The domain.
        domain: String,
    },
    /// "example.org is a Microsoft address. Its sign-in opens in your browser." From here on
    /// [`Event::SignIn`](crate::Event::SignIn) says how it goes, and the commands are those of a sign-in.
    Microsoft {
        /// The domain.
        domain: String,
    },
    /// "How do you want to connect Gmail?".
    HowGmail,
    /// "Make your own Google client": the five steps, and the field for the file.
    OwnClient {
        /// The address.
        address: String,
        /// The account it is for; `None` while one is added.
        account: Option<AccountSummary>,
        /// Why the client that was given can't be used.
        problem: Option<ClientProblem>,
    },
    /// "Your Google client is ready", or "Google needs you to sign in again" for an account that is here.
    ClientReady {
        /// The client's id.
        client_id: String,
        /// The account that signs in again; `None` while one is added.
        account: Option<AccountSummary>,
    },
    /// The browser card, for Google.
    AtGoogle {
        /// The page, to be copied.
        url: String,
        /// The browser did not open.
        browser_failed: bool,
    },
    /// The user is signed in; Gmail is asked whether it lets the client in.
    LookingAtGmail,
    /// It did not work.
    Google(GoogleProblem),
    /// A password is to be typed.
    Password(PasswordCard),
    /// "No settings found for example.org".
    NotFound {
        /// The domain.
        domain: String,
        /// Thunderbird's list was asked too, and doesn't know it either.
        asked_thunderbird: bool,
    },
    /// "This mail server is inside your network": it is not used on a domain's word.
    InsideNetwork {
        /// The domain that says so.
        domain: String,
        /// The names, as far as they lead there.
        incoming: Option<ServerName>,
        /// The same for outgoing mail.
        outgoing: Option<ServerName>,
    },
    /// "Your mail servers".
    ByHand {
        /// What is filled in for incoming mail.
        incoming: ServerFields,
        /// The same for outgoing mail.
        outgoing: ServerFields,
        /// The account whose servers these are; `None` while one is added. An empty password then means the one it has,
        /// as long as the server stays in its domain.
        changes: Option<AccountSummary>,
        /// Outgoing mail has a user name or a password of its own.
        outgoing_is_own: bool,
        /// "Compare these names with what your company gave you": they lead into the user's own network.
        is_inside_network: bool,
    },
    /// What was typed can't be right; the fields stay as they are.
    BadServers {
        /// The fields of incoming mail.
        incoming: FieldProblems,
        /// Those of outgoing mail.
        outgoing: FieldProblems,
    },
    /// "Checking example.net…".
    Checking {
        /// Whose servers.
        place: String,
        /// How far it is.
        steps: CheckSteps,
    },
    /// The servers did not let the user in.
    Failed(Box<CheckFailure>),
    /// "You're offline".
    Offline {
        /// It goes on by itself, once, when the connection is back.
        retries_when_online: bool,
    },
    /// The network asks for a sign-in of its own first; then "Try again".
    NetworkSignIn,
    /// Both servers let the user in; the account is being saved.
    Saving,
    /// "Unlock your keyring to finish": [`AddingCommand::Continue`].
    KeyringLocked,
    /// "my-mail needs a keyring".
    NoKeyring,
    /// "This account is already in my-mail".
    AlreadyAdded {
        /// The account that is here.
        existing: AccountSummary,
    },
    /// The account is there.
    Added {
        /// It.
        account: AccountSummary,
        /// The server doesn't say which folder is for what, so "Which folder is which?" comes once they are here.
        asks_folders: bool,
        /// What Google was not allowed.
        left_out: LeftOut,
    },
    /// The account has a new password or a new sign-in, and goes on where it was.
    Renewed {
        /// It.
        account: AccountSummary,
        /// What Google was not allowed.
        left_out: LeftOut,
    },
    /// The account has these servers now.
    ServersChanged {
        /// It.
        account: AccountSummary,
        /// It is another mailbox: its mail is fetched anew.
        is_other_mailbox: bool,
    },
    /// With these servers the account would be another mailbox, and this would be lost. Nothing was changed;
    /// [`AddingCommand::ChangeAnyway`] does it all the same.
    WouldLose {
        /// The account.
        account: AccountSummary,
        /// How much of what.
        losses: Losses,
    },
    /// The account is to get the user's own Google client, and these servers would leave it with that. Nothing was changed;
    /// [`AddingCommand::SetUpAnyway`] goes on.
    OthersLeave(Leaving),
    /// The account was removed meanwhile.
    AccountGone,
    /// This computer's list of trusted certificates could not be read, so no server can be trusted. Nothing was asked.
    NoCertificates {
        /// For "Details".
        details: String,
    },
    /// Something on this computer failed. Nothing was kept.
    Local {
        /// Which part.
        problem: LocalProblem,
        /// For "Details".
        details: String,
    },
}

impl AddingState {
    /// Its name, without what it carries.
    pub(crate) const fn kind(&self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::BadAddress(_) => "BadAddress",
            Self::Looking { .. } => "Looking",
            Self::Microsoft { .. } => "Microsoft",
            Self::HowGmail => "HowGmail",
            Self::OwnClient { .. } => "OwnClient",
            Self::ClientReady { .. } => "ClientReady",
            Self::AtGoogle { .. } => "AtGoogle",
            Self::LookingAtGmail => "LookingAtGmail",
            Self::Google(_) => "Google",
            Self::Password(_) => "Password",
            Self::NotFound { .. } => "NotFound",
            Self::InsideNetwork { .. } => "InsideNetwork",
            Self::ByHand { .. } => "ByHand",
            Self::BadServers { .. } => "BadServers",
            Self::Checking { .. } => "Checking",
            Self::Failed(_) => "Failed",
            Self::Offline { .. } => "Offline",
            Self::NetworkSignIn => "NetworkSignIn",
            Self::Saving => "Saving",
            Self::KeyringLocked => "KeyringLocked",
            Self::NoKeyring => "NoKeyring",
            Self::AlreadyAdded { .. } => "AlreadyAdded",
            Self::Added { .. } => "Added",
            Self::Renewed { .. } => "Renewed",
            Self::ServersChanged { .. } => "ServersChanged",
            Self::WouldLose { .. } => "WouldLose",
            Self::OthersLeave(_) => "OthersLeave",
            Self::AccountGone => "AccountGone",
            Self::NoCertificates { .. } => "NoCertificates",
            Self::Local { .. } => "Local",
        }
    }
}

impl fmt::Debug for AddingState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Checking { steps, .. } => f.debug_tuple("Checking").field(steps).finish(),
            Self::Failed(failure) => f.debug_tuple("Failed").field(failure).finish(),
            Self::Password(card) => card.fmt(f),
            other => f.write_str(other.kind()),
        }
    }
}
