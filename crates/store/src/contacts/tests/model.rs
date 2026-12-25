//! Random histories: what somebody else does at two servers, what the user does here, pages that break off, lists that lag
//! behind, contacts that are listed in part, answers and requests that are lost, refusals, and my-mail being ended at any time.
//!
//! After every step, what is shown is what comes out when it is worked out again from nothing. In the end, when everything has its
//! outcome, the screen has what the servers have. That no call is ever made in another form than the first time, that nothing
//! is made twice, and that no change of ours runs into one of our own, is checked by the servers ([`super::world`]).

use my_mail_model::{ContactWish, ContactWork, GroupKey};
use proptest::prelude::*;

use super::super::news::MISSED;
use super::super::*;
use super::world::{Fate, Kind, LATER, Somebody, World, card, email, id};
use crate::{ItemCall, ItemState, ItemsAdded};

/// What happens next, and numbers for which and how.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// Somebody else.
    Elsewhere(u8, u8, u8),
    /// The user.
    User(u8, u8, u8),
    /// The user does something with a group.
    Group(u8, u8, u8),
    Page(u8, u8),
    /// A list lags behind by so many changes.
    Lag(u8),
    Anew(u8),
    Ask(u8, u8),
    Undo,
    Decide(u8),
    Read,
    Apart(u8, u8),
    Restart,
    Later,
    /// The second account goes, or comes back.
    Hide,
}

fn step() -> impl Strategy<Value = Step> {
    let any = any::<u8>;
    prop_oneof![
        5 => (any(), any(), any()).prop_map(|(a, b, c)| Step::Elsewhere(a, b, c)),
        8 => (any(), any(), any()).prop_map(|(a, b, c)| Step::User(a, b, c)),
        8 => (any(), any(), any()).prop_map(|(a, b, c)| Step::Group(a, b, c)),
        6 => (any(), any()).prop_map(|(a, b)| Step::Page(a, b)),
        1 => any().prop_map(Step::Lag),
        1 => any().prop_map(Step::Anew),
        10 => (any(), any()).prop_map(|(a, b)| Step::Ask(a, b)),
        1 => Just(Step::Undo),
        2 => any().prop_map(Step::Decide),
        1 => Just(Step::Read),
        1 => (any(), any()).prop_map(|(a, b)| Step::Apart(a, b)),
        1 => Just(Step::Restart),
        1 => Just(Step::Later),
        1 => Just(Step::Hide),
    ]
}

/// Few enough that people share them.
const ADDRESSES: [&str; 5] = [
    "ann@example.com",
    "Ben@example.com",
    "info@example.org",
    "cat@example.net",
    "dan@example.com",
];
const NAMES: [&str; 6] = ["Ann Lee", "Ben Lee", "Cat Ode", "Dan", "ann lee", "Eve Fox"];
const BOARDS: [&str; 3] = ["board", "team", "crew"];

struct History {
    world: World,
    held: Option<i64>,
    is_hidden: bool,
}

fn pick<T: Clone>(all: &[T], which: u8) -> Option<T> {
    all.get(usize::from(which) % all.len().max(1)).cloned()
}

fn addresses(how: u8) -> Vec<String> {
    let first = ADDRESSES[usize::from(how) % ADDRESSES.len()];
    let second = ADDRESSES[usize::from(how / 8) % ADDRESSES.len()];
    match how % 7 {
        0 => Vec::new(),
        1 | 2 => vec![first.to_owned(), second.to_owned()],
        _ => vec![first.to_owned()],
    }
}

fn note(how: u8) -> String {
    match how % 4 {
        0 => String::new(),
        1 => "short".to_owned(),
        _ => format!("a long note {how}"),
    }
}

impl History {
    fn account(&self, which: u8) -> usize {
        usize::from(which / 128) % self.world.servers.len()
    }

    fn elsewhere(&mut self, what: u8, which: u8, how: u8) {
        let account = self.account(which);
        let server = &mut self.world.servers[account];
        let place = usize::from(how) % server.places.len();
        let people: Vec<_> = server.there.people.keys().cloned().collect();
        let boards: Vec<_> = server.there.boards.keys().cloned().collect();
        let name = NAMES[usize::from(how) % NAMES.len()];
        let Some(person) = pick(&people, which).filter(|_| !what.is_multiple_of(9)) else {
            let emails = addresses(how);
            let emails: Vec<_> = emails.iter().map(String::as_str).collect();
            server.add(Somebody::new(place, name, &emails));
            return;
        };
        let has_boards = server.kind != Kind::Names;
        match what % 9 {
            1 => server.change(&person, |one| name.clone_into(&mut one.name)),
            2 => server.change(&person, |one| one.emails = addresses(how)),
            3 => server.change(&person, |one| one.notes = note(how)),
            4 => server.delete(&person),
            5 if server.kind == Kind::Items => {
                server.rename(&person);
            }
            // To another folder.
            5 => server.change(&person, |one| one.place = place),
            6 if has_boards => {
                server.add_board(BOARDS[usize::from(how) % 3]);
            }
            7 if has_boards => match pick(&boards, which) {
                Some(board) if how.is_multiple_of(3) => server.delete(&board),
                Some(board) => server.rename_board(&board, BOARDS[usize::from(how) % 3]),
                None => {}
            },
            _ => {
                let board = if has_boards {
                    pick(&boards, how)
                } else {
                    Some(BOARDS[usize::from(how) % 3].to_owned())
                };
                if let Some(board) = board {
                    server.regroup(&person, &board, how.is_multiple_of(2), true);
                }
            }
        }
    }

    async fn someone(&self, account: usize, which: u8) -> Option<OpenContact> {
        let everybody = self.world.everybody(account).await;
        match pick(&everybody, which) {
            Some(contact) => Some(self.world.open(contact).await),
            None => None,
        }
    }

    async fn place_of(&self, open: &OpenContact) -> String {
        let places = self.world.store.contact_places().await.unwrap();
        let place = places.iter().find(|one| one.id == open.place).unwrap();
        place.record.id.as_str().to_owned()
    }

    fn is_shown(&self, account: usize) -> bool {
        !(self.is_hidden && account == 1)
    }

    async fn user(&mut self, what: u8, which: u8, how: u8) {
        let account = self.account(which);
        if !self.is_shown(account) {
            return;
        }
        let place = self.world.servers[account].places[0];
        let has_stars = self.world.servers[account].kind == Kind::Items;
        let found = self.someone(account, which).await;
        let name = NAMES[usize::from(how) % NAMES.len()];
        let Some(open) = found.filter(|_| !what.is_multiple_of(6)) else {
            let groups = self.world.store.contact_groups().await.unwrap();
            let own: Vec<_> = groups
                .iter()
                .filter(|group| group.account == self.world.accounts[account])
                .collect();
            let mut keys = Vec::new();
            if let Some(group) = pick(&own, how).filter(|_| how.is_multiple_of(2)) {
                let open = self.world.store.open_contact_group(group.id).await.unwrap();
                keys.push(open.unwrap().key);
            }
            let work = ContactWork::Create {
                key: self.world.key(),
                card: Box::new(card(name, &addresses(how), &note(how))),
                groups: keys,
            };
            self.add(account, place, work, None, how).await;
            return;
        };
        let wish = |wish: ContactWish| ContactWork::Change {
            id: open.record.id.clone(),
            wish: Box::new(wish),
        };
        let work = match what % 6 {
            1 => wish(ContactWish {
                name: Some(card(name, &[], "").name),
                ..ContactWish::default()
            }),
            2 => wish(ContactWish {
                emails: Some(addresses(how).iter().map(|one| email(one)).collect()),
                ..ContactWish::default()
            }),
            3 if open.has_to_be_read || !open.record.in_part.is_empty() => return,
            3 => wish(ContactWish {
                notes: Some(note(how)),
                ..ContactWish::default()
            }),
            4 => ContactWork::Delete {
                id: open.record.id.clone(),
            },
            _ if has_stars => ContactWork::Favourite {
                id: open.record.id.clone(),
                is_favourite: how.is_multiple_of(2),
            },
            _ => {
                let is_star = how.is_multiple_of(2);
                self.world
                    .store
                    .set_star_here(open.id, is_star)
                    .await
                    .unwrap();
                return;
            }
        };
        let place = self.place_of(&open).await;
        let kept = work.seen().and(open.kept);
        self.add(account, &place, work, kept, how).await;
    }

    async fn add(
        &mut self,
        account: usize,
        place: &str,
        work: ContactWork,
        kept: Option<my_mail_model::Kept>,
        how: u8,
    ) {
        let is_held = how.is_multiple_of(5);
        let shown = format!("{work:?}");
        let added = self
            .world
            .add(vec![(account, place, work, kept)], is_held)
            .await;
        let ItemsAdded::Step(step) = added else {
            panic!("{added:?} {shown}")
        };
        self.held = is_held.then_some(step);
    }

    async fn group(&mut self, what: u8, which: u8, how: u8) {
        let account = self.account(which);
        if !self.is_shown(account) {
            return;
        }
        let kind = self.world.servers[account].kind;
        let open = self.someone(account, how).await;
        let mut members = Vec::new();
        if let Some(open) = &open {
            members.push(my_mail_model::Member {
                place: id(&self.place_of(open).await),
                id: open.record.id.clone(),
                uid: open.record.uid.clone(),
            });
        }
        let groups = self.world.store.contact_groups().await.unwrap();
        let own: Vec<_> = groups
            .iter()
            .filter(|group| group.account == self.world.accounts[account])
            .collect();
        let name = BOARDS[usize::from(how) % 3].to_owned();
        let Some(group) = pick(&own, which).filter(|_| !what.is_multiple_of(5)) else {
            let work = if kind == Kind::Names {
                if members.is_empty() {
                    return;
                }
                ContactWork::ChangeMembers {
                    group: GroupKey::Name(name),
                    join: members,
                    leave: Vec::new(),
                }
            } else {
                ContactWork::CreateGroup {
                    key: self.world.key(),
                    name,
                    members,
                }
            };
            return self.add(account, "main", work, None, how).await;
        };
        let there = self
            .world
            .store
            .open_contact_group(group.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            there.group.people as usize,
            there.members.len() + there.others.len()
        );
        let all: Vec<_> = there
            .members
            .iter()
            .map(|(_, member)| member.clone())
            .collect();
        let is_in = members.first().is_some_and(|one| all.contains(one));
        let work = match what % 5 {
            1 => ContactWork::RenameGroup {
                group: there.key,
                from: there.group.name,
                to: name,
                members: all,
            },
            2 => ContactWork::DeleteGroup {
                group: there.key,
                members: all,
            },
            _ if members.is_empty() => return,
            _ => {
                let (join, leave) = if is_in {
                    (Vec::new(), members)
                } else {
                    (members, Vec::new())
                };
                ContactWork::ChangeMembers {
                    group: there.key,
                    join,
                    leave,
                }
            }
        };
        self.add(account, "main", work, None, how).await;
    }

    /// The user decides about something that stopped: again, again as it is now, or not at all.
    async fn decide(&mut self, how: u8) {
        let waiting = self.world.store.waiting_items().await.unwrap();
        let stopped = waiting
            .iter()
            .find(|one| matches!(one.state, ItemState::Question | ItemState::Failed));
        let Some(one) = stopped else { return };
        let store = &self.world.store;
        if how.is_multiple_of(3) {
            assert!(store.let_item_change_go(one.id).await.unwrap());
        } else if one.state == ItemState::Failed {
            store.retry_item_change(one.id).await.unwrap();
        } else if let Some(contact) = one.contact {
            // "Keep mine": the same wish from what is there now.
            let parts = store.open_person(contact).await.unwrap();
            if let Some(kept) = parts.into_iter().next().and_then(|one| one.kept) {
                let call = one.call.clone();
                assert!(
                    store
                        .replace_item_change(one.id, call, Some(kept))
                        .await
                        .unwrap()
                );
            }
        }
    }

    async fn step(&mut self, step: Step) {
        match step {
            Step::Elsewhere(what, which, how) => self.elsewhere(what, which, how),
            Step::User(what, which, how) => self.user(what, which, how).await,
            Step::Group(what, which, how) => self.group(what, which, how).await,
            Step::Page(which, size) => {
                let account = self.account(which);
                if self.is_shown(account) {
                    let places = self.world.servers[account].places.len();
                    let place = usize::from(which) % places;
                    self.world
                        .page(account, place, usize::from(1 + size % 4))
                        .await;
                }
            }
            Step::Lag(by) => self.world.lag = usize::from(by % 5),
            Step::Anew(which) => {
                let account = self.account(which);
                if self.is_shown(account) {
                    let places = self.world.servers[account].places.len();
                    self.world.anew(account, usize::from(which) % places).await;
                }
            }
            Step::Ask(which, fate) => {
                let fate = match fate % 9 {
                    0 => Fate::LostRequest,
                    1 | 2 => Fate::LostAnswer,
                    3 => Fate::Refused,
                    _ => Fate::Fine,
                };
                self.world.ask(usize::from(which), fate).await;
            }
            Step::Undo => {
                if let Some(step) = self.held.take() {
                    self.world.store.undo_item_step(step).await.unwrap();
                }
            }
            Step::Decide(how) => self.decide(how).await,
            Step::Read => self.world.read_whole().await,
            Step::Apart(one, other) => {
                let rows = self
                    .world
                    .store
                    .contact_list(ContactsOf::All, ContactOrder::LastName, 0, 100)
                    .await
                    .unwrap();
                if let Some(row) = pick(&rows, one) {
                    let parts = self.world.store.open_person(row.contact).await.unwrap();
                    let ids = parts.iter().map(|part| part.id).collect();
                    let are_apart = !other.is_multiple_of(4);
                    self.world
                        .store
                        .set_contacts_apart(ids, are_apart)
                        .await
                        .unwrap();
                }
            }
            Step::Restart => self.world.restart().await,
            Step::Later => self.world.now += LATER,
            Step::Hide => self.hide(!self.is_hidden).await,
        }
        self.world.check().await;
    }

    async fn hide(&mut self, is_hidden: bool) {
        let account = self.world.accounts[1];
        self.world
            .store
            .set_removal_pending(account, is_hidden)
            .await
            .unwrap();
        self.is_hidden = is_hidden;
    }

    /// Everything comes to its end: what failed or asks something is let go.
    async fn settle(&mut self) {
        if self.is_hidden {
            self.hide(false).await;
        }
        self.world.lag = 0;
        self.world.now += LATER;
        let mut lists = std::collections::BTreeMap::new();
        for _ in 0..400 {
            if self.world.ask(0, Fate::Fine).await {
                continue;
            }
            let waiting = self.world.store.waiting_items().await.unwrap();
            let Some(one) = waiting.first() else { break };
            let stopped = waiting
                .iter()
                .find(|one| matches!(one.state, ItemState::Question | ItemState::Failed));
            let Some(stopped) = stopped else {
                // Only a deletion of somebody who is gone waits, for a list that would name them under another id: never for longer.
                let ItemCall::Contact(call) = &one.call else {
                    panic!("{one:?}")
                };
                let lists = lists.entry(one.id.raw()).or_insert(0);
                assert!(
                    matches!(call.work, ContactWork::Delete { .. }) && *lists < 2,
                    "{one:?} waits for nothing"
                );
                *lists += 1;
                self.world.now += LATER;
                self.world.sync().await;
                continue;
            };
            let store = &self.world.store;
            assert!(store.let_item_change_go(stopped.id).await.unwrap());
        }
        assert_eq!(self.world.store.waiting_items().await.unwrap(), []);
        self.world.now += LATER;
        // The first ends a reading that broke off, which says what was when it began.
        for _ in 0..2 {
            self.world.sync().await;
        }
        self.world.read_whole().await;
        // Who had another id when they joined or left a group is known by it only now, and joins or leaves.
        let waiting = self.world.store.waiting_items().await.unwrap();
        for one in &waiting {
            let ItemCall::Contact(call) = &one.call else {
                panic!("{one:?}")
            };
            let is_sought = matches!(&call.work, ContactWork::ChangeMembers { join, leave, .. } if join.is_empty() != leave.is_empty());
            assert!(is_sought && one.state == ItemState::Ready, "{one:?}");
        }
        self.world.work().await;
        assert_eq!(self.world.store.waiting_items().await.unwrap(), []);
        self.world.sync().await;
        self.world.check().await;
    }
}

async fn run(kinds: [Kind; 2], dates_groups: bool, is_alone: bool, steps: &[Step]) {
    let mut history = History {
        world: World::new(&kinds).await,
        held: None,
        is_hidden: false,
    };
    for server in &mut history.world.servers {
        server.dates_groups = dates_groups;
    }
    for (number, step) in steps.iter().enumerate() {
        if !(is_alone && number > 8 && matches!(step, Step::Elsewhere(..))) {
            history.step(*step).await;
        }
    }
    history.settle().await;
    let world = &history.world;
    assert_eq!(world.screen().await, world.servers_screen());
    assert_eq!(world.boards().await, world.servers_boards());
    // Somebody a list doesn't name any more keeps their row for a while, only if this computer knows something of them that no server does.
    assert_eq!(rows_left(world, "missed_since IS NULL").await, 0);
    let only_here =
        "is_star_here = 0 AND NOT EXISTS (SELECT 1 FROM contacts_apart WHERE id IN (one, other))";
    assert_eq!(rows_left(world, only_here).await, 0);
    // After that nothing is left of them.
    let world = &mut history.world;
    world.now += MISSED + LATER;
    for account in 0..world.accounts.len() {
        for place in 0..world.servers[account].places.len() {
            world.anew(account, place).await;
        }
    }
    world.sync().await;
    assert_eq!(rows_left(world, "1").await, 0, "rows nobody speaks for");
    assert_eq!(world.screen().await, world.servers_screen());
}

/// So many contacts without a word of any server, of those `which` says, and so many people whom a change that is over still names.
async fn rows_left(world: &World, which: &'static str) -> u32 {
    let count = format!(
        "SELECT (SELECT count(*) FROM contacts WHERE NOT EXISTS (SELECT 1 FROM contact_texts AS t WHERE t.contact_id = id) AND ({which})) \
         + (SELECT count(*) FROM item_change_links)"
    );
    (world.store.step(move |db| db.count(&count, [])))
        .await
        .unwrap()
}

/// A star is only on this computer when somebody else deletes the contact and the server can only say who is there.
#[tokio::test]
async fn a_star_of_somebody_who_is_gone_is_not_kept_for_ever() {
    let steps = [
        Step::User(0, 0, 1),
        Step::Ask(0, 112),
        Step::User(5, 0, 128),
        Step::Elsewhere(49, 0, 0),
        Step::Elsewhere(0, 0, 0),
        Step::Elsewhere(0, 0, 0),
    ];
    run([Kind::Files, Kind::Names], false, false, &steps).await;
}

/// Who is to be deleted is not there any more, and no list has said so yet. They may only have another id, under which the user wants them
/// deleted too, so the deletion waits for a list that is young enough, and is over with it.
#[tokio::test]
async fn a_deletion_of_somebody_who_is_gone_waits_for_a_list() {
    for kind in [Kind::Names, Kind::Items, Kind::Files] {
        for elsewhere in [Step::Elsewhere(4, 0, 0), Step::Elsewhere(5, 0, 0)] {
            let steps = [
                Step::Elsewhere(0, 0, 3),
                Step::Page(0, 3),
                Step::User(4, 0, 1),
                elsewhere,
            ];
            run([kind, Kind::Items], false, false, &steps).await;
        }
    }
}

/// The user renames somebody, changes the note, and deletes them once the new name has arrived. The note is refused and let go. Nobody else was
/// there, so nobody is asked about a note that somebody changed. The random test found it, with the name that was there already.
#[tokio::test]
async fn a_field_an_earlier_change_did_not_touch_is_known() {
    for name in [0, 5] {
        let steps = [
            Step::User(0, 0, 0),
            Step::User(49, 0, name),
            Step::Page(128, 0),
            Step::User(0, 128, 9),
            Step::Group(203, 56, 169),
            Step::Ask(16, 149),
            Step::User(51, 125, 199),
            Step::User(22, 140, 247),
            Step::Ask(56, 121),
            Step::Ask(117, 250),
            Step::Group(140, 240, 164),
            Step::Ask(220, 21),
            Step::User(136, 32, 7),
        ];
        run([Kind::Items, Kind::Items], false, false, &steps).await;
    }
}

/// Somebody gets another id, and the user puts them into a new group before that is known here: they join once it is.
#[tokio::test]
async fn who_joins_a_group_under_an_old_id_is_in_it_at_the_end() {
    let mut history = History {
        world: World::new(&[Kind::Items, Kind::Names]).await,
        held: None,
        is_hidden: false,
    };
    for step in [
        Step::User(127, 65, 239),
        Step::Ask(230, 116),
        Step::Elsewhere(59, 11, 61),
        Step::Group(218, 6, 97),
    ] {
        history.step(step).await;
    }
    history.settle().await;
    let there = &history.world.servers[0].there;
    let one = there.people.values().next().unwrap();
    assert_eq!(one.groups, there.boards.keys().cloned().collect());
    assert_eq!(one.groups.len(), 1);
    assert_eq!(history.world.screen().await, history.world.servers_screen());
}

/// The answer to making somebody is lost, a list shows them as somebody else, and the user changes the note of both. When the two are known to be one
/// the notes contradict each other, and the user is asked.
#[tokio::test]
async fn two_changes_of_one_who_was_shown_twice_are_asked_about() {
    let mut history = History {
        world: World::new(&[Kind::Names, Kind::Items]).await,
        held: None,
        is_hidden: false,
    };
    for step in [
        Step::User(0, 128, 1),
        Step::Ask(0, 82),
        Step::User(9, 128, 0),
        Step::User(0, 0, 0),
        Step::Page(128, 0),
        Step::User(171, 187, 158),
        Step::Ask(5, 28),
        Step::Ask(4, 3),
        Step::Ask(1, 130),
    ] {
        history.step(step).await;
    }
    history.world.work().await;
    let waiting = history.world.store.waiting_items().await.unwrap();
    assert!(
        waiting.iter().any(|one| one.state == ItemState::Question),
        "{waiting:?}"
    );
    let there = &history.world.servers[1].there.people;
    let notes: Vec<_> = there.values().map(|one| one.notes.as_str()).collect();
    assert_eq!(notes, ["a long note 158"], "nothing is written over");
    history.settle().await;
}

/// A reading from the start goes on after the user's change was answered, and still says what was before it. They change the same once more, and
/// nobody asks them about their own change.
#[tokio::test]
async fn a_later_change_is_not_in_the_way_of_an_answered_one() {
    let steps = [
        Step::User(192, 124, 61),
        Step::Elsewhere(46, 53, 158),
        Step::User(205, 43, 150),
        Step::Ask(169, 61),
        Step::Page(100, 68),
        Step::Page(125, 34),
        Step::Ask(231, 185),
        Step::Page(28, 248),
        Step::User(223, 120, 43),
    ];
    run([Kind::Names, Kind::Items], true, false, &steps).await;
}

/// The answer to making somebody is lost, a list shows them once more, and the user renames one of the two and deletes the other: that is asked
/// about, as nobody saw both.
#[tokio::test]
async fn a_deletion_of_one_who_was_shown_twice_is_asked_about() {
    let steps = [
        Step::User(89, 37, 242),
        Step::User(208, 83, 186),
        Step::Group(11, 229, 13),
        Step::Ask(33, 255),
        Step::User(203, 71, 83),
        Step::Ask(241, 235),
        Step::Page(86, 74),
        Step::User(121, 23, 63),
        Step::Ask(8, 224),
        Step::User(10, 123, 198),
    ];
    run([Kind::Files, Kind::Files], false, false, &steps).await;
}

/// So many histories.
const CASES: u32 = 48;

fn kind() -> impl Strategy<Value = Kind> {
    prop_oneof![Just(Kind::Names), Just(Kind::Items), Just(Kind::Files)]
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: CASES,
        failure_persistence: None,
        max_shrink_iters: 250,
        ..ProptestConfig::default()
    })]

    #[test]
    fn the_screen_comes_to_what_the_servers_have(
        kinds in [kind(), kind()],
        dates_groups in any::<bool>(),
        is_alone in any::<bool>(),
        steps in proptest::collection::vec(step(), 1..90),
    ) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(run(kinds, dates_groups, is_alone, &steps));
    }
}

/// A contact gets another id while a change of it waits for its answer: one history the random test found.
#[tokio::test]
async fn a_contact_with_another_id_is_asked_for_by_that() {
    let world = World::new(&[Kind::Names, Kind::Items]).await;
    let mut history = History {
        world,
        held: None,
        is_hidden: false,
    };
    let steps = vec![
        Step::Elsewhere(0, 0, 0),
        Step::Anew(0),
        Step::Elsewhere(0, 128, 0),
        Step::Page(128, 0),
        Step::User(0, 10, 240),
        Step::User(228, 111, 233),
        Step::Ask(60, 211),
        Step::Group(78, 162, 77),
        Step::Group(48, 213, 126),
        Step::User(125, 254, 114),
        Step::Ask(76, 86),
        Step::Ask(72, 206),
        Step::Ask(241, 222),
        Step::Elsewhere(14, 181, 105),
        Step::User(120, 162, 25),
        Step::Ask(163, 166),
        Step::Page(213, 251),
    ];
    for step in steps {
        history.step(step).await;
    }
    history.settle().await;
}
