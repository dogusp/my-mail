//! Any sequence of moves, removals, Undos and finished removals against a model of the list: the
//! manager always shows what the model says, and after quitting the database and the keyring
//! hold exactly the accounts that were left. A second model mixes sign-ins in: adding someone
//! new, adding someone back in their undo window (with the same registration, or another one,
//! which replaces them), adding someone who is here, and cancelling while the sign-in is saved.

use std::collections::HashMap;
use std::sync::Arc;

use my_mail_model::{AccountId, AppRegistration, DisplayName, IdentityKey, NewAccount};
use my_mail_store::Store;
use proptest::prelude::*;

use super::support::{Bench, CLIENT, FakeVault, Person, TENANT};
use crate::accounts::{AccountSummary, ParentWindow, SignInFailure, SignInState, SignInTarget};
use crate::{Command, Event};

#[derive(Debug, Clone)]
enum Op {
    Move(usize, usize),
    Remove(usize),
    Undo(usize),
    Finish(usize),
}

fn op(accounts: usize) -> impl Strategy<Value = Op> {
    prop_oneof![
        (0..accounts, 0..accounts + 1).prop_map(|(i, to)| Op::Move(i, to)),
        (0..accounts).prop_map(Op::Remove),
        (0..accounts).prop_map(Op::Undo),
        (0..accounts).prop_map(Op::Finish),
    ]
}

/// The list as the user should see it: every account still there, in order, and whether its
/// removal is pending.
#[derive(Debug, Clone, PartialEq)]
struct Model(Vec<(AccountId, bool)>);

impl Model {
    fn visible(&self) -> Vec<AccountId> {
        self.0
            .iter()
            .filter(|(_, pending)| !pending)
            .map(|(id, _)| *id)
            .collect()
    }

    fn state(&self, id: AccountId) -> Option<bool> {
        self.0.iter().find(|(row, _)| *row == id).map(|(_, p)| *p)
    }

    fn set(&mut self, id: AccountId, pending: bool) {
        for row in &mut self.0 {
            if row.0 == id {
                row.1 = pending;
            }
        }
    }

    /// Applies `op`; returns whether the visible list changed (and an event is due).
    fn apply(&mut self, op: &Op, ids: &[AccountId]) -> bool {
        match *op {
            Op::Move(i, to) => {
                let id = ids[i];
                if self.state(id) != Some(false) {
                    return false;
                }
                let before = self.visible();
                let to = to.min(before.len() - 1);
                // Where it already is, nothing moves, hidden accounts included.
                if before[to] == id {
                    return false;
                }
                // The others keep their order, hidden ones included; the account goes before
                // the visible account now at `to`, or after the last visible one.
                let mut rest: Vec<(AccountId, bool)> = self
                    .0
                    .iter()
                    .copied()
                    .filter(|(row, _)| *row != id)
                    .collect();
                let slots: Vec<usize> = rest
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, pending))| !pending)
                    .map(|(index, _)| index)
                    .collect();
                let at = slots
                    .get(to)
                    .copied()
                    .unwrap_or_else(|| slots.last().map_or(0, |last| last + 1));
                rest.insert(at, (id, false));
                self.0 = rest;
                self.visible() != before
            }
            Op::Remove(i) => {
                if self.state(ids[i]) == Some(false) {
                    self.set(ids[i], true);
                    true
                } else {
                    false
                }
            }
            Op::Undo(i) => {
                if self.state(ids[i]) == Some(true) {
                    self.set(ids[i], false);
                    true
                } else {
                    false
                }
            }
            Op::Finish(i) => {
                if self.state(ids[i]) == Some(true) {
                    self.0.retain(|(row, _)| *row != ids[i]);
                }
                false
            }
        }
    }
}

fn command(op: &Op, ids: &[AccountId]) -> Command {
    match *op {
        Op::Move(i, position) => Command::MoveAccount {
            account: ids[i],
            position,
        },
        Op::Remove(i) => Command::RemoveAccount { account: ids[i] },
        Op::Undo(i) => Command::UndoRemoveAccount { account: ids[i] },
        Op::Finish(i) => Command::FinishRemovingAccount { account: ids[i] },
    }
}

async fn run(accounts: usize, ops: Vec<Op>) {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(FakeVault::default());
    let store = Store::open(dir.path()).await.unwrap();
    let mut ids = Vec::new();
    let mut keys: Vec<(AccountId, IdentityKey)> = Vec::new();
    for n in 0..accounts {
        let person = Person::work(u32::try_from(n).unwrap() + 1);
        let row = store
            .add_account(NewAccount::microsoft(
                person.key(),
                person.address().parse().unwrap(),
                DisplayName::new("Someone"),
                AppRegistration::MyMail,
            ))
            .await
            .unwrap();
        vault.put(person.key(), "FAKE-REFRESH-TOKEN-0");
        ids.push(row.id);
        keys.push((row.id, person.key()));
    }
    store.close().await.unwrap();
    let mut model = Model(ids.iter().map(|id| (*id, false)).collect());
    let mut bench = Bench::start_over(dir, Arc::clone(&vault), None).await;

    for op in &ops {
        // Every Undo is answered: the list again for an account that is here, a problem for one
        // whose removal was finished.
        let (mut again, mut too_late) = (false, false);
        if let Op::Undo(i) = *op {
            again = model.state(ids[i]) == Some(false);
            too_late = model.state(ids[i]).is_none();
        }
        let changed = model.apply(op, &ids);
        bench.send(command(op, &ids));
        bench.send(Command::QueryAccounts);
        let mut lists = usize::from(changed) + usize::from(again) + 1;
        while lists > 0 {
            match bench.next().await {
                Event::Accounts(list) => {
                    lists -= 1;
                    let shown: Vec<AccountId> = list.iter().map(|a| a.id).collect();
                    assert_eq!(shown, model.visible(), "after {op:?}");
                }
                Event::AccountsProblem(problem) => {
                    assert!(too_late, "{problem:?} after {op:?}");
                    assert_eq!(problem.action, crate::accounts::AccountAction::Undo);
                    too_late = false;
                }
                Event::AccountMoved {
                    account,
                    position,
                    count,
                } => {
                    let visible = model.visible();
                    assert_eq!(visible[position], account.id);
                    assert_eq!(count, visible.len());
                }
                Event::AccountRemoved(account) => {
                    assert_eq!(model.state(account.id), Some(true));
                }
                Event::Status(status) => assert_eq!(status.accounts, model.visible().len()),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(!too_late, "a late Undo after {op:?} was answered");
    }

    let (dir, vault, _) = bench.stop().await;
    let store = Store::open(dir.path()).await.unwrap();
    let rows = store.accounts().await.unwrap();
    store.close().await.unwrap();
    let left = model.visible();
    assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), left);
    assert!(rows.iter().all(|row| !row.removal_pending));
    let mut expected: Vec<IdentityKey> = keys
        .iter()
        .filter(|(id, _)| left.contains(id))
        .map(|(_, key)| *key)
        .collect();
    expected.sort_by_key(IdentityKey::keyring_key);
    assert_eq!(vault.keys(), expected);
}

proptest! {
    #![proptest_config(ProptestConfig::default())]

    #[test]
    fn any_sequence_of_list_changes_matches_the_model(
        (accounts, ops) in (1usize..5).prop_flat_map(|n| (Just(n), prop::collection::vec(op(n), 0..14)))
    ) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(run(accounts, ops));
    }
}

// ----- Sign-ins mixed with list changes -----

/// How many people the sign-in model knows; the first ones are there at the start.
const PEOPLE: usize = 4;

#[derive(Debug, Clone)]
enum Step {
    /// A list change on person `n`'s account (its current one, or its last one if it has none).
    List(Op),
    /// Person `person` signs in with my-mail's registration or the organisation's; `cancel`
    /// presses Cancel once the sign-in is being saved.
    SignIn {
        person: usize,
        organisation: bool,
        cancel: bool,
    },
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        op(PEOPLE).prop_map(Step::List),
        (0..PEOPLE, any::<bool>(), any::<bool>()).prop_map(|(person, organisation, cancel)| {
            Step::SignIn {
                person,
                organisation,
                cancel,
            }
        }),
    ]
}

/// One account as the model has it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Row {
    person: usize,
    organisation: bool,
    pending: bool,
}

/// What a sign-in ends with.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Ending {
    /// "Getting your mail…": added, brought back, or replaced.
    SignedIn,
    /// "Already in my-mail"; `renewed` when its sign-in was renewed quietly (same registration),
    /// which shows the list again.
    AlreadyHere { renewed: bool },
}

/// The accounts in order, by person.
#[derive(Debug, Clone, Default)]
struct People(Vec<Row>);

impl People {
    fn visible(&self) -> Vec<usize> {
        self.0
            .iter()
            .filter(|row| !row.pending)
            .map(|row| row.person)
            .collect()
    }

    fn row(&mut self, person: usize) -> Option<&mut Row> {
        self.0.iter_mut().find(|row| row.person == person)
    }

    /// Applies a list change; returns whether the visible list changed.
    fn apply(&mut self, op: &Op) -> bool {
        // The same rules as `Model`, on rows of people.
        let mut by_id = Model(
            self.0
                .iter()
                .map(|row| (person_id(row.person), row.pending))
                .collect(),
        );
        let ids: Vec<AccountId> = (0..PEOPLE).map(person_id).collect();
        let changed = by_id.apply(op, &ids);
        let rows = by_id
            .0
            .iter()
            .map(|(id, pending)| {
                let person = ids.iter().position(|known| known == id).unwrap();
                let organisation = self
                    .0
                    .iter()
                    .find(|row| row.person == person)
                    .unwrap()
                    .organisation;
                Row {
                    person,
                    organisation,
                    pending: *pending,
                }
            })
            .collect();
        self.0 = rows;
        changed
    }

    /// Applies a sign-in and says how it ends.
    fn sign_in(&mut self, person: usize, organisation: bool) -> Ending {
        let Some(row) = self.row(person) else {
            self.0.push(Row {
                person,
                organisation,
                pending: false,
            });
            return Ending::SignedIn;
        };
        let same = row.organisation == organisation;
        match (row.pending, same) {
            (false, same) => Ending::AlreadyHere { renewed: same },
            (true, true) => {
                row.pending = false;
                Ending::SignedIn
            }
            (true, false) => {
                self.0.retain(|row| row.person != person);
                self.0.push(Row {
                    person,
                    organisation,
                    pending: false,
                });
                Ending::SignedIn
            }
        }
    }
}

/// A stand-in id per person, for running `Model`'s rules on people.
fn person_id(person: usize) -> AccountId {
    let hex = format!("{:08x}-0000-4000-8000-000000000000", person + 1);
    hex.parse().unwrap()
}

fn person(n: usize) -> Person {
    Person::work(u32::try_from(n).unwrap() + 1)
}

fn addresses(people: &[usize]) -> Vec<String> {
    people.iter().map(|n| person(*n).address()).collect()
}

fn shown(list: &[AccountSummary]) -> Vec<String> {
    list.iter().map(|account| account.address.clone()).collect()
}

/// The harness: the bench, the model, and each person's current (or last) account id.
struct Mixed {
    bench: Bench,
    people: People,
    ids: HashMap<usize, AccountId>,
}

impl Mixed {
    /// The id to send for person `n`: its account's, its last one's, or one nobody has.
    fn id(&self, n: usize) -> AccountId {
        self.ids.get(&n).copied().unwrap_or_else(|| person_id(n))
    }

    fn learn(&mut self, list: &[AccountSummary]) {
        for account in list {
            let n = (0..PEOPLE)
                .find(|n| person(*n).address() == account.address)
                .unwrap();
            self.ids.insert(n, account.id);
        }
    }

    async fn list_change(&mut self, op: &Op) {
        // Every Undo is answered: the list again for an account that is here or was never known,
        // a problem for one whose removal was finished.
        let (mut again, mut too_late) = (false, false);
        if let Op::Undo(n) = *op {
            match self.people.0.iter().find(|row| row.person == n) {
                Some(row) => again = !row.pending,
                None if self.ids.contains_key(&n) => too_late = true,
                None => again = true,
            }
        }
        let changed = self.people.apply(op);
        let command = match *op {
            Op::Move(n, position) => Command::MoveAccount {
                account: self.id(n),
                position,
            },
            Op::Remove(n) => Command::RemoveAccount {
                account: self.id(n),
            },
            Op::Undo(n) => Command::UndoRemoveAccount {
                account: self.id(n),
            },
            Op::Finish(n) => Command::FinishRemovingAccount {
                account: self.id(n),
            },
        };
        self.bench.send(command);
        self.bench.send(Command::QueryAccounts);
        let expected = addresses(&self.people.visible());
        let mut lists = usize::from(changed) + usize::from(again) + 1;
        while lists > 0 {
            match self.bench.next().await {
                Event::Accounts(list) => {
                    lists -= 1;
                    assert_eq!(shown(&list), expected, "after {op:?}");
                }
                Event::AccountsProblem(problem) => {
                    assert!(too_late, "{problem:?} after {op:?}");
                    assert_eq!(problem.action, crate::accounts::AccountAction::Undo);
                    too_late = false;
                }
                Event::Status(status) => assert_eq!(status.accounts, expected.len()),
                Event::AccountMoved { account, .. } | Event::AccountRemoved(account) => {
                    assert!(self.ids.values().any(|id| *id == account.id));
                }
                other => panic!("unexpected {other:?} after {op:?}"),
            }
        }
        assert!(!too_late, "a late Undo after {op:?} was answered");
    }

    async fn sign_in(&mut self, n: usize, organisation: bool, cancel: bool) {
        let ending = self.people.sign_in(n, organisation);
        // Only a sign-in that is saved can be cancelled while it is.
        let cancel = cancel && ending == Ending::SignedIn;
        let expected = addresses(&self.people.visible());
        self.bench.platform.signs_in(&person(n));
        self.bench.send(Command::StartSignIn {
            attempt: crate::SignInAttempt::default(),
            target: if organisation {
                SignInTarget::Organisation {
                    client_id: CLIENT.to_owned(),
                    tenant: TENANT.to_owned(),
                }
            } else {
                SignInTarget::Ours
            },
            window: ParentWindow::none(),
        });
        let mut cancelled = false;
        let mut listed = false;
        loop {
            match self.bench.next().await {
                Event::SignIn {
                    state: SignInState::WaitingForBrowser { .. },
                    ..
                } => {}
                Event::SignIn {
                    state: SignInState::Finishing,
                    ..
                } => {
                    if cancel {
                        self.bench.send(Command::CancelSignIn {
                            attempt: crate::SignInAttempt::default(),
                        });
                    }
                }
                Event::SignIn {
                    state: SignInState::Idle,
                    ..
                } => {
                    assert!(cancel);
                    cancelled = true;
                }
                Event::Accounts(list) => {
                    assert_eq!(shown(&list), expected, "sign-in of {n}");
                    self.learn(&list);
                    listed = true;
                }
                Event::Status(status) => assert_eq!(status.accounts, expected.len()),
                Event::SignIn {
                    state: SignInState::SignedIn { account },
                    ..
                } => {
                    assert_eq!(ending, Ending::SignedIn);
                    assert!(!cancelled, "nothing is announced after Cancel");
                    assert_eq!(account.address, person(n).address());
                    self.ids.insert(n, account.id);
                    if !cancel {
                        break;
                    }
                }
                Event::SignIn {
                    state: SignInState::Failed(SignInFailure::AlreadyAdded { existing }),
                    ..
                } => {
                    let Ending::AlreadyHere { renewed } = ending else {
                        panic!("{n} was not here");
                    };
                    assert_eq!(listed, renewed);
                    assert_eq!(existing.address, person(n).address());
                    break;
                }
                other => panic!("unexpected {other:?} in the sign-in of {n}"),
            }
            if cancel && cancelled && listed {
                break;
            }
        }
        // Everything the sign-in caused has been told before this answer (after a cancel, the
        // count may still follow its list).
        self.bench.send(Command::QueryAccounts);
        loop {
            match self.bench.next().await {
                Event::Accounts(list) => {
                    assert_eq!(shown(&list), expected);
                    break;
                }
                Event::Status(status) if cancel => {
                    assert_eq!(status.accounts, expected.len());
                }
                other => panic!("unexpected {other:?} after the sign-in of {n}"),
            }
        }
    }
}

async fn run_mixed(present: usize, steps: Vec<Step>) {
    let dir = tempfile::tempdir().unwrap();
    let vault = Arc::new(FakeVault::default());
    let store = Store::open(dir.path()).await.unwrap();
    let mut ids = HashMap::new();
    let mut rows = Vec::new();
    for n in 0..present {
        let someone = person(n);
        let row = store
            .add_account(NewAccount::microsoft(
                someone.key(),
                someone.address().parse().unwrap(),
                DisplayName::new("Someone"),
                AppRegistration::MyMail,
            ))
            .await
            .unwrap();
        vault.put(someone.key(), "FAKE-REFRESH-TOKEN-0");
        ids.insert(n, row.id);
        rows.push(Row {
            person: n,
            organisation: false,
            pending: false,
        });
    }
    store.close().await.unwrap();
    let bench = Bench::start_over(dir, Arc::clone(&vault), None).await;
    let mut mixed = Mixed {
        bench,
        people: People(rows),
        ids,
    };
    for step in &steps {
        match *step {
            Step::List(ref op) => mixed.list_change(op).await,
            Step::SignIn {
                person,
                organisation,
                cancel,
            } => mixed.sign_in(person, organisation, cancel).await,
        }
    }

    let Mixed { bench, people, .. } = mixed;
    let (dir, vault, _) = bench.stop().await;
    let store = Store::open(dir.path()).await.unwrap();
    let rows = store.accounts().await.unwrap();
    store.close().await.unwrap();
    let left = people.visible();
    assert_eq!(
        rows.iter()
            .map(|row| row.address.as_str().to_owned())
            .collect::<Vec<_>>(),
        addresses(&left)
    );
    assert!(rows.iter().all(|row| !row.removal_pending));
    for (row, n) in rows.iter().zip(&left) {
        let organisation = people
            .0
            .iter()
            .find(|r| r.person == *n)
            .unwrap()
            .organisation;
        assert_eq!(
            matches!(row.registration, AppRegistration::Organisation { .. }),
            organisation,
            "the registration of {n}"
        );
    }
    let mut expected: Vec<IdentityKey> = left.iter().map(|n| person(*n).key()).collect();
    expected.sort_by_key(IdentityKey::keyring_key);
    assert_eq!(vault.keys(), expected);
}

proptest! {
    // Each sign-in is a whole flow over HTTP; fewer cases keep the suite quick.
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn sign_ins_mixed_with_list_changes_match_the_model(
        present in 0usize..=3,
        steps in prop::collection::vec(step(), 0..12),
    ) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(run_mixed(present, steps));
    }
}
