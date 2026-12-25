//! State 6, "You're offline": a sign-in that could not reach Microsoft starts again by itself,
//! once, when the network monitor portal says the connection is back; without the portal it does
//! not, and the failure says which.

use std::sync::Arc;

use super::support::{Bench, Person, Platform};
use crate::accounts::{ParentWindow, SignInFailure, SignInState, SignInTarget};
use crate::{Command, Event};
use my_mail_sync::Connectivity;

fn ours() -> Command {
    Command::StartSignIn {
        attempt: crate::SignInAttempt::default(),
        target: SignInTarget::Ours,
        window: ParentWindow::wayland("exported-handle"),
    }
}

fn offline(retries_when_online: bool) -> SignInState {
    SignInState::Failed(SignInFailure::Offline {
        retries_when_online,
    })
}

fn is_waiting(state: &SignInState) -> bool {
    matches!(state, SignInState::WaitingForBrowser { .. })
}

/// A bench whose identity platform cannot be reached yet, with the portal reporting `network`.
async fn unreachable(network: Connectivity) -> Bench {
    let bench = Bench::start_over(
        tempfile::tempdir().unwrap(),
        Arc::default(),
        Some(Platform::offline().await),
    )
    .await;
    bench.network.send_replace(network);
    bench
}

/// Waits for the browser, then for the code's redemption to fail (the redemption is part of the
/// wait: `Finishing` comes only with an answer).
async fn fails_offline(bench: &mut Bench) -> SignInState {
    assert!(is_waiting(&bench.state().await));
    bench.state().await
}

/// The rest of a sign-in that succeeds after the browser: the list, the count, the account.
async fn signs_in(bench: &mut Bench, accounts: usize) {
    assert!(is_waiting(&bench.state().await));
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(bench.list().await.len(), accounts);
    bench.count(accounts).await;
    assert!(matches!(bench.state().await, SignInState::SignedIn { .. }));
}

#[tokio::test]
async fn a_sign_in_offline_starts_again_once_when_the_network_is_back() {
    let mut bench = unreachable(Connectivity::Offline).await;
    bench.send(ours());
    assert_eq!(fails_offline(&mut bench).await, offline(true));
    bench.quiet().await;
    // The connection comes back: the same sign-in starts again, in the same window.
    bench.platform.come_online();
    bench.network.send_replace(Connectivity::Online);
    signs_in(&mut bench, 1).await;
    let opened = bench.browser.opened();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[1].1, ParentWindow::wayland("exported-handle"));
    // Once: later changes start nothing.
    bench.network.send_replace(Connectivity::Offline);
    bench.network.send_replace(Connectivity::Online);
    bench.quiet().await;
    assert_eq!(bench.browser.opened().len(), 2);
    bench.stop().await;
}

#[tokio::test]
async fn the_repetition_is_not_repeated() {
    let mut bench = unreachable(Connectivity::Offline).await;
    bench.send(ours());
    assert_eq!(fails_offline(&mut bench).await, offline(true));
    // The portal says the network is back, but Microsoft still cannot be reached.
    bench.network.send_replace(Connectivity::Online);
    assert_eq!(fails_offline(&mut bench).await, offline(false));
    bench.network.send_replace(Connectivity::Offline);
    bench.network.send_replace(Connectivity::Online);
    bench.quiet().await;
    assert_eq!(bench.browser.opened().len(), 2);
    // "Try again" by hand arms it again.
    bench.network.send_replace(Connectivity::Offline);
    bench.send(ours());
    assert_eq!(fails_offline(&mut bench).await, offline(true));
    bench.stop().await;
}

#[tokio::test]
async fn a_network_already_back_starts_the_sign_in_again_at_once() {
    // The portal says online, yet the code could not be redeemed: the network came back while
    // the answer was on its way, or Microsoft alone is unreachable. One more try, then the card.
    let mut bench = unreachable(Connectivity::Online).await;
    bench.send(ours());
    assert!(is_waiting(&bench.state().await));
    assert_eq!(fails_offline(&mut bench).await, offline(false));
    assert_eq!(bench.browser.opened().len(), 2);
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn without_the_portal_nothing_starts_again_by_itself() {
    let mut bench = unreachable(Connectivity::Unknown).await;
    bench.send(ours());
    assert_eq!(fails_offline(&mut bench).await, offline(false));
    bench.network.send_replace(Connectivity::Online);
    bench.quiet().await;
    assert_eq!(bench.browser.opened().len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn the_portal_going_away_takes_the_promise_back() {
    let mut bench = unreachable(Connectivity::Offline).await;
    bench.send(ours());
    assert_eq!(fails_offline(&mut bench).await, offline(true));
    bench.network.send_replace(Connectivity::Unknown);
    assert_eq!(bench.state().await, offline(false));
    bench.network.send_replace(Connectivity::Online);
    bench.quiet().await;
    assert_eq!(bench.browser.opened().len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn cancel_or_another_sign_in_disarms_the_retry() {
    let mut bench = unreachable(Connectivity::Offline).await;
    bench.send(ours());
    assert_eq!(fails_offline(&mut bench).await, offline(true));
    bench.send(Command::CancelSignIn {
        attempt: crate::SignInAttempt::default(),
    });
    assert_eq!(bench.state().await, SignInState::Idle);
    bench.network.send_replace(Connectivity::Online);
    bench.quiet().await;
    assert_eq!(bench.browser.opened().len(), 1);

    // A new sign-in replaces the armed one; it is the one repeated.
    bench.network.send_replace(Connectivity::Offline);
    bench.send(ours());
    assert_eq!(fails_offline(&mut bench).await, offline(true));
    bench.send(Command::StartSignIn {
        attempt: crate::SignInAttempt::default(),
        target: SignInTarget::Organisation {
            client_id: super::support::CLIENT.to_owned(),
            tenant: super::support::TENANT.to_owned(),
        },
        window: ParentWindow::none(),
    });
    assert_eq!(fails_offline(&mut bench).await, offline(true));
    bench.platform.come_online();
    bench.network.send_replace(Connectivity::Online);
    signs_in(&mut bench, 1).await;
    let opened = bench.browser.opened();
    assert_eq!(opened.len(), 4);
    assert!(
        opened[3].0.contains(super::support::CLIENT),
        "the organisation's sign-in was repeated"
    );
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn signing_in_again_offline_is_repeated_for_the_same_account() {
    // Added while online, then the platform's port goes away (a new platform, offline, over the
    // same database and keyring).
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let account = bench.add(&person).await;
    let (dir, vault, _) = bench.stop().await;
    let mut bench = Bench::start_over(dir, vault, Some(Platform::offline().await)).await;
    bench.network.send_replace(Connectivity::Offline);
    bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: account.id,
        window: ParentWindow::none(),
    });
    assert_eq!(fails_offline(&mut bench).await, offline(true));
    bench.platform.signs_in(&person);
    bench.platform.come_online();
    bench.network.send_replace(Connectivity::Online);
    let SignInState::WaitingForBrowser { url } = bench.state().await else {
        panic!("not waiting");
    };
    let hint = url::Url::parse(&url)
        .unwrap()
        .query_pairs()
        .find(|(key, _)| key == "login_hint")
        .map(|(_, value)| value.into_owned());
    assert_eq!(hint.as_deref(), Some("person1@example.com"));
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(bench.list().await.len(), 1);
    assert_eq!(
        bench.state().await,
        SignInState::SignedIn {
            account: account.clone()
        }
    );
    bench.stop().await;
}

#[tokio::test]
async fn an_account_removed_while_the_retry_waits_is_gone_when_it_runs() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::work(1)).await;
    let (dir, vault, _) = bench.stop().await;
    let mut bench = Bench::start_over(dir, vault, Some(Platform::offline().await)).await;
    bench.network.send_replace(Connectivity::Offline);
    bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: account.id,
        window: ParentWindow::none(),
    });
    assert_eq!(fails_offline(&mut bench).await, offline(true));
    bench.send(Command::RemoveAccount {
        account: account.id,
    });
    assert_eq!(bench.list().await.len(), 0);
    bench.count(0).await;
    assert!(matches!(bench.next().await, Event::AccountRemoved(_)));
    bench.network.send_replace(Connectivity::Online);
    assert_eq!(
        bench.state().await,
        SignInState::Failed(SignInFailure::AccountGone)
    );
    assert_eq!(bench.browser.opened().len(), 1);
    bench.stop().await;
}
