//! Every account's token service: access tokens in memory, one refresh for many callers, the
//! rotated refresh token saved quietly, and "needs sign-in again" when the refresh token stops
//! working.

use std::time::Duration;

use my_mail_auth::CredentialStoreError;
use my_mail_graph::{AccessTokens, TokenProblem};
use my_mail_model::AccountId;

use super::changing::until;
use super::support::{Bench, Op, Person, Refresh, unavailable};
use crate::accounts::tokens::TokenError;
use crate::accounts::{AccountSummary, ParentWindow, SignInState};
use crate::{Command, Event};

/// A bench with one account whose token service starts from the keyring (as after a restart),
/// so its first access token is a refresh.
async fn restarted() -> (Bench, AccountSummary, Person) {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let account = bench.add(&person).await;
    let bench = bench.restart().await;
    (bench, account, person)
}

#[tokio::test]
async fn many_callers_share_one_refresh_and_the_new_token_is_saved_quietly() {
    let (bench, account, person) = restarted().await;
    let tokens = bench.tokens(account.id);
    let callers: Vec<_> = (0..8)
        .map(|_| {
            let tokens = tokens.clone();
            tokio::spawn(async move { tokens.access_token().await })
        })
        .collect();
    for caller in callers {
        let token = caller.await.unwrap().unwrap();
        assert_eq!(token.expose_secret(), "FAKE-ACCESS-TOKEN-2");
    }
    assert_eq!(bench.platform.refreshes_asked().await, 1);
    let requests = bench.platform.token_requests().await;
    let refresh = requests.last().unwrap();
    assert_eq!(refresh["refresh_token"], "FAKE-REFRESH-TOKEN-1");
    // The access token doesn't wait for the save, which goes on in the background.
    until("the new refresh token is saved", async || {
        bench.vault.token(&person.key()).as_deref() == Some("FAKE-REFRESH-TOKEN-2")
    })
    .await;
    // After the sign-in's own save: one read, one quiet save.
    assert_eq!(bench.vault.calls(), [Op::Save, Op::Load, Op::SaveQuietly]);
    // The token is kept: no further refresh.
    tokens.access_token().await.unwrap();
    assert_eq!(bench.platform.refreshes_asked().await, 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_rejected_token_is_replaced_at_the_next_call() {
    let (bench, account, _) = restarted().await;
    let tokens = bench.tokens(account.id);
    let first = tokens.access_token().await.unwrap();
    tokens.reject(&first).await;
    let second = tokens.access_token().await.unwrap();
    assert_ne!(first.expose_secret(), second.expose_secret());
    assert_eq!(bench.platform.refreshes_asked().await, 2);
    bench.stop().await;
}

#[tokio::test]
async fn a_refused_refresh_token_marks_the_account_once_until_it_signs_in_again() {
    let (mut bench, account, person) = restarted().await;
    bench.platform.refreshes(Refresh::Refuse);
    let tokens = bench.tokens(account.id);
    assert!(matches!(
        tokens.access_token().await,
        Err(TokenError::SignInAgain)
    ));
    let list = bench.list().await;
    assert!(list[0].needs_sign_in);
    assert_eq!(
        list[0],
        AccountSummary {
            needs_sign_in: true,
            ..account.clone()
        }
    );
    // Asked again: no request to Microsoft, no new event.
    assert!(matches!(
        tokens.access_token().await,
        Err(TokenError::SignInAgain)
    ));
    assert_eq!(bench.platform.refreshes_asked().await, 1);
    bench.quiet().await;
    bench.send(Command::QueryAccounts);
    assert!(bench.list().await[0].needs_sign_in);

    // Signing in again clears it with a new token service.
    bench.platform.signs_in(&person);
    bench.platform.refreshes(Refresh::Rotate);
    bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: account.id,
        window: ParentWindow::none(),
    });
    assert!(matches!(
        bench.state().await,
        SignInState::WaitingForBrowser { .. }
    ));
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(bench.list().await, std::slice::from_ref(&account));
    assert_eq!(
        bench.state().await,
        SignInState::SignedIn {
            account: account.clone()
        }
    );
    let fresh = bench.tokens(account.id).access_token().await.unwrap();
    assert_ne!(fresh.expose_secret().len(), 0);
    // The old service is retired.
    assert!(matches!(
        tokens.access_token().await,
        Err(TokenError::Retired)
    ));
    // The mark is not kept anywhere: after a restart the account is fine.
    let bench = bench.restart().await;
    assert!(!bench.initial[0].needs_sign_in);
    bench.stop().await;
}

#[tokio::test]
async fn a_refresh_token_of_someone_else_is_treated_as_refused() {
    let (mut bench, account, person) = restarted().await;
    bench
        .platform
        .issue("FAKE-REFRESH-TOKEN-OTHER", &Person::work(9));
    bench.vault.put(person.key(), "FAKE-REFRESH-TOKEN-OTHER");
    let tokens = bench.tokens(account.id);
    assert!(matches!(
        tokens.access_token().await,
        Err(TokenError::SignInAgain)
    ));
    assert!(bench.list().await[0].needs_sign_in);
    bench.stop().await;
}

#[tokio::test]
async fn no_sign_in_in_the_keyring_needs_a_new_sign_in() {
    for corrupt in [false, true] {
        let (mut bench, account, person) = restarted().await;
        if corrupt {
            bench.vault.fail(Op::Load, CredentialStoreError::Corrupt);
        } else {
            // Someone deleted it in the keyring's own application.
            bench.vault.take(&person.key());
        }
        let tokens = bench.tokens(account.id);
        assert!(matches!(
            tokens.access_token().await,
            Err(TokenError::SignInAgain)
        ));
        assert!(bench.list().await[0].needs_sign_in);
        assert_eq!(bench.platform.refreshes_asked().await, 0);
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_locked_keyring_or_an_unreachable_microsoft_marks_nothing() {
    let (mut bench, account, _) = restarted().await;
    let tokens = bench.tokens(account.id);
    bench.vault.fail(Op::Load, CredentialStoreError::Locked);
    assert!(matches!(
        tokens.access_token().await,
        Err(TokenError::Keyring(CredentialStoreError::Locked))
    ));
    bench.platform.refreshes(Refresh::Unavailable);
    assert!(matches!(
        tokens.access_token().await,
        Err(TokenError::Auth(_))
    ));
    bench.quiet().await;
    assert!(!tokens.needs_sign_in());
    // Once Microsoft answers again, the same service works.
    bench.platform.refreshes(Refresh::Rotate);
    tokens.access_token().await.unwrap();
    bench.stop().await;
}

#[tokio::test]
async fn a_refresh_that_ends_after_the_removal_does_not_bring_the_token_back() {
    let (mut bench, account, person) = restarted().await;
    bench.platform.refreshes_after(Duration::from_millis(600));
    let tokens = bench.tokens(account.id);
    let running = tokio::spawn({
        let tokens = tokens.clone();
        async move { tokens.access_token().await }
    });
    while bench.platform.refreshes_asked().await == 0 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    bench.send(Command::RemoveAccount {
        account: account.id,
    });
    bench.list().await;
    bench.count(0).await;
    assert!(matches!(bench.next().await, Event::AccountRemoved(_)));
    bench.send(Command::FinishRemovingAccount {
        account: account.id,
    });
    bench.quiet().await;
    assert!(bench.vault.token(&person.key()).is_none());
    // The refresh still returns its token to whoever asked, but saves nothing.
    let _ = running.await.unwrap();
    assert!(bench.vault.token(&person.key()).is_none());
    assert!(!bench.vault.calls().contains(&Op::SaveQuietly));
    assert!(matches!(
        tokens.access_token().await,
        Err(TokenError::Retired)
    ));
    bench.stop().await;
}

#[tokio::test]
async fn token_errors_say_what_happened_and_debug_names_no_one() {
    assert_eq!(
        TokenError::SignInAgain.to_string(),
        "the account has to sign in again"
    );
    assert_eq!(
        TokenError::Retired.to_string(),
        "the account was removed or signed in anew"
    );
    assert_eq!(
        TokenError::Keyring(CredentialStoreError::Locked).to_string(),
        "the keyring could not be read"
    );
    let (bench, account, _) = restarted().await;
    let text = format!("{:?}", bench.tokens(account.id));
    assert!(text.starts_with("TokenService"), "{text}");
    assert!(!text.contains("example.com"), "{text}");
    assert!(!text.contains("FAKE"), "{text}");
    bench.stop().await;
}

/// What Microsoft Graph's client is told for each thing that can be wrong.
#[tokio::test]
async fn graph_is_told_what_is_wrong_in_its_own_words() {
    let (bench, account, _) = restarted().await;
    let tokens = bench.tokens(account.id);
    let problem = async || {
        AccessTokens::access_token(&tokens)
            .await
            .unwrap_err()
            .problem()
    };
    bench.vault.fail(Op::Load, CredentialStoreError::Locked);
    assert_eq!(problem().await, TokenProblem::KeyringLocked);
    bench.vault.fail(Op::Load, CredentialStoreError::Dismissed);
    assert_eq!(problem().await, TokenProblem::KeyringLocked);
    bench.vault.fail(Op::Load, unavailable());
    assert_eq!(problem().await, TokenProblem::Other);
    bench.platform.refreshes(Refresh::Unavailable);
    assert_eq!(problem().await, TokenProblem::Other);
    bench.platform.refreshes(Refresh::Rotate);
    let token = AccessTokens::access_token(&tokens).await.unwrap();
    AccessTokens::reject(&tokens, &token).await;
    let next = AccessTokens::access_token(&tokens).await.unwrap();
    assert_ne!(token.expose_secret(), next.expose_secret());
    AccessTokens::reject(&tokens, &next).await;
    bench.platform.refreshes(Refresh::Refuse);
    assert_eq!(problem().await, TokenProblem::SignInAgain);
    // A retired service gives no answer: whoever asks is stopped.
    tokens.retire();
    let silence = tokio::time::timeout(
        Duration::from_millis(50),
        AccessTokens::access_token(&tokens),
    );
    assert!(silence.await.is_err());
    bench.stop().await;
}

#[tokio::test]
async fn a_refusal_by_graph_marks_the_account_and_keeps_what_was_asked_for() {
    let (mut bench, account, _) = restarted().await;
    let tokens = bench.tokens(account.id);
    assert_eq!(tokens.claims(), None);
    tokens.refused(Some("e30=".to_owned()));
    assert!(bench.list().await[0].needs_sign_in);
    // A second refusal without claims forgets nothing and is not told again.
    tokens.refused(None);
    assert_eq!(tokens.claims().as_deref(), Some("e30="));
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn the_mailboxes_follow_the_accounts() {
    let (bench, account, _) = restarted().await;
    let mut mailboxes = bench.shared.mailboxes();
    let first = mailboxes.borrow_and_update().clone();
    assert_eq!(first.len(), 1);
    assert!(first[0].1.is_same(&bench.tokens(account.id)));
    bench.send(Command::RemoveAccount {
        account: account.id,
    });
    mailboxes.changed().await.unwrap();
    assert_eq!(mailboxes.borrow_and_update().len(), 0);
    bench.send(Command::UndoRemoveAccount {
        account: account.id,
    });
    mailboxes.changed().await.unwrap();
    let back = mailboxes.borrow_and_update().clone();
    assert_eq!(back[0].0, account.id);
    assert!(!back[0].1.is_same(&first[0].1), "a new service");
    // What changes nothing about them is not told.
    bench.send(Command::MoveAccount {
        account: account.id,
        position: 0,
    });
    bench.send(Command::RemoveAccount {
        account: AccountId::random(),
    });
    // The manager answers within milliseconds.
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert!(!mailboxes.has_changed().unwrap());
    let shared = std::sync::Arc::clone(&bench.shared);
    bench.stop().await;
    assert_eq!(
        shared.mailboxes().borrow().len(),
        0,
        "nothing is held on to"
    );
}
