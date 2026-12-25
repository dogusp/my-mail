//! Adding Gmail with the user's own client at Google, and signing such an account in again (`docs/DESIGN.md` §3.33 and 3.35):
//! the client from its file or pasted, the sign-in in the browser, and a look whether Google lets the client read mail.
//!
//! It is a part of adding by an address ([`Adding`]) and has its cards. **Nothing is written until Gmail has answered**; what
//! was typed and the sign-in stay in memory, so that "Try again" goes on where it was.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use my_mail_auth::{AccessToken, AccountSecret, CredentialStoreError, GoogleClientSecret};
use my_mail_discover::{Address, Provider};
use my_mail_gmail::sign_in::scope::{GMAIL, GMAIL_SETTINGS, GrantedScopes, Scope};
use my_mail_gmail::sign_in::{
    ClientError, GoogleClient, SignInError, SignInErrorKind, SignInRequest, SignedIn,
};
use my_mail_gmail::{AccessTokens, ErrorKind, GmailClient, GmailError, TokenUnavailable};
use my_mail_google::Feature;
use my_mail_model::{
    AccountId, AppRegistration, Capabilities, ConfirmedFolders, DisplayName, EmailAddress,
    Identity, NewAccess, NewAccount, Permissions,
};
use tokio::io::AsyncReadExt as _;

use super::super::adding::{
    AddingState, ClientProblem, GoogleProblem, Leaving, LeftOut, TypedPassword,
};
use super::super::failure::{error_details, with_time};
use super::super::portal::BrowserError;
use super::super::ports::{Browser, Records, Vault};
use super::super::tokens::{Google, Shared};
use super::super::view::{LocalProblem, ParentWindow};
use super::adding::{Adding, Again, Card, Step};
use super::{Flow, Fresh, Input, Manager, Plan, Way};

/// More than any file of Google's has.
const LARGEST_FILE: u64 = 64 * 1024;
/// Where Gmail is turned on for a client.
const GMAIL_PAGE: &str = "https://console.cloud.google.com/apis/library/gmail.googleapis.com";
/// What an account is asked for when it is added.
const WANTED: [Feature; 3] = [Feature::Calendar, Feature::FreeTimes, Feature::Contacts];

/// What is known of the user's client and the sign-in with it.
#[derive(Default)]
pub(super) struct Own {
    client: Option<GoogleClient>,
    /// The account that signs in again.
    account: Option<AccountId>,
    /// That account has an app password, and is to get this client in its place ([`super::own_client`]).
    replaces_password: bool,
    /// The servers of the user's own that may leave that account.
    pub(super) agreed: Leaving,
    /// Those of the question that is shown.
    pub(super) asked: Option<Leaving>,
    /// The page asks for every permission again, also for those that were left unticked.
    asks_again: bool,
    /// What the page asks for beside what every account is asked for.
    further: Option<Feature>,
    /// The browser opens as soon as the client was read from the keyring.
    opens: bool,
    /// The page of the sign-in, while it is waited for.
    page: Option<Page>,
    /// A sign-in that worked, while Gmail does not answer yet.
    signed_in: Option<Box<SignedIn>>,
}

struct Page {
    url: String,
    failed: bool,
}

impl Own {
    /// The client for an account that has an app password, with the sign-in when there is one already.
    pub(super) fn instead_of_password(
        account: AccountId,
        agreed: Leaving,
        there: Option<(GoogleClient, Option<SignedIn>)>,
    ) -> Self {
        let (client, signed_in) = there.map_or((None, None), |(client, signed_in)| {
            (Some(client), signed_in.map(Box::new))
        });
        Self {
            client,
            account: Some(account),
            replaces_password: true,
            agreed,
            signed_in,
            ..Self::default()
        }
    }

    pub(super) const fn account(&self) -> Option<AccountId> {
        self.account
    }

    pub(super) const fn is_signed_in(&self) -> bool {
        self.signed_in.is_some()
    }
}

/// A finished sign-in with the user's own client, to be kept.
#[derive(Debug)]
pub(crate) struct OwnClient {
    pub(super) identity: Identity,
    pub(super) client: GoogleClient,
    pub(super) signed_in: SignedIn,
}

impl OwnClient {
    /// What the keyring keeps.
    pub(super) fn secret(&self) -> AccountSecret {
        let mut secret = AccountSecret::of_refresh_token(self.signed_in.refresh.clone());
        secret.google_client = Some(GoogleClientSecret {
            id: self.client.id().to_owned(),
            secret: self.client.expose_secret().map(Into::into),
        });
        secret
    }

    /// What the user allowed.
    pub(super) fn permissions(&self) -> Permissions {
        Permissions::new(&self.signed_in.granted.to_line())
    }

    /// What the account can do with that.
    pub(super) fn capabilities(&self) -> Capabilities {
        let left_out = self.left_out();
        Capabilities {
            automatic_replies: !left_out.automatic_replies,
            server_rules: !left_out.automatic_replies,
            calendar: !left_out.calendar,
            contacts: !left_out.contacts,
            ..Capabilities::GMAIL
        }
    }

    pub(super) fn left_out(&self) -> LeftOut {
        let granted = &self.signed_in.granted;
        LeftOut {
            calendar: !Feature::Calendar.is_granted(granted),
            contacts: !Feature::Contacts.is_granted(granted),
            automatic_replies: !granted.has(GMAIL_SETTINGS),
        }
    }
}

/// How the sign-in, or the look at Gmail after it, ended.
#[derive(Debug)]
pub(crate) enum GoogleEnd {
    Done(Box<SignedIn>, EmailAddress),
    SignIn(SignInError),
    /// The sign-in worked, and Gmail did not.
    Mail(Box<SignedIn>, GmailError),
}

/// One access token, for the look at Gmail.
struct OneToken(AccessToken);

impl AccessTokens for OneToken {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        std::future::ready(Ok(self.0.clone()))
    }

    async fn reject(&self, _: &AccessToken) {}
}

/// Asks Gmail whose mailbox it is: that needs the Gmail API to be turned on for the client.
async fn look_at_gmail(google: &Google, signed_in: Box<SignedIn>) -> GoogleEnd {
    let tokens = OneToken(signed_in.access.clone());
    let profile = match GmailClient::new(google.gmail.clone(), tokens) {
        Ok(gmail) => gmail.profile().await,
        Err(error) => Err(error),
    };
    match profile {
        Ok(profile) => GoogleEnd::Done(signed_in, profile.address),
        Err(error) => GoogleEnd::Mail(signed_in, error),
    }
}

async fn read_file(path: &Path) -> Result<GoogleClient, ClientProblem> {
    let unreadable = |error: std::io::Error| {
        // The kind alone: the text can name the folder.
        tracing::debug!(kind = ?error.kind(), "the client's file cannot be read");
        ClientProblem::Unreadable
    };
    // Before it is opened: Windows opens no folder, and opening a pipe would wait for its other end.
    let found = tokio::fs::metadata(path).await.map_err(unreadable)?;
    if !found.is_file() {
        return Err(ClientProblem::NotAClient);
    }
    let file = tokio::fs::File::open(path).await.map_err(unreadable)?;
    let mut bytes = Vec::new();
    // One more than allowed, so that a larger one is seen to be larger.
    let mut start = file.take(LARGEST_FILE + 1);
    start.read_to_end(&mut bytes).await.map_err(unreadable)?;
    GoogleClient::from_json(&bytes).map_err(ClientProblem::from)
}

impl From<ClientError> for ClientProblem {
    fn from(error: ClientError) -> Self {
        match error {
            ClientError::WebClient => Self::WebApplication,
            ClientError::ServiceAccount => Self::ServiceAccount,
            ClientError::InvalidId => Self::Id,
            ClientError::InvalidSecret => Self::Secret,
            // Also what a later version of the crate finds.
            _ => Self::NotAClient,
        }
    }
}

impl<R: Records, V: Vault, B: Browser> Manager<R, V, B> {
    /// "With your own Google client", "Make a client", "Change".
    pub(super) fn ask_client(&mut self, adding: &mut Adding, problem: Option<ClientProblem>) {
        adding.card = Card::OwnClient;
        let state = AddingState::OwnClient {
            address: adding.address.email().as_str().to_owned(),
            account: self.google_account(adding),
            problem,
        };
        self.adding_state(state);
    }

    fn google_account(&self, adding: &Adding) -> Option<crate::AccountSummary> {
        let id = adding.own.account?;
        self.visible(id).map(|account| self.summary(account))
    }

    pub(super) fn read_client(&mut self, adding: &mut Adding, path: PathBuf) {
        self.start_task(adding, async move { Step::Client(read_file(&path).await) });
    }

    pub(super) fn paste_client(&mut self, adding: &mut Adding, id: &str, secret: &TypedPassword) {
        let client = GoogleClient::pasted(id, secret.expose());
        self.client_read(adding, client.map_err(ClientProblem::from));
    }

    pub(super) fn client_read(
        &mut self,
        adding: &mut Adding,
        client: Result<GoogleClient, ClientProblem>,
    ) {
        match client {
            Ok(client) => {
                // A sign-in with another client is of no use any more.
                adding.own.signed_in = None;
                adding.own.client = Some(client);
                self.client_ready(adding);
            }
            Err(problem) => self.ask_client(adding, Some(problem)),
        }
    }

    fn client_ready(&mut self, adding: &mut Adding) {
        let Some(client) = &adding.own.client else {
            self.ask_client(adding, None);
            return;
        };
        let state = AddingState::ClientReady {
            client_id: client.id().to_owned(),
            // One with an app password signs in at Google for the first time.
            account: self
                .google_account(adding)
                .filter(|_| !adding.own.replaces_password),
        };
        adding.card = Card::ClientReady;
        self.adding_state(state);
    }

    /// The card of an account that signs in again. `window`: "Ask Google again", which opens the browser at once.
    pub(super) fn open_google(
        &mut self,
        id: AccountId,
        window: Option<ParentWindow>,
        further: Option<Feature>,
    ) {
        self.stop_flow();
        let account = self.visible(id);
        let Some(account) = account.filter(|one| matches!(one.identity, Identity::Google(_)))
        else {
            self.adding_state(AddingState::AccountGone);
            return;
        };
        let identity = account.identity.clone();
        let Ok(address) = Address::new(account.address.as_str()) else {
            // It came from Google.
            tracing::warn!("a Google account has an address that can't be one");
            self.adding_state(AddingState::AccountGone);
            return;
        };
        let opens = window.is_some();
        let window = window.unwrap_or_else(ParentWindow::none);
        let mut adding = Box::new(Adding::new(address, window, true));
        adding.own = Own {
            account: Some(id),
            asks_again: opens,
            further,
            opens,
            ..Own::default()
        };
        self.load_client(&mut adding, identity);
        self.flow = Flow::Adding(adding);
    }

    fn load_client(&mut self, adding: &mut Adding, identity: Identity) {
        adding.card = Card::ReadingClient;
        let shared = Arc::clone(&self.shared);
        self.start_task(adding, async move {
            // The user pressed a button, so the keyring may ask.
            let kept = match shared.vault.unlock().await {
                Ok(()) => shared.vault.load_secret(&identity).await,
                Err(error) => Err(error),
            };
            Step::Kept(Box::new(kept))
        });
    }

    /// "Continue" once the keyring is open.
    pub(super) fn keyring_open(&mut self, adding: &mut Adding) {
        if adding.own.replaces_password {
            // The client was given, and the user is signed in: what is missing is the app password.
            self.at_google(adding);
            return;
        }
        let account = adding.own.account.and_then(|id| self.visible(id));
        match account.map(|account| account.identity.clone()) {
            Some(identity) => self.load_client(adding, identity),
            None => self.adding_state(AddingState::AccountGone),
        }
    }

    pub(super) fn client_kept(
        &mut self,
        adding: &mut Adding,
        kept: Result<Option<AccountSecret>, CredentialStoreError>,
    ) {
        let client = match kept {
            Ok(kept) => kept.and_then(|secret| secret.google_client),
            // The user makes or picks it once more, and saving replaces what can't be read.
            Err(CredentialStoreError::Corrupt) => None,
            Err(error) => {
                adding.card = Card::LockedClient;
                let state = match error {
                    CredentialStoreError::Locked | CredentialStoreError::Dismissed => {
                        AddingState::KeyringLocked
                    }
                    CredentialStoreError::Unavailable(_) => AddingState::NoKeyring,
                    error => AddingState::Local {
                        problem: LocalProblem::KeyringUnread,
                        details: error_details(&error),
                    },
                };
                self.adding_state(state);
                return;
            }
        };
        adding.own.client = client.and_then(|client| {
            use secrecy::ExposeSecret as _;
            let secret = client.secret.as_ref().map_or("", |one| one.expose_secret());
            GoogleClient::pasted(&client.id, secret).ok()
        });
        if adding.own.opens && adding.own.client.is_some() {
            self.at_google(adding);
        } else {
            self.client_ready(adding);
        }
    }

    /// "Sign in with Google", "Sign in again", "Ask Google again".
    pub(super) fn sign_in_at_google(&mut self, adding: &mut Adding, window: ParentWindow) {
        adding.window = window;
        adding.own.signed_in = None;
        self.at_google(adding);
    }

    /// Opens the browser and waits for its answer; or only looks at Gmail once more, when the sign-in is there already.
    pub(super) fn at_google(&mut self, adding: &mut Adding) {
        let shared = Arc::clone(&self.shared);
        adding.again = Again::Google;
        let google = match shared.google() {
            Ok(google) => google.clone(),
            Err(error) => {
                self.google_failed(adding, GoogleEnd::SignIn(error));
                return;
            }
        };
        if let Some(signed_in) = adding.own.signed_in.take() {
            adding.card = Card::LookingAtGmail;
            self.adding_state(AddingState::LookingAtGmail);
            // If Gmail still doesn't answer, the end brings it back.
            self.start_task(adding, async move {
                Step::Google(look_at_gmail(&google, signed_in).await)
            });
            return;
        }
        let Some(client) = adding.own.client.clone() else {
            self.ask_client(adding, None);
            return;
        };
        let (records, account) = (self.records.clone(), adding.own.account);
        let hint = adding.address.email().as_str().to_owned();
        let (asks_again, further) = (adding.own.asks_again, adding.own.further);
        let inputs = self.inputs.clone();
        // The number `start_task` gives this task.
        let generation = self.generation + 1;
        adding.card = Card::AtGoogle;
        // Giving the task up closes the port the browser's answer would come to.
        self.start_task(adding, async move {
            let scopes = scopes(&records, account, further).await;
            let mut request = SignInRequest::for_scopes(client, [GMAIL], scopes).with_hint(&hint);
            if asks_again {
                request = request.with_consent();
            }
            let pending = match google.authenticator.start_sign_in(request).await {
                Ok(pending) => pending,
                Err(error) => return Step::Google(GoogleEnd::SignIn(error)),
            };
            let step = Step::Page(pending.authorization_url().to_string());
            let _ = inputs.send(Input::Adding { generation, step });
            Step::Google(match pending.finish().await {
                Ok(signed_in) => look_at_gmail(&google, Box::new(signed_in)).await,
                Err(error) => GoogleEnd::SignIn(error),
            })
        });
    }

    /// The port for the answer is open: the browser may go.
    pub(super) fn google_page(&mut self, adding: &mut Adding, url: String) {
        self.adding_state(AddingState::AtGoogle {
            url: url.clone(),
            browser_failed: false,
        });
        self.open_browser(adding.generation, url.clone(), adding.window.clone());
        adding.own.page = Some(Page { url, failed: false });
    }

    pub(super) fn open_google_page(&mut self, adding: &Adding, window: ParentWindow) {
        if let Some(page) = &adding.own.page {
            self.open_browser(adding.generation, page.url.clone(), window);
        }
    }

    pub(super) fn google_page_answered(&mut self, result: &Result<(), BrowserError>) {
        let Flow::Adding(adding) = &mut self.flow else {
            return;
        };
        if let Err(error) = result {
            tracing::debug!(reason = error.kind(), "the browser could not be opened");
        }
        if let Some(page) = &mut adding.own.page
            && page.failed != result.is_err()
        {
            page.failed = result.is_err();
            let state = AddingState::AtGoogle {
                url: page.url.clone(),
                browser_failed: page.failed,
            };
            self.adding_state(state);
        }
    }

    /// The sign-in failed, or Gmail did not let the client in. What can be used again stays.
    pub(super) fn google_failed(&mut self, adding: &mut Adding, end: GoogleEnd) {
        adding.own.page = None;
        let problem = match end {
            GoogleEnd::Done(..) => return,
            GoogleEnd::SignIn(error) => match error.kind() {
                SignInErrorKind::Stopped => return,
                SignInErrorKind::Offline => {
                    self.no_network(adding);
                    return;
                }
                kind => {
                    tracing::debug!(?kind, "the sign-in at Google failed");
                    sign_in_problem(kind, adding.own.client.as_ref(), &error)
                }
            },
            GoogleEnd::Mail(signed_in, error) => {
                let kind = error.kind();
                tracing::debug!(?kind, "Gmail did not answer after the sign-in");
                if kind != ErrorKind::SignInAgain {
                    adding.own.signed_in = Some(signed_in);
                }
                match kind {
                    ErrorKind::Offline => {
                        self.no_network(adding);
                        return;
                    }
                    ErrorKind::ApiDisabled => GoogleProblem::GmailOff {
                        page: GMAIL_PAGE.to_owned(),
                    },
                    _ => GoogleProblem::Other {
                        details: with_time(error_details(&error)),
                    },
                }
            }
        };
        if problem == GoogleProblem::MailNotAllowed {
            // Google would not show the page with the boxes again by itself.
            adding.own.asks_again = true;
        }
        adding.card = Card::GoogleFailed;
        self.adding_state(AddingState::Google(problem));
    }

    /// Google and Gmail let the user in: keeps it.
    pub(super) fn google_done(
        &mut self,
        mut adding: Adding,
        signed_in: SignedIn,
        mailbox: EmailAddress,
    ) {
        let (generation, client) = (adding.generation, adding.own.client.take());
        let subject = signed_in.account.subject.parse();
        let (Some(client), Ok(subject)) = (client, subject) else {
            // The crate has checked it.
            self.adding_state(AddingState::Google(GoogleProblem::Other {
                details: with_time("Google's answer does not name the account.".to_owned()),
            }));
            return;
        };
        let identity = Identity::Google(subject);
        if let (Some(id), true) = (adding.own.account, adding.own.replaces_password) {
            let own = OwnClient {
                identity,
                client,
                signed_in,
            };
            self.google_done_for_password(&mut adding, id, own, mailbox);
            if self.visible(id).is_some() {
                self.flow = Flow::Adding(Box::new(adding));
            }
            return;
        }
        let address = signed_in.account.address.clone().unwrap_or(mailbox);
        let own = OwnClient {
            identity,
            client,
            signed_in,
        };
        let plan = if let Some(id) = adding.own.account {
            let Some(account) = self.visible(id) else {
                self.adding_state(AddingState::AccountGone);
                return;
            };
            if account.identity != own.identity {
                let expected = self.summary(account);
                adding.own.client = Some(own.client);
                adding.own.page = None;
                adding.card = Card::GoogleFailed;
                self.adding_state(AddingState::Google(GoogleProblem::WrongAccount {
                    expected,
                }));
                self.flow = Flow::Adding(Box::new(adding));
                return;
            }
            Plan::Renew {
                id,
                restore: false,
                already_added: false,
            }
        } else {
            if let Some(existing) = self.with_app_password(&address) {
                self.adding_state(AddingState::AlreadyAdded { existing });
                return;
            }
            self.google_plan(&own, address)
        };
        self.finishing(generation, Way::Address);
        self.save(generation, plan, Fresh::Google(Box::new(own)));
    }

    /// The account that has this mailbox with an app password already: another address was typed than the one that signed in.
    fn with_app_password(&self, address: &EmailAddress) -> Option<crate::AccountSummary> {
        self.visible_at(address)
            .map(|account| self.summary(account))
            .find(|account| account.provider() == Some(Provider::Google))
    }

    fn google_plan(&self, own: &OwnClient, address: EmailAddress) -> Plan {
        let new = NewAccount {
            identity: own.identity.clone(),
            address,
            display_name: DisplayName::new(own.signed_in.account.name.as_deref().unwrap_or("")),
            registration: AppRegistration::MyMail,
            access: NewAccess::Gmail,
            capabilities: Some(own.capabilities()),
            permissions: own.permissions(),
            folders: ConfirmedFolders::default(),
        };
        let existing = self
            .accounts
            .iter()
            .find(|one| one.identity == own.identity);
        match existing {
            Some(existing) if !self.committing.contains(&existing.id) => Plan::Renew {
                id: existing.id,
                restore: existing.removal_pending,
                already_added: !existing.removal_pending,
            },
            // One whose removal is being finished is gone before the new one is written.
            _ => Plan::Add {
                new: Box::new(new),
                replace: None,
            },
        }
    }
}

/// What is asked for beside the mail itself. A new sign-in takes the old one's place, so what an account has is asked for too.
async fn scopes<R: Records>(
    records: &R,
    account: Option<AccountId>,
    further: Option<Feature>,
) -> Vec<Scope> {
    let granted = match account {
        Some(id) => records.permissions(id).await.unwrap_or_else(|error| {
            tracing::warn!(%error, "what a Google account allowed is not known");
            Permissions::default()
        }),
        None => Permissions::default(),
    };
    let wanted: Vec<Feature> = WANTED.into_iter().chain(further).collect();
    let mut scopes = Feature::to_ask(&wanted, &GrantedScopes::new(&granted.to_line()));
    scopes.push(GMAIL_SETTINGS);
    scopes
}

fn sign_in_problem(
    kind: SignInErrorKind,
    client: Option<&GoogleClient>,
    error: &SignInError,
) -> GoogleProblem {
    match kind {
        SignInErrorKind::Declined => GoogleProblem::Declined,
        SignInErrorKind::PermissionMissing => GoogleProblem::MailNotAllowed,
        SignInErrorKind::ClientRefused => GoogleProblem::ClientRefused {
            details: with_time(error_details(error)),
        },
        SignInErrorKind::BlockedByAdmin => GoogleProblem::NeedsAdmin {
            client_id: client.map_or("", GoogleClient::id).to_owned(),
        },
        _ => GoogleProblem::Other {
            details: with_time(error_details(error)),
        },
    }
}

impl<V: Vault> Shared<V> {
    /// How Google is reached, made when it is first needed.
    pub(crate) fn google(&self) -> Result<&Google, SignInError> {
        if let Some(google) = self.google.get() {
            return Ok(google);
        }
        let made = Google::new()?;
        Ok(self.google.get_or_init(|| made))
    }
}
