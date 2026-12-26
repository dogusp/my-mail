//! Which key for whom.

use my_mail_store::{KeyAddress, KeyKind, KeyName, KeyRef};

use crate::keys::choose::{Candidate, Chosen, Ours, Person, Standing, choose};

const PGP: KeyKind = KeyKind::OpenPgp;
const SMIME: KeyKind = KeyKind::Smime;
const BOTH: Ours<'static> = Ours {
    ways: &[PGP, SMIME],
    answers: None,
};

fn reference(way: KeyKind, no: u8) -> KeyRef {
    match way {
        KeyKind::OpenPgp => KeyRef::openpgp(KeyName::new(&[no; 32]).unwrap()),
        KeyKind::Smime => KeyRef::smime(&[no; 300], &[no; 40]),
    }
}

/// Its number is also when it was first seen.
fn key(way: KeyKind, no: u8, standing: Standing) -> Candidate {
    Candidate {
        key: reference(way, no),
        standing,
        is_usable: true,
        was_asked_for: false,
        first_seen: no.into(),
    }
}

fn fetched(key: Candidate) -> Candidate {
    Candidate {
        was_asked_for: true,
        ..key
    }
}

fn over(key: Candidate) -> Candidate {
    Candidate {
        is_usable: false,
        ..key
    }
}

fn address(who: &str) -> KeyAddress {
    format!("{who}@example.org").parse().unwrap()
}

fn person(who: &str, keys: &[Candidate]) -> Person {
    Person {
        address: address(who),
        keys: keys.to_vec(),
    }
}

/// The key of one person who has these, and whether it is asked about.
fn picked(way: KeyKind, keys: &[Candidate]) -> Option<(KeyRef, bool)> {
    let ours = Ours {
        ways: &[way],
        answers: None,
    };
    match choose(&[person("mateo", keys)], ours) {
        Chosen::Everybody {
            keys, ask_first, ..
        } => Some((keys[0].1.clone(), !ask_first.is_empty())),
        Chosen::Missing { people, .. } => {
            assert_eq!(people, [address("mateo")]);
            None
        }
        other => panic!("{other:?}"),
    }
}

fn way_of(people: &[Person], ours: Ours<'_>) -> KeyKind {
    match choose(people, ours) {
        Chosen::Everybody { way, .. } => way,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_best_key_of_a_person_is_used() {
    use Standing::{Compared, NotTheirs, Seen, Vouched};
    let pgp = |no, standing| key(PGP, no, standing);
    let smime = |no, standing| key(SMIME, no, standing);
    let is = |way, no, asks| Some((reference(way, no), asks));
    for (way, keys, wanted) in [
        (PGP, vec![], None),
        // Whoever writes a mail chooses the key in it: another than was here is asked about, though nobody compared the first either, and
        // though that one can't be used any more.
        (PGP, vec![pgp(1, Seen), pgp(2, Seen)], is(PGP, 2, true)),
        (
            PGP,
            vec![over(pgp(1, Seen)), pgp(2, Seen)],
            is(PGP, 2, true),
        ),
        (
            PGP,
            vec![fetched(pgp(1, Seen)), pgp(2, Seen)],
            is(PGP, 2, true),
        ),
        // One the user went for himself is what he wants.
        (
            PGP,
            vec![pgp(1, Seen), fetched(pgp(2, Seen))],
            is(PGP, 2, false),
        ),
        // What wasn't theirs is no key of theirs that was replaced.
        (
            PGP,
            vec![pgp(1, NotTheirs), pgp(2, Seen)],
            is(PGP, 2, false),
        ),
        // The older one again if the newer can't be used.
        (
            PGP,
            vec![pgp(1, Seen), over(pgp(2, Seen))],
            is(PGP, 1, false),
        ),
        // Never one that isn't theirs, or has ended.
        (PGP, vec![pgp(1, NotTheirs)], None),
        (PGP, vec![over(pgp(1, Compared))], None),
        // A certificate nobody vouches for isn't used; one somebody vouches for is, without comparing.
        (SMIME, vec![smime(1, Seen)], None),
        (
            SMIME,
            vec![smime(1, Vouched), smime(2, Seen)],
            is(SMIME, 1, false),
        ),
        (
            SMIME,
            vec![smime(2, Vouched), smime(1, Compared)],
            is(SMIME, 1, false),
        ),
        // A newer one after a compared one: theirs may be the new one alone, so it is asked about.
        (PGP, vec![pgp(1, Compared), pgp(2, Seen)], is(PGP, 2, true)),
        (
            PGP,
            vec![over(pgp(1, Compared)), pgp(2, Seen)],
            is(PGP, 2, true),
        ),
        // An older one doesn't push out one that was compared after it, but is asked about in its place.
        (PGP, vec![pgp(1, Seen), pgp(2, Compared)], is(PGP, 2, false)),
        (
            PGP,
            vec![pgp(1, Seen), over(pgp(2, Compared))],
            is(PGP, 1, true),
        ),
        (
            PGP,
            vec![pgp(1, Compared), pgp(2, Compared)],
            is(PGP, 2, false),
        ),
        // Somebody whose certificate is known gets no key that came by itself without a question either; an unknown one says nothing.
        (
            PGP,
            vec![smime(1, Compared), pgp(2, Seen)],
            is(PGP, 2, true),
        ),
        (PGP, vec![smime(1, Vouched), pgp(2, Seen)], is(PGP, 2, true)),
        (
            PGP,
            vec![smime(1, Compared), fetched(pgp(2, Seen))],
            is(PGP, 2, false),
        ),
        (PGP, vec![smime(1, Seen), pgp(2, Seen)], is(PGP, 2, false)),
        (PGP, vec![smime(1, Compared)], None),
    ] {
        assert_eq!(picked(way, &keys), wanted, "{keys:?}");
    }
}

#[test]
fn everybody_gets_the_same_way() {
    use Standing::{Compared, Seen, Vouched};
    let both = |who, pgp, smime| person(who, &[key(PGP, 1, pgp), key(SMIME, 2, smime)]);
    let one = [both("mateo", Seen, Vouched)];
    // The one that is known goes before, then the way of the first key.
    assert_eq!(way_of(&one, BOTH), SMIME);
    let equal = [both("mateo", Compared, Vouched)];
    assert_eq!(way_of(&equal, BOTH), PGP);
    let other_first = Ours {
        ways: &[SMIME, PGP, SMIME],
        ..BOTH
    };
    assert_eq!(way_of(&equal, other_first), SMIME);
    // The way of the message that is answered goes before that.
    let answers = Ours {
        answers: Some(PGP),
        ..BOTH
    };
    assert_eq!(way_of(&one, answers), PGP);
    // But not before everybody being able to read it.
    let two = [one[0].clone(), person("ines", &[key(SMIME, 3, Vouched)])];
    assert_eq!(way_of(&two, answers), SMIME);
    // A way we have no key for is none.
    let only_pgp = Ours {
        ways: &[PGP],
        answers: Some(SMIME),
    };
    let missing = Chosen::Missing {
        way: PGP,
        people: vec![address("ines")],
    };
    assert_eq!(choose(&two, only_pgp), missing);
}

#[test]
fn the_keys_come_in_the_order_of_the_people() {
    let people: Vec<_> = (1..6)
        .map(|no| person(&format!("a{no}"), &[key(PGP, no, Standing::Seen)]))
        .collect();
    let Chosen::Everybody {
        keys, ask_first, ..
    } = choose(&people, BOTH)
    else {
        panic!("everybody has one");
    };
    assert_eq!(ask_first.len(), 0);
    let wanted = (1..6).map(|no| (address(&format!("a{no}")), reference(PGP, no)));
    assert_eq!(keys, wanted.collect::<Vec<_>>());
}

#[test]
fn who_has_none_is_named() {
    use Standing::{Seen, Vouched};
    let mateo = person("mateo", &[key(PGP, 1, Seen)]);
    let ines = person("ines", &[key(SMIME, 2, Vouched)]);
    let nobody = person("noor", &[]);
    // Each has one, and there is no way for both.
    let none_for_both = Chosen::NoCommonWay {
        certificate: vec![address("ines")],
        key: vec![address("mateo")],
    };
    assert_eq!(choose(&[mateo.clone(), ines.clone()], BOTH), none_for_both);
    // The way in which the fewest are missing.
    let more = [ines.clone(), nobody.clone(), mateo.clone(), mateo.clone()];
    let missing = Chosen::Missing {
        way: PGP,
        people: vec![address("ines"), address("noor")],
    };
    assert_eq!(choose(&more, BOTH), missing);
    let ours = Ours {
        ways: &[],
        answers: Some(PGP),
    };
    assert_eq!(choose(&[mateo], ours), Chosen::NoKeyOfOurs);
    // A mail to nobody but us.
    assert!(matches!(
        choose(&[], BOTH),
        Chosen::Everybody { way: PGP, .. }
    ));
}
