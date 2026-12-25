//! "People's keys": who is on the page and how, and what the user does there.

use std::sync::Mutex;

use my_mail_model::{DisplayName, Timestamp};
use my_mail_store::{
    KeyAddress, KeyKind, KeySource, KeyWithdrawal, KeyWord, NewPeerKey, WhyWithdrawn,
};
use sha2::{Digest as _, Sha256};

use super::bench::{DAY, Made, Step, WORDS, World, today};
use crate::keys::known::{Memory, count};
use crate::keys::locksmith::key_address;
use crate::keys::own::NotDone;
use crate::keys::view::{
    KeyStanding, KeyTrouble, KeysDone, KeysTask, PeoplePage, PersonRow, PersonState,
};
use crate::keys::workshop::{Authority, Fault, Found, FoundKey, KeyOver, KeyPlace, Whose};

const PAUL: &str = "paul@example.org";
const INES: &str = "ines@example.org";

fn who(address: &str) -> KeyAddress {
    key_address(address).unwrap()
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_unix_millis(second * 1000)
}

fn of(address: &str, made: Made) -> Made {
    Made {
        addresses: vec![address.to_owned()],
        ..made
    }
}

/// This key came with a mail from this address.
async fn came(world: &World, made: &Made, address: &str, second: i64) {
    let new = NewPeerKey {
        key: made.key(),
        public: made.form(WORDS).public,
        above: Vec::new(),
        from: None,
        addresses: vec![who(address)],
        source: KeySource::Mail,
        at: at(second),
    };
    world.keys.store.keep_peer_key(new).await.unwrap();
}

async fn told(world: &World, memory: &Memory) -> Vec<PeoplePage> {
    let pages = Mutex::new(Vec::new());
    let tell = |page| pages.lock().unwrap().push(page);
    world.keys.people(memory, tell).await;
    pages.into_inner().unwrap()
}

async fn page(world: &World, memory: &Memory) -> PeoplePage {
    told(world, memory).await.pop().unwrap()
}

async fn paul(world: &World, memory: &Memory) -> PersonRow {
    let page = page(world, memory).await;
    let mut people = page.people.into_iter();
    people.find(|one| one.address == PAUL).unwrap()
}

#[tokio::test]
async fn everybody_whose_key_is_here_is_on_the_page_and_nobody_is_asked() {
    let (world, memory) = (World::new().await, Memory::default());
    assert_eq!(page(&world, &memory).await, PeoplePage::default());
    came(&world, &of(PAUL, Made::pgp(1)), PAUL, 5).await;
    // A key that says nothing of this address: no name is shown that it has for another.
    came(&world, &of(PAUL, Made::pgp(2)), INES, 6).await;
    let page = page(&world, &memory).await;
    assert_eq!((page.problem, page.companies.len()), (None, 0));
    let [ines, paul] = &page.people[..] else {
        panic!("{:?}", page.people);
    };
    assert_eq!((ines.address.as_str(), ines.name.as_str()), (INES, ""));
    assert_eq!(
        (paul.address.as_str(), paul.name.as_str()),
        (PAUL, "Paul Novak")
    );
    assert_eq!(paul.state, PersonState::NotCompared);
    assert!(!paul.is_always);
    assert_eq!(paul.keys[0].groups, "01".repeat(32));
    assert_eq!(paul.keys[0].first_seen, at(5));
    assert_eq!(count(&world.keys.store).await.unwrap(), 2);
    assert_eq!(world.work.asked().len(), 0);
    let shown = format!("{:?}", page.people);
    assert!(!shown.contains(PAUL) && !shown.contains("Novak") && !shown.contains("0101"));
}

/// The helper looks at a key once, and again after it changed.
#[tokio::test]
async fn what_was_found_out_is_remembered_until_the_key_changes() {
    let (world, memory) = (World::new().await, Memory::default());
    let made = of(PAUL, Made::pgp(1));
    came(&world, &made, PAUL, 5).await;
    for _ in 0..3 {
        page(&world, &memory).await;
    }
    assert_eq!(world.work.count(Step::LookAtAll), 1);
    let revision = world.keys.store.peer_key(made.key()).await.unwrap();
    let new = NewPeerKey {
        key: made.key(),
        public: made.form(WORDS).public,
        above: Vec::new(),
        from: revision.map(|key| key.revision),
        addresses: vec![who(PAUL)],
        source: KeySource::Mail,
        at: at(9),
    };
    world.keys.store.keep_peer_key(new).await.unwrap();
    page(&world, &memory).await;
    assert_eq!(world.work.count(Step::LookAtAll), 2);
}

/// "New key, not compared" is said only after another one was compared, and stands before the older one.
#[tokio::test]
async fn a_new_key_after_a_compared_one_is_said_so() {
    let (world, memory) = (World::new().await, Memory::default());
    let [old, new] = [1, 2].map(|no| of(PAUL, Made::pgp(no)));
    came(&world, &old, PAUL, 5).await;
    let found = world.keys.say(PAUL, &old.key(), KeyWord::Same).await;
    found.unwrap();
    let state = paul(&world, &memory).await.state;
    assert!(matches!(state, PersonState::Compared(_)), "{state:?}");
    came(&world, &new, PAUL, 7).await;
    let row = paul(&world, &memory).await;
    assert_eq!(row.state, PersonState::New);
    assert_eq!(
        [&row.keys[0].key, &row.keys[1].key],
        [&new.key(), &old.key()]
    );
    assert_eq!(row.keys[0].standing, KeyStanding::Seen);
    assert!(matches!(row.keys[1].standing, KeyStanding::Compared(_)));

    // It isn't his: the old one is used again. The word is about this key alone.
    let found = world.keys.say(PAUL, &new.key(), KeyWord::Other).await;
    found.unwrap();
    let row = paul(&world, &memory).await;
    assert!(matches!(row.state, PersonState::Compared(_)));
    assert_eq!(row.keys[0].key, old.key());
    assert_eq!(row.keys[1].standing, KeyStanding::NotTheirs);
    let other = world.keys.say(INES, &new.key(), KeyWord::Same).await;
    assert!(matches!(other, Err(NotDone::Changed)), "it was never hers");
}

#[tokio::test]
async fn a_key_that_is_over_says_why() {
    let (world, memory) = (World::new().await, Memory::default());
    let ended = today() - DAY;
    let old = Made {
        until: Some(ended),
        ..of(PAUL, Made::pgp(1))
    };
    came(&world, &old, PAUL, 5).await;
    let state = paul(&world, &memory).await.state;
    assert_eq!(state, PersonState::Over(KeyOver::Ended(ended)));
    // What my-mail knows of a withdrawal goes before.
    let withdrawal = KeyWithdrawal {
        key: old.key(),
        why: WhyWithdrawn::Retired,
        since: Some(at(77)),
        source: KeySource::PublicList,
        learnt_at: at(80),
    };
    world.keys.store.withdraw_key(withdrawal).await.unwrap();
    let expected = KeyOver::Withdrawn {
        when: Some(77),
        is_retired: true,
        is_unchecked: false,
    };
    let state = paul(&world, &memory).await.state;
    assert_eq!(state, PersonState::Over(expected));
    // One that isn't his says that, whatever else is so.
    let found = world.keys.say(PAUL, &old.key(), KeyWord::Other).await;
    found.unwrap();
    assert_eq!(paul(&world, &memory).await.state, PersonState::NotTheirs);
    // It only signs.
    let signs = Made {
        missing: vec![2],
        ..of(INES, Made::pgp(3))
    };
    came(&world, &signs, INES, 5).await;
    let ines = page(&world, &memory).await.people.remove(0);
    assert_eq!(ines.state, PersonState::Over(KeyOver::NotForMail));
}

/// Nothing is claimed of a certificate before it is known, and it is asked again when the user trusts somebody else.
#[tokio::test]
async fn who_vouches_for_a_certificate_is_told_when_it_is_known() {
    let (world, memory) = (World::new().await, Memory::default());
    let made = of(PAUL, Made::smime(1));
    came(&world, &made, PAUL, 5).await;
    let pages = told(&world, &memory).await;
    let states: Vec<_> = pages.iter().map(|page| &page.people[0].state).collect();
    assert_eq!(states, [&PersonState::NotYet, &PersonState::NotCompared]);
    let certificate = made.form(WORDS).public;
    let digest = Sha256::digest(&certificate);
    let digits = digest
        .iter()
        .fold(String::new(), |all, byte| format!("{all}{byte:02X}"));
    assert_eq!(pages[1].people[0].keys[0].groups, digits);
    assert_eq!(told(&world, &memory).await.len(), 1);
    assert_eq!(world.work.count(Step::Voucher), 1);

    let company = Made::smime(9).form(WORDS).public;
    let store = &world.keys.store;
    let id = store.trust_company(company, at(50)).await.unwrap();
    let vouched = PersonState::VouchedFor(DisplayName::new("Example Ltd"));
    let now = page(&world, &memory).await;
    assert_eq!(now.people[0].state, vouched);
    assert_eq!((now.companies[0].id, now.companies[0].since), (id, at(50)));
    store.distrust_company(id).await.unwrap();
    let now = page(&world, &memory).await;
    assert_eq!(now.people[0].state, PersonState::NotCompared);

    // One that was compared needs nobody.
    let before = world.work.count(Step::Voucher);
    world
        .keys
        .say(PAUL, &made.key(), KeyWord::Same)
        .await
        .unwrap();
    let company = Made::smime(8).form(WORDS).public;
    store.trust_company(company, at(51)).await.unwrap();
    let state = paul(&world, &memory).await.state;
    assert!(matches!(state, PersonState::Compared(_)));
    assert_eq!(world.work.count(Step::Voucher), before);
}

/// Where encryption doesn't work, the keys are still shown, compared and removed.
#[tokio::test]
async fn without_the_helper_everybody_is_still_there() {
    let (world, memory) = (World::new().await, Memory::default());
    let made = of(PAUL, Made::pgp(1));
    came(&world, &made, PAUL, 5).await;
    let not_here = || Fault::NotHere("no landlock".to_owned());
    world.work.fail(Step::LookAtAll, not_here());
    let shown = page(&world, &memory).await;
    let problem = KeyTrouble::NotHere("no landlock".to_owned());
    assert_eq!(shown.problem, Some(problem.clone()));
    let row = &shown.people[0];
    assert_eq!((row.address.as_str(), row.name.as_str()), (PAUL, ""));
    assert_eq!(row.keys[0].groups, "01".repeat(32));
    // It works again.
    let shown = page(&world, &memory).await;
    assert_eq!(
        (shown.problem, shown.people[0].name.as_str()),
        (None, "Paul Novak")
    );

    came(&world, &of(INES, Made::smime(2)), INES, 5).await;
    world.work.fail(Step::Voucher, not_here());
    let shown = page(&world, &memory).await;
    assert_eq!(shown.problem, Some(problem));
    assert_eq!(shown.people[0].state, PersonState::NotYet, "nobody knows");
    world.keys.store.clone().close().await.unwrap();
    let shown = page(&world, &memory).await;
    assert!(shown.problem.is_some() && shown.people.is_empty());
}

#[tokio::test]
async fn a_person_is_removed_and_comes_back_as_he_was() {
    let (world, memory) = (World::new().await, Memory::default());
    let [old, new] = [1, 2].map(|no| of(PAUL, Made::pgp(no)));
    came(&world, &old, PAUL, 5).await;
    let found = world.keys.say(PAUL, &old.key(), KeyWord::Same).await;
    found.unwrap();
    came(&world, &new, PAUL, 7).await;
    let store = &world.keys.store;
    let seen = store.peer_key_seen(who(PAUL), old.key(), KeySource::Mail, at(6));
    seen.await.unwrap();
    world.keys.always(PAUL, true).await.unwrap();
    let before = paul(&world, &memory).await;
    assert!(before.is_always);
    assert_eq!(before.keys[1].last_seen, at(6));

    let task = KeysTask::next();
    let removed = world.keys.remove_person(task, PAUL, &memory).await;
    removed.unwrap();
    assert_eq!(page(&world, &memory).await.people, []);
    assert_eq!(count(store).await.unwrap(), 0);
    let again = world
        .keys
        .remove_person(KeysTask::next(), PAUL, &memory)
        .await;
    assert!(matches!(again, Err(NotDone::Changed)));
    // The number of another removal brings nobody back.
    let other = world.keys.undo(KeysTask::next(), &memory).await;
    assert!(matches!(other, Err(NotDone::Changed)));
    world.keys.undo(task, &memory).await.unwrap();
    assert_eq!(paul(&world, &memory).await, before);
    let twice = world.keys.undo(task, &memory).await;
    assert!(matches!(twice, Err(NotDone::Changed)));
}

/// The key came again before the user pressed "Undo": both are put together, and nothing the user said is lost.
#[tokio::test]
async fn an_undo_meets_a_key_that_came_again() {
    let (world, memory) = (World::new().await, Memory::default());
    let made = of(PAUL, Made::pgp(1));
    came(&world, &made, PAUL, 5).await;
    let found = world.keys.say(PAUL, &made.key(), KeyWord::Same).await;
    found.unwrap();
    let task = KeysTask::next();
    let removed = world.keys.remove_person(task, PAUL, &memory).await;
    removed.unwrap();
    came(&world, &made, PAUL, 9).await;
    let state = paul(&world, &memory).await.state;
    assert_eq!(state, PersonState::NotCompared);
    world.keys.undo(task, &memory).await.unwrap();
    let row = paul(&world, &memory).await;
    assert!(matches!(row.state, PersonState::Compared(_)));
    let key = &row.keys[0];
    assert_eq!((key.first_seen, key.last_seen), (at(5), at(9)));
}

fn company(no: u8, over: Option<KeyOver>) -> Authority {
    let certificate = Made::smime(no).form(WORDS).public;
    let id = Sha256::digest(&certificate).into();
    Authority {
        id,
        certificate,
        name: DisplayName::new("Example Ltd"),
        groups: "AB".repeat(32),
        over,
    }
}

fn companies(all: &[Authority]) -> Whose {
    Whose {
        authorities: all.to_vec(),
        are_certificates: true,
        ..Whose::default()
    }
}

#[tokio::test]
async fn a_company_is_trusted_only_after_the_user_said_so() {
    let (world, memory) = (World::new().await, Memory::default());
    let one = company(1, None);
    world.work.will_have(companies(std::slice::from_ref(&one)));
    let asked = KeysTask::next();
    let found = world.keys.add_people(asked, b"a file", &memory).await;
    let KeysDone::CompanyFound(offered) = found.unwrap() else {
        panic!("he is asked");
    };
    assert_eq!((offered[0].id, &offered[0].groups), (one.id, &one.groups));
    assert_eq!(
        page(&world, &memory).await.companies,
        [],
        "nothing was done"
    );
    // Neither the answer to another question nor one about another certificate counts.
    let other = company(2, None);
    for (question, id) in [(KeysTask::next(), one.id), (asked, other.id)] {
        let refused = world.keys.trust(question, id, &memory).await;
        assert!(matches!(refused, Err(NotDone::Changed)));
    }
    world.keys.trust(asked, one.id, &memory).await.unwrap();
    let trusted = page(&world, &memory).await.companies;
    assert_eq!(trusted[0].id, one.id);

    // The same file again: there is nothing to ask.
    world.work.will_have(companies(std::slice::from_ref(&one)));
    let again = world.keys.add_people(KeysTask::next(), b"a file", &memory);
    assert_eq!(again.await.unwrap(), KeysDone::CompanyTrusted(one.id));

    let task = KeysTask::next();
    world.keys.distrust(task, one.id, &memory).await.unwrap();
    assert_eq!(page(&world, &memory).await.companies, []);
    world.keys.undo(task, &memory).await.unwrap();
    assert_eq!(page(&world, &memory).await.companies, trusted);
}

#[tokio::test]
async fn a_file_with_nobody_in_it_says_why() {
    let (world, memory) = (World::new().await, Memory::default());
    let add = async |whose: Whose| {
        world.work.will_have(whose);
        let added = world.keys.add_people(KeysTask::next(), b"a file", &memory);
        added.await
    };
    let nobody = add(Whose::default()).await;
    assert!(matches!(nobody, Err(NotDone::NobodysKey)));
    let certificate = add(companies(&[])).await;
    assert!(matches!(certificate, Err(NotDone::NoAuthority)));
    let ended = KeyOver::Ended(today() - DAY);
    let done = add(companies(&[company(1, Some(ended))])).await.unwrap();
    let expected = KeysDone::PeopleAdded {
        kept: Vec::new(),
        not_kept: vec![("Example Ltd".to_owned(), KeyTrouble::Over(ended))],
    };
    assert_eq!(done, expected);
    world.work.fail(Step::Whose, Fault::BadFile);
    let bad = add(Whose::default()).await;
    assert!(matches!(bad, Err(NotDone::Fault(Fault::BadFile))));
}

/// Everybody in the file gets what is his, and of whom nothing could be used that is said.
#[tokio::test]
async fn a_file_brings_the_keys_of_everybody_in_it() {
    let (world, memory) = (World::new().await, Memory::default());
    let sam = "sam@example.org";
    let refused = of(sam, Made::pgp(3));
    came(&world, &refused, sam, 5).await;
    let found = world.keys.say(sam, &refused.key(), KeyWord::Other).await;
    found.unwrap();
    let ended = KeyOver::Ended(today() - DAY);
    let key = |made: &Made, over| FoundKey {
        key: made.key(),
        public: made.form(WORDS).public,
        above: Vec::new(),
        place: KeyPlace::File,
        until: made.until,
        over,
    };
    world.work.will_have(Whose {
        people: vec![who(INES), who(PAUL), who(sam)],
        ..Whose::default()
    });
    let ines = of(INES, Made::pgp(1));
    world.work.will_find(Found {
        over: vec![key(&ines, Some(ended))],
        ..Found::default()
    });
    for made in [&of(PAUL, Made::pgp(2)), &refused] {
        world.work.will_find(Found {
            offers: vec![key(made, None)],
            ..Found::default()
        });
    }
    let done = world
        .keys
        .add_people(KeysTask::next(), b"a file", &memory)
        .await;
    let expected = KeysDone::PeopleAdded {
        kept: vec![PAUL.to_owned()],
        not_kept: vec![
            (INES.to_owned(), KeyTrouble::Over(ended)),
            (sam.to_owned(), KeyTrouble::NotTheirs),
        ],
    };
    assert_eq!(done.unwrap(), expected);
    let row = paul(&world, &memory).await;
    assert_eq!(
        row.state,
        PersonState::NotCompared,
        "nobody has compared it"
    );
    assert_eq!(world.work.asked().len(), 0);
}

#[tokio::test]
async fn a_key_is_saved_as_a_file() {
    let world = World::new().await;
    let made = of(PAUL, Made::pgp(1));
    let to = world.folder.path().join("paul.asc");
    let missing = world.keys.save_public(&made.key(), to.clone()).await;
    assert!(matches!(missing, Err(NotDone::Changed)));
    came(&world, &made, PAUL, 5).await;
    let nowhere = world.folder.path().join("nowhere").join("paul.asc");
    let failed = world.keys.save_public(&made.key(), nowhere).await;
    assert!(matches!(failed, Err(NotDone::NotWritten(_))));
    let saved = world.keys.save_public(&made.key(), to.clone()).await;
    saved.unwrap();
    let file = std::fs::read(to).unwrap();
    assert_eq!(
        file,
        [b"a file with ", &made.form(WORDS).public[..]].concat()
    );
    assert_eq!(made.kind(), KeyKind::OpenPgp);
}
