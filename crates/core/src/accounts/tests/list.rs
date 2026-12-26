//! The list: moving, removing with Undo, finishing removals, and what start-up and quitting do
//! with the removals left pending.

use std::sync::Arc;

use my_mail_auth::CredentialStoreError;
use my_mail_model::{AccountId, AppRegistration, DisplayName, NewAccount, OccurrenceTime};
use my_mail_store::{Agreed, EventDraftRow, NewDraft, OutboxRow, Store, StoreError};

use super::changing::until;
use super::support::{Bench, Call, FakeVault, FaultyRecords, Op, Person, Platform, failed};
use crate::accounts::manager::moved;
use crate::accounts::{AccountAction, AccountSummary, AccountsProblem, RemovalFacts};
use crate::{Command, Event};

/// A bench with `n` accounts, added through sign-in.
async fn with_accounts(n: u32) -> (Bench, Vec<AccountSummary>) {
    let mut bench = Bench::start().await;
    let mut accounts = Vec::new();
    for i in 1..=n {
        accounts.push(bench.add(&Person::work(i)).await);
    }
    (bench, accounts)
}

fn ids(list: &[AccountSummary]) -> Vec<AccountId> {
    list.iter().map(|account| account.id).collect()
}

#[tokio::test]
async fn query_lists_the_accounts_and_the_status_counts_them() {
    let (mut bench, accounts) = with_accounts(2).await;
    bench.send(Command::QueryAccounts);
    assert_eq!(bench.list().await, accounts);
    assert_eq!(bench.status.get().accounts, 2);
    bench.stop().await;
}

#[tokio::test]
async fn moving_an_account_saves_the_order_and_tells_the_screen_reader() {
    let (mut bench, accounts) = with_accounts(3).await;
    let [a, b, c] = [&accounts[0], &accounts[1], &accounts[2]];
    bench.send(Command::MoveAccount {
        account: c.id,
        position: 0,
    });
    assert_eq!(ids(&bench.list().await), [c.id, a.id, b.id]);
    assert_eq!(
        bench.next().await,
        Event::AccountMoved {
            account: c.clone(),
            position: 0,
            count: 3
        }
    );
    // A position past the end is the end.
    bench.send(Command::MoveAccount {
        account: c.id,
        position: 99,
    });
    assert_eq!(ids(&bench.list().await), [a.id, b.id, c.id]);
    assert_eq!(
        bench.next().await,
        Event::AccountMoved {
            account: c.clone(),
            position: 2,
            count: 3
        }
    );
    // Where it already is, or an account that is not here: nothing.
    bench.send(Command::MoveAccount {
        account: c.id,
        position: 2,
    });
    bench.send(Command::MoveAccount {
        account: AccountId::random(),
        position: 0,
    });
    bench.quiet().await;
    let rows = bench.rows().await;
    assert_eq!(
        rows.iter().map(|row| row.id).collect::<Vec<_>>(),
        [a.id, b.id, c.id]
    );
    // The order survives a restart.
    let mut bench = bench.restart().await;
    assert_eq!(ids(&bench.initial), [a.id, b.id, c.id]);
    bench.send(Command::MoveAccount {
        account: a.id,
        position: 1,
    });
    assert_eq!(ids(&bench.list().await), [b.id, a.id, c.id]);
    bench.next().await;
    let bench = bench.restart().await;
    assert_eq!(ids(&bench.initial), [b.id, a.id, c.id]);
    bench.stop().await;
}

#[tokio::test]
async fn a_move_that_meets_a_changed_list_reads_it_again_and_retries() {
    let (mut bench, accounts) = with_accounts(2).await;
    bench.records.fail(Call::Reorder, StoreError::OrderMismatch);
    bench.send(Command::MoveAccount {
        account: accounts[1].id,
        position: 0,
    });
    assert_eq!(ids(&bench.list().await), [accounts[1].id, accounts[0].id]);
    assert!(matches!(bench.next().await, Event::AccountMoved { .. }));
    // Twice in a row: the move is given up and reported.
    bench.records.fail(Call::Reorder, StoreError::OrderMismatch);
    bench.records.fail(Call::Reorder, StoreError::OrderMismatch);
    bench.send(Command::MoveAccount {
        account: accounts[1].id,
        position: 1,
    });
    assert_eq!(ids(&bench.list().await), [accounts[1].id, accounts[0].id]);
    let Event::AccountsProblem(problem) = bench.next().await else {
        panic!("no problem reported");
    };
    assert_eq!(problem.action, AccountAction::Move);
    assert_eq!(problem.account, accounts[1]);
    bench.stop().await;
}

#[tokio::test]
async fn a_move_the_database_refuses_is_reported_and_the_list_stays() {
    let (mut bench, accounts) = with_accounts(2).await;
    bench.records.fail(Call::Reorder, StoreError::Closed);
    bench.send(Command::MoveAccount {
        account: accounts[0].id,
        position: 1,
    });
    assert_eq!(bench.list().await, accounts);
    let Event::AccountsProblem(AccountsProblem {
        action,
        account,
        details,
    }) = bench.next().await
    else {
        panic!("no problem reported");
    };
    assert_eq!(action, AccountAction::Move);
    assert_eq!(account, accounts[0]);
    assert!(details.contains("\nTime (UTC): "), "{details}");
    bench.stop().await;
}

#[tokio::test]
async fn removing_hides_at_once_and_undo_brings_it_back_in_its_place() {
    let (mut bench, accounts) = with_accounts(3).await;
    let b = &accounts[1];
    let key = *bench.rows().await[1].identity.microsoft().unwrap();
    bench.send(Command::RemoveAccount { account: b.id });
    assert_eq!(ids(&bench.list().await), [accounts[0].id, accounts[2].id]);
    bench.count(2).await;
    assert_eq!(bench.next().await, Event::AccountRemoved(b.clone()));
    // Nothing is deleted yet.
    assert!(bench.rows().await[1].removal_pending);
    assert!(bench.vault.token(&key).is_some());
    assert!(
        bench.shared.tokens(b.id).is_none(),
        "its tokens are retired"
    );

    bench.send(Command::UndoRemoveAccount { account: b.id });
    assert_eq!(bench.list().await, accounts);
    bench.count(3).await;
    assert!(!bench.rows().await[1].removal_pending);
    assert!(bench.shared.tokens(b.id).is_some());
    // Undo of an account that is here is answered with the list again (the interface waits for
    // an answer to every Undo); so is Undo of an account nobody knows.
    bench.send(Command::UndoRemoveAccount { account: b.id });
    assert_eq!(bench.list().await, accounts);
    bench.send(Command::UndoRemoveAccount {
        account: AccountId::random(),
    });
    assert_eq!(bench.list().await, accounts);
    // Removing something unknown, finishing something not removed: nothing.
    bench.send(Command::RemoveAccount {
        account: AccountId::random(),
    });
    bench.send(Command::FinishRemovingAccount { account: b.id });
    bench.quiet().await;
    assert_eq!(bench.rows().await.len(), 3);
    bench.stop().await;
}

#[tokio::test]
async fn a_finished_removal_deletes_the_keyring_entry_and_the_row() {
    let (mut bench, accounts) = with_accounts(2).await;
    let key = *bench.rows().await[0].identity.microsoft().unwrap();
    bench.send(Command::RemoveAccount {
        account: accounts[0].id,
    });
    bench.list().await;
    bench.count(1).await;
    bench.next().await;
    bench.send(Command::FinishRemovingAccount {
        account: accounts[0].id,
    });
    until("the account is gone", async || {
        bench.rows().await.len() == 1
    })
    .await;
    bench.quiet().await;
    let rows = bench.rows().await;
    assert_eq!(rows[0].id, accounts[1].id);
    assert!(bench.vault.token(&key).is_none());
    assert_eq!(bench.vault.keys().len(), 1);
    // Too late for Undo: it says so, with the account's name.
    bench.send(Command::UndoRemoveAccount {
        account: accounts[0].id,
    });
    let Event::AccountsProblem(problem) = bench.next().await else {
        panic!("a late Undo is answered with a problem");
    };
    assert_eq!(problem.action, AccountAction::Undo);
    assert_eq!(problem.account, accounts[0]);
    assert!(
        problem.details.contains("already removed for good"),
        "{}",
        problem.details
    );
    bench.send(Command::FinishRemovingAccount {
        account: accounts[0].id,
    });
    bench.quiet().await;
    assert_eq!(bench.rows().await.len(), 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_removal_the_database_refuses_keeps_the_account() {
    let (mut bench, accounts) = with_accounts(1).await;
    bench.records.fail(Call::SetPending, StoreError::Closed);
    bench.send(Command::RemoveAccount {
        account: accounts[0].id,
    });
    assert_eq!(bench.list().await, accounts);
    let Event::AccountsProblem(problem) = bench.next().await else {
        panic!("no problem reported");
    };
    assert_eq!(problem.action, AccountAction::Remove);
    bench.quiet().await;
    assert!(!bench.rows().await[0].removal_pending);
    bench.stop().await;
}

#[tokio::test]
async fn an_undo_the_database_refuses_is_reported() {
    let (mut bench, accounts) = with_accounts(1).await;
    bench.send(Command::RemoveAccount {
        account: accounts[0].id,
    });
    bench.list().await;
    bench.count(0).await;
    bench.next().await;
    bench.records.fail(Call::SetPending, StoreError::Closed);
    bench.send(Command::UndoRemoveAccount {
        account: accounts[0].id,
    });
    assert_eq!(bench.list().await.len(), 0);
    let Event::AccountsProblem(problem) = bench.next().await else {
        panic!("no problem reported");
    };
    assert_eq!(problem.action, AccountAction::Undo);
    assert_eq!(problem.account.id, accounts[0].id);
    bench.stop().await;
}

#[tokio::test]
async fn a_removal_that_cannot_finish_stays_pending_and_is_retried_at_quit() {
    for keyring in [true, false] {
        let (mut bench, accounts) = with_accounts(1).await;
        let key = *bench.rows().await[0].identity.microsoft().unwrap();
        if keyring {
            bench.vault.fail(Op::Delete, CredentialStoreError::Locked);
        } else {
            bench.records.fail(Call::Remove, StoreError::Closed);
        }
        bench.send(Command::RemoveAccount {
            account: accounts[0].id,
        });
        bench.list().await;
        bench.count(0).await;
        bench.next().await;
        bench.send(Command::FinishRemovingAccount {
            account: accounts[0].id,
        });
        let Event::AccountsProblem(problem) = bench.next().await else {
            panic!("no problem reported");
        };
        assert_eq!(problem.action, AccountAction::Remove);
        assert_eq!(problem.account.id, accounts[0].id);
        let rows = bench.rows().await;
        assert_eq!(rows.len(), 1);
        assert!(rows[0].removal_pending);
        // Undo still works: it is not gone.
        bench.send(Command::UndoRemoveAccount {
            account: accounts[0].id,
        });
        assert_eq!(bench.list().await, accounts);
        bench.count(1).await;
        // Removed again and left: quitting finishes it.
        bench.send(Command::RemoveAccount {
            account: accounts[0].id,
        });
        bench.list().await;
        bench.count(0).await;
        bench.next().await;
        let (dir, vault, _) = bench.stop().await;
        assert!(vault.token(&key).is_none());
        let store = Store::open(dir.path()).await.unwrap();
        assert_eq!(store.accounts().await.unwrap().len(), 0);
        store.close().await.unwrap();
    }
}

#[tokio::test]
async fn removals_left_by_a_crash_are_finished_at_the_next_start() {
    // As a crash leaves them: one account whose removal was pending, one half-added (hidden,
    // with or without its keyring entry), one that is fine.
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(FakeVault::default());
    let store = Store::open(dir.path()).await.unwrap();
    let mut keys = Vec::new();
    for n in 1..=3 {
        let person = Person::work(n);
        let new = NewAccount::microsoft(
            person.key(),
            person.address().parse().unwrap(),
            DisplayName::new("Someone"),
            AppRegistration::MyMail,
        );
        let row = store.add_pending_account(new).await.unwrap();
        if n != 2 {
            vault.put(person.key(), "FAKE-REFRESH-TOKEN-0");
        }
        if n == 1 {
            // Confirmed, then removed: pending again.
            store.set_removal_pending(row.id, false).await.unwrap();
            store.set_removal_pending(row.id, true).await.unwrap();
        }
        if n == 3 {
            store.set_removal_pending(row.id, false).await.unwrap();
        }
        keys.push(person.key());
    }
    store.close().await.unwrap();

    let bench = Bench::start_over(dir, Arc::clone(&vault), None).await;
    assert_eq!(
        bench.initial.len(),
        1,
        "only the confirmed account is listed"
    );
    // The leftovers are finished in the background; quitting waits for them.
    let (dir, vault, _) = bench.stop().await;
    assert_eq!(vault.keys(), [keys[2]]);
    let store = Store::open(dir.path()).await.unwrap();
    let rows = store.accounts().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].identity, keys[2]);
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_failing_leftover_is_reported_and_kept_for_later() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(FakeVault::default());
    let store = Store::open(dir.path()).await.unwrap();
    let person = Person::work(1);
    store
        .add_pending_account(NewAccount::microsoft(
            person.key(),
            person.address().parse().unwrap(),
            DisplayName::new(""),
            AppRegistration::MyMail,
        ))
        .await
        .unwrap();
    vault.put(person.key(), "FAKE-REFRESH-TOKEN-0");
    // At start, and again at quit.
    vault.fail(Op::Delete, failed());
    vault.fail(Op::Delete, failed());
    let records = FaultyRecords::new(store);
    let mut bench = Bench::start_with(dir, records, vault, Platform::start().await).await;
    let Event::AccountsProblem(problem) = bench.next().await else {
        panic!("no problem reported");
    };
    assert_eq!(problem.action, AccountAction::Remove);
    assert!(problem.details.contains("keyring"), "{}", problem.details);
    let (dir, vault, platform) = bench.stop().await;
    assert!(vault.token(&person.key()).is_some());
    // The next start finishes it.
    let bench = Bench::start_over(dir, vault, Some(platform)).await;
    let (dir, vault, _) = bench.stop().await;
    assert_eq!(vault.keys().len(), 0);
    let store = Store::open(dir.path()).await.unwrap();
    assert_eq!(store.accounts().await.unwrap().len(), 0);
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_database_that_cannot_be_read_at_start_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).await.unwrap();
    let records = FaultyRecords::new(store);
    records.fail(Call::Accounts, StoreError::Closed);
    let platform = Platform::start().await;
    let (needs_tx, needs_rx) = tokio::sync::mpsc::unbounded_channel();
    let shared = Arc::new(crate::accounts::tokens::Shared::new(
        platform.authenticator(),
        Arc::new(FakeVault::default()),
        crate::accounts::manager::writes_lock(),
        needs_tx,
    ));
    let (event_tx, _event_rx) = tokio::sync::mpsc::unbounded_channel();
    let result = crate::accounts::assemble(
        records.clone(),
        shared,
        needs_rx,
        super::support::FakeBrowser::default(),
        tokio::sync::watch::channel(my_mail_sync::Connectivity::Unknown).1,
        crate::event::EventSink::new(event_tx),
        crate::status::StatusCell::default(),
    )
    .await;
    assert!(matches!(
        result,
        Err(crate::AccountsError::Store(StoreError::Closed))
    ));
    // The database was closed on the way out.
    assert!(matches!(
        records.store.accounts().await,
        Err(StoreError::Closed)
    ));
}

#[test]
fn moving_keeps_hidden_accounts_beside_their_neighbours() {
    use my_mail_model::{Account, Timestamp};
    let make = |n: u32, pending: bool| -> Account {
        let person = Person::work(n);
        Account {
            id: AccountId::random(),
            identity: person.key().into(),
            address: person.address().parse().unwrap(),
            display_name: DisplayName::new(""),
            registration: AppRegistration::MyMail,
            access: my_mail_model::MailAccess::Graph,
            added_at: Timestamp::from_unix_millis(0),
            position: n,
            removal_pending: pending,
        }
    };
    // a, (h), b, c
    let list = [
        make(0, false),
        make(1, true),
        make(2, false),
        make(3, false),
    ];
    let [a, h, b, c] = [list[0].id, list[1].id, list[2].id, list[3].id];
    assert_eq!(moved(&list, c, 0), [c, a, h, b]);
    assert_eq!(moved(&list, a, 1), [h, b, a, c]);
    assert_eq!(moved(&list, a, 2), [h, b, c, a]);
    assert_eq!(moved(&list, b, 0), [b, a, h, c]);
    assert_eq!(moved(&list, a, 9), [h, b, c, a]);
    // Only hidden others.
    let lonely = [make(0, true), make(1, false)];
    assert_eq!(
        moved(&lonely, lonely[1].id, 0),
        [lonely[1].id, lonely[0].id]
    );
}

#[tokio::test]
async fn an_undo_while_the_removal_is_being_finished_is_too_late() {
    let (mut bench, accounts) = with_accounts(1).await;
    bench.send(Command::RemoveAccount {
        account: accounts[0].id,
    });
    bench.list().await;
    bench.count(0).await;
    bench.next().await;
    // The keyring delete waits; the removal is being finished meanwhile.
    let gate = bench.vault.hold(Op::Delete);
    bench.send(Command::FinishRemovingAccount {
        account: accounts[0].id,
    });
    bench.send(Command::UndoRemoveAccount {
        account: accounts[0].id,
    });
    let Event::AccountsProblem(problem) = bench.next().await else {
        panic!("Undo during the finish is answered with a problem");
    };
    assert_eq!(problem.action, AccountAction::Undo);
    assert_eq!(problem.account, accounts[0]);
    gate.send(()).unwrap();
    bench.quiet().await;
    assert_eq!(bench.rows().await.len(), 0);
    bench.stop().await;
}

#[tokio::test]
#[allow(clippy::too_many_lines, reason = "one scene after the other")]
async fn what_a_removal_would_lose_is_told_before_it() {
    let (mut bench, accounts) = with_accounts(2).await;
    let store = bench.records.store.clone();
    let facts = |account: usize, changes, unsent| RemovalFacts {
        account: accounts[account].clone(),
        changes,
        unsent,
        event_drafts: 0,
        snoozed: 0,
    };
    let ask = |account: usize| Command::DescribeRemoval {
        account: accounts[account].id,
    };
    bench.send(ask(0));
    let nothing = facts(0, 0, 0);
    assert!(nothing.loses_nothing());
    let snoozed = RemovalFacts {
        snoozed: 1,
        ..nothing.clone()
    };
    assert!(!snoozed.loses_nothing(), "nobody would bring it back");
    assert_eq!(bench.next().await, Event::Removal(nothing));

    let colour = my_mail_model::CategoryColour::NONE;
    let made = store.create_category(accounts[0].id, "Red".to_owned(), colour, None);
    made.await.unwrap().unwrap();
    let draft = store.add_draft(NewDraft {
        account: accounts[0].id,
        key: "k".to_owned(),
        fields: "{}".to_owned(),
        body: String::new(),
        server: None,
    });
    let row = OutboxRow {
        state: "queued".to_owned(),
        attempts: 0,
        counted: 0,
        unanswered: false,
        uploads_pending: false,
        queued_at: my_mail_model::Timestamp::now(),
        agreed: Agreed {
            version: 1,
            account: accounts[0].id,
            files: Vec::new(),
            protection: my_mail_store::Protection::None,
        },
    };
    store.write_outbox(draft.await.unwrap(), row).await.unwrap();
    bench.send(ask(0));
    let (both, none) = (facts(0, 1, 1), facts(1, 0, 0));
    assert!(!both.loses_nothing());
    assert_eq!(bench.next().await, Event::Removal(both.clone()));
    bench.send(ask(1));
    assert_eq!(bench.next().await, Event::Removal(none));

    // A draft that is not saved there is a change of its own.
    let draft = store.add_draft(NewDraft {
        account: accounts[0].id,
        key: "l".to_owned(),
        fields: "{}".to_owned(),
        body: String::new(),
        server: None,
    });
    draft.await.unwrap();
    let both = facts(0, 2, 1);
    bench.send(ask(0));
    assert_eq!(bench.next().await, Event::Removal(both.clone()));

    // An event that is being written is nowhere else either.
    let now = my_mail_model::Timestamp::now();
    let event = EventDraftRow {
        id: None,
        account: accounts[1].id,
        calendar: None,
        event: None,
        is_change: false,
        fields: "{}".to_owned(),
        time: OccurrenceTime::Timed(now, now),
        files: Vec::new(),
        changed_at: now,
    };
    store.keep_event_draft(event).await.unwrap();
    bench.send(ask(1));
    let written = RemovalFacts {
        event_drafts: 1,
        ..facts(1, 0, 0)
    };
    assert!(!written.loses_nothing());
    assert_eq!(bench.next().await, Event::Removal(written));

    // Asking changed nothing. Removed, it is answered with the list; and back, nothing was lost.
    assert!(!bench.rows().await[0].removal_pending);
    bench.send(Command::RemoveAccount {
        account: accounts[0].id,
    });
    bench.list().await;
    bench.count(1).await;
    bench.next().await;
    bench.send(ask(0));
    assert_eq!(ids(&bench.list().await), [accounts[1].id]);
    bench.send(Command::UndoRemoveAccount {
        account: accounts[0].id,
    });
    bench.list().await;
    bench.count(2).await;
    bench.send(ask(0));
    assert_eq!(bench.next().await, Event::Removal(both));

    // The database cannot say: that is told too.
    let broken = StoreError::NotFound { id: accounts[0].id };
    bench.records.fail(Call::NotOnServer, broken);
    bench.send(ask(0));
    bench.list().await;
    let Event::AccountsProblem(problem) = bench.next().await else {
        panic!("a question that cannot be answered is a problem");
    };
    assert_eq!(problem.action, AccountAction::Remove);
    bench.stop().await;
}
