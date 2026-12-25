//! An account at Gmail that was added with an app password gets the user's own Google client: "Set it up…" on its page
//! (`docs/DESIGN.md` §3.35). Its mail stays, and the calendar, contacts and automatic replies come to it.
//!
//! 1. The user goes through the five steps and signs in at Google ([`super::google`]). It has to be the same mailbox.
//! 2. **While the account goes on as before**, Gmail is asked over IMAP what everything here is called by its API ([`prepare`]).
//! 3. The account's work ends ([`super::pause`]), so that nothing is written under an old name any more, and what came in meanwhile is
//!    asked for.
//! 4. The new sign-in is written into the keyring, noted as one to go, and the database changes everything in one transaction, the notes
//!    too ([`switch`]).
//!
//! **Until that transaction the account is the old one, and after it the new one, whole**: at every other moment my-mail can be stopped, and
//! what is noted in the database says which of the two entries of the keyring goes at the next start. The app password's entry is not
//! touched before.
//!
//! Not everything can go over at every moment: a mail that may have left can only be looked for by the old way in. Then the account goes back
//! to its work for a while, and it is tried again, until the user gives it up.
//!
//! **Servers of the user's own for calendars and contacts leave the account**, since Google has its own. The user is asked first, by the names of the
//! servers, and what is there is looked at once more when nobody else can write: with one that came since, nothing changes and the user is asked
//! again.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use my_mail_auth::{Ask, CredentialStoreError, RefreshToken};
use my_mail_discover::{Address, Provider};
use my_mail_gmail::GmailClient;
use my_mail_gmail::sign_in::{GoogleAccount, GoogleSession, GoogleTokenStore, SignInError};
use my_mail_imap::{CredentialUnavailable, Credentials, ImapClient};
use my_mail_model::{AccountId, EmailAddress, Identity, ServerId};
use my_mail_net::Credential;
use my_mail_provider::gmail::{AnyTokens, GmailMailbox};
use my_mail_provider::imap::{AnyCredentials, AtGmail, ImapMailbox};
use my_mail_provider::{ErrorKind, ProviderError};
use my_mail_store::{
    IdsAtGmail, NotYet, OwnClient as ForTheStore, OwnClientNeeds, OwnClientResult, StoreError,
};
use tokio::sync::watch;

use super::super::adding::{AddingState, GoogleProblem, Leaving, ServerName};
use super::super::failure::{error_details, with_time};
use super::super::ports::{Browser, Records, Vault};
use super::super::tokens::{Google, Reached, Shared};
use super::super::view::{LocalProblem, ParentWindow};
use super::adding::{Adding, Again, Card, Step};
use super::google::{Own, OwnClient};
use super::{
    Ending, Entry, Flow, Fresh, Manager, NoEntry, Outcome, Plan, StillAtWork, Way,
    clear_after_change, enter, make_way, opened, pause, put, take_back,
};

/// How often it is tried by itself while something of the account is under way.
const TRIES: u32 = 6;
/// How long the account goes on with its work between two of them.
const BETWEEN: Duration = Duration::from_secs(5);
/// How often what came in while it was asked is asked for once more, with the account's work over. Only the user can add something then.
const ROUNDS: u32 = 3;

/// What Gmail said before the account's work was stopped. Every clone is the same.
#[derive(Clone)]
pub(crate) struct Prepared(Arc<Ways>);

/// Both ways into the mailbox.
struct Ways {
    old: ImapMailbox,
    new: GmailMailbox,
    /// What the account signs in with until then.
    was: Identity,
    /// Whose mailbox it is, as its profile says.
    address: EmailAddress,
    /// What the user knows of that leaves the account.
    agreed: Leaving,
    messages: HashMap<ServerId, Option<IdsAtGmail>>,
    /// Those that nobody could say anything of while the account was at work: something remembers them, and the mailbox has them no more.
    stale: HashSet<ServerId>,
    /// The refresh token, when Google replaced the one of the sign-in.
    latest: Arc<Latest>,
    given_up: watch::Sender<bool>,
}

impl fmt::Debug for Prepared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Prepared")
            .field("messages", &self.0.messages.len())
            .field("stale", &self.0.stale.len())
            .finish_non_exhaustive()
    }
}

impl Prepared {
    /// The user doesn't want it any more. What is written already is taken back, unless the database has changed.
    pub(super) fn give_up(&self) {
        self.0.given_up.send_replace(true);
    }

    fn is_given_up(&self) -> bool {
        *self.0.given_up.borrow()
    }

    /// Waits, and says whether it is still wanted after that.
    async fn wait(&self, time: Duration) -> bool {
        let mut given_up = self.0.given_up.subscribe();
        let waited = tokio::time::timeout(time, given_up.wait_for(|given_up| *given_up)).await;
        waited.is_err()
    }
}

/// Why it could not be done. Nothing was changed.
#[derive(Debug)]
pub(crate) enum Unprepared {
    Keyring(CredentialStoreError),
    Store(StoreError),
    /// Gmail, by either of the two ways.
    Gmail(ProviderError),
    /// Google's sign-in could not be made ready.
    Google(Box<SignInError>),
}

impl From<ProviderError> for Unprepared {
    fn from(error: ProviderError) -> Self {
        Self::Gmail(error)
    }
}

impl From<StoreError> for Unprepared {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// How a try ended that did not change the account.
#[derive(Debug)]
pub(crate) enum Unchanged {
    Failed(Unprepared),
    /// Something of the account is under way, and the tries are over. With the server it has not reached, if that is one of the user's own.
    NotYet(Option<ServerName>),
    /// These servers would leave the account, and the user hasn't agreed to all of them.
    OthersLeave(Leaving),
}

/// The app password, for as long as the change takes.
struct AppPassword(Credential);

impl Credentials for AppPassword {
    fn credential(&self) -> impl Future<Output = Result<Credential, CredentialUnavailable>> + Send {
        std::future::ready(Ok(self.0.clone()))
    }

    fn refused(&self, _: &Credential) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }
}

/// A refresh token that has no place in the keyring yet.
#[derive(Default)]
struct Latest(std::sync::Mutex<Option<RefreshToken>>);

impl Latest {
    fn token(&self) -> Option<RefreshToken> {
        // Every change is one assignment: a panic cannot leave half of one.
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl GoogleTokenStore for Latest {
    type Error = std::convert::Infallible;

    fn save_quietly(
        &self,
        _: &GoogleAccount,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(token.clone());
        std::future::ready(Ok(()))
    }
}

/// What the account signs in with, and where: everything [`prepare`] needs of it.
struct Old {
    id: AccountId,
    identity: Identity,
    reached: Reached,
    agreed: Leaving,
}

fn between<V: Vault>(shared: &Shared<V>) -> Duration {
    let time = shared.between_tries.get().copied();
    time.unwrap_or(BETWEEN)
}

/// Asks Gmail over IMAP what the account's folders and messages are called by the API, and whether the API answers.
async fn prepare<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    google: &Google,
    old: Old,
    own: &OwnClient,
    address: EmailAddress,
) -> Result<Prepared, Unprepared> {
    let kept = &old.reached.kept;
    // The user is at the screen, so the keyring may ask.
    let secret = opened(shared, &old.identity).await;
    let secret = secret.map_err(Unprepared::Keyring)?;
    let credential = secret
        .as_ref()
        .and_then(|secret| secret.for_incoming(kept))
        .and_then(|password| Credential::password(kept.login(), password.clone()).ok())
        .ok_or(Unprepared::Keyring(CredentialStoreError::Corrupt))?;
    let client = ImapClient::new(
        old.reached.server,
        old.reached.tls,
        AnyCredentials::new(AppPassword(credential)),
        None,
    );
    let mailbox = ImapMailbox::new(client, old.reached.can);
    let mut messages = HashMap::new();
    let mut said = ask(records, &mailbox, old.id, &messages).await?;
    messages.extend(std::mem::take(&mut said.messages));
    if !said.unsettled.is_empty() {
        // Somebody moved mail or renamed a folder a moment ago, as a rule: the account hears of it by itself.
        tokio::time::sleep(between(shared)).await;
        said = ask(records, &mailbox, old.id, &messages).await?;
        messages.extend(std::mem::take(&mut said.messages));
    }
    let latest = Arc::new(Latest::default());
    let session = GoogleSession::signed_in(
        google.authenticator.clone(),
        own.client.clone(),
        own.signed_in.clone(),
        Arc::clone(&latest),
    );
    let client = GmailClient::new(google.gmail.clone(), AnyTokens::new(session));
    let new = GmailMailbox::new(client.map_err(ProviderError::from)?);
    // Better to know it now than after the account has stopped its work.
    new.own_client(said.snoozed.as_deref()).await?;
    Ok(Prepared(Arc::new(Ways {
        old: mailbox,
        new,
        was: old.identity,
        address,
        agreed: old.agreed,
        messages,
        stale: said.unsettled.into_iter().collect(),
        latest,
        given_up: watch::Sender::new(false),
    })))
}

/// What Gmail says over IMAP of the account's folders, and of its messages that are not `known`.
async fn ask<R: Records>(
    records: &R,
    mailbox: &ImapMailbox,
    id: AccountId,
    known: &HashMap<ServerId, Option<IdsAtGmail>>,
) -> Result<AtGmail, Unprepared> {
    for (folder, path) in &records.folder_addresses(id).await? {
        mailbox.paths().learn(folder, path);
    }
    let mut needs: OwnClientNeeds = records.own_client_needs(id).await?;
    needs
        .messages
        .retain(|message| !known.contains_key(message));
    Ok(mailbox.at_gmail(&needs).await?)
}

/// Whether the account has its new way in.
enum Changed {
    Yes,
    /// Something is under way that only the old way in can end, or that has not reached this server of the user's own.
    NotYet(Option<ServerName>),
    OthersLeave(Leaving),
    GivenUp,
    Gone,
    AlreadyAdded(AccountId),
}

/// Has the account reached with the user's own client, as [`Plan::OwnClient`] says: stops its work, asks for what came in since it was
/// [`prepare`]d, and changes the keyring and the database.
pub(super) async fn switch<R: Records, V: Vault>(
    records: &R,
    shared: &Arc<Shared<V>>,
    id: AccountId,
    prepared: Prepared,
    tries: u32,
    signed_in: Fresh,
) -> Outcome {
    let Fresh::Google(mut own) = signed_in else {
        return Outcome::Gone;
    };
    if tries > 0 && !prepared.wait(between(shared)).await {
        return Outcome::GivenUp { id };
    }
    if !pause(shared, id).await {
        return Outcome::Failed {
            problem: LocalProblem::Storage,
            details: error_details(&StillAtWork),
        };
    }
    let changed = change(records, shared, id, &prepared, &mut own).await;
    // A sign-in that Google replaced is of no use any more, whatever comes next.
    if let Some(token) = prepared.0.latest.token() {
        own.signed_in.refresh = token;
    }
    let signed_in = Fresh::Google(own);
    let agreed = Box::new(prepared.0.agreed.clone());
    let unchanged = |signed_in, why| Outcome::NoOwnClient {
        id,
        signed_in,
        agreed,
        why,
    };
    match changed {
        Ok(Changed::Yes) => Outcome::HasOwnClient { id, signed_in },
        Ok(Changed::GivenUp) => Outcome::GivenUp { id },
        Ok(Changed::Gone) => Outcome::Gone,
        Ok(Changed::AlreadyAdded(existing)) => Outcome::AlreadyAdded { existing },
        Ok(Changed::NotYet(_)) if tries < TRIES => Outcome::OnceMore {
            plan: Plan::OwnClient {
                id,
                prepared,
                tries: tries + 1,
            },
            signed_in,
        },
        Ok(Changed::NotYet(at)) => unchanged(signed_in, Unchanged::NotYet(at)),
        Ok(Changed::OthersLeave(leaving)) => unchanged(signed_in, Unchanged::OthersLeave(leaving)),
        Err(why) => unchanged(signed_in, Unchanged::Failed(why)),
    }
}

async fn change<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    id: AccountId,
    prepared: &Prepared,
    own: &mut OwnClient,
) -> Result<Changed, Unprepared> {
    let ways = &prepared.0;
    let mut messages = ways.messages.clone();
    for _ in 0..ROUNDS {
        let mut said = ask(records, &ways.old, id, &messages).await?;
        messages.extend(said.messages);
        if said
            .unsettled
            .iter()
            .any(|message| !ways.stale.contains(message))
        {
            // The account hears where they are when it goes on.
            return Ok(Changed::NotYet(None));
        }
        // Not in the mailbox: gone, whatever still remembers them.
        messages.extend(said.unsettled.drain(..).map(|message| (message, None)));
        let there = ways.new.own_client(said.snoozed.as_deref()).await?;
        if let Some(token) = ways.latest.token() {
            own.signed_in.refresh = token;
        }
        let with = ForTheStore {
            identity: own.identity.clone(),
            address: ways.address.clone(),
            capabilities: own.capabilities(),
            permissions: own.permissions(),
            places: there.places,
            labels: there.labels,
            folders: said.folders,
            messages: messages.clone(),
        };
        if prepared.is_given_up() {
            return Ok(Changed::GivenUp);
        }
        if let Some(changed) = write(records, shared, id, prepared, own, with).await? {
            return Ok(changed);
        }
    }
    Ok(Changed::NotYet(None))
}

/// The sign-in into the keyring, and then everything else into the database at once. `None` when something is there that nobody asked for.
async fn write<R: Records, V: Vault>(
    records: &R,
    shared: &Shared<V>,
    id: AccountId,
    prepared: &Prepared,
    own: &OwnClient,
    with: ForTheStore,
) -> Result<Option<Changed>, Unprepared> {
    let _writes = shared.writes.lock().await;
    let all = records.accounts().await?;
    let row = all.iter().find(|row| row.id == id && !row.removal_pending);
    if row.is_none_or(|row| row.identity != prepared.0.was) {
        return Ok(Some(Changed::Gone));
    }
    // Whoever writes them holds the same lock.
    let leaving = leaving(records, id).await?;
    if !prepared.0.agreed.covers(&leaving) {
        return Ok(Some(Changed::OthersLeave(leaving)));
    }
    shared.vault.unlock().await.map_err(Unprepared::Keyring)?;
    let made = make_way(records, shared, &all, id, &own.identity).await;
    if let Some(existing) = made.map_err(unwritten)? {
        return Ok(Some(Changed::AlreadyAdded(existing)));
    }
    let entered = enter(records, shared, &own.identity).await;
    let entered = entered.map_err(unwritten)?;
    let secret = own.secret();
    if let Err(error) = put(shared, Entry::Secret(&own.identity, &secret)).await {
        // Whether it was written nobody knows. If it is noted, it goes.
        clear_after_change(records, shared, Ask::Nobody).await;
        return Err(Unprepared::Keyring(error));
    }
    let result = if prepared.is_given_up() {
        Ok(Some(Changed::GivenUp))
    } else {
        match records.use_own_client(id, with).await {
            Ok(OwnClientResult::Done { .. }) => {
                // The app password's entry is noted now, and the new one isn't any more.
                clear_after_change(records, shared, Ask::Nobody).await;
                return Ok(Some(Changed::Yes));
            }
            Ok(OwnClientResult::Missing(_)) => Ok(None),
            Ok(OwnClientResult::NotYet(why)) => {
                tracing::debug!(?why, "an account keeps its app password for now");
                let at = match why {
                    NotYet::ItemsUnderWay { in_calendars: true } => leaving.calendars,
                    NotYet::ItemsUnderWay { .. } => leaving.contacts,
                    NotYet::MailMayBeOut | NotYet::ChangesUnderWay => None,
                };
                Ok(Some(Changed::NotYet(at)))
            }
            Err(StoreError::AlreadyAdded { existing }) => Ok(Some(Changed::AlreadyAdded(existing))),
            Err(StoreError::NotFound { .. }) => Ok(Some(Changed::Gone)),
            Err(error) => Err(Unprepared::Store(error)),
        }
    };
    take_back(records, shared, &own.identity, entered).await;
    result
}

/// What leaves the account with its own servers for calendars and contacts.
pub(super) async fn leaving<R: Records>(records: &R, id: AccountId) -> Result<Leaving, StoreError> {
    let servers = records.dav_servers(id).await?;
    Ok(Leaving::of(&servers, records.stars_here(id).await?))
}

fn unwritten(why: NoEntry) -> Unprepared {
    match why {
        NoEntry::Keyring(error) => Unprepared::Keyring(error),
        NoEntry::Store(error) => Unprepared::Store(error),
    }
}

impl<R: Records, V: Vault, B: Browser> Manager<R, V, B> {
    /// Whether the account has an app password at Gmail.
    pub(super) fn can_have_own_client(&self, id: AccountId) -> bool {
        self.visible(id).is_some_and(|account| {
            matches!(account.identity, Identity::Mailbox(_))
                && self.summary(account).provider() == Some(Provider::Google)
        })
    }

    /// "Set it up…" on the page of an account with an app password at Gmail: the five steps, after the question about servers of its own that the
    /// user hasn't `agreed` to.
    pub(super) async fn set_up_own_client(&mut self, id: AccountId, agreed: Leaving) {
        self.stop_flow();
        let Some(account) = self.visible(id).cloned() else {
            self.adding_state(AddingState::AccountGone);
            return;
        };
        if let Some(generation) = self.changing.get(&id).copied() {
            // Its card was closed while something was being saved: it shows again how it goes.
            self.finishing(generation, Way::Address);
            return;
        }
        let address = Address::new(account.address.as_str());
        let (Ok(address), true) = (address, self.can_have_own_client(id)) else {
            tracing::debug!("an account that can't have the user's own client was asked for it");
            self.adding_state(AddingState::Idle);
            return;
        };
        let leaving = match leaving(&self.records, id).await {
            Ok(leaving) => leaving,
            Err(error) => {
                self.adding_state(AddingState::Local {
                    problem: LocalProblem::Storage,
                    details: error_details(&error),
                });
                return;
            }
        };
        let mut adding = Box::new(Adding::new(address, ParentWindow::none(), true));
        let is_agreed = agreed.covers(&leaving);
        adding.own = Own::instead_of_password(id, agreed, None);
        if is_agreed {
            self.ask_client(&mut adding, None);
        } else {
            self.ask_about_others(&mut adding, leaving);
        }
        self.flow = Flow::Adding(adding);
    }

    /// "Your other calendars leave my-mail".
    fn ask_about_others(&mut self, adding: &mut Adding, leaving: Leaving) {
        adding.own.asked = Some(leaving.clone());
        adding.card = Card::OthersLeave;
        self.adding_state(AddingState::OthersLeave(leaving));
    }

    /// "Set it up anyway…": on to the five steps, or on with the sign-in when that is done already.
    pub(super) fn others_may_leave(&mut self, adding: &mut Adding) {
        if let Some(leaving) = adding.own.asked.take() {
            adding.own.agreed = leaving;
        }
        if adding.own.is_signed_in() {
            self.at_google(adding);
        } else {
            self.ask_client(adding, None);
        }
    }

    /// The user signed in at Google with the client that is to take the app password's place: Gmail is asked what everything is called.
    pub(super) fn google_done_for_password(
        &mut self,
        adding: &mut Adding,
        id: AccountId,
        own: OwnClient,
        mailbox: EmailAddress,
    ) {
        let Some(account) = self.visible(id) else {
            self.adding_state(AddingState::AccountGone);
            return;
        };
        if !account.address.is_same_at_google(&mailbox) {
            let expected = self.summary(account);
            let agreed = std::mem::take(&mut adding.own.agreed);
            adding.own = Own::instead_of_password(id, agreed, Some((own.client, None)));
            adding.card = Card::GoogleFailed;
            self.adding_state(AddingState::Google(GoogleProblem::WrongAccount {
                expected,
            }));
            return;
        }
        let identity = account.identity.clone();
        let reached = self.reached.get(&id).cloned().flatten();
        let google = self.shared.google().cloned();
        let agreed = adding.own.agreed.clone();
        adding.card = Card::LookingAtGmail;
        self.adding_state(AddingState::LookingAtGmail);
        let (records, shared) = (self.records.clone(), Arc::clone(&self.shared));
        self.start_task(adding, async move {
            let prepared = async {
                let reached = reached.ok_or(StoreError::NoMailServers { id })?;
                let google = google.map_err(|error| Unprepared::Google(Box::new(error)))?;
                let old = Old {
                    id,
                    identity,
                    reached,
                    agreed,
                };
                prepare(&records, &shared, &google, old, &own, mailbox).await
            };
            let result = prepared.await;
            Step::Prepared(Box::new(own), result)
        });
    }

    /// Gmail has said what everything is called, or not.
    pub(super) fn prepared(
        &mut self,
        mut adding: Box<Adding>,
        own: OwnClient,
        result: Result<Prepared, Unprepared>,
    ) {
        let Some(id) = adding.own.account() else {
            return;
        };
        match result {
            Ok(prepared) => {
                let plan = Plan::OwnClient {
                    id,
                    prepared,
                    tries: 0,
                };
                self.change_over(adding.generation, plan, Fresh::Google(Box::new(own)));
            }
            Err(why) => {
                self.not_changed(&mut adding, own, Unchanged::Failed(why));
                self.flow = Flow::Adding(adding);
            }
        }
    }

    /// What [`switch`] came to, for the card that is shown when `is_current`. Without one, nobody waits for another try.
    pub(super) async fn own_client_settled(
        &mut self,
        generation: u64,
        is_current: bool,
        outcome: Outcome,
    ) -> Option<Ending> {
        match outcome {
            Outcome::HasOwnClient { id, signed_in } => {
                // Its calendars and contacts are at Google now.
                self.beside.remove(&id);
                self.mailbox_changed(id).await;
                return Some(self.renewed(id, signed_in, false, false).await);
            }
            _ if !is_current => {}
            // Its card was opened again meanwhile: it begins with the steps.
            Outcome::GivenUp { id } => self.set_up_own_client(id, Leaving::default()).await,
            Outcome::OnceMore { plan, signed_in } => {
                self.change_over(generation, plan, signed_in);
            }
            Outcome::NoOwnClient {
                id,
                signed_in,
                agreed,
                why,
            } => self.show_not_changed(id, signed_in, *agreed, why),
            _ => {}
        }
        None
    }

    /// Changes the account over, or tries it once more. It can be cancelled until the database has changed.
    pub(super) fn change_over(&mut self, generation: u64, plan: Plan, signed_in: Fresh) {
        if let Plan::OwnClient { prepared, .. } = &plan {
            self.giving_up = Some(prepared.clone());
        }
        self.flow = Flow::Finishing {
            generation,
            way: Way::Address,
        };
        self.adding_state(AddingState::LookingAtGmail);
        self.save(generation, plan, signed_in);
    }

    /// The card that says why the account has its app password still. "Try again" goes on with the same sign-in.
    fn show_not_changed(
        &mut self,
        id: AccountId,
        signed_in: Fresh,
        agreed: Leaving,
        why: Unchanged,
    ) {
        let address = self.visible(id).map(|account| account.address.clone());
        let address = address.and_then(|address| Address::new(address.as_str()).ok());
        let (Some(address), Fresh::Google(own)) = (address, signed_in) else {
            self.adding_state(AddingState::AccountGone);
            return;
        };
        let mut adding = Box::new(Adding::new(address, ParentWindow::none(), false));
        adding.own = Own::instead_of_password(id, agreed, None);
        self.not_changed(&mut adding, *own, why);
        self.flow = Flow::Adding(adding);
    }

    fn not_changed(&mut self, adding: &mut Adding, own: OwnClient, why: Unchanged) {
        let Some(id) = adding.own.account() else {
            return;
        };
        let agreed = std::mem::take(&mut adding.own.agreed);
        let there = Some((own.client, Some(own.signed_in)));
        adding.own = Own::instead_of_password(id, agreed, there);
        adding.again = Again::Google;
        adding.card = Card::GoogleFailed;
        let state = match why {
            Unchanged::NotYet(None) => AddingState::Google(GoogleProblem::NotYet),
            Unchanged::NotYet(Some(at)) => AddingState::Google(GoogleProblem::NotYetAt(at)),
            Unchanged::OthersLeave(leaving) => {
                self.ask_about_others(adding, leaving);
                return;
            }
            Unchanged::Failed(Unprepared::Gmail(error)) if error.kind() == ErrorKind::Offline => {
                self.no_network(adding);
                return;
            }
            Unchanged::Failed(Unprepared::Gmail(error)) => {
                tracing::debug!(kind = ?error.kind(), "Gmail did not say what an account's mail is called");
                AddingState::Google(GoogleProblem::Other {
                    details: with_time(error_details(&error)),
                })
            }
            Unchanged::Failed(Unprepared::Google(error)) => {
                AddingState::Google(GoogleProblem::Other {
                    details: with_time(error_details(&error)),
                })
            }
            Unchanged::Failed(Unprepared::Store(error)) => {
                tracing::warn!(%error, "an account keeps its app password");
                AddingState::Local {
                    problem: LocalProblem::Storage,
                    details: error_details(&error),
                }
            }
            Unchanged::Failed(Unprepared::Keyring(error)) => match error {
                CredentialStoreError::Locked | CredentialStoreError::Dismissed => {
                    adding.card = Card::LockedClient;
                    AddingState::KeyringLocked
                }
                CredentialStoreError::Unavailable(_) => {
                    adding.card = Card::LockedClient;
                    AddingState::NoKeyring
                }
                error => AddingState::Local {
                    problem: LocalProblem::Keyring,
                    details: error_details(&error),
                },
            },
        };
        self.adding_state(state);
    }
}
