//! The accounts, as places old mail goes to: [`Takers`] says which can take it, [`Way`] is the way into one. Traits, as the tests bring
//! servers of their own that lose answers.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use my_mail_model::{AccountId, FolderName, ServerId};
use my_mail_provider::imap::ImapMailbox;
use my_mail_provider::putting::{
    FolderMade, Found, KnownPage, Look, OldMessage, Permission, PutEnd, PutFacts, PutFolder,
    Putting, Removed,
};
use my_mail_provider::{Client, ErrorKind, ProviderError};
use my_mail_store::Store;
use tokio::sync::{OnceCell, mpsc, oneshot, watch};

use super::choice::Rules;
use super::view::ImportNotNow;
use super::{Can, Facts};
use crate::accounts::manager as accounts;
use crate::accounts::tokens::Mailboxes;
use crate::accounts::{ParentWindow, Permission as Asked};
use crate::mail::Mailbox;
use crate::mail::clients::Clients;

/// The largest message, where the server names no limit: more than any server takes.
const LARGEST: u64 = 4 * 1024 * 1024 * 1024;

/// So many folders can be in each other at most.
const LEVELS: usize = 10;

/// The most bytes of a folder's name: what most servers can do.
const NAME_BYTES: usize = 200;

/// The accounts, as places old mail can go to.
pub(crate) trait Takers: Send + Sync + 'static {
    /// The way into an account.
    type Way: Way;

    /// Whether `account` can take old mail, and how much.
    fn can(&self, account: AccountId) -> impl Future<Output = Can> + Send;

    /// Asks the user for what is missing, in the browser, and says how it is then.
    fn allow(&self, account: AccountId, window: ParentWindow) -> impl Future<Output = Can> + Send;

    /// Asks the user in the browser to let my-mail use the account's contacts. The technical words when the organisation or the provider
    /// does not allow it; whether the user did is seen by asking the account again.
    fn allow_contacts(
        &self,
        account: AccountId,
        window: ParentWindow,
    ) -> impl Future<Output = Option<String>> + Send;

    /// The way into `account`. Kept while an import runs: it has the pace.
    fn way(&self, account: AccountId) -> Result<Self::Way, Fault>;
}

/// The server did not do it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fault {
    /// What it means.
    pub(crate) kind: ErrorKind,
    /// When the server wants to be asked again.
    pub(crate) after: Option<Duration>,
}

impl From<ErrorKind> for Fault {
    fn from(kind: ErrorKind) -> Self {
        Self { kind, after: None }
    }
}

impl From<ProviderError> for Fault {
    fn from(error: ProviderError) -> Self {
        tracing::debug!(%error, "a server did not do what an import asked for");
        Self {
            kind: error.kind(),
            after: error.retry_after(),
        }
    }
}

type Done<T> = Result<T, Fault>;

/// The way old mail takes into one account: [`Putting`], where each question is explained.
pub(crate) trait Way: Clone + Send + Sync + 'static {
    /// Whether what a message is marked with is a folder there, as at Gmail: it is made before, and can be removed again.
    fn labels_are_folders(&self) -> bool;

    /// Whether the folders have other ids on this way than those my-mail knows them by.
    fn has_own_ids(&self) -> bool;

    /// What the mailbox takes.
    fn facts(&self, folder: Option<&PutFolder>) -> impl Future<Output = Done<PutFacts>> + Send;

    /// Makes a folder.
    fn make_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> impl Future<Output = Done<FolderMade>> + Send;

    /// Finds one.
    fn find_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> impl Future<Output = Done<Option<PutFolder>>> + Send;

    /// Puts a message in.
    fn put(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        file: &mut tokio::fs::File,
    ) -> impl Future<Output = Done<PutEnd>> + Send;

    /// Looks for one.
    fn find(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        known: &[ServerId],
    ) -> impl Future<Output = Done<Found>> + Send;

    /// How messages are that were put in.
    fn look(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> impl Future<Output = Done<Vec<Look>>> + Send;

    /// What is in a folder.
    fn list(
        &self,
        folder: &PutFolder,
        after: Option<&str>,
    ) -> impl Future<Output = Done<KnownPage>> + Send;

    /// How many are.
    fn count(&self, folder: &PutFolder) -> impl Future<Output = Done<u64>> + Send;

    /// Takes messages out again.
    fn remove(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
        bin: Option<&ServerId>,
    ) -> impl Future<Output = Done<Vec<Removed>>> + Send;

    /// Removes a folder with nothing in it.
    fn remove_folder_if_empty(&self, folder: &PutFolder)
    -> impl Future<Output = Done<bool>> + Send;
}

/// The way into a real account.
#[derive(Debug, Clone)]
pub(crate) struct ToProvider<M> {
    door: Door<M>,
    labels_are_folders: bool,
}

#[derive(Debug, Clone)]
enum Door<M> {
    Open(Putting),
    Beside(Beside<M>),
}

/// Microsoft's mail server, beside the account's own way. It is made when it is first used: the permission can come and go until then.
#[derive(Debug, Clone)]
struct Beside<M> {
    client: Client<M>,
    mailbox: M,
    account: AccountId,
    store: Store,
    made: Arc<OnceCell<Putting>>,
}

impl<M: Mailbox> Beside<M> {
    /// The mail server's mailbox, if the user allows it.
    async fn open(&self) -> Done<ImapMailbox> {
        let accounts = self.store.accounts().await.map_err(|error| {
            tracing::warn!(%error, "the address of an account cannot be read");
            ErrorKind::ServiceUnavailable
        })?;
        let own = accounts.iter().find(|own| own.id == self.account);
        // Not here now: it is being removed.
        let address = &own.ok_or(ErrorKind::Cancelled)?.address;
        let opened = Clients::imap_beside_graph(&self.mailbox, address).await;
        Ok(opened.ok_or(ErrorKind::PermissionMissing)?)
    }
}

impl<M: Mailbox> ToProvider<M> {
    fn new(client: Client<M>, mailbox: M, account: AccountId, store: Store) -> Self {
        let labels_are_folders = matches!(client, Client::Gmail(_));
        let door = if matches!(client, Client::Graph(_)) {
            Door::Beside(Beside {
                client,
                mailbox,
                account,
                store,
                made: Arc::default(),
            })
        } else {
            Door::Open(client.putting(None))
        };
        Self {
            door,
            labels_are_folders,
        }
    }

    async fn putting(&self) -> Done<&Putting> {
        match &self.door {
            Door::Open(putting) => Ok(putting),
            Door::Beside(beside) => {
                let make = async || Ok(beside.client.putting(Some(&beside.open().await?)));
                beside.made.get_or_try_init(make).await
            }
        }
    }

    /// What the server answered. A mail server says of a permission that was taken back that somebody has to sign in; the account
    /// itself needn't.
    async fn told<T>(&self, answer: Result<T, ProviderError>) -> Done<T> {
        let error = match answer {
            Ok(answer) => return Ok(answer),
            Err(error) => error,
        };
        if error.kind() == ErrorKind::SignInAgain
            && let Door::Beside(beside) = &self.door
            && let Err(fault) = beside.open().await
        {
            return Err(fault);
        }
        Err(error.into())
    }
}

impl<M: Mailbox> Way for ToProvider<M> {
    fn labels_are_folders(&self) -> bool {
        self.labels_are_folders
    }

    fn has_own_ids(&self) -> bool {
        matches!(self.door, Door::Beside(_))
    }

    async fn facts(&self, folder: Option<&PutFolder>) -> Done<PutFacts> {
        let putting = self.putting().await?;
        self.told(putting.facts(folder).await).await
    }

    async fn make_folder(&self, parent: Option<&PutFolder>, name: &FolderName) -> Done<FolderMade> {
        let putting = self.putting().await?;
        self.told(putting.make_folder(parent, name).await).await
    }

    async fn find_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> Done<Option<PutFolder>> {
        let putting = self.putting().await?;
        self.told(putting.find_folder(parent, name).await).await
    }

    async fn put(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        file: &mut tokio::fs::File,
    ) -> Done<PutEnd> {
        let putting = self.putting().await?;
        self.told(putting.put(folder, message, file).await).await
    }

    async fn find(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        known: &[ServerId],
    ) -> Done<Found> {
        let putting = self.putting().await?;
        self.told(putting.find(folder, message, known).await).await
    }

    async fn look(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> Done<Vec<Look>> {
        let putting = self.putting().await?;
        self.told(putting.look(folder, messages).await).await
    }

    async fn list(&self, folder: &PutFolder, after: Option<&str>) -> Done<KnownPage> {
        let putting = self.putting().await?;
        self.told(putting.list(folder, after).await).await
    }

    async fn count(&self, folder: &PutFolder) -> Done<u64> {
        let putting = self.putting().await?;
        self.told(putting.count(folder).await).await
    }

    async fn remove(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
        bin: Option<&ServerId>,
    ) -> Done<Vec<Removed>> {
        let putting = self.putting().await?;
        self.told(putting.remove(folder, messages, bin).await).await
    }

    async fn remove_folder_if_empty(&self, folder: &PutFolder) -> Done<bool> {
        let putting = self.putting().await?;
        self.told(putting.remove_folder_if_empty(folder).await)
            .await
    }
}

/// What a server takes, as the dialog and the names of the folders need it.
pub(super) fn facts_of(facts: &PutFacts) -> Facts {
    Facts {
        message: facts.largest.unwrap_or(LARGEST).min(LARGEST),
        a_day: facts.a_day,
        // No provider says it yet.
        room: None,
        can_take_out: facts.names_messages,
        rules: Rules {
            separator: facts.separator,
            levels: LEVELS,
            bytes: NAME_BYTES,
        },
    }
}

/// The same where no mail goes in, so that no server has to be asked.
pub(super) fn unknown() -> Facts {
    facts_of(&NOT_ASKED)
}

fn not_now(kind: ErrorKind) -> ImportNotNow {
    match kind {
        ErrorKind::Offline => ImportNotNow::Offline,
        ErrorKind::SignInAgain => ImportNotNow::SignIn,
        _ => ImportNotNow::NoAnswer,
    }
}

/// The user's accounts.
pub(crate) struct RealTakers<M> {
    pub(crate) store: Store,
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    /// Who asks for a permission.
    pub(crate) accounts: mpsc::UnboundedSender<accounts::Input>,
}

/// Takes the question for a permission back when nobody waits for the answer any more: "Back" was pressed.
struct Question(Option<mpsc::UnboundedSender<accounts::Input>>);

impl Drop for Question {
    fn drop(&mut self) {
        if let Some(accounts) = self.0.take() {
            let _ = accounts.send(accounts::Input::ImportGivenUp);
        }
    }
}

impl<M: Mailbox> RealTakers<M> {
    /// Asks for a permission in the browser and waits for the end of that. The technical words when it was refused by somebody else than the
    /// user.
    async fn permit(
        &self,
        account: AccountId,
        permission: Asked,
        window: ParentWindow,
    ) -> Option<String> {
        let (answer, answered) = oneshot::channel();
        let _ = self.accounts.send(accounts::Input::AllowImport {
            account,
            permission,
            window,
            answer,
        });
        let mut question = Question(Some(self.accounts.clone()));
        let answered = answered.await;
        question.0 = None;
        answered.ok().flatten()
    }

    async fn ask(&self, account: AccountId) -> Result<Can, Fault> {
        let way = self.way(account)?;
        let putting = match way.putting().await {
            Ok(putting) => putting,
            Err(fault) if fault.kind == ErrorKind::PermissionMissing => {
                return Ok(Can::Permission(facts_of(&NOT_ASKED)));
            }
            Err(fault) => return Err(fault),
        };
        match way.told(putting.permission().await).await {
            Ok(Permission::Granted) => Ok(Can::Yes(facts_of(&way.facts(None).await?))),
            Ok(Permission::Refused(details)) => Ok(Can::Blocked(details)),
            // It was taken back at Microsoft, which is found out only now.
            Ok(Permission::Missing)
            | Err(Fault {
                kind: ErrorKind::PermissionMissing,
                ..
            }) => Ok(Can::Permission(facts_of(&NOT_ASKED))),
            Err(fault) => Err(fault),
        }
    }
}

/// What Microsoft's mail server takes, before the user lets my-mail ask it.
const NOT_ASKED: PutFacts = PutFacts {
    largest: None,
    a_day: None,
    separator: Some('/'),
    senders: 1,
    search_lags: false,
    names_messages: true,
    can_delete: true,
    keeps_labels: false,
    date_from_header: false,
};

impl<M: Mailbox> Takers for RealTakers<M> {
    type Way = ToProvider<M>;

    async fn can(&self, account: AccountId) -> Can {
        let asked = self.ask(account).await;
        asked.unwrap_or_else(|fault| Can::NotNow(not_now(fault.kind)))
    }

    async fn allow(&self, account: AccountId, window: ParentWindow) -> Can {
        match self.permit(account, Asked::OldMail, window).await {
            Some(details) => Can::Blocked(details),
            // Allowed or not: that is seen by asking.
            None => self.can(account).await,
        }
    }

    async fn allow_contacts(&self, account: AccountId, window: ParentWindow) -> Option<String> {
        self.permit(account, Asked::Contacts, window).await
    }

    fn way(&self, account: AccountId) -> Result<ToProvider<M>, Fault> {
        let mailbox = {
            let mailboxes = self.mailboxes.borrow();
            let own = mailboxes.iter().find(|(own, _)| *own == account);
            own.map(|(_, mailbox)| mailbox.clone())
        };
        // Not here now: it is being removed, or signed in to again.
        let mailbox = mailbox.ok_or(ErrorKind::Cancelled)?;
        let client = self.clients.mailbox(account, &mailbox)?;
        Ok(ToProvider::new(
            client,
            mailbox,
            account,
            self.store.clone(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use my_mail_graph::GraphConfig;

    use super::*;
    use crate::reading::tests::Tokens;

    /// Microsoft's side is tested with the accounts (`accounts/tests/old_mail.rs`).
    #[tokio::test]
    async fn an_account_that_went_can_not_be_asked_now() {
        let (here, gone) = (AccountId::random(), AccountId::random());
        let directory = tempfile::tempdir().unwrap();
        let (_mailboxes, all) = watch::channel(vec![(here, Tokens::default())]);
        let (accounts, asked) = mpsc::unbounded_channel();
        drop(asked);
        let store = Store::open(directory.path()).await.unwrap();
        let takers = RealTakers {
            clients: Clients::new(GraphConfig::default(), store.clone()),
            store,
            mailboxes: all,
            accounts,
        };
        // Its row is gone from the store, or all of it.
        for account in [here, gone] {
            assert_eq!(
                takers.can(account).await,
                Can::NotNow(ImportNotNow::NoAnswer)
            );
            let after = takers.allow(account, ParentWindow::none()).await;
            assert_eq!(after, Can::NotNow(ImportNotNow::NoAnswer));
        }
        let way = takers.way(here).unwrap();
        assert!(way.has_own_ids() && !way.labels_are_folders());
        let fault = way.facts(None).await.unwrap_err();
        assert_eq!(fault.kind, ErrorKind::Cancelled);
        assert!(
            takers
                .way(gone)
                .is_err_and(|fault| fault.kind == ErrorKind::Cancelled)
        );
    }

    #[test]
    fn why_an_account_cannot_be_asked_is_told() {
        assert_eq!(not_now(ErrorKind::Offline), ImportNotNow::Offline);
        assert_eq!(not_now(ErrorKind::SignInAgain), ImportNotNow::SignIn);
        for kind in [ErrorKind::ServiceUnavailable, ErrorKind::Throttled] {
            assert_eq!(not_now(kind), ImportNotNow::NoAnswer);
        }
    }

    #[test]
    fn a_server_without_a_limit_has_ours() {
        let facts = PutFacts {
            largest: None,
            a_day: Some(5),
            separator: Some('.'),
            senders: 1,
            search_lags: false,
            names_messages: true,
            can_delete: true,
            keeps_labels: true,
            date_from_header: false,
        };
        let own = facts_of(&facts);
        assert_eq!((own.message, own.a_day, own.room), (LARGEST, Some(5), None));
        assert_eq!(own.rules.separator, Some('.'));
        assert!(own.can_take_out);
        let small = PutFacts {
            largest: Some(9),
            names_messages: false,
            ..facts
        };
        let own = facts_of(&small);
        assert_eq!((own.message, own.can_take_out), (9, false));
    }
}
