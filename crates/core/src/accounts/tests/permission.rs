//! What an account allows beyond its mail: asked for once, in the browser, when it is first used, and never at the cost of
//! the mail.

use my_mail_model::{AccountId, Permissions};
use url::Url;

use super::support::{Bench, Person, Refresh, Visit, error_body};
use crate::accounts::{
    AccountPermissions, Permission, PermissionCommand, PermissionState, SignInFailure, SignInState,
};
use crate::{Command, Event, ParentWindow};

const CONTACTS: &str = "Contacts.ReadWrite";
const SHARED: &str = "Calendars.ReadWrite.Shared";

pub(super) fn allow(bench: &Bench, account: AccountId, permission: Permission) {
    bench.send(Command::Permission(PermissionCommand::Allow {
        attempt: crate::SignInAttempt::default(),
        account,
        permission,
        window: ParentWindow::none(),
    }));
}

/// What the account allows now.
pub(super) async fn shown(bench: &mut Bench, account: AccountId) -> AccountPermissions {
    bench.permissions();
    bench.send(Command::Permission(PermissionCommand::Show { account }));
    bench.permission_told().await
}

pub(super) fn of(permissions: &AccountPermissions, wanted: PermissionState) -> Vec<Permission> {
    let mut all = Permission::ALL.to_vec();
    all.retain(|one| permissions.state(*one) == wanted);
    all
}

/// The scopes the browser was sent to ask for beside those of every account.
pub(super) fn further(state: SignInState) -> (Vec<String>, Url) {
    let SignInState::WaitingForBrowser { url } = state else {
        panic!("expected the browser, got {state:?}");
    };
    let url: Url = url.parse().unwrap();
    let scope = url.query_pairs().find(|(name, _)| name == "scope");
    let scope = scope.unwrap().1.into_owned();
    let mut asked: Vec<String> = scope.split(' ').map(str::to_owned).collect();
    for base in my_mail_auth::SCOPES {
        assert!(asked.iter().any(|one| one == base), "{base}");
    }
    asked.retain(|one| !my_mail_auth::SCOPES.contains(&one.as_str()));
    (asked, url)
}

/// Asks for it, and the user says yes; what was asked for beside the usual.
pub(super) async fn allowed(
    bench: &mut Bench,
    account: AccountId,
    permission: Permission,
) -> Vec<String> {
    bench.permissions();
    allow(bench, account, permission);
    let (asked, url) = further(bench.state().await);
    assert!(url.query_pairs().any(|(name, _)| name == "login_hint"));
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    // Told before the end, so that whoever waits for the end knows.
    let told = bench.permissions();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].state(permission), PermissionState::Allowed);
    assert!(matches!(bench.state().await, SignInState::SignedIn { .. }));
    asked
}

/// The further scopes of every refresh so far.
async fn refreshed_for(bench: &Bench) -> Vec<String> {
    let requests = bench.platform.token_requests().await;
    requests
        .iter()
        .filter(|form| form["grant_type"] == "refresh_token")
        .map(|form| {
            let mut asked: Vec<&str> = form["scope"].split(' ').collect();
            asked.retain(|one| !my_mail_auth::SCOPES.contains(one));
            asked.join(" ")
        })
        .collect()
}

#[tokio::test]
async fn an_account_is_not_asked_for_what_it_does_not_use() {
    let mut bench = Bench::start().await;
    bench.platform.signs_in(&Person::work(1));
    bench.send(Command::StartSignIn {
        attempt: crate::SignInAttempt::default(),
        target: crate::SignInTarget::Ours,
        window: ParentWindow::none(),
    });
    assert_eq!(further(bench.state().await).0, Vec::<String>::new());
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    bench.count(1).await;
    let SignInState::SignedIn { account } = bench.state().await else {
        panic!("not signed in");
    };
    let now = shown(&mut bench, account.id).await;
    assert_eq!(now.account, account.id);
    assert_eq!(
        of(&now, PermissionState::Needed),
        [
            Permission::Contacts,
            Permission::SharedCalendars,
            Permission::Directory,
            Permission::OldMail
        ]
    );
    assert_eq!(of(&now, PermissionState::NotOffered), []);
    let personal = bench.add(&Person::personal(2)).await.id;
    let now = shown(&mut bench, personal).await;
    assert_eq!(
        of(&now, PermissionState::Needed),
        [Permission::Contacts, Permission::OldMail]
    );
    assert_eq!(
        of(&now, PermissionState::NotOffered),
        [Permission::SharedCalendars, Permission::Directory]
    );
    // Nothing opens for what isn't there, or is there already.
    for permission in [Permission::Directory, Permission::Calendars] {
        allow(&bench, personal, permission);
        bench.quiet().await;
        assert_eq!(bench.permissions(), std::slice::from_ref(&now));
    }
    // One that is gone.
    let gone = AccountId::random();
    bench.send(Command::Permission(PermissionCommand::Show {
        account: gone,
    }));
    allow(&bench, gone, Permission::Contacts);
    let end = bench.state().await;
    assert_eq!(end, SignInState::Failed(SignInFailure::AccountGone));
    assert_eq!(bench.permissions(), []);
    bench.stop().await;
}

#[tokio::test]
async fn what_was_allowed_stays_and_every_new_token_has_it() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::work(1)).await.id;
    assert_eq!(
        allowed(&mut bench, account, Permission::Contacts).await,
        [CONTACTS]
    );
    // The token of the sign-in has it.
    bench.tokens(account).access_token().await.unwrap();
    assert_eq!(refreshed_for(&bench).await, Vec::<String>::new());
    let asked = allowed(&mut bench, account, Permission::SharedCalendars).await;
    assert_eq!(asked, [CONTACTS, SHARED]);
    let mut bench = bench.restart().await;
    bench.tokens(account).access_token().await.unwrap();
    assert_eq!(
        refreshed_for(&bench).await,
        [format!("{CONTACTS} {SHARED}")]
    );
    let now = shown(&mut bench, account).await;
    assert_eq!(
        of(&now, PermissionState::Needed),
        [Permission::Directory, Permission::OldMail]
    );
    bench.stop().await;
}

#[tokio::test]
async fn signing_in_again_asks_for_the_mail_alone_and_loses_nothing() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::work(1)).await.id;
    allowed(&mut bench, account, Permission::Contacts).await;
    bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account,
        window: ParentWindow::none(),
    });
    assert_eq!(further(bench.state().await).0, Vec::<String>::new());
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    assert!(matches!(bench.state().await, SignInState::SignedIn { .. }));
    let now = shown(&mut bench, account).await;
    assert_eq!(now.state(Permission::Contacts), PermissionState::Allowed);
    // The token of this sign-in lacks it, so it is replaced before anybody has it.
    bench.tokens(account).access_token().await.unwrap();
    assert_eq!(refreshed_for(&bench).await, [CONTACTS]);
    bench.stop().await;
}

#[tokio::test]
async fn a_no_and_an_administrator_leave_the_account_as_it_was() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::work(1)).await.id;
    let before = bench.vault.token(&Person::work(1).key());
    bench.browser.will(&[Visit::Deny]);
    allow(&bench, account, Permission::Directory);
    assert_eq!(further(bench.state().await).0, ["User.ReadBasic.All"]);
    let end = bench.state().await;
    assert_eq!(end, SignInState::Failed(SignInFailure::Cancelled));

    let text = "Needs administrator approval.";
    let body = error_body("invalid_grant", 90094, text);
    bench.platform.refuses_code(400, body);
    allow(&bench, account, Permission::Directory);
    further(bench.state().await);
    let end = bench.state().await;
    let SignInState::Failed(SignInFailure::AdminApprovalNeeded { .. }) = end else {
        panic!("expected the administrator, got {end:?}");
    };
    assert_eq!(bench.permissions(), []);
    assert_eq!(bench.vault.token(&Person::work(1).key()), before);
    let now = shown(&mut bench, account).await;
    assert_eq!(now.state(Permission::Directory), PermissionState::Needed);
    bench.tokens(account).access_token().await.unwrap();
    bench.stop().await;
}

#[tokio::test]
async fn what_was_taken_back_is_needed_again_and_the_mail_goes_on() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::work(1)).await.id;
    allowed(&mut bench, account, Permission::Contacts).await;
    let mut bench = bench.restart().await;
    bench.platform.script.lock().unwrap().is_further_taken_back = true;
    let tokens = bench.tokens(account);
    let token = tokens.access_token().await.unwrap();
    let told = bench.permission_told().await;
    assert_eq!(told.state(Permission::Contacts), PermissionState::Needed);
    assert!(!tokens.needs_sign_in());
    tokens.reject(&token).await;
    tokens.access_token().await.unwrap();
    let bench = bench.restart().await;
    bench.tokens(account).access_token().await.unwrap();
    assert_eq!(refreshed_for(&bench).await, [CONTACTS, "", "", ""]);
    let store = &bench.records.store;
    let kept = store.permissions(account).await.unwrap();
    assert!(!kept.is_empty() && !kept.to_line().contains(CONTACTS));
    bench.stop().await;
}

#[tokio::test]
async fn an_account_from_before_is_asked_and_somebody_else_changes_nothing() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::work(1)).await.id;
    // Added before permissions were kept.
    let store = &bench.records.store;
    let none = Permissions::default();
    store.set_permissions(account, none).await.unwrap();
    let mut bench = bench.restart().await;
    bench.platform.signs_in(&Person::work(2));
    allow(&bench, account, Permission::Contacts);
    further(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    let end = bench.state().await;
    let SignInState::Failed(SignInFailure::WrongAccount { .. }) = end else {
        panic!("expected the wrong account, got {end:?}");
    };
    let now = shown(&mut bench, account).await;
    assert_eq!(now.state(Permission::Contacts), PermissionState::Needed);
    bench.platform.signs_in(&Person::work(1));
    allowed(&mut bench, account, Permission::Contacts).await;
    bench.platform.refreshes(Refresh::Refuse);
    bench.stop().await;
}

#[test]
fn only_what_is_among_them_has_a_state() {
    let permissions = AccountPermissions::new(AccountId::random(), |one| match one {
        Permission::Contacts => PermissionState::Needed,
        _ => PermissionState::Allowed,
    });
    assert_eq!(
        of(&permissions, PermissionState::Needed),
        [Permission::Contacts]
    );
    assert_eq!(of(&permissions, PermissionState::Allowed).len(), 7);
}

/// The account's own page at Microsoft, which has no servers to show.
#[tokio::test]
async fn the_page_of_an_account_at_microsoft_has_no_servers() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::work(1)).await.id;
    bench.send(Command::ShowAccount { account });
    let Event::AccountPage { page: Ok(page), .. } = bench.next().await else {
        panic!("expected the page");
    };
    assert_eq!(page.can, my_mail_model::Capabilities::MICROSOFT);
    assert_eq!(page.servers, None);
}
