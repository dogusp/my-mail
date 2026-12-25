//! Adding an account and signing one in again: every state of the sign-in card
//! (`docs/DESIGN.md` §3.3) and every way it ends.

use std::collections::HashMap;

use my_mail_auth::OUR_CLIENT_ID;
use my_mail_model::{AccountKind, AppRegistration};
use my_mail_store::StoreError;
use url::Url;

use super::support::{
    Bench, CLIENT, Call, OTHER_CLIENT, Op, PERSONAL, Person, TENANT, Visit, error_body, failed,
    follow, unavailable,
};
use crate::accounts::{
    LocalProblem, ParentWindow, Permission, PermissionCommand, RegistrationProblems, SignInAttempt,
    SignInFailure, SignInState, SignInTarget,
};
use crate::{Command, Event};

fn query(url: &str) -> HashMap<String, String> {
    Url::parse(url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

fn ours() -> Command {
    Command::StartSignIn {
        attempt: crate::SignInAttempt::default(),
        target: SignInTarget::Ours,
        window: ParentWindow::none(),
    }
}

fn organisation(client: &str, tenant: &str) -> Command {
    Command::StartSignIn {
        attempt: crate::SignInAttempt::default(),
        target: SignInTarget::Organisation {
            client_id: client.to_owned(),
            tenant: tenant.to_owned(),
        },
        window: ParentWindow::wayland("exported-handle"),
    }
}

/// The URL of a `WaitingForBrowser` state.
fn waiting(state: SignInState) -> String {
    match state {
        SignInState::WaitingForBrowser { url } => url,
        other => panic!("expected WaitingForBrowser, got {other:?}"),
    }
}

fn failure(state: SignInState) -> SignInFailure {
    match state {
        SignInState::Failed(failure) => failure,
        other => panic!("expected Failed, got {other:?}"),
    }
}

#[tokio::test]
async fn a_work_account_is_added_with_our_registration() {
    let mut bench = Bench::start().await;
    assert_eq!(bench.initial.len(), 0);
    let person = Person::work(1);
    bench.platform.signs_in(&person);
    bench.send(Command::StartSignIn {
        attempt: crate::SignInAttempt::default(),
        target: SignInTarget::Ours,
        window: ParentWindow::x11(0x2a),
    });
    let url = waiting(bench.state().await);
    let fields = query(&url);
    assert_eq!(fields["client_id"], OUR_CLIENT_ID.to_string());
    assert!(
        Url::parse(&url).unwrap().path().starts_with("/common/"),
        "{url}"
    );
    assert!(!fields.contains_key("login_hint"));
    assert_eq!(bench.state().await, SignInState::Finishing);
    let list = bench.list().await;
    bench.count(1).await;
    let SignInState::SignedIn { account } = bench.state().await else {
        panic!("not signed in");
    };
    assert_eq!(list, std::slice::from_ref(&account));
    assert_eq!(account.address, "person1@example.com");
    assert_eq!(account.display_name, "Test Person 1");
    assert_eq!(account.initials, "T1");
    assert_eq!(account.kind, AccountKind::WorkOrSchool);
    assert!(!account.own_registration);
    assert!(!account.needs_sign_in);
    assert_eq!(
        bench.browser.opened(),
        [(url.clone(), ParentWindow::x11(0x2a))]
    );

    let rows = bench.rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, account.id);
    assert_eq!(rows[0].identity, person.key());
    assert_eq!(rows[0].registration, AppRegistration::MyMail);
    assert!(!rows[0].removal_pending);
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-1")
    );
    // The sign-in's access token is used at once; nothing is refreshed.
    let token = bench.tokens(account.id).access_token().await.unwrap();
    assert_eq!(token.expose_secret(), "FAKE-ACCESS-TOKEN-1");
    assert_eq!(bench.platform.refreshes_asked().await, 0);
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn a_personal_account_is_personal() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::personal(2)).await;
    assert_eq!(account.kind, AccountKind::Personal);
    assert_eq!(account.address, "person2@example.org");
    assert_eq!(bench.rows().await[0].kind(), AccountKind::Personal);
    bench.stop().await;
}

#[tokio::test]
async fn an_organisations_registration_signs_in_through_its_own_directory() {
    let mut bench = Bench::start().await;
    bench.platform.signs_in(&Person::work(3));
    bench.send(organisation(&format!(" {CLIENT} "), "contoso.example"));
    let url = waiting(bench.state().await);
    assert_eq!(query(&url)["client_id"], CLIENT);
    assert!(
        Url::parse(&url)
            .unwrap()
            .path()
            .starts_with("/contoso.example/"),
        "{url}"
    );
    assert_eq!(
        bench.browser.opened()[0].1,
        ParentWindow::wayland("exported-handle")
    );
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    bench.count(1).await;
    let SignInState::SignedIn { account } = bench.state().await else {
        panic!("not signed in");
    };
    assert!(account.own_registration);
    // The domain typed is replaced by the directory's id, which never changes.
    assert_eq!(
        bench.rows().await[0].registration,
        AppRegistration::Organisation {
            client_id: CLIENT.parse().unwrap(),
            tenant_id: TENANT.parse().unwrap(),
        }
    );
    bench.stop().await;
}

#[tokio::test]
async fn a_registration_that_does_not_parse_is_refused_before_the_browser() {
    let mut bench = Bench::start().await;
    let cases = [
        ("not a guid", "contoso.example", true, false),
        (CLIENT, "organizations", false, true),
        ("", "", true, true),
        ("00000000-0000-0000-0000-000000000000", TENANT, true, false),
    ];
    for (client, tenant, client_bad, tenant_bad) in cases {
        bench.send(organisation(client, tenant));
        assert_eq!(
            failure(bench.state().await),
            SignInFailure::InvalidRegistration(RegistrationProblems {
                client_id: client_bad,
                tenant: tenant_bad,
            }),
            "{client:?} {tenant:?}"
        );
    }
    assert_eq!(bench.browser.opened().len(), 0);
    assert_eq!(bench.platform.token_requests().await.len(), 0);
    bench.stop().await;
}

#[tokio::test]
async fn adding_an_account_that_is_here_renews_its_sign_in_and_says_so() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let first = bench.add(&person).await;
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(bench.list().await, std::slice::from_ref(&first));
    assert_eq!(
        failure(bench.state().await),
        SignInFailure::AlreadyAdded {
            existing: first.clone()
        }
    );
    assert_eq!(bench.rows().await.len(), 1);
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-2")
    );
    let token = bench.tokens(first.id).access_token().await.unwrap();
    assert_eq!(token.expose_secret(), "FAKE-ACCESS-TOKEN-2");
    bench.stop().await;
}

#[tokio::test]
async fn adding_an_account_that_is_here_with_another_registration_changes_nothing() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let first = bench.add(&person).await;
    bench.send(organisation(CLIENT, TENANT));
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(
        failure(bench.state().await),
        SignInFailure::AlreadyAdded { existing: first }
    );
    assert_eq!(bench.rows().await[0].registration, AppRegistration::MyMail);
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-1")
    );
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn an_account_already_here_keeps_its_sign_in_when_the_keyring_refuses_the_new_one() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let first = bench.add(&person).await;
    bench
        .vault
        .fail(Op::Save, my_mail_auth::CredentialStoreError::Locked);
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    assert_eq!(
        failure(bench.state().await),
        SignInFailure::AlreadyAdded { existing: first }
    );
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-1")
    );
    bench.stop().await;
}

#[tokio::test]
async fn cancel_while_waiting_stops_the_sign_in() {
    let mut bench = Bench::start().await;
    bench.browser.will(&[Visit::Linger]);
    bench.send(ours());
    let url = waiting(bench.state().await);
    bench.send(Command::CancelSignIn {
        attempt: crate::SignInAttempt::default(),
    });
    assert_eq!(bench.state().await, SignInState::Idle);
    // The browser comes back too late: nobody listens, or the answer is dropped.
    let _ = follow(&url, &[("code", "fake-code")]).await;
    bench.quiet().await;
    assert_eq!(bench.rows().await.len(), 0);
    assert_eq!(bench.vault.keys().len(), 0);
    // Nothing to open again or to continue.
    bench.send(Command::OpenSignInPage {
        window: ParentWindow::none(),
    });
    bench.send(Command::ContinueSignIn);
    bench.quiet().await;
    assert_eq!(bench.browser.opened().len(), 1);
    bench.stop().await;
}

/// The next state of a sign-in, with the number of the sign-in.
async fn numbered(bench: &mut Bench) -> (SignInAttempt, SignInState) {
    match bench.next().await {
        Event::SignIn { attempt, state } => (attempt, state),
        other => panic!("expected a sign-in state, got {other:?}"),
    }
}

/// Closing the card of a sign-in that is over cancels it once more, and the next one may be on its way by then.
#[tokio::test]
async fn what_is_late_for_one_sign_in_does_nothing_to_the_next() {
    let mut bench = Bench::start().await;
    let (first, second) = (SignInAttempt::next(), SignInAttempt::next());
    let start = |attempt| Command::StartSignIn {
        attempt,
        target: SignInTarget::Ours,
        window: ParentWindow::none(),
    };
    bench.browser.will(&[Visit::Linger, Visit::Linger]);
    bench.send(start(first));
    let (attempt, state) = numbered(&mut bench).await;
    waiting(state);
    assert_eq!(attempt, first);
    bench.send(Command::CancelSignIn { attempt: first });
    assert_eq!(numbered(&mut bench).await, (first, SignInState::Idle));

    bench.send(start(second));
    let (attempt, state) = numbered(&mut bench).await;
    waiting(state);
    assert_eq!(attempt, second);
    // Late: nothing is said, and the second one goes on.
    bench.send(Command::CancelSignIn { attempt: first });
    bench.quiet().await;
    // It stops when it is meant.
    bench.send(Command::CancelSignIn { attempt: second });
    assert_eq!(numbered(&mut bench).await, (second, SignInState::Idle));
    bench.stop().await;
}

/// The other two commands that can become a sign-in give it their number too.
#[tokio::test]
async fn a_sign_in_again_and_a_permission_carry_their_number() {
    let mut bench = Bench::start().await;
    let account = bench.add(&Person::work(1)).await.id;
    let (again, more) = (SignInAttempt::next(), SignInAttempt::next());
    bench.browser.will(&[Visit::Linger, Visit::Linger]);
    let window = ParentWindow::none;
    for (number, command) in [
        (
            again,
            Command::SignInAgain {
                attempt: again,
                account,
                window: window(),
            },
        ),
        (
            more,
            Command::Permission(PermissionCommand::Allow {
                attempt: more,
                account,
                permission: Permission::Contacts,
                window: window(),
            }),
        ),
    ] {
        bench.send(command);
        let (attempt, state) = numbered(&mut bench).await;
        waiting(state);
        assert_eq!(attempt, number);
        bench.send(Command::CancelSignIn { attempt: number });
        assert_eq!(numbered(&mut bench).await, (number, SignInState::Idle));
    }
    bench.stop().await;
}

#[tokio::test]
async fn cancel_while_finishing_still_adds_the_account_quietly() {
    let mut bench = Bench::start().await;
    let gate = bench.vault.hold(Op::Save);
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.send(Command::CancelSignIn {
        attempt: crate::SignInAttempt::default(),
    });
    assert_eq!(bench.state().await, SignInState::Idle);
    gate.send(()).unwrap();
    assert_eq!(bench.list().await.len(), 1);
    bench.count(1).await;
    bench.quiet().await;
    assert_eq!(bench.rows().await.len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_browser_that_does_not_open_offers_the_link_and_tries_again() {
    let mut bench = Bench::start().await;
    bench.browser.will(&[Visit::Fail(2), Visit::Linger]);
    bench.send(ours());
    let url = waiting(bench.state().await);
    assert_eq!(
        bench.state().await,
        SignInState::BrowserNotOpened { url: url.clone() }
    );
    bench.send(Command::OpenSignInPage {
        window: ParentWindow::x11(7),
    });
    assert_eq!(
        bench.state().await,
        SignInState::WaitingForBrowser { url: url.clone() }
    );
    let opened = bench.browser.opened();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[1], (url.clone(), ParentWindow::x11(7)));
    // The user copied the link into a browser by hand.
    assert_eq!(follow(&url, &[("code", "fake-code")]).await, Some(200));
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    bench.count(1).await;
    assert!(matches!(bench.state().await, SignInState::SignedIn { .. }));
    bench.stop().await;
}

#[tokio::test]
async fn opening_the_page_again_while_it_is_open_says_nothing_new() {
    let mut bench = Bench::start().await;
    bench.browser.will(&[Visit::Linger, Visit::Linger]);
    bench.send(ours());
    let url = waiting(bench.state().await);
    bench.send(Command::OpenSignInPage {
        window: ParentWindow::none(),
    });
    bench.quiet().await;
    assert_eq!(bench.browser.opened().len(), 2);
    bench.send(Command::CancelSignIn {
        attempt: crate::SignInAttempt::default(),
    });
    assert_eq!(bench.state().await, SignInState::Idle);
    drop(url);
    bench.stop().await;
}

#[tokio::test]
async fn a_new_sign_in_replaces_the_one_in_progress() {
    let mut bench = Bench::start().await;
    bench.browser.will(&[Visit::Linger]);
    bench.send(ours());
    let first = waiting(bench.state().await);
    bench.platform.signs_in(&Person::work(2));
    bench.send(ours());
    let second = waiting(bench.state().await);
    assert_ne!(first, second);
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    bench.count(1).await;
    let SignInState::SignedIn { account } = bench.state().await else {
        panic!("not signed in");
    };
    assert_eq!(account.address, "person2@example.com");
    // The first page's listener is gone.
    assert_eq!(follow(&first, &[("code", "fake-code")]).await, None);
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn turning_the_sign_in_down_is_a_cancel() {
    let mut bench = Bench::start().await;
    bench.browser.will(&[Visit::Deny]);
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(failure(bench.state().await), SignInFailure::Cancelled);
    assert_eq!(bench.rows().await.len(), 0);
    bench.stop().await;
}

#[tokio::test]
async fn admin_approval_is_explained_with_the_client_id_and_details() {
    let mut bench = Bench::start().await;
    bench.platform.refuses_code(
        400,
        error_body(
            "invalid_grant",
            65001,
            "The user or administrator has not consented to use the application.",
        ),
    );
    bench.send(organisation(CLIENT, TENANT));
    waiting(bench.state().await);
    let SignInFailure::AdminApprovalNeeded { client_id, details } = failure(bench.state().await)
    else {
        panic!("not admin approval");
    };
    assert_eq!(client_id, CLIENT);
    assert!(details.contains("AADSTS65001"), "{details}");
    assert!(details.contains("\nTime (UTC): "), "{details}");
    assert_eq!(bench.rows().await.len(), 0);
    assert_eq!(bench.vault.keys().len(), 0);
    bench.stop().await;
}

#[tokio::test]
async fn a_blocked_sign_in_has_a_one_line_summary_to_copy() {
    let mut bench = Bench::start().await;
    bench.platform.refuses_code(
        400,
        error_body(
            "invalid_grant",
            53003,
            "Access has been blocked by Conditional Access policies. The access policy does not \
             allow token issuance.",
        ),
    );
    bench.send(ours());
    waiting(bench.state().await);
    let SignInFailure::Blocked {
        code,
        summary,
        details,
    } = failure(bench.state().await)
    else {
        panic!("not blocked");
    };
    assert_eq!(code, 53003);
    assert_eq!(
        summary,
        "AADSTS53003 \u{b7} Access has been blocked by Conditional Access policies."
    );
    assert!(
        details.contains("0000aaaa-11bb-cccc-dd22-eeeeee333333"),
        "{details}"
    );
    bench.stop().await;
}

#[tokio::test]
async fn any_other_refusal_shows_its_details() {
    let mut bench = Bench::start().await;
    bench.platform.refuses_code(
        400,
        error_body("invalid_grant", 9_002_313, "Invalid request."),
    );
    bench.send(ours());
    waiting(bench.state().await);
    let SignInFailure::Other { details } = failure(bench.state().await) else {
        panic!("not other");
    };
    assert!(details.contains("9002313"), "{details}");
    bench.stop().await;
}

#[tokio::test]
async fn no_connection_to_microsoft_is_offline() {
    let platform = super::support::Platform::offline().await;
    let dir = tempfile::tempdir().unwrap();
    let mut bench = Bench::start_over(dir, std::sync::Arc::default(), Some(platform)).await;
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(
        failure(bench.state().await),
        SignInFailure::Offline {
            retries_when_online: false
        }
    );
    bench.stop().await;
}

#[tokio::test]
async fn an_answer_without_an_address_adds_nothing() {
    let mut bench = Bench::start().await;
    let mut person = Person::work(1);
    person.username = None;
    bench.platform.signs_in(&person);
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    let SignInFailure::Other { details } = failure(bench.state().await) else {
        panic!("not other");
    };
    assert!(details.contains("preferred_username"), "{details}");
    assert_eq!(bench.rows().await.len(), 0);
    assert_eq!(bench.vault.calls().len(), 0, "the keyring was not touched");
    // A sign-in name that is not an address (a phone number) is the same.
    person.username = Some("+1 555 0100".to_owned());
    bench.platform.signs_in(&person);
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert!(matches!(
        failure(bench.state().await),
        SignInFailure::Other { .. }
    ));
    bench.stop().await;
}

#[tokio::test]
async fn a_locked_keyring_holds_the_sign_in_in_memory_until_continue() {
    for refusal in [
        my_mail_auth::CredentialStoreError::Locked,
        my_mail_auth::CredentialStoreError::Dismissed,
    ] {
        let mut bench = Bench::start().await;
        let person = Person::work(1);
        bench.vault.fail(Op::Save, refusal);
        bench.send(ours());
        waiting(bench.state().await);
        assert_eq!(bench.state().await, SignInState::Finishing);
        // The half-added row went again (it was never listed): nothing is kept but in memory.
        assert_eq!(bench.state().await, SignInState::KeyringLocked);
        assert_eq!(bench.rows().await.len(), 0);
        assert_eq!(bench.vault.keys().len(), 0);

        bench.send(Command::ContinueSignIn);
        assert_eq!(bench.state().await, SignInState::Finishing);
        bench.list().await;
        bench.count(1).await;
        let SignInState::SignedIn { account } = bench.state().await else {
            panic!("not signed in");
        };
        assert_eq!(account.address, person.address());
        assert_eq!(bench.rows().await.len(), 1);
        assert_eq!(
            bench.vault.token(&person.key()).as_deref(),
            Some("FAKE-REFRESH-TOKEN-1")
        );
        // Continue again does nothing.
        bench.send(Command::ContinueSignIn);
        bench.quiet().await;
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_keyring_still_locked_at_continue_asks_again() {
    let mut bench = Bench::start().await;
    bench
        .vault
        .fail(Op::Save, my_mail_auth::CredentialStoreError::Locked);
    bench
        .vault
        .fail(Op::Save, my_mail_auth::CredentialStoreError::Dismissed);
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(bench.state().await, SignInState::KeyringLocked);
    bench.send(Command::ContinueSignIn);
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(bench.state().await, SignInState::KeyringLocked);
    bench.send(Command::CancelSignIn {
        attempt: crate::SignInAttempt::default(),
    });
    assert_eq!(bench.state().await, SignInState::Idle);
    bench.send(Command::ContinueSignIn);
    bench.quiet().await;
    assert_eq!(bench.rows().await.len(), 0);
    assert_eq!(bench.vault.keys().len(), 0);
    bench.stop().await;
}

#[tokio::test]
async fn no_keyring_and_a_failing_keyring_add_nothing() {
    let mut bench = Bench::start().await;
    bench.vault.fail(Op::Save, unavailable());
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    assert_eq!(bench.state().await, SignInState::NoKeyring);
    assert_eq!(bench.rows().await.len(), 0);

    bench.vault.fail(Op::Save, failed());
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    let SignInFailure::Local {
        problem: LocalProblem::Keyring,
        details,
    } = failure(bench.state().await)
    else {
        panic!("not the keyring's own failure");
    };
    assert!(details.contains("the keyring failed"), "{details}");
    assert_eq!(bench.rows().await.len(), 0);
    assert_eq!(bench.vault.keys().len(), 0);
    bench.stop().await;
}

#[tokio::test]
async fn a_database_that_fails_leaves_neither_row_nor_keyring_entry() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    // The hidden row cannot be written: the keyring is never touched.
    bench.records.fail(Call::AddPending, StoreError::Closed);
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    assert!(matches!(
        failure(bench.state().await),
        SignInFailure::Local {
            problem: LocalProblem::Storage,
            ..
        }
    ));
    assert_eq!(bench.vault.calls().len(), 0);

    // The row cannot be confirmed: the token saved a moment before goes again, then the row.
    bench.records.fail(Call::SetPending, StoreError::Closed);
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    assert!(matches!(
        failure(bench.state().await),
        SignInFailure::Local {
            problem: LocalProblem::Storage,
            ..
        }
    ));
    assert_eq!(bench.vault.calls(), [Op::Save, Op::Delete]);
    assert!(bench.vault.token(&person.key()).is_none());
    assert_eq!(bench.rows().await.len(), 0);
    bench.stop().await;
}

#[tokio::test]
async fn a_half_added_account_that_could_not_be_cleaned_is_finished_at_the_next_start() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    // The keyring refuses, and the database refuses to drop the hidden row.
    bench.vault.fail(Op::Save, failed());
    bench.records.fail(Call::Remove, StoreError::Closed);
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(bench.list().await.len(), 0, "the hidden row is not listed");
    assert!(matches!(
        failure(bench.state().await),
        SignInFailure::Local {
            problem: LocalProblem::Keyring,
            ..
        }
    ));
    let rows = bench.rows().await;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].removal_pending);
    // Quitting finishes it.
    let (dir, vault, platform) = bench.stop().await;
    let bench = super::support::Bench::start_over(dir, vault, Some(platform)).await;
    assert_eq!(bench.rows().await.len(), 0);
    assert!(bench.vault.token(&person.key()).is_none());
    bench.stop().await;
}

#[tokio::test]
async fn signing_in_again_renews_the_same_account() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    bench.platform.signs_in(&person);
    bench.send(organisation(CLIENT, "contoso.example"));
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.list().await;
    bench.count(1).await;
    let SignInState::SignedIn { account } = bench.state().await else {
        panic!("not signed in");
    };

    bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: account.id,
        window: ParentWindow::none(),
    });
    let url = waiting(bench.state().await);
    let fields = query(&url);
    assert_eq!(fields["login_hint"], "person1@example.com");
    assert_eq!(fields["client_id"], CLIENT);
    // The directory the account signed in to, not the domain typed at first.
    assert!(
        Url::parse(&url)
            .unwrap()
            .path()
            .starts_with(&format!("/{TENANT}/")),
        "{url}"
    );
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(bench.list().await, std::slice::from_ref(&account));
    assert_eq!(
        bench.state().await,
        SignInState::SignedIn {
            account: account.clone()
        }
    );
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-2")
    );
    assert_eq!(bench.rows().await.len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn signing_in_again_as_someone_else_changes_nothing() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let account = bench.add(&person).await;
    bench.platform.signs_in(&Person::work(2));
    bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: account.id,
        window: ParentWindow::none(),
    });
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(
        failure(bench.state().await),
        SignInFailure::WrongAccount {
            expected: account.clone()
        }
    );
    assert_eq!(bench.rows().await.len(), 1);
    assert_eq!(bench.vault.keys(), [person.key()]);
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-1")
    );
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn signing_in_again_to_an_account_that_is_gone() {
    let mut bench = Bench::start().await;
    bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: my_mail_model::AccountId::random(),
        window: ParentWindow::none(),
    });
    assert_eq!(failure(bench.state().await), SignInFailure::AccountGone);
    assert_eq!(bench.browser.opened().len(), 0);

    // Removed while the browser was open.
    let account = bench.add(&Person::work(1)).await;
    bench.browser.will(&[Visit::Linger]);
    bench.send(Command::SignInAgain {
        attempt: crate::SignInAttempt::default(),
        account: account.id,
        window: ParentWindow::none(),
    });
    let url = waiting(bench.state().await);
    bench.send(Command::RemoveAccount {
        account: account.id,
    });
    assert_eq!(bench.list().await.len(), 0);
    bench.count(0).await;
    assert!(matches!(bench.next().await, Event::AccountRemoved(_)));
    assert_eq!(follow(&url, &[("code", "fake-code")]).await, Some(200));
    assert_eq!(bench.state().await, SignInState::Finishing);
    assert_eq!(failure(bench.state().await), SignInFailure::AccountGone);
    bench.stop().await;
}

#[tokio::test]
async fn adding_an_account_back_in_its_undo_window_brings_it_back() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let account = bench.add(&person).await;
    bench.send(Command::RemoveAccount {
        account: account.id,
    });
    assert_eq!(bench.list().await.len(), 0);
    bench.count(0).await;
    assert_eq!(bench.next().await, Event::AccountRemoved(account.clone()));
    // The toast went away meanwhile: its removal must wait for the sign-in.
    let gate = bench.vault.hold(Op::Save);
    bench.send(ours());
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    bench.send(Command::FinishRemovingAccount {
        account: account.id,
    });
    gate.send(()).unwrap();
    assert_eq!(bench.list().await, std::slice::from_ref(&account));
    bench.count(1).await;
    assert_eq!(bench.state().await, SignInState::SignedIn { account });
    bench.quiet().await;
    let rows = bench.rows().await;
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].removal_pending);
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-2")
    );
    bench.stop().await;
}

#[tokio::test]
async fn adding_an_account_back_with_another_registration_replaces_it() {
    let mut bench = Bench::start().await;
    let person = Person::work(1);
    let old = bench.add(&person).await;
    bench.send(Command::RemoveAccount { account: old.id });
    bench.list().await;
    bench.count(0).await;
    bench.next().await;
    bench.send(organisation(OTHER_CLIENT, TENANT));
    waiting(bench.state().await);
    assert_eq!(bench.state().await, SignInState::Finishing);
    let list = bench.list().await;
    bench.count(1).await;
    let SignInState::SignedIn { account } = bench.state().await else {
        panic!("not signed in");
    };
    assert_eq!(list, std::slice::from_ref(&account));
    assert_ne!(account.id, old.id, "a new account");
    assert!(account.own_registration);
    let rows = bench.rows().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].registration,
        AppRegistration::Organisation {
            client_id: OTHER_CLIENT.parse().unwrap(),
            tenant_id: TENANT.parse().unwrap(),
        }
    );
    assert_eq!(
        bench.vault.token(&person.key()).as_deref(),
        Some("FAKE-REFRESH-TOKEN-2")
    );
    // Undo of the old one is too late now: its row was replaced. The interface is told so.
    bench.send(Command::UndoRemoveAccount { account: old.id });
    let Event::AccountsProblem(problem) = bench.next().await else {
        panic!("Undo of the replaced account is answered with a problem");
    };
    assert_eq!(problem.action, crate::accounts::AccountAction::Undo);
    assert_eq!(problem.account.id, old.id);
    assert_eq!(problem.account.address, old.address);
    bench.quiet().await;
    assert_eq!(bench.rows().await.len(), 1, "the new account stays");
    bench.stop().await;
}

#[tokio::test]
async fn several_accounts_live_side_by_side() {
    let mut bench = Bench::start().await;
    let first = bench.add(&Person::work(1)).await;
    let second = bench.add(&Person::personal(2)).await;
    let third = bench
        .add(&Person {
            tenant: PERSONAL.to_owned(),
            ..Person::work(3)
        })
        .await;
    bench.send(Command::QueryAccounts);
    assert_eq!(bench.list().await, [first, second, third]);
    assert_eq!(bench.vault.keys().len(), 3);
    bench.stop().await;
}

#[tokio::test]
async fn an_unexpected_answer_from_the_page_is_shown_with_its_details() {
    let mut bench = Bench::start().await;
    bench.browser.will(&[Visit::Linger]);
    bench.send(ours());
    let url = waiting(bench.state().await);
    follow(
        &url,
        &[
            ("error", "server_error"),
            (
                "error_description",
                "AADSTS90033: A transient error has occurred.",
            ),
        ],
    )
    .await;
    let SignInFailure::Other { details } = failure(bench.state().await) else {
        panic!("not other");
    };
    assert!(details.contains("server_error"), "{details}");
    bench.stop().await;
}
