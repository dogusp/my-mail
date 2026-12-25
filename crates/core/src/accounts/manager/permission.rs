//! What the accounts allowed, and asking for more ([`super::super::permission`]).

use std::sync::PoisonError;

use my_mail_auth::{IMAP_PERMISSION, SCOPES, is_granted};
use my_mail_gmail::sign_in::scope::{GMAIL_SETTINGS, GrantedScopes};
use my_mail_google::Feature;
use my_mail_graph::{CONTACTS_PERMISSION, DIRECTORY_PERMISSION, SHARED_CALENDARS_PERMISSION};
use my_mail_model::{
    Account, AccountId, AccountKind, Capabilities, Identity, MailAccess, Permissions,
};
use my_mail_store::StoreError;
use tokio::sync::oneshot;

use super::super::permission::{
    AccountPermissions, Permission, PermissionCommand, PermissionState,
};
use super::super::ports::{Browser, Records, Vault};
use super::super::tokens::Shared;
use super::super::view::{ParentWindow, SignInAttempt, SignInFailure, SignInState};
use super::Manager;
use crate::{Command, Event};

/// What Microsoft is asked for only when it is used.
const FURTHER: [&str; 3] = [
    CONTACTS_PERMISSION,
    SHARED_CALENDARS_PERMISSION,
    DIRECTORY_PERMISSION,
];

/// Those of [`FURTHER`] that were granted, and the one for old mail, which has access tokens of its own.
fn further_of(granted: &Permissions) -> Vec<String> {
    let granted: Vec<&str> = granted.iter().collect();
    FURTHER
        .iter()
        .chain([&IMAP_PERMISSION])
        .filter(|scope| is_granted(&granted, scope))
        .map(|scope| (*scope).to_owned())
        .collect()
}

/// What Microsoft's permission for this is called; `None` when every account gave it at its sign-in.
const fn at_microsoft(permission: Permission) -> Option<&'static str> {
    match permission {
        Permission::Calendars
        | Permission::MailSettings
        | Permission::OwnCalendars
        | Permission::CalendarSettings => None,
        Permission::Contacts => Some(CONTACTS_PERMISSION),
        Permission::SharedCalendars => Some(SHARED_CALENDARS_PERMISSION),
        Permission::Directory => Some(DIRECTORY_PERMISSION),
        Permission::OldMail => Some(IMAP_PERMISSION),
    }
}

/// The same at Google; `None` for the mail and its settings, which every sign-in asks for.
pub(super) const fn at_google(permission: Permission) -> Option<Feature> {
    Some(match permission {
        Permission::Calendars => Feature::Calendar,
        Permission::Contacts => Feature::Contacts,
        Permission::MailSettings | Permission::OldMail => return None,
        Permission::SharedCalendars => Feature::CalendarList,
        Permission::OwnCalendars => Feature::OwnCalendars,
        Permission::CalendarSettings => Feature::CalendarSettings,
        Permission::Directory => Feature::Directory,
    })
}

/// How it stands with a permission of an account that granted these.
pub(crate) fn state(
    account: &Account,
    granted: &Permissions,
    permission: Permission,
) -> PermissionState {
    let of = |is_allowed: bool| {
        if is_allowed {
            PermissionState::Allowed
        } else {
            PermissionState::Needed
        }
    };
    let kind = account.kind();
    match &account.identity {
        Identity::Mailbox(_) => PermissionState::NotOffered,
        Identity::Microsoft(_) => {
            let work_only = matches!(
                permission,
                Permission::SharedCalendars | Permission::Directory
            );
            if work_only && kind == AccountKind::Personal {
                return PermissionState::NotOffered;
            }
            let granted: Vec<&str> = granted.iter().collect();
            of(at_microsoft(permission).is_none_or(|scope| is_granted(&granted, scope)))
        }
        Identity::Google(_) => {
            if permission == Permission::Directory && kind == AccountKind::Gmail {
                return PermissionState::NotOffered;
            }
            if permission == Permission::OldMail {
                // Whoever may change the mail there may put some in.
                return PermissionState::Allowed;
            }
            let granted = GrantedScopes::new(&granted.to_line());
            of(at_google(permission).map_or_else(
                || granted.has(GMAIL_SETTINGS),
                |feature| feature.is_granted(&granted),
            ))
        }
    }
}

/// Notes what Microsoft granted with a new sign-in. The further permissions that were known stay: such a sign-in doesn't ask
/// for them, so its answer needn't name them. One that was taken back shows at the next refresh.
pub(super) async fn note_granted<R: Records>(
    records: &R,
    id: AccountId,
    granted: &[String],
) -> Result<(), StoreError> {
    let before = records.permissions(id).await?;
    let mut now = granted.join(" ");
    for scope in further_of(&before) {
        if !is_granted(granted, &scope) {
            now.push(' ');
            now.push_str(&scope);
        }
    }
    let now = Permissions::new(&now);
    if now == before {
        return Ok(());
    }
    let can = Capabilities::of(MailAccess::Graph);
    records.set_granted(id, now, can).await
}

impl<R: Records, V: Vault, B: Browser> Manager<R, V, B> {
    /// Reads what every account allowed that nobody has read yet.
    pub(crate) async fn learn_permissions(&mut self) {
        let accounts = &self.accounts;
        self.granted
            .retain(|id, _| accounts.iter().any(|account| account.id == *id));
        let unknown: Vec<AccountId> = accounts
            .iter()
            .filter(|account| !matches!(account.identity, Identity::Mailbox(_)))
            .map(|account| account.id)
            .filter(|id| !self.granted.contains_key(id))
            .collect();
        for id in unknown {
            self.learn_granted(id).await;
        }
    }

    /// Reads what an account allowed. `false` when it is as it was.
    async fn learn_granted(&mut self, id: AccountId) -> bool {
        let granted = match self.records.permissions(id).await {
            Ok(granted) => granted,
            Err(error) => {
                tracing::warn!(%error, "what an account allowed cannot be read");
                return false;
            }
        };
        self.shared.set_further(id, further_of(&granted));
        self.granted.insert(id, granted.clone()) != Some(granted)
    }

    /// After a sign-in: what it allowed is used from now on, and told when it is something else than before.
    pub(super) async fn granted_anew(&mut self, id: AccountId) {
        if self.learn_granted(id).await {
            self.tell_permissions(id);
        }
    }

    pub(super) async fn permission(&mut self, command: PermissionCommand) {
        match command {
            PermissionCommand::Show { account } => self.tell_permissions(account),
            PermissionCommand::ForgetOldMail { account } => {
                if self.visible(account).is_some() {
                    self.take_back(account, &[IMAP_PERMISSION]).await;
                }
            }
            PermissionCommand::Allow {
                attempt,
                account,
                permission,
                window,
            } => {
                self.allow(attempt, account, permission, window, true).await;
            }
        }
    }

    fn tell_permissions(&self, id: AccountId) {
        if let Some(permissions) = self.permissions_of(id) {
            self.events.emit(Event::Permissions(permissions));
        }
    }

    fn permissions_of(&self, id: AccountId) -> Option<AccountPermissions> {
        let account = self.visible(id)?;
        let unknown = Permissions::default();
        let granted = self.granted.get(&id).unwrap_or(&unknown);
        Some(AccountPermissions::new(id, |one| {
            state(account, granted, one)
        }))
    }

    /// Asks for one more in the browser. `retry` arms the repetition when Microsoft can't be reached.
    pub(super) async fn allow(
        &mut self,
        attempt: SignInAttempt,
        id: AccountId,
        permission: Permission,
        window: ParentWindow,
        retry: bool,
    ) {
        let Some(known) = self.permissions_of(id) else {
            self.attempt = attempt;
            self.stop_flow();
            self.sign_in_state(SignInState::Failed(SignInFailure::AccountGone));
            return;
        };
        if known.state(permission) != PermissionState::Needed {
            self.tell_permissions(id);
            return;
        }
        self.attempt = attempt;
        let is_google = self
            .visible(id)
            .is_some_and(|account| matches!(account.identity, Identity::Google(_)));
        if is_google {
            self.open_google(id, Some(window), at_google(permission));
            return;
        }
        let mut further = self.granted.get(&id).map(further_of).unwrap_or_default();
        further.extend(at_microsoft(permission).map(str::to_owned));
        let command = Command::Permission(PermissionCommand::Allow {
            attempt,
            account: id,
            permission,
            window: window.clone(),
        });
        self.known_sign_in(id, further, window, retry.then_some(command))
            .await;
    }

    /// Asks for what an import needs, which waits for the `answer`.
    pub(super) async fn allow_import(
        &mut self,
        id: AccountId,
        permission: Permission,
        window: ParentWindow,
        answer: oneshot::Sender<Option<String>>,
    ) {
        let attempt = SignInAttempt::next();
        self.import = Some((attempt, answer));
        // The import has its own "Try again".
        self.allow(attempt, id, permission, window, false).await;
        let known = self.permissions_of(id);
        if known.is_none_or(|known| known.state(permission) != PermissionState::Needed) {
            self.answer_import(&SignInState::Idle);
        }
    }

    /// Tells the import that waits for it that the sign-in ended, if this is an end.
    pub(super) fn answer_import(&mut self, state: &SignInState) {
        let refused = match state {
            SignInState::WaitingForBrowser { .. }
            | SignInState::BrowserNotOpened { .. }
            | SignInState::Finishing
            | SignInState::KeyringLocked => return,
            SignInState::Failed(
                SignInFailure::Blocked { details, .. }
                | SignInFailure::AdminApprovalNeeded { details, .. },
            ) => Some(details.clone()),
            SignInState::Idle
            | SignInState::SignedIn { .. }
            | SignInState::NoKeyring
            | SignInState::Failed(_) => None,
        };
        if let Some((_, answer)) = self.import.take() {
            let _ = answer.send(refused);
        }
    }

    /// The import no longer wants it: the browser isn't waited for either, unless it is there for something else.
    pub(super) fn import_given_up(&mut self) {
        if let Some((attempt, _)) = self.import.take_if(|(_, answer)| answer.is_closed()) {
            self.cancel_sign_in(attempt);
        }
    }

    /// Microsoft no longer gives an account its further permissions: they are asked for again when they are used.
    pub(super) async fn further_refused(&mut self, id: AccountId) {
        let service = self.shared.tokens(id);
        if !service.is_some_and(|one| one.is_alive() && one.is_further_refused()) {
            // It has signed in anew meanwhile.
            return;
        }
        // Which of them it was Microsoft doesn't say. The one for old mail is asked for by itself.
        self.take_back(id, &FURTHER).await;
    }

    /// Microsoft no longer lets old mail be brought in; everything else goes on.
    pub(super) async fn old_mail_refused(&mut self, id: AccountId) {
        let service = self.shared.tokens(id);
        if service.is_some_and(|one| one.is_alive() && one.is_old_mail_refused()) {
            self.take_back(id, &[IMAP_PERMISSION]).await;
        }
    }

    /// Notes that an account doesn't allow these any more.
    async fn take_back(&mut self, id: AccountId, gone: &[&str]) {
        let Some(granted) = self.granted.get(&id) else {
            return;
        };
        let left: Vec<&str> = granted
            .iter()
            .filter(|one| !gone.iter().any(|scope| is_granted(&[one], scope)))
            .collect();
        if left.len() == granted.iter().count() {
            return;
        }
        // An empty list would say that nobody knows.
        let left = if left.is_empty() {
            SCOPES.join(" ")
        } else {
            left.join(" ")
        };
        let can = Capabilities::of(MailAccess::Graph);
        if let Err(error) = self
            .records
            .set_granted(id, Permissions::new(&left), can)
            .await
        {
            tracing::warn!(%error, "permissions that were taken back stay noted; the next refresh finds out again");
            return;
        }
        self.granted_anew(id).await;
    }
}

impl<V> Shared<V> {
    /// What an account's access tokens carry beside what all of them do.
    fn set_further(&self, id: AccountId, further: Vec<String>) {
        self.further
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, further);
    }

    /// Whether an account at Microsoft allowed that old mail is brought in.
    pub(crate) fn may_bring_old_mail(&self, id: AccountId) -> bool {
        self.further(id).iter().any(|one| one == IMAP_PERMISSION)
    }

    pub(crate) fn further(&self, id: AccountId) -> Vec<String> {
        self.further
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&id)
            .cloned()
            .unwrap_or_default()
    }
}
