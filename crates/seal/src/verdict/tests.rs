use my_mail_cms_envelope::Capabilities;

use super::*;
use crate::pgp::Fingerprint;

const KEY: Fingerprint = Fingerprint::V4([7; 20]);

fn address(text: &str) -> Address {
    Address::read(text).unwrap()
}

fn from() -> Sender {
    Sender::new(address("mara@example.org"), None)
}

/// What a certificate says about its use: the whole of it, with a key usage of these bits, and for mail or not.
fn purposes(bits: u8, mail: bool) -> Purposes {
    let write = |tag: u8, body: &[u8]| {
        let length = u8::try_from(body.len()).unwrap();
        [&[tag, length][..], body].concat()
    };
    let usage = write(
        0x30,
        &[&[6, 3, 0x55, 0x1d, 0x0f][..], &write(4, &[3, 2, 0, bits])].concat(),
    );
    let purpose = [6, 8, 0x2b, 6, 1, 5, 5, 7, 3, if mail { 4 } else { 1 }];
    let extended = [
        &[6, 3, 0x55, 0x1d, 0x25][..],
        &write(4, &write(0x30, &purpose)),
    ]
    .concat();
    let list = write(0x30, &[usage, write(0x30, &extended)].concat());
    let empty = write(0x30, &[]);
    let inner = [
        &write(0xa0, &[2, 1, 2]),
        &write(2, &[1]),
        &empty,
        &empty,
        &empty,
        &empty,
        &empty,
        &write(0xa3, &list),
    ];
    let inner = write(0x30, &inner.map(Vec::as_slice).concat());
    Purposes::of_certificate(&write(0x30, &inner)).unwrap()
}

fn signed() -> SmimeSignature {
    SmimeSignature {
        state: SmimeState::Fits,
        certificate: Some(vec![1]),
        key: Some((KeyKind::Rsa, 2048)),
        digest: Some(Digest::Sha256),
        is_bare: false,
        claimed_time: Some(1),
        capabilities: Capabilities::default(),
    }
}

fn answers() -> SmimeAnswers {
    SmimeAnswers {
        chain: Chain::Trusted,
        validity: Validity::Valid,
        withdrawal: Withdrawal::No,
        purposes: purposes(0x80, true),
        addresses: vec!["other@example.org".into(), "Mara@example.org".into()],
        known: Known::First,
    }
}

const TAKEN_BACK: Withdrawn = Withdrawn {
    when: Some(5),
    why: WhyWithdrawn::Unsafe,
};

#[test]
fn a_certificate_in_order_says_who_signed() {
    let Verdict::InOrder(good) = smime(&signed(), &answers(), &from()) else {
        unreachable!()
    };
    assert_eq!(
        (good.who(), good.how_known()),
        ("Mara@example.org", HowKnown::Certified)
    );
}

/// That somebody compared a key doesn't say that it wasn't taken back.
#[test]
fn whether_it_was_looked_up_is_said_as_it_was() {
    let looked_up = |chain, known, withdrawal| {
        let answers = SmimeAnswers {
            chain,
            withdrawal,
            known,
            ..answers()
        };
        match smime(&signed(), &answers, &from()) {
            Verdict::InOrder(good) => {
                assert_ne!(good.looked_up(), LookedUp::NotYet);
                good.looked_up()
            }
            Verdict::NotChecked(good) => {
                assert_eq!(good.looked_up(), LookedUp::NotYet);
                good.looked_up()
            }
            other => panic!("{other:?}"),
        }
    };
    for known in [Known::First, Known::Compared] {
        let of = |withdrawal| looked_up(Chain::Trusted, known, withdrawal);
        assert_eq!(of(Withdrawal::No), LookedUp::NotWithdrawn);
        assert_eq!(of(Withdrawal::NotChecked), LookedUp::NotYet);
        assert_eq!(of(Withdrawal::Nowhere), LookedUp::Nowhere);
    }
    let untrusted = looked_up(Chain::Untrusted, Known::Compared, Withdrawal::NotChecked);
    assert_eq!(untrusted, LookedUp::Nowhere);
}

#[test]
fn every_question_about_a_certificate_counts() {
    let with = |change: fn(&mut SmimeAnswers)| {
        let mut answers = answers();
        change(&mut answers);
        smime(&signed(), &answers, &from())
    };
    let is_untrusted = |change| assert_eq!(with(change), Verdict::Untrusted);
    is_untrusted(|one| one.chain = Chain::Untrusted);
    is_untrusted(|one| one.purposes = purposes(0x80, false));
    is_untrusted(|one| one.purposes = purposes(0x20, true));
    // Comparing the key does not make a certificate for a web server one for mail.
    is_untrusted(|one| {
        one.known = Known::Compared;
        one.purposes = purposes(0x80, false);
    });
    assert_eq!(with(|one| one.validity = Validity::Ended), Verdict::Ended);
    assert_eq!(with(|one| one.known = Known::Denied), Verdict::NotTheirs);
    // Nobody was asked: that is said, and is no fault.
    let Verdict::NotChecked(good) = with(|one| one.withdrawal = Withdrawal::NotChecked) else {
        unreachable!()
    };
    assert_eq!(good.how_known(), HowKnown::Certified);
    let is_good = |verdict| assert!(matches!(verdict, Verdict::InOrder(_)));
    is_good(with(|one| one.withdrawal = Withdrawal::Nowhere));
    // What nobody vouches for cannot be looked up either.
    is_good(with(|one| {
        one.known = Known::Compared;
        one.chain = Chain::Untrusted;
        one.withdrawal = Withdrawal::NotChecked;
    }));
    assert_eq!(with(|one| one.known = Known::Changed), Verdict::KeyChanged);
    assert_eq!(
        with(|one| one.withdrawal = Withdrawal::Yes(TAKEN_BACK)),
        Verdict::Withdrawn(TAKEN_BACK)
    );
    let others = vec!["other@example.org".to_owned()];
    assert_eq!(
        with(|one| one.addresses.truncate(1)),
        Verdict::OtherSender(others)
    );
    let Verdict::InOrder(good) = with(|one| {
        one.known = Known::Compared;
        one.chain = Chain::Untrusted;
    }) else {
        unreachable!()
    };
    assert_eq!(good.how_known(), HowKnown::Compared);
}

#[test]
fn a_certificate_is_only_for_what_it_says() {
    // Signing, wrapping a key with RSA, agreeing on one with a curve.
    for (bits, signs, encrypts) in [
        (0x80, true, false),
        (0x20, false, true),
        (0x08, false, true),
    ] {
        let mut answers = answers();
        answers.purposes = purposes(bits, true);
        for (purpose, is_right) in [(Use::Signs, signs), (Use::Encrypts, encrypts)] {
            let verdict = certificate(&answers, purpose, &from());
            assert_eq!(matches!(verdict, Verdict::InOrder(_)), is_right);
            assert_eq!(verdict == Verdict::Untrusted, !is_right);
        }
    }
}

#[test]
fn what_mathematics_says_comes_before_trust() {
    let with = |change: fn(&mut SmimeSignature)| {
        let mut signature = signed();
        change(&mut signature);
        smime(&signature, &answers(), &from())
    };
    for digest in [Digest::Md5, Digest::Sha1, Digest::Sha224] {
        let mut signature = signed();
        signature.digest = Some(digest);
        assert_eq!(smime(&signature, &answers(), &from()), Verdict::TooWeak);
        // Also where the library may not compute it and calls it wrong.
        signature.state = SmimeState::Wrong;
        assert_eq!(smime(&signature, &answers(), &from()), Verdict::TooWeak);
    }
    for (key, verdict) in [
        ((KeyKind::Rsa, 2047), Some(Verdict::TooWeak)),
        ((KeyKind::Curve, 112), Some(Verdict::TooWeak)),
        ((KeyKind::Curve, 255), Some(Verdict::TooWeak)),
        ((KeyKind::Curve, 256), None),
        ((KeyKind::Edwards, 253), None),
        // DSA.
        ((KeyKind::Other, 512), Some(Verdict::NotSupported)),
        ((KeyKind::Other, 3072), Some(Verdict::NotSupported)),
    ] {
        let mut signature = signed();
        signature.key = Some(key);
        assert_eq!(smime_alone(&signature), verdict, "{key:?}");
    }
    assert_eq!(
        with(|one| one.state = SmimeState::Wrong),
        Verdict::BytesChanged
    );
    assert_eq!(
        with(|one| one.state = SmimeState::OtherContent),
        Verdict::BytesChanged
    );
    assert_eq!(
        with(|one| one.state = SmimeState::Unsupported),
        Verdict::NotSupported
    );
    assert_eq!(
        with(|one| one.state = SmimeState::NoCertificate),
        Verdict::UnknownKey(None)
    );
}

fn pgp_signed() -> PgpSignature {
    PgpSignature {
        state: PgpState::Fits,
        key: Some(KEY),
        named: Some(KeyName::Full(KEY)),
        digest: Some(Digest::Sha512),
        is_of_text: false,
        claimed_time: Some(100),
        addresses: vec!["mara@example.org".into()],
        withdrawn: None,
        ended: Some(200),
    }
}

#[test]
fn a_key_is_believed_only_as_far_as_it_is_known() {
    let with = |known| {
        pgp(
            &pgp_signed(),
            PgpAnswers {
                known,
                arrived: 150,
            },
            &from(),
        )
    };
    let Verdict::InOrder(good) = with(Known::Compared) else {
        unreachable!()
    };
    let how = (good.who(), good.how_known());
    assert_eq!(how, ("mara@example.org", HowKnown::Compared));
    for (known, is_first) in [(Known::First, true), (Known::Seen, false)] {
        assert_eq!(with(known), Verdict::NotCompared { is_first });
    }
    assert_eq!(with(Known::Changed), Verdict::KeyChanged);
    assert_eq!(with(Known::Denied), Verdict::NotTheirs);
}

#[test]
fn only_the_person_makes_a_key_known() {
    let record = |key, found| Record { key, found };
    let (nothing, same, other) = (Found::Nothing, Found::Same, Found::Other);
    for (records, known) in [
        (vec![], Known::First),
        (vec![record(2, nothing)], Known::First),
        (vec![record(1, nothing), record(2, nothing)], Known::Seen),
        (vec![record(1, same), record(2, same)], Known::Compared),
        (vec![record(2, same)], Known::Changed),
        // Seen once since the change, and still not compared.
        (vec![record(1, nothing), record(2, same)], Known::Changed),
        (vec![record(1, other), record(2, same)], Known::Denied),
        // Two answers for one key: the bad one counts.
        (vec![record(1, same), record(1, other)], Known::Denied),
        (vec![record(2, other)], Known::First),
    ] {
        assert_eq!(Known::of(&1, &records), known, "{records:?}");
    }
}

#[test]
fn both_senders_have_to_be_the_signer() {
    let known = Known::Compared;
    let with = |outer: &str, inner: &str| {
        let from = Sender::new(address(outer), Some(address(inner)));
        let by_key = pgp(
            &pgp_signed(),
            PgpAnswers {
                known,
                arrived: 150,
            },
            &from,
        );
        let by_certificate = smime(&signed(), &answers(), &from);
        assert_eq!(from.is_one(), outer.eq_ignore_ascii_case(inner));
        (by_key, by_certificate)
    };
    let (key, certificate) = with("mara@example.org", "Mara@Example.org");
    assert!(matches!(
        (key, certificate),
        (Verdict::InOrder(_), Verdict::InOrder(_))
    ));
    // What the servers saw is somebody else, or what the signer protected is.
    let own = |addresses: &[&str]| {
        Verdict::OtherSender(addresses.iter().map(ToString::to_string).collect())
    };
    let (key, certificate) = with("boss@example.com", "mara@example.org");
    assert_eq!(key, own(&["mara@example.org"]));
    assert_eq!(certificate, own(&["other@example.org", "Mara@example.org"]));
    let (key, certificate) = with("mara@example.org", "boss@example.com");
    // The signer is who the key names, never who he says he is.
    assert_eq!(key, own(&["mara@example.org"]));
    assert_eq!(certificate, own(&["other@example.org", "Mara@example.org"]));
}

#[test]
fn every_fact_about_a_key_counts() {
    let with = |change: &dyn Fn(&mut PgpSignature)| {
        let mut signature = pgp_signed();
        change(&mut signature);
        pgp(
            &signature,
            PgpAnswers {
                known: Known::Compared,
                arrived: 150,
            },
            &from(),
        )
    };
    for (state, verdict) in [
        (PgpState::Wrong, Verdict::BytesChanged),
        (PgpState::OtherLines, Verdict::BytesChanged),
        (
            PgpState::UnknownKey,
            Verdict::UnknownKey(Some(KeyName::Full(KEY))),
        ),
        (PgpState::OutOfTime, Verdict::Ended),
        (PgpState::TooWeak, Verdict::TooWeak),
        (
            PgpState::ForOthers,
            Verdict::ForOthers { is_compared: true },
        ),
        (PgpState::Unsupported, Verdict::NotSupported),
        // The key ends only later, so something else is wrong with it.
        (PgpState::UnfitKey, Verdict::Untrusted),
    ] {
        assert_eq!(with(&|one| one.state = state), verdict);
    }
    let unfit = |ended, withdrawn| {
        with(&|one| {
            one.state = PgpState::UnfitKey;
            one.ended = ended;
            one.withdrawn = withdrawn;
        })
    };
    assert_eq!(unfit(Some(100), None), Verdict::Ended);
    assert_eq!(unfit(None, None), Verdict::Untrusted);
    assert_eq!(
        unfit(Some(100), Some(TAKEN_BACK)),
        Verdict::Withdrawn(TAKEN_BACK)
    );
    assert_eq!(
        with(&|one| one.digest = Some(Digest::Sha1)),
        Verdict::TooWeak
    );
    assert_eq!(
        with(&|one| one.withdrawn = Some(TAKEN_BACK)),
        Verdict::Withdrawn(TAKEN_BACK)
    );
    // A key that was only replaced later signed in order before.
    let retired = Withdrawn {
        when: Some(500),
        why: WhyWithdrawn::Retired,
    };
    assert!(matches!(
        with(&|one| one.withdrawn = Some(retired)),
        Verdict::InOrder(_)
    ));
    // The same with a key that somebody may have taken back, whatever the date.
    let unchecked = Withdrawn {
        when: Some(500),
        why: WhyWithdrawn::Unchecked,
    };
    assert_eq!(
        with(&|one| one.withdrawn = Some(unchecked)),
        Verdict::Withdrawn(unchecked)
    );
    let others = vec!["mara@example.com".to_owned()];
    assert_eq!(
        with(&|one| one.addresses.clone_from(&others)),
        Verdict::OtherSender(others.clone())
    );
    assert_eq!(
        with(&|one| one.addresses.clear()),
        Verdict::OtherSender(vec![])
    );
}

/// What is said of the sender's key is said only of a key that is his.
#[test]
fn the_worse_is_said_first() {
    let with = |known, change: &dyn Fn(&mut PgpSignature)| {
        let mut signature = pgp_signed();
        change(&mut signature);
        pgp(
            &signature,
            PgpAnswers {
                known,
                arrived: 150,
            },
            &from(),
        )
    };
    let others = |one: &mut PgpSignature| one.state = PgpState::ForOthers;
    for (known, verdict) in [
        (Known::Compared, Verdict::ForOthers { is_compared: true }),
        (Known::Seen, Verdict::ForOthers { is_compared: false }),
        (Known::First, Verdict::ForOthers { is_compared: false }),
        (Known::Changed, Verdict::KeyChanged),
        (Known::Denied, Verdict::NotTheirs),
    ] {
        assert_eq!(with(known, &others), verdict);
    }
    let ended = with(Known::Compared, &|one| {
        others(one);
        one.ended = Some(100);
    });
    assert_eq!(ended, Verdict::Ended);
    let back = |one: &mut PgpSignature| one.withdrawn = Some(TAKEN_BACK);
    let withdrawn = with(Known::Compared, &|one| {
        others(one);
        back(one);
    });
    assert_eq!(withdrawn, Verdict::Withdrawn(TAKEN_BACK));
    assert_eq!(with(Known::Denied, &back), Verdict::NotTheirs);

    // Another one's key, in every state that would name the sender.
    let eve = vec!["eve@example.net".to_owned()];
    for state in [
        PgpState::Fits,
        PgpState::ForOthers,
        PgpState::OutOfTime,
        PgpState::UnfitKey,
    ] {
        for (withdrawn, ended) in [(None, Some(100)), (Some(TAKEN_BACK), None)] {
            let verdict = with(Known::Compared, &|one| {
                one.state = state;
                one.addresses.clone_from(&eve);
                one.withdrawn = withdrawn;
                one.ended = ended;
            });
            assert_eq!(verdict, Verdict::OtherSender(eve.clone()), "{state:?}");
        }
    }
    // The same for certificates.
    let mut answers = answers();
    answers.withdrawal = Withdrawal::Yes(TAKEN_BACK);
    answers.known = Known::Denied;
    assert_eq!(smime(&signed(), &answers, &from()), Verdict::NotTheirs);
    answers.addresses.clone_from(&eve);
    assert_eq!(
        smime(&signed(), &answers, &from()),
        Verdict::OtherSender(eve)
    );
}

#[test]
fn a_signature_is_not_older_than_its_message() {
    assert_eq!(made_at(Some(WAY), 2 * WAY), WAY);
    assert_eq!(made_at(Some(WAY - 1), 2 * WAY), WAY);
    assert_eq!(made_at(Some(3 * WAY), 2 * WAY), 2 * WAY);
    assert_eq!(made_at(None, 2 * WAY), 2 * WAY);
    assert_eq!(made_at(Some(i64::MIN), i64::MIN), i64::MIN);
    // A key that ended at 200 and was then found by somebody: he can write any date.
    let known = Known::Compared;
    let with = |arrived, withdrawn| {
        let mut signature = pgp_signed();
        signature.withdrawn = withdrawn;
        pgp(&signature, PgpAnswers { known, arrived }, &from())
    };
    let is_good = |verdict| matches!(verdict, Verdict::InOrder(_));
    assert!(is_good(with(199, None)) && is_good(with(200 + WAY - 1, None)));
    assert_eq!(with(200 + WAY, None), Verdict::Ended);
    let retired = Withdrawn {
        when: Some(150),
        why: WhyWithdrawn::Retired,
    };
    assert!(is_good(with(150 + WAY - 1, Some(retired))));
    assert_eq!(with(150 + WAY, Some(retired)), Verdict::Withdrawn(retired));
    let never = Withdrawn {
        when: None,
        ..retired
    };
    assert_eq!(with(150, Some(never)), Verdict::Withdrawn(never));
}
