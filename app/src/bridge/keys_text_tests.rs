use my_mail_core::keys::{FileTrouble, OfferedKey};

use super::super::when::tests::{NOW, calendar};
use super::*;

/// 1 December 2026, noon.
const FIRST: i64 = 1_796_126_400;
const DAY: i64 = 24 * 60 * 60;

fn paul() -> Whose {
    Whose {
        name: "Paul Novak".into(),
        first: "Paul".into(),
        domain: "example.com".into(),
    }
}

fn nothing_found() -> Looked {
    Looked {
        address: "paul.novak@example.com".into(),
        offer: None,
        over: Vec::new(),
        unclear: None,
        silent: Vec::new(),
    }
}

fn said(found: &Looked) -> String {
    let (said, note) = looked(found, &paul(), &calendar(NOW));
    assert_eq!(note, "", "{said}");
    said
}

fn withdrawn(when: Option<i64>, is_unchecked: bool) -> KeyOver {
    KeyOver::Withdrawn {
        when,
        is_retired: false,
        is_unchecked,
    }
}

#[test]
fn days_have_their_year() {
    let calendar = calendar(NOW);
    assert_eq!(day(&calendar, FIRST), "1 December 2026");
    assert_eq!(near_day(&calendar, FIRST), "1 December");
    assert_eq!(near_day(&calendar, FIRST + 731 * DAY), "1 December 2028");
    assert_eq!(day(&calendar, i64::MAX), "");
    assert_eq!(near_day(&calendar, i64::MAX), "");
}

/// The tables of DESIGN §3.40, word for word.
#[test]
fn what_came_of_looking_is_said_as_designed() {
    use KeyPlace::{Domain, PublicList};
    use PlaceTrouble::{Busy, NoAnswer, Unexpected};
    let silent = |silent: &[(KeyPlace, PlaceTrouble)]| Looked {
        silent: silent.to_vec(),
        ..nothing_found()
    };
    let over = |over: &[(KeyPlace, KeyOver)]| Looked {
        over: over.to_vec(),
        ..nothing_found()
    };
    for (found, words) in [
        (nothing_found(), "No key found. Ask Paul for it."),
        (
            silent(&[(Domain, NoAnswer)]),
            "keys.openpgp.org has no key for Paul. example.com didn't answer, so there may still be one.",
        ),
        (
            silent(&[(PublicList, NoAnswer)]),
            "example.com has no key for Paul. keys.openpgp.org didn't answer, so there may still be one.",
        ),
        (
            silent(&[(Domain, NoAnswer), (PublicList, NoAnswer)]),
            "Neither example.com nor keys.openpgp.org answered. There may still be a key for Paul.",
        ),
        (
            silent(&[(Domain, Unexpected), (PublicList, Busy)]),
            "keys.openpgp.org was asked too often. Look again in a few minutes.",
        ),
        (
            silent(&[(Domain, Unexpected)]),
            "example.com sent an answer my-mail can't use. There may still be a key for Paul.",
        ),
        (
            over(&[(Domain, KeyOver::Ended(FIRST))]),
            "Paul's key at example.com ended on 1 December. Ask Paul for a newer one.",
        ),
        (
            over(&[
                (Domain, KeyOver::Ended(FIRST)),
                (PublicList, withdrawn(Some(FIRST), false)),
            ]),
            "Paul's key was withdrawn on 1 December, says keys.openpgp.org. Ask Paul for the new one.",
        ),
        (
            over(&[(PublicList, withdrawn(None, false))]),
            "Paul's key was withdrawn, says keys.openpgp.org. Ask Paul for the new one.",
        ),
        (
            over(&[(PublicList, withdrawn(None, true))]),
            "Paul's key may have been withdrawn. Ask Paul for the new one.",
        ),
        (
            over(&[(Domain, KeyOver::NotForMail)]),
            "Paul's key at example.com can't be used for encrypted mail. Ask Paul for another one.",
        ),
        (
            Looked {
                unclear: Some(PublicList),
                ..over(&[(Domain, KeyOver::Ended(FIRST))])
            },
            "Paul's key at example.com ended on 1 December. keys.openpgp.org has a copy that hasn't ended, and my-mail can't \
             tell which is newer. Ask Paul.",
        ),
        (
            Looked {
                silent: vec![(PublicList, NoAnswer)],
                ..over(&[(Domain, KeyOver::Ended(FIRST))])
            },
            "Paul's key at example.com ended on 1 December. Ask Paul for a newer one. keys.openpgp.org didn't answer.",
        ),
    ] {
        assert_eq!(said(&found), words);
    }
}

#[test]
fn an_offer_says_where_it_is_from_and_what_else_is_known() {
    let offer = OfferedKey {
        place: KeyPlace::Domain,
        until: None,
        older: None,
        is_another: false,
    };
    let mut found = Looked {
        offer: Some(offer.clone()),
        ..nothing_found()
    };
    let calendar = calendar(NOW);
    let words = |found: &Looked| looked(found, &paul(), &calendar);
    let at_domain = "Found a key for Paul Novak at example.com";
    assert_eq!(words(&found), (at_domain.into(), String::new()));
    found.silent = vec![(KeyPlace::PublicList, PlaceTrouble::NoAnswer)];
    assert_eq!(words(&found).1, "keys.openpgp.org didn't answer.");
    found.silent.clear();
    found.offer = Some(OfferedKey {
        is_another: true,
        ..offer
    });
    assert_eq!(words(&found).1, "New key, not compared.");
    found.offer = Some(OfferedKey {
        place: KeyPlace::PublicList,
        until: Some(FIRST + 731 * DAY),
        older: Some((KeyPlace::Domain, FIRST)),
        is_another: false,
    });
    assert_eq!(
        words(&found),
        (
            "Found a key for Paul Novak at keys.openpgp.org".into(),
            "Renewed until 1 December 2028. The copy at example.com is older and ended on 1 December.".into()
        )
    );
}

#[test]
fn a_key_that_is_over_in_a_file_names_no_place() {
    let calendar = calendar(NOW);
    let words = |why: KeyOver| over_in_file(&why, &paul(), &calendar);
    assert_eq!(
        words(KeyOver::Ended(FIRST)),
        "Paul's key ended on 1 December. Ask Paul for a newer one."
    );
    assert_eq!(
        words(withdrawn(Some(FIRST), false)),
        "Paul's key was withdrawn on 1 December. Ask Paul for the new one."
    );
    assert_eq!(
        words(withdrawn(None, true)),
        "Paul's key may have been withdrawn. Ask Paul for the new one."
    );
    assert_eq!(
        words(KeyOver::NotForMail),
        "Paul's key can't be used for encrypted mail. Ask Paul for another one."
    );
}

#[test]
fn troubles_are_said_as_designed() {
    let said = |why: KeyTrouble| trouble(&why, Asked::File);
    for (why, words) in [
        (
            KeyTrouble::WrongPassphrase,
            "That isn't the password of this file.",
        ),
        (
            KeyTrouble::Easy(Easy::Run),
            "A plain run is easy to guess. Use four or five words that don't belong together.",
        ),
        (
            KeyTrouble::Easy(Easy::Repeated),
            "Repeating the same characters is easy to guess. Use four or five words that don't belong together.",
        ),
        (
            KeyTrouble::Easy(Easy::Common),
            "A common word is easy to guess. Use four or five words that don't belong together.",
        ),
        (
            KeyTrouble::Easy(Easy::Own),
            "Your own address or name is easy to guess. Use four or five words that don't belong together.",
        ),
        (
            KeyTrouble::Easy(Easy::Number),
            "A number alone is easy to guess. Use four or five words that don't belong together.",
        ),
        (KeyTrouble::TooShort, "At least 12 characters."),
        (KeyTrouble::OnlyPublic, "This file has no key in it."),
        // 17 is DSA (RFC 9580, 9.1).
        (
            KeyTrouble::Unusable(vec![17]),
            "my-mail can't use this kind of key (DSA).",
        ),
        (
            KeyTrouble::Unusable(Vec::new()),
            "my-mail can't use this kind of key.",
        ),
        (
            KeyTrouble::Unusable(vec![250]),
            "my-mail can't use this kind of key.",
        ),
        (KeyTrouble::Failed, "Try again in a moment."),
    ] {
        assert_eq!(said(why), words);
    }
    let key = trouble(&KeyTrouble::WrongPassphrase, Asked::Key);
    assert_eq!(key, "That isn't the passphrase of this key.");
    assert_eq!(
        not_backed_up(&KeyTrouble::DiskFull),
        "The backup couldn't be saved: the disk is full."
    );
    assert_eq!(
        not_backed_up(&KeyTrouble::File(FileTrouble::NotAllowed)),
        "The backup couldn't be saved."
    );
    assert_eq!(
        not_backed_up(&KeyTrouble::WrongPassphrase),
        "That isn't the passphrase of this key."
    );
}

/// Never the whole number: a message that was never opened here doesn't say which key it needs.
#[test]
fn how_many_messages_need_a_key_is_said_as_the_least_there_are() {
    let said = [
        (
            0,
            "my-mail found no message that needs this key, but there may be some that you haven't opened here.",
        ),
        (
            1,
            "At least 1 encrypted message can be read only with this key. There may be more that you haven't opened here. Without it, it stays closed, on this computer and everywhere else.",
        ),
        (
            2,
            "At least 2 encrypted messages can be read only with this key. There may be more that you haven't opened here. Without it they stay closed, on this computer and everywhere else.",
        ),
    ];
    for (count, expected) in said {
        assert_eq!(needed_by_messages(count), expected);
    }
}

#[test]
fn what_a_file_left_out_is_said_with_its_reason() {
    // 16 is ElGamal.
    let one = left_out(&[LeftOut::Part(16)], true);
    assert_eq!(
        one,
        [(
            "Your key is here, without one of its parts".to_owned(),
            "my-mail can't use that part (ElGamal). A backup made here doesn't have it, so keep the old file.".to_owned()
        )]
    );
    let two = left_out(&[LeftOut::Part(16), LeftOut::Part(250)], true);
    assert_eq!(two[0].0, "Your key is here, without 2 of its parts");
    let keys = [LeftOut::NoCertificate, LeftOut::NoCertificate];
    assert_eq!(
        left_out(&keys[..1], true),
        [(
            "1 key was left out".to_owned(),
            "Its certificate isn't in the file. Keep the old file.".to_owned()
        )]
    );
    assert_eq!(left_out(&keys, true)[0].0, "2 keys were left out");
    assert_eq!(
        left_out(&keys, false),
        [(
            "No key could be taken from this file".to_owned(),
            "Its certificate isn't in the file.".to_owned()
        )]
    );
    assert_eq!(left_out(&[], true), []);
}

#[test]
fn groups_stand_in_lines_that_are_read_one_by_one() {
    let short = groups("7C4109AED2F855B3E6102B9D84CAF13760DEA952");
    assert_eq!(short.len(), 2);
    assert_eq!(short[0], ["7C41", "09AE", "D2F8", "55B3", "E610"]);
    let spoken = spoken_groups(&short);
    assert_eq!(
        spoken[0],
        "Line 1 of 2: 7, C, 4, 1. 0, 9, A, E. D, 2, F, 8. 5, 5, B, 3. E, 6, 1, 0."
    );
    let long = groups(&"3FA9".repeat(16));
    assert_eq!(long.iter().map(Vec::len).collect::<Vec<_>>(), [4; 4]);
    assert!(spoken_groups(&long)[0].starts_with("Line 1 of 4: 3, F, A, 9. "));
}

#[test]
fn an_accounts_key_is_said_in_one_line() {
    let calendar = calendar(NOW);
    let line = |kind, issuer, until, saved| {
        whose_made(kind, issuer, FIRST + 2 * DAY, until, saved, &calendar)
    };
    assert_eq!(
        line(KeyKind::OpenPgp, None, Some(FIRST + 731 * DAY), true),
        "Your own key, made on 3 December 2026 · backup saved"
    );
    assert_eq!(
        line(KeyKind::OpenPgp, None, None, false),
        "Your own key, made on 3 December 2026"
    );
    assert_eq!(
        line(
            KeyKind::Smime,
            Some("Example Ltd"),
            Some(FIRST + 459 * DAY),
            false
        ),
        "Certificate from Example Ltd, until 4 March 2028"
    );
    assert_eq!(
        line(KeyKind::Smime, Some("Example Ltd"), None, false),
        "Certificate from Example Ltd"
    );
    assert_eq!(
        line(KeyKind::Smime, Some("Example Ltd"), Some(FIRST), true),
        "Ended on 1 December"
    );
}
