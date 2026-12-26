//! Looking for somebody's key, using what was found, and the public list.

use my_mail_model::Timestamp;
use my_mail_store::{KeyKind, KeySource, KeyWord};

use super::bench::{DAY, ME, Made, Step, WORDS, World, secret, today};
use crate::keys::locksmith::key_address;
use crate::keys::own::NotDone;
use crate::keys::people::Offered;
use crate::keys::workshop::{Fault, Found, FoundKey, KeyOver, KeyPlace, PlaceTrouble};

const PAUL: &str = "paul@example.org";

fn key(no: u8, place: KeyPlace, over: Option<KeyOver>) -> FoundKey {
    let made = Made::pgp(no);
    FoundKey {
        key: made.key(),
        public: made.form(WORDS).public,
        above: Vec::new(),
        place,
        until: made.until,
        over,
    }
}

fn offers(all: &[FoundKey]) -> Found {
    Found {
        offers: all.to_vec(),
        ..Found::default()
    }
}

fn withdrawn(is_unchecked: bool) -> KeyOver {
    KeyOver::Withdrawn {
        when: Some(today() - DAY),
        is_retired: false,
        is_unchecked,
    }
}

async fn known(world: &World) -> Vec<(KeySource, KeyWord)> {
    let paul = key_address(PAUL).unwrap();
    let records = world.keys.store.peer_records(Some(paul)).await.unwrap();
    records.iter().map(|one| (one.source, one.found)).collect()
}

#[tokio::test]
async fn a_key_is_only_offered_and_used_when_the_user_says_so() {
    let world = World::new().await;
    let offered = Offered::default();
    // Nothing was looked for, so there is nothing to use.
    let used = world.keys.use_found(PAUL, &offered).await;
    assert!(matches!(used, Err(NotDone::Changed)));
    assert_eq!(world.work.asked().len(), 0);

    world
        .work
        .will_find(offers(&[key(1, KeyPlace::Domain, None)]));
    let looked = world.keys.look_for(PAUL, &offered).await.unwrap();
    let offer = looked.offer.unwrap();
    assert_eq!(offer.place, KeyPlace::Domain);
    assert!(!offer.is_another && offer.older.is_none());
    assert_eq!(world.work.asked(), [PAUL]);
    assert_eq!(known(&world).await, [], "it is an offer");

    let sam = world.keys.use_found("sam@example.org", &offered).await;
    assert!(matches!(sam, Err(NotDone::Changed)), "it was for Paul");
    world.keys.use_found(PAUL, &offered).await.unwrap();
    assert_eq!(known(&world).await, [(KeySource::Domain, KeyWord::Nothing)]);
    let again = world.keys.use_found(PAUL, &offered).await;
    assert!(matches!(again, Err(NotDone::Changed)), "once");
}

#[tokio::test]
async fn an_address_that_is_none_is_not_asked_about() {
    let world = World::new().await;
    let looked = world.keys.look_for("nobody", &Offered::default()).await;
    assert!(matches!(looked, Err(NotDone::NobodysKey)));
    assert_eq!(world.work.asked().len(), 0);
}

#[tokio::test]
async fn a_search_that_failed_leaves_no_offer_behind() {
    let world = World::new().await;
    let offered = Offered::default();
    world
        .work
        .will_find(offers(&[key(1, KeyPlace::Domain, None)]));
    world.keys.look_for(PAUL, &offered).await.unwrap();
    world
        .work
        .fail(Step::Find, Fault::NotHere("no landlock".to_owned()));
    let looked = world.keys.look_for(PAUL, &offered).await;
    assert!(matches!(looked, Err(NotDone::Fault(Fault::NotHere(_)))));
    let used = world.keys.use_found(PAUL, &offered).await;
    assert!(matches!(used, Err(NotDone::Changed)));
}

#[tokio::test]
async fn what_the_user_compared_stays_and_what_he_refused_is_not_offered() {
    let world = World::new().await;
    let offered = Offered::default();
    let paul = key_address(PAUL).unwrap();
    for (no, word) in [(1, KeyWord::Same), (2, KeyWord::Other)] {
        world
            .work
            .will_find(offers(&[key(no, KeyPlace::PublicList, None)]));
        world.keys.look_for(PAUL, &offered).await.unwrap();
        world.keys.use_found(PAUL, &offered).await.unwrap();
        let key = Made::pgp(no).key();
        let said = world
            .keys
            .store
            .say_of_peer_key(paul.clone(), key, word, Timestamp::now());
        said.await.unwrap();
    }

    world.work.will_find(offers(&[
        key(2, KeyPlace::Domain, None),
        key(3, KeyPlace::PublicList, None),
    ]));
    let looked = world.keys.look_for(PAUL, &offered).await.unwrap();
    let offer = looked.offer.unwrap();
    assert_eq!(offer.place, KeyPlace::PublicList, "the refused one is gone");
    assert!(offer.is_another, "another one was compared");

    // The compared one again, from a better place: it stays compared.
    world
        .work
        .will_find(offers(&[key(1, KeyPlace::Domain, None)]));
    let looked = world.keys.look_for(PAUL, &offered).await.unwrap();
    assert!(!looked.offer.unwrap().is_another);
    world.keys.use_found(PAUL, &offered).await.unwrap();
    let known = known(&world).await;
    assert!(known.contains(&(KeySource::Domain, KeyWord::Same)));
    assert!(known.contains(&(KeySource::PublicList, KeyWord::Other)));
}

#[tokio::test]
async fn a_key_that_was_taken_back_is_so_from_then_on() {
    let world = World::new().await;
    let offered = Offered::default();
    let place = KeyPlace::PublicList;
    let taken_back = |is_unchecked| Found {
        over: vec![key(1, place, Some(withdrawn(is_unchecked)))],
        ..Found::default()
    };
    let is_back = async || {
        let key = Made::pgp(1).key();
        world
            .keys
            .store
            .key_withdrawal(key)
            .await
            .unwrap()
            .is_some()
    };
    // Of a key that isn't here nothing is noted.
    world.work.will_find(taken_back(false));
    let looked = world.keys.look_for(PAUL, &offered).await.unwrap();
    assert_eq!(looked.over, [(place, withdrawn(false))]);
    assert!(!is_back().await);

    world.work.will_find(offers(&[key(1, place, None)]));
    world.keys.look_for(PAUL, &offered).await.unwrap();
    world.keys.use_found(PAUL, &offered).await.unwrap();
    // What can't be checked may be made up.
    world.work.will_find(taken_back(true));
    world.keys.look_for(PAUL, &offered).await.unwrap();
    assert!(!is_back().await);
    world.work.will_find(taken_back(false));
    world.keys.look_for(PAUL, &offered).await.unwrap();
    assert!(is_back().await);

    // A place that hasn't heard of it offers it in vain.
    world
        .work
        .will_find(offers(&[key(1, KeyPlace::Domain, None)]));
    let looked = world.keys.look_for(PAUL, &offered).await.unwrap();
    assert!(looked.offer.is_none());
    assert_eq!(looked.over.len(), 1);
}

#[tokio::test]
async fn what_the_places_said_is_told() {
    let world = World::new().await;
    let ended = KeyOver::Ended(today() - DAY);
    world.work.will_find(Found {
        offers: vec![key(1, KeyPlace::PublicList, None)],
        over: vec![
            key(2, KeyPlace::Domain, Some(KeyOver::NotForMail)),
            key(1, KeyPlace::Domain, Some(ended)),
        ],
        unclear: vec![key(3, KeyPlace::Domain, None)],
        silent: vec![(KeyPlace::Domain, PlaceTrouble::Busy)],
    });
    let looked = world.keys.look_for(PAUL, &Offered::default()).await;
    let looked = looked.unwrap();
    let older = looked.offer.as_ref().unwrap().older;
    assert_eq!(older, Some((KeyPlace::Domain, today() - DAY)));
    assert_eq!(looked.unclear, Some(KeyPlace::Domain));
    assert_eq!(looked.silent, [(KeyPlace::Domain, PlaceTrouble::Busy)]);
    assert!(!format!("{looked:?}").contains(PAUL));
}

#[tokio::test]
async fn a_file_is_taken_for_this_person_only() {
    let world = World::new().await;
    let file = secret("a file");
    let nothing = world.keys.add_from_file(PAUL, &file).await;
    assert!(matches!(nothing, Err(NotDone::NobodysKey)));

    let ended = KeyOver::Ended(today() - DAY);
    world.work.will_find(Found {
        over: vec![key(1, KeyPlace::File, Some(ended))],
        ..Found::default()
    });
    let over = world.keys.add_from_file(PAUL, &file).await;
    assert!(matches!(over, Err(NotDone::Over(KeyOver::Ended(_)))));

    world.work.fail(Step::ReadPublic, Fault::BadFile);
    let bad = world.keys.add_from_file(PAUL, &file).await;
    assert!(matches!(bad, Err(NotDone::Fault(Fault::BadFile))));
    assert_eq!(known(&world).await, []);

    world
        .work
        .will_find(offers(&[key(1, KeyPlace::File, None)]));
    world.keys.add_from_file(PAUL, &file).await.unwrap();
    assert_eq!(known(&world).await, [(KeySource::File, KeyWord::Nothing)]);
    assert_eq!(world.work.asked().len(), 0, "nobody was asked");
}

#[tokio::test]
async fn a_key_goes_on_the_list_once_and_a_certificate_never() {
    let world = World::new().await;
    let made = world.make().await;
    world.work.list_fails(PlaceTrouble::NoAnswer);
    let failed = world.keys.publish(made, ME).await;
    assert!(matches!(failed, Err(NotDone::List(PlaceTrouble::NoAnswer))));
    assert!(!world.one(made).await.choices.is_published);

    let world = World::new().await;
    let made = world.make().await;
    assert!(world.keys.publish(made, ME).await.unwrap());
    assert!(world.one(made).await.choices.is_published);
    assert_eq!(world.work.asked(), [ME]);

    let file = super::bench::file("pass", &[Made::smime(9)]);
    let mine = [key_address(ME).unwrap()];
    let words = secret("pass");
    let came = world.keys.bring_in(&file, &words, None, &mine);
    came.await.unwrap();
    let all = world.all().await;
    let certificate = all.iter().find(|one| one.key.kind() == KeyKind::Smime);
    let refused = world.keys.publish(certificate.unwrap().id, ME).await;
    assert!(matches!(refused, Err(NotDone::Fault(Fault::Unusable(_)))));
    assert_eq!(world.work.asked().len(), 1);
}

/// How the user has the key of this number, if he has it.
async fn has(world: &World, no: u8) -> bool {
    let key = Made::pgp(no).key();
    world.keys.store.peer_key(key).await.unwrap().is_some()
}

async fn comes(world: &World, no: u8) {
    let paul = key_address(PAUL).unwrap();
    let made = Made::pgp(no);
    let (key, public) = (made.key(), Some(made.form(WORDS).public));
    let kept = world.keys.keep_from_mail(&paul, &key, public, Vec::new());
    kept.await.unwrap();
    // Two that come in the same moment have no order.
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
}

/// Whoever writes in somebody's name again and again takes no place that the right one needs, and never that of the first.
#[tokio::test]
async fn keys_that_come_with_mail_make_room_for_one_another_but_not_the_first() {
    let world = World::new().await;
    for no in 1..=6 {
        comes(&world, no).await;
        assert!(has(&world, no).await, "{no} has a place");
    }
    assert!(has(&world, 1).await, "the first stays");
    assert!(!has(&world, 2).await && !has(&world, 3).await);
    // One that is known and only seen again needs no place.
    comes(&world, 1).await;
    assert!(has(&world, 6).await);
}

/// Somebody who is always written to encrypted loses none of his.
#[tokio::test]
async fn nothing_of_somebody_marked_is_let_go() {
    let world = World::new().await;
    world.keys.always(PAUL, true).await.unwrap();
    for no in 1..=5 {
        comes(&world, no).await;
    }
    for no in 1..=4 {
        assert!(has(&world, no).await, "{no}");
    }
    assert!(
        !has(&world, 5).await,
        "there is no room, and it comes again"
    );
}

/// What nobody saw for a year goes, but for those who are always written to encrypted, and what the user went for himself.
#[tokio::test]
async fn what_was_not_seen_for_a_year_is_forgotten() {
    let world = World::new().await;
    let long_ago = Timestamp::from_unix_millis(Timestamp::now().unix_millis() - 400 * DAY * 1000);
    for (no, who, source) in [
        (1, PAUL, KeySource::Mail),
        (2, "sam@example.org", KeySource::Mail),
        (3, "ines@example.org", KeySource::File),
    ] {
        let made = Made::pgp(no);
        let new = my_mail_store::NewPeerKey {
            key: made.key(),
            public: made.form(WORDS).public,
            above: Vec::new(),
            from: None,
            addresses: vec![key_address(who).unwrap()],
            source,
            at: long_ago,
        };
        world.keys.store.keep_peer_key(new).await.unwrap();
    }
    comes(&world, 4).await;
    world.keys.always("sam@example.org", true).await.unwrap();
    world.keys.forget_unseen().await.unwrap();
    let here = [
        has(&world, 1).await,
        has(&world, 2).await,
        has(&world, 3).await,
        has(&world, 4).await,
    ];
    assert_eq!(here, [false, true, true, true]);
}
