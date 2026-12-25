//! A keyring that is locked, or not there, when my-mail starts (`docs/DESIGN.md` §3.48): what is told, that no window of the
//! system comes up unless the user pressed something, and that everything goes on once it is open.

use std::time::Duration;

use my_mail_auth::{Ask, CredentialStoreError, KeyEntry};
use my_mail_graph::{AccessTokens, TokenProblem};
use my_mail_model::AccountId;
use secrecy::ExposeSecret as _;

use super::support::{Bench, Door, FakeVault, Op, Person, Refresh, failed, unavailable};
use crate::accounts::Bus;
use crate::accounts::KeyringState::{Locked, Missing, NewVersion, Open, StillLocked};
use crate::accounts::ports::{Keyring, Vault};
use crate::accounts::tokens::{Seen, TokenError, TokenService};
use crate::accounts::{AccountAction, AccountSummary, LocalProblem, SignInFailure, SignInState};
use crate::{Command, Event, ParentWindow, SignInTarget};

/// A start with these accounts, whose keyring is as `door` says.
async fn started(people: u32, door: Door) -> (Bench, Vec<AccountSummary>) {
    let mut bench = Bench::start().await;
    let mut accounts = Vec::new();
    for number in 1..=people {
        accounts.push(bench.add(&Person::work(number)).await);
    }
    let (dir, vault, platform) = bench.stop().await;
    vault.set_door(door);
    let bench = Bench::start_over(dir, vault, Some(platform)).await;
    (bench, accounts)
}

async fn problem<V: Vault>(tokens: &TokenService<V>) -> TokenProblem {
    let error = AccessTokens::access_token(tokens).await.unwrap_err();
    error.problem()
}

/// Removes an account; its Undo is offered.
async fn remove(bench: &mut Bench, account: AccountId, left: usize) {
    bench.send(Command::RemoveAccount { account });
    assert_eq!(bench.list().await.len(), left);
    bench.count(left).await;
    assert!(matches!(bench.next().await, Event::AccountRemoved(_)));
}

/// Waits until the keyring has nothing of `person`.
async fn forgotten(bench: &Bench, person: &Person) {
    let gone = async {
        while bench.vault.token(&person.key()).is_some() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(20), gone)
        .await
        .expect("the removal is finished");
}

#[tokio::test]
async fn a_locked_keyring_is_said_once_and_no_window_comes_up() {
    let (mut bench, accounts) = started(2, Door::Locked).await;
    assert_eq!(bench.keyring().await, Locked);
    for account in &accounts {
        let tokens = bench.tokens(account.id);
        assert_eq!(problem(&tokens).await, TokenProblem::KeyringLocked);
        assert!(!tokens.needs_sign_in());
    }
    // It is looked at again and again meanwhile.
    bench.keyring_quiet().await;
    assert_eq!(bench.vault.windows(), 0);
    bench.stop().await;
}

#[tokio::test]
async fn whoever_asks_for_the_accounts_hears_of_the_keyring_while_it_is_not_open() {
    let (mut bench, accounts) = started(1, Door::Locked).await;
    assert_eq!(bench.keyring().await, Locked);
    // The window came up after it was told.
    for _ in 0..2 {
        bench.send(Command::QueryAccounts);
        assert_eq!(bench.list().await, accounts);
        assert_eq!(bench.keyring().await, Locked);
    }
    bench.vault.will_answer(true);
    bench.send(Command::UnlockKeyring);
    assert_eq!(bench.keyring().await, Open);
    bench.send(Command::QueryAccounts);
    assert_eq!(bench.list().await, accounts);
    bench.keyring_quiet().await;
    bench.stop().await;
}

/// A start after an update, on a system that asks about a new version.
async fn updated() -> (Bench, Vec<AccountSummary>) {
    let mut bench = Bench::start().await;
    let accounts = vec![bench.add(&Person::work(1)).await];
    let (dir, vault, platform) = bench.stop().await;
    vault.was_updated();
    let bench = Bench::start_over(dir, vault, Some(platform)).await;
    (bench, accounts)
}

#[tokio::test]
async fn after_an_update_it_is_said_before_the_system_asks() {
    let (mut bench, accounts) = updated().await;
    assert_eq!(bench.keyring().await, NewVersion);
    let tokens = bench.tokens(accounts[0].id);
    assert_eq!(problem(&tokens).await, TokenProblem::KeyringLocked);
    // It is looked at again and again meanwhile, and the system says nothing.
    bench.keyring_quiet().await;
    assert_eq!(bench.vault.windows(), 0);
    bench.vault.will_answer(true);
    bench.send(Command::UnlockKeyring);
    assert_eq!(bench.keyring().await, Open);
    assert_eq!(bench.vault.windows(), 1);
    bench.tokens(accounts[0].id).access_token().await.unwrap();
    // The keyring is locked later on: that is no new version.
    bench.vault.set_door(Door::Locked);
    let (dir, vault, platform) = bench.stop().await;
    let mut bench = Bench::start_over(dir, vault, Some(platform)).await;
    assert_eq!(bench.keyring().await, Locked);
    bench.stop().await;
}

#[tokio::test]
async fn a_press_while_it_is_looked_at_is_not_lost() {
    let (mut bench, _) = started(1, Door::Locked).await;
    assert_eq!(bench.keyring().await, Locked);
    let look = bench.vault.hold(Op::Check);
    // Long enough for the next look to be going on.
    tokio::time::sleep(Duration::from_millis(200)).await;
    bench.vault.will_answer(true);
    bench.send(Command::UnlockKeyring);
    bench.keyring_quiet().await;
    drop(look);
    assert_eq!(bench.keyring().await, Open);
    assert_eq!(bench.vault.windows(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn not_now_leaves_the_accounts_as_with_a_locked_keyring() {
    let (mut bench, _) = updated().await;
    assert_eq!(bench.keyring().await, NewVersion);
    bench.send(Command::LeaveKeyring);
    assert_eq!(bench.keyring().await, Locked);
    bench.send(Command::LeaveKeyring);
    bench.keyring_quiet().await;
    assert_eq!(bench.vault.windows(), 0, "the system was not asked");
    // The bar's button brings the question up after all, and it can be refused.
    bench.vault.will_answer(false);
    bench.send(Command::UnlockKeyring);
    assert_eq!(bench.keyring().await, StillLocked);
    bench.send(Command::LeaveKeyring);
    bench.keyring_quiet().await;
    bench.vault.will_answer(true);
    bench.send(Command::UnlockKeyring);
    assert_eq!(bench.keyring().await, Open);
    bench.stop().await;
}

#[tokio::test]
async fn an_open_keyring_says_nothing() {
    let (mut bench, accounts) = started(1, Door::Open).await;
    bench.tokens(accounts[0].id).access_token().await.unwrap();
    bench.keyring_quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn the_press_opens_it_and_every_mailbox_starts_anew() {
    let (mut bench, accounts) = started(2, Door::Locked).await;
    assert_eq!(bench.keyring().await, Locked);
    let mut mailboxes = bench.shared.mailboxes();
    let before = mailboxes.borrow_and_update().clone();
    bench.vault.will_answer(true);
    bench.send(Command::UnlockKeyring);
    assert_eq!(bench.keyring().await, Open);
    assert_eq!(bench.vault.windows(), 1);
    mailboxes.changed().await.unwrap();
    let after = mailboxes.borrow_and_update().clone();
    assert_eq!(after.len(), 2);
    for ((old_id, old), (id, new)) in before.iter().zip(&after) {
        assert_eq!(old_id, id);
        assert!(!old.is_same(new), "whoever stopped starts again");
        assert!(matches!(old.access_token().await, Err(TokenError::Retired)));
    }
    for account in &accounts {
        bench.tokens(account.id).access_token().await.unwrap();
    }
    bench.keyring_quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn a_closed_window_is_said_and_does_not_come_again_by_itself() {
    let (mut bench, accounts) = started(1, Door::Locked).await;
    assert_eq!(bench.keyring().await, Locked);
    for windows in 1..=2 {
        // Every press is answered, also when nothing changed.
        bench.vault.will_answer(false);
        bench.send(Command::UnlockKeyring);
        assert_eq!(bench.keyring().await, StillLocked);
        // Reading mail does not change what the bar says, and asks nothing.
        problem(&bench.tokens(accounts[0].id)).await;
        bench.keyring_quiet().await;
        assert_eq!(bench.vault.windows(), windows);
    }
    bench.stop().await;
}

#[tokio::test]
async fn a_second_press_waits_for_the_window_that_is_there() {
    // Without a keyring nothing looks by itself, so the press is what waits.
    let (mut bench, _) = started(1, Door::Missing).await;
    assert_eq!(bench.keyring().await, Missing);
    bench.vault.set_door(Door::Locked);
    let gate = bench.vault.hold(Op::Check);
    bench.vault.will_answer(false);
    bench.send(Command::UnlockKeyring);
    bench.send(Command::UnlockKeyring);
    bench.keyring_quiet().await;
    drop(gate);
    assert_eq!(bench.keyring().await, StillLocked);
    bench.keyring_quiet().await;
    assert_eq!(bench.vault.windows(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn one_opened_somewhere_else_is_noticed() {
    let (mut bench, accounts) = started(1, Door::Locked).await;
    assert_eq!(bench.keyring().await, Locked);
    bench.vault.set_door(Door::Open);
    assert_eq!(bench.keyring().await, Open);
    assert_eq!(bench.vault.windows(), 0);
    bench.tokens(accounts[0].id).access_token().await.unwrap();
    bench.stop().await;
}

#[tokio::test]
async fn no_keyring_is_said_and_looked_for_on_a_press() {
    let (mut bench, accounts) = started(1, Door::Missing).await;
    assert_eq!(bench.keyring().await, Missing);
    let tokens = bench.tokens(accounts[0].id);
    assert_eq!(problem(&tokens).await, TokenProblem::Other);
    bench.send(Command::UnlockKeyring);
    assert_eq!(bench.keyring().await, Missing, "the press is answered");
    // One is started: the user says so.
    bench.vault.set_door(Door::Open);
    bench.keyring_quiet().await;
    bench.send(Command::UnlockKeyring);
    assert_eq!(bench.keyring().await, Open);
    bench.stop().await;
}

#[tokio::test]
async fn mail_that_works_again_by_itself_takes_the_bar_away() {
    let (mut bench, accounts) = started(1, Door::Missing).await;
    assert_eq!(bench.keyring().await, Missing);
    bench.vault.set_door(Door::Open);
    // The mail tries again, as after every failure.
    let tokens = bench.tokens(accounts[0].id);
    tokens.access_token().await.unwrap();
    assert_eq!(bench.keyring().await, Open);
    let now = bench.tokens(accounts[0].id);
    assert!(now.is_same(&tokens), "it works and goes on");
    bench.stop().await;
}

#[tokio::test]
async fn an_account_that_was_read_before_goes_on() {
    let (mut bench, accounts) = started(2, Door::Open).await;
    let first = bench.tokens(accounts[0].id);
    first.access_token().await.unwrap();
    bench.vault.set_door(Door::Locked);
    let second = bench.tokens(accounts[1].id);
    assert_eq!(problem(&second).await, TokenProblem::KeyringLocked);
    assert_eq!(bench.keyring().await, Locked);
    first.access_token().await.unwrap();
    bench.vault.set_door(Door::Open);
    assert_eq!(bench.keyring().await, Open);
    assert!(bench.tokens(accounts[0].id).is_same(&first));
    bench.tokens(accounts[1].id).access_token().await.unwrap();
    bench.stop().await;
}

#[tokio::test]
async fn a_failure_of_the_keyring_says_nothing_but_answers_a_press() {
    let (mut bench, accounts) = started(1, Door::Open).await;
    bench.vault.fail(Op::Load, failed());
    let tokens = bench.tokens(accounts[0].id);
    assert!(matches!(
        tokens.access_token().await,
        Err(TokenError::Keyring(CredentialStoreError::Failed(_)))
    ));
    bench.keyring_quiet().await;
    bench.vault.fail(Op::Check, failed());
    bench.send(Command::UnlockKeyring);
    assert_eq!(bench.keyring().await, StillLocked);
    bench.stop().await;
}

#[tokio::test]
async fn a_removal_left_from_before_waits_for_the_keyring_without_a_window() {
    let (mut bench, accounts) = started(2, Door::Open).await;
    let (first, second) = (Person::work(1), Person::work(2));
    remove(&mut bench, accounts[0].id, 1).await;
    bench.vault.set_door(Door::Locked);
    let mut bench = bench.restart().await;
    assert_eq!(bench.keyring().await, Locked);
    // Nothing is said about the removal: the user did nothing.
    bench.keyring_quiet().await;
    assert_eq!(
        bench.vault.windows(),
        0,
        "neither quitting nor starting asks"
    );
    assert!(bench.vault.token(&first.key()).is_some());
    // One that is removed now keeps its Undo when the keyring opens; the old one is finished.
    remove(&mut bench, accounts[1].id, 0).await;
    bench.vault.set_door(Door::Open);
    assert_eq!(bench.keyring().await, Open);
    forgotten(&bench, &first).await;
    bench.quiet().await;
    assert!(bench.vault.token(&second.key()).is_some());
    bench.send(Command::UndoRemoveAccount {
        account: accounts[1].id,
    });
    assert_eq!(bench.list().await.len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_removal_of_the_only_account_waits_for_the_next_sign_in() {
    let (mut bench, accounts) = started(1, Door::Open).await;
    remove(&mut bench, accounts[0].id, 0).await;
    bench.vault.set_door(Door::Locked);
    let mut bench = bench.restart().await;
    // There is no account whose mail waits, so nothing is said.
    bench.keyring_quiet().await;
    bench.vault.will_answer(true);
    bench.add(&Person::work(2)).await;
    forgotten(&bench, &Person::work(1)).await;
    bench.keyring_quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn a_removal_the_user_waits_for_may_ask_and_says_when_it_failed() {
    let (mut bench, accounts) = started(2, Door::Locked).await;
    assert_eq!(bench.keyring().await, Locked);
    remove(&mut bench, accounts[0].id, 1).await;
    bench.vault.will_answer(false);
    bench.send(Command::FinishRemovingAccount {
        account: accounts[0].id,
    });
    let Event::AccountsProblem(problem) = bench.next().await else {
        panic!("no problem reported");
    };
    assert_eq!(problem.action, AccountAction::Remove);
    assert_eq!(bench.vault.windows(), 1);
    // Brought back after all: the opened keyring takes nothing away.
    bench.send(Command::UndoRemoveAccount {
        account: accounts[0].id,
    });
    assert_eq!(bench.list().await.len(), 2);
    bench.count(2).await;
    bench.vault.set_door(Door::Open);
    assert_eq!(bench.keyring().await, Open);
    bench.quiet().await;
    assert!(bench.vault.token(&Person::work(1).key()).is_some());
    bench.stop().await;
}

#[tokio::test]
async fn an_opened_keyring_says_nothing_about_microsoft() {
    let (mut bench, accounts) = started(1, Door::Locked).await;
    assert_eq!(bench.keyring().await, Locked);
    bench.platform.refreshes(Refresh::Unavailable);
    bench.vault.set_door(Door::Open);
    assert_eq!(bench.keyring().await, Open);
    assert!(matches!(
        bench.tokens(accounts[0].id).access_token().await,
        Err(TokenError::Auth(_))
    ));
    bench.keyring_quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn an_entry_that_only_looked_broken_once_is_not_deleted() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    bench.vault.fail(Op::Save, CredentialStoreError::Corrupt);
    bench.add(&person).await;
    assert_eq!(bench.vault.calls(), [Op::Save, Op::Save]);
    assert!(bench.vault.token(&person.key()).is_some());
    bench.stop().await;
}

/// The keyring writes over nothing it can't read. A new sign-in takes a broken entry away first; one of a newer my-mail stays.
#[tokio::test]
async fn a_new_sign_in_replaces_a_broken_entry_but_not_one_of_a_newer_version() {
    for is_new in [false, true] {
        let mut bench = Bench::start().await;
        let person = Person::work(1);
        if is_new {
            bench.vault.fail(Op::Save, CredentialStoreError::TooNew);
        } else {
            // It is read twice before anything is deleted.
            bench.vault.fail(Op::Save, CredentialStoreError::Corrupt);
            bench.vault.fail(Op::Save, CredentialStoreError::Corrupt);
        }
        if !is_new {
            bench.add(&person).await;
            assert_eq!(
                bench.vault.calls(),
                [Op::Save, Op::Save, Op::Delete, Op::Save]
            );
            assert!(bench.vault.token(&person.key()).is_some());
            bench.stop().await;
            continue;
        }
        bench.platform.signs_in(&person);
        bench.send(Command::StartSignIn {
            attempt: crate::SignInAttempt::default(),
            target: SignInTarget::Ours,
            window: ParentWindow::none(),
        });
        bench.state().await;
        assert_eq!(bench.state().await, SignInState::Finishing);
        assert_eq!(bench.list().await.len(), 0);
        let SignInState::Failed(SignInFailure::Local { problem, details }) = bench.state().await
        else {
            panic!("not said");
        };
        assert_eq!(problem, LocalProblem::Keyring);
        assert!(details.contains("newer version"), "{details}");
        assert_eq!(bench.vault.calls(), [Op::Save]);
        bench.stop().await;
    }
}

#[test]
fn what_an_answer_says_about_the_keyring() {
    let of = |error: CredentialStoreError| Seen::of(&Err::<(), _>(error));
    assert_eq!(Seen::of(&Ok(())), Some(Seen::Open));
    assert_eq!(of(CredentialStoreError::Corrupt), Some(Seen::Open));
    assert_eq!(of(CredentialStoreError::TooNew), Some(Seen::Open));
    assert_eq!(of(CredentialStoreError::Locked), Some(Seen::Locked));
    assert_eq!(of(CredentialStoreError::Dismissed), Some(Seen::Locked));
    assert_eq!(of(unavailable()), Some(Seen::Missing));
    assert_eq!(of(failed()), None);
}

/// Through the seam: a keyring that is missing or locked never says that a passphrase isn't there.
#[tokio::test]
async fn a_passphrase_is_missing_only_in_an_open_keyring() {
    let entry = KeyEntry::from_bytes([1; 16]);
    let nowhere = Keyring::new(Bus::Address("unix:path=/nowhere/at-all".to_owned()));
    for result in [
        nowhere
            .load_passphrase(entry, Ask::Nobody)
            .await
            .map(|_| ()),
        nowhere
            .save_passphrase(entry, &"FAKE".into(), Ask::User)
            .await,
        nowhere.delete_passphrase(entry, Ask::Nobody).await,
    ] {
        assert!(matches!(result, Err(CredentialStoreError::Unavailable(_))));
    }

    let vault = std::sync::Arc::new(FakeVault::default());
    vault
        .save_passphrase(entry, &"FAKE".into(), Ask::User)
        .await
        .unwrap();
    vault.set_door(Door::Locked);
    let quiet = vault.load_passphrase(entry, Ask::Nobody).await;
    assert!(matches!(quiet, Err(CredentialStoreError::Locked)));
    assert_eq!(vault.windows(), 0);
    vault.will_answer(true);
    let found = vault.load_passphrase(entry, Ask::User).await.unwrap();
    assert_eq!(found.unwrap().expose_secret(), "FAKE");
    vault.delete_passphrase(entry, Ask::Nobody).await.unwrap();
    assert!(
        vault
            .load_passphrase(entry, Ask::Nobody)
            .await
            .unwrap()
            .is_none()
    );
}
