//! Work that overlaps: a refresh still running when a new sign-in is saved, a removal while a
//! sign-in is being saved or held, an account added again while its removal is being finished,
//! and quitting while the keyring never answers.

use std::sync::Arc;
use std::time::{Duration, Instant};

use my_mail_auth::CredentialStoreError;

use super::support::{Bench, Op, Person, failed};
use crate::accounts::tokens::TokenError;
use crate::accounts::{AccountSummary, ParentWindow, SignInFailure, SignInState, SignInTarget};
use crate::{Command, Event};

fn ours() -> Command {
    Command::StartSignIn {
        attempt: crate::SignInAttempt::default(),
        target: SignInTarget::Ours,
        window: ParentWindow::none(),
    }
}

fn again(account: &AccountSummary) -> Command {
    Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: account.id,
        window: ParentWindow::none(),
    }
}

fn is_waiting(state: &SignInState) -> bool {
    matches!(state, SignInState::WaitingForBrowser { .. })
}

/// Removes `account` and takes the three events that say so.
async fn remove(bench: &mut Bench, account: &AccountSummary, left: usize) {
    bench.send(Command::RemoveAccount {
        account: account.id,
    });
    assert_eq!(bench.list().await.len(), left);
    bench.count(left).await;
    assert!(matches!(bench.next().await, Event::AccountRemoved(_)));
}

/// Waits until the fake platform has been asked for `count` refreshes.
async fn refreshes_asked(bench: &Bench, count: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while bench.platform.refreshes_asked().await < count {
        assert!(Instant::now() < deadline, "the refresh was asked in time");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn a_refresh_still_running_cannot_overwrite_a_new_sign_in() {
    // An account whose token service reads the keyring (as after a restart).
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let account = bench.add(&person).await;
    let mut bench = bench.restart().await;

    // The old service refreshes; Microsoft takes its time to answer.
    bench.platform.refreshes_after(Duration::from_millis(600));
    let old = bench.tokens(account.id);
    let refresh = tokio::spawn(async move { old.access_token().await });
    refreshes_asked(&bench, 1).await;
    // Meanwhile the account signs in again, and its save waits inside the keyring lock.
    let gate = bench.vault.hold(Op::Save);
    bench.send(again(&account));
    assert!(is_waiting(&bench.state().await));
    assert_eq!(bench.state().await, SignInState::Finishing);
    // The refresh's answer comes (a rotated token): the caller has its access token at once,
    // and the session's quiet save of the rotated token queues for the lock behind the sign-in.
    let token = refresh.await.unwrap().unwrap();
    assert_eq!(token.expose_secret(), "FAKE-ACCESS-TOKEN-2");
    tokio::time::sleep(Duration::from_millis(200)).await;
    gate.send(()).unwrap();
    assert_eq!(bench.list().await.len(), 1);
    assert!(matches!(bench.state().await, SignInState::SignedIn { .. }));
    // The quiet save got the lock after the sign-in and found its service retired: the keyring
    // holds the new sign-in's token.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-3")
    );
    assert!(!bench.vault.calls().contains(&Op::SaveQuietly));
    // The account's service now is the new sign-in's: no refresh needed.
    let fresh = bench.tokens(account.id).access_token().await.unwrap();
    assert_eq!(fresh.expose_secret(), "FAKE-ACCESS-TOKEN-3");
    assert_eq!(bench.platform.refreshes_asked().await, 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_sign_in_again_that_fails_to_save_leaves_a_working_service() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let account = bench.add(&person).await;
    let mut bench = bench.restart().await;
    let old = bench.tokens(account.id);
    bench.vault.fail(Op::Save, failed());
    bench.send(again(&account));
    assert!(is_waiting(&bench.state().await));
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    assert!(matches!(
        bench.state().await,
        SignInState::Failed(SignInFailure::Local { .. })
    ));
    // The service retired for the save is replaced by one that reads the keyring.
    assert!(matches!(old.access_token().await, Err(TokenError::Retired)));
    let token = bench.tokens(account.id).access_token().await.unwrap();
    assert_eq!(token.expose_secret(), "FAKE-ACCESS-TOKEN-3");
    // The session saves the rotated token in the background.
    let deadline = Instant::now() + Duration::from_secs(10);
    while bench.vault.token(&person.key()).as_deref() != Some("FAKE-REFRESH-TOKEN-3") {
        assert!(
            Instant::now() < deadline,
            "the refresh's rotated token is saved"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    bench.stop().await;
}

#[tokio::test]
async fn a_refresh_of_a_replaced_account_cannot_overwrite_its_replacement() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let account = bench.add(&person).await;
    let mut bench = bench.restart().await;
    let old = bench.tokens(account.id);
    // The old account refreshes slowly.
    bench.platform.refreshes_after(Duration::from_millis(600));
    let refresh = tokio::spawn(async move { old.access_token().await });
    refreshes_asked(&bench, 1).await;
    // Meanwhile it is removed and added again with another registration, which replaces it.
    remove(&mut bench, &account, 0).await;
    let gate = bench.vault.hold(Op::Delete);
    bench.send(Command::StartSignIn {
        attempt: crate::SignInAttempt::default(),
        target: SignInTarget::Organisation {
            client_id: super::support::OTHER_CLIENT.to_owned(),
            tenant: super::support::TENANT.to_owned(),
        },
        window: ParentWindow::none(),
    });
    assert!(is_waiting(&bench.state().await));
    assert_eq!(bench.state().await, SignInState::Finishing);
    // The refresh answers while the replacement holds the lock; its quiet save queues for it.
    let _ = refresh.await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    gate.send(()).unwrap();
    assert_eq!(bench.list().await.len(), 1);
    bench.count(1).await;
    let SignInState::SignedIn { account: new } = bench.state().await else {
        panic!("not signed in");
    };
    assert_ne!(new.id, account.id);
    // The replacement's token is the one kept.
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-3")
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!bench.vault.calls().contains(&Op::SaveQuietly));
    bench.stop().await;
}

#[tokio::test]
async fn an_account_removed_while_its_sign_in_is_saved_is_gone() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let account = bench.add(&person).await;

    // Removed before the save reaches it: nothing is written for it.
    let writes = Arc::clone(&bench.shared.writes);
    let lock = writes.lock().await;
    bench.send(again(&account));
    assert!(is_waiting(&bench.state().await));
    assert_eq!(bench.state().await, SignInState::Finishing);
    remove(&mut bench, &account, 0).await;
    drop(lock);
    assert_eq!(bench.list().await.len(), 0);
    assert_eq!(
        bench.state().await,
        SignInState::Failed(SignInFailure::AccountGone)
    );
    assert_eq!(bench.vault.calls(), [Op::Save], "only the first sign-in's");

    // Removed while the save runs: the save ends, the account stays removed, and finishing the
    // removal deletes the new token.
    bench.send(Command::UndoRemoveAccount {
        account: account.id,
    });
    assert_eq!(bench.list().await.len(), 1);
    bench.count(1).await;
    let gate = bench.vault.hold(Op::Save);
    bench.send(again(&account));
    assert!(is_waiting(&bench.state().await));
    assert_eq!(bench.state().await, SignInState::Finishing);
    remove(&mut bench, &account, 0).await;
    gate.send(()).unwrap();
    assert_eq!(bench.list().await.len(), 0);
    assert_eq!(
        bench.state().await,
        SignInState::Failed(SignInFailure::AccountGone)
    );
    assert!(bench.shared.tokens(account.id).is_none());
    bench.send(Command::FinishRemovingAccount {
        account: account.id,
    });
    bench.quiet().await;
    assert_eq!(bench.rows().await.len(), 0);
    assert_eq!(bench.vault.keys().len(), 0);
    bench.stop().await;
}

#[tokio::test]
async fn an_account_removed_while_its_sign_in_is_held_ends_the_sign_in() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::work(1)).await;
    bench.vault.fail(Op::Save, CredentialStoreError::Locked);
    bench.send(again(&account));
    assert!(is_waiting(&bench.state().await));
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(bench.state().await, SignInState::KeyringLocked);
    remove(&mut bench, &account, 0).await;
    assert_eq!(
        bench.state().await,
        SignInState::Failed(SignInFailure::AccountGone)
    );
    // Continue has nothing left to save.
    bench.send(Command::ContinueSignIn);
    bench.quiet().await;
    assert_eq!(
        bench
            .vault
            .calls()
            .iter()
            .filter(|op| **op == Op::Save)
            .count(),
        2,
        "the first sign-in's and the held one's single try"
    );
    bench.stop().await;
}

#[tokio::test]
async fn adding_back_while_a_removal_is_finished_and_fails_replaces_the_hidden_row() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let old = bench.add(&person).await;
    remove(&mut bench, &old, 0).await;
    // Finishing the removal waits in the keyring, then fails.
    bench.vault.fail(Op::Delete, failed());
    let gate = bench.vault.hold(Op::Delete);
    bench.send(Command::FinishRemovingAccount { account: old.id });
    // The same person is added again meanwhile: its sign-in waits for the removal.
    bench.send(ours());
    assert!(is_waiting(&bench.state().await));
    assert_eq!(bench.state().await, SignInState::Finishing);
    gate.send(()).unwrap();
    // The removal reports its failure; the sign-in then finds the hidden row and replaces it.
    let mut signed_in = None;
    let mut problem = false;
    while signed_in.is_none() {
        match bench.next().await {
            Event::AccountsProblem(report) => {
                assert_eq!(report.account.id, old.id);
                problem = true;
            }
            Event::SignIn {
                state: SignInState::SignedIn { account },
                ..
            } => signed_in = Some(account),
            Event::Accounts(_) | Event::Status(_) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
    assert!(problem, "the failed removal was reported");
    let new = signed_in.unwrap();
    assert_ne!(new.id, old.id);
    let rows = bench.rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, new.id);
    assert!(!rows[0].removal_pending);
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-2")
    );
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn quitting_waits_three_seconds_for_a_keyring_that_never_answers() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let account = bench.add(&person).await;
    remove(&mut bench, &account, 0).await;
    // The keyring never answers the delete (the gate is kept, never used).
    let _never = bench.vault.hold(Op::Delete);
    let started = Instant::now();
    let (dir, vault, platform) = bench.stop().await;
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(2900) && took < Duration::from_secs(6),
        "quitting took {took:?}"
    );
    // The removal is left for the next start, which finishes it.
    let mut bench = Bench::start_over(dir, vault, Some(platform)).await;
    assert_eq!(bench.initial.len(), 0);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !bench.rows().await.is_empty() {
        assert!(
            Instant::now() < deadline,
            "the leftover was finished in time"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(bench.vault.keys().len(), 0);
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn quitting_while_a_sign_in_waits_for_the_keyring_leaves_nothing_half_added() {
    let mut bench = Bench::start().await;
    let _never = bench.vault.hold(Op::Save);
    bench.send(ours());
    assert!(is_waiting(&bench.state().await));
    assert_eq!(bench.state().await, SignInState::Finishing);
    // The hidden row is written before the keyring is asked.
    let deadline = Instant::now() + Duration::from_secs(10);
    while bench.rows().await.is_empty() {
        assert!(
            Instant::now() < deadline,
            "the hidden row was written in time"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let started = Instant::now();
    let (dir, vault, platform) = bench.stop().await;
    let took = started.elapsed();
    assert!(
        took >= Duration::from_millis(2900) && took < Duration::from_secs(6),
        "quitting took {took:?}"
    );
    let bench = Bench::start_over(dir, vault, Some(platform)).await;
    assert_eq!(
        bench.initial.len(),
        0,
        "the half-added account is not shown"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while !bench.rows().await.is_empty() {
        assert!(
            Instant::now() < deadline,
            "the half-added row was removed in time"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(bench.vault.keys().len(), 0);
    bench.stop().await;
}
