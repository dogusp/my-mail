//! Every verdict and every closed message with what is shown of it.

#![allow(clippy::unwrap_used, clippy::panic)]

use my_mail_cms_envelope::Purposes;
use my_mail_layers::{Closed, Own, Unchecked};
use my_mail_seal::facts::{Address, WhyWithdrawn, Withdrawn};
use my_mail_seal::pgp::Fingerprint;
use my_mail_seal::verdict::{
    Chain, Known, Sender, SmimeAnswers, Use, Validity, Verdict, Withdrawal, certificate,
};
use my_mail_store::{KeyAddress, KeyForm, KeyKind, KeyName, KeyRef, OwnKeyId, StoreError};

use super::say::{Around, closed, signature, unchecked};
use super::view::{
    CannotOpen, Doubt, HowKnown, KeyChoice, LookedUp, NotKnown, ProtectionNotice as Notice,
    SignatureMark as Mark,
};
use crate::keys::{NoKey, NoPassphrase, NoStore};

const WHO: &str = "Mateo@example.org";

/// Those of a certificate that says nothing of them, so that it is for everything.
fn purposes() -> Purposes {
    let made = rcgen::generate_simple_self_signed(vec!["mateo.example".to_owned()]).unwrap();
    Purposes::of_certificate(made.cert.der()).unwrap()
}

/// What a certificate of the sender comes to. "In order" can only be had by asking everything.
fn verdict(known: Known, chain: Chain, withdrawal: Withdrawal) -> Verdict {
    let answers = SmimeAnswers {
        chain,
        validity: Validity::Valid,
        withdrawal,
        purposes: purposes(),
        addresses: vec![WHO.to_owned()],
        known,
    };
    let from = Sender::new(Address::read(WHO).unwrap(), None);
    certificate(&answers, Use::Signs, &from)
}

fn by(how: HowKnown, looked_up: LookedUp) -> Mark {
    Mark::SignedBy {
        who: WHO.to_owned(),
        how,
        looked_up,
    }
}

/// Only what the issuer says of the key itself is written down as said of the key: a wrong word there would take good certificates away for
/// good.
#[test]
fn what_is_written_down_is_what_the_issuer_said() {
    use my_mail_store::WhyWithdrawn as Reason;
    for (said, written) in [
        (WhyWithdrawn::Unsafe, Some(Reason::Unsafe)),
        (WhyWithdrawn::Other, Some(Reason::Other)),
        (WhyWithdrawn::Retired, Some(Reason::Retired)),
        (WhyWithdrawn::Unchecked, None),
    ] {
        assert_eq!(super::open::for_good(said), written);
    }
}

#[test]
fn only_a_signature_in_order_gets_the_good_mark() {
    use HowKnown::{Certified, Compared};
    for (verdict, mark) in [
        (
            verdict(Known::First, Chain::Trusted, Withdrawal::No),
            by(Certified, LookedUp::NotWithdrawn),
        ),
        (
            verdict(Known::Seen, Chain::Trusted, Withdrawal::NotChecked),
            by(Certified, LookedUp::NotYet),
        ),
        (
            verdict(Known::Seen, Chain::Trusted, Withdrawal::Nowhere),
            by(Certified, LookedUp::Nowhere),
        ),
        // That it was compared says whose it is, and not that it wasn't withdrawn since.
        (
            verdict(Known::Compared, Chain::Trusted, Withdrawal::NotChecked),
            by(Compared, LookedUp::NotYet),
        ),
        (
            verdict(Known::Compared, Chain::Trusted, Withdrawal::No),
            by(Compared, LookedUp::NotWithdrawn),
        ),
        (
            verdict(Known::Compared, Chain::Untrusted, Withdrawal::NotChecked),
            by(Compared, LookedUp::Nowhere),
        ),
    ] {
        assert_eq!(
            signature(&verdict, true),
            (mark.clone(), None),
            "{verdict:?}"
        );
        assert!(mark.is_good());
    }
}

#[test]
fn every_other_verdict_has_its_mark_and_its_notice() {
    let back = |why| Verdict::Withdrawn(Withdrawn { when: Some(7), why });
    let since = Some(7);
    let others = vec!["ines@example.org".to_owned()];
    for (verdict, mark, notice) in [
        (
            Verdict::NotCompared { is_first: true },
            Mark::NotCompared { is_first: true },
            Some(Notice::FirstKey),
        ),
        (
            Verdict::NotCompared { is_first: false },
            Mark::NotCompared { is_first: false },
            None,
        ),
        (
            Verdict::KeyChanged,
            Mark::NewKey,
            Some(Notice::KeyChanged { until: None }),
        ),
        (
            Verdict::OtherSender(others.clone()),
            Mark::SomebodyElse,
            Some(Notice::OtherSigner(others)),
        ),
        (Verdict::UnknownKey(None), Mark::KeyNotKnown, None),
        (Verdict::Untrusted, Mark::Doubtful(Doubt::Untrusted), None),
        (
            Verdict::NotTheirs,
            Mark::NotTheirKey,
            Some(Notice::NotTheirKey),
        ),
        (Verdict::Ended, Mark::Doubtful(Doubt::Ended), None),
        (
            back(WhyWithdrawn::Unchecked),
            Mark::PerhapsWithdrawn,
            Some(Notice::PerhapsWithdrawn),
        ),
        (
            back(WhyWithdrawn::Unsafe),
            Mark::Doubtful(Doubt::WithdrawnUnsafe(since)),
            Some(Notice::Withdrawn {
                since,
                is_retired: false,
            }),
        ),
        // Its issuer didn't say that somebody else has the key, and nobody can say that it isn't so.
        (
            back(WhyWithdrawn::Other),
            Mark::Doubtful(Doubt::WithdrawnUnsafe(since)),
            Some(Notice::Withdrawn {
                since,
                is_retired: false,
            }),
        ),
        (
            back(WhyWithdrawn::Retired),
            Mark::Doubtful(Doubt::WithdrawnRetired(since)),
            Some(Notice::Withdrawn {
                since,
                is_retired: true,
            }),
        ),
        (Verdict::TooWeak, Mark::NotChecked(NotKnown::TooWeak), None),
        (
            Verdict::NotSupported,
            Mark::NotChecked(NotKnown::NotSupported),
            None,
        ),
        (
            Verdict::ForOthers { is_compared: true },
            Mark::ForSomebodyElse,
            Some(Notice::ForSomebodyElse),
        ),
    ] {
        let shown = signature(&verdict, true);
        assert_eq!(shown, (mark, notice), "{verdict:?}");
        assert!(!shown.0.is_good(), "{verdict:?}");
    }
    // Whoever is accused of nothing isn't named.
    for is_by_sender in [false, true] {
        let shown = signature(&Verdict::BytesChanged, is_by_sender);
        let notice = Notice::Changed { is_by_sender };
        assert_eq!(shown, (Mark::DoesNotMatch, Some(notice)));
    }
    for (why, told) in [
        (Unchecked::Damaged, NotKnown::Damaged),
        (Unchecked::TooLarge, NotKnown::TooLarge),
        (Unchecked::Unavailable, NotKnown::NotHere),
    ] {
        assert_eq!(unchecked(why), Mark::NotChecked(told));
    }
}

/// The number of a key in a store, as nobody else makes them.
async fn numbers() -> Vec<OwnKeyId> {
    let folder = tempfile::tempdir().unwrap();
    let store = my_mail_store::KeyStore::open(folder.path()).await.unwrap();
    let mut numbers = Vec::new();
    for no in 1..3 {
        let made = crate::keys::made_up_key(no);
        let (key, form): (KeyRef, KeyForm) = made;
        assert_eq!(key.kind(), KeyKind::OpenPgp);
        let new = my_mail_store::NewOwnKey {
            key,
            form,
            addresses: Vec::<KeyAddress>::new(),
            passphrase: my_mail_store::NewPassphrase::Asked,
            is_made_here: false,
            at: my_mail_model::Timestamp::now(),
        };
        match store.add_own_key(new).await.unwrap() {
            my_mail_store::AddedKey::Ready { key, .. } => numbers.push(key),
            other => panic!("{other:?}"),
        }
    }
    numbers
}

fn choice(key: OwnKeyId) -> KeyChoice {
    KeyChoice {
        key,
        address: None,
        is_used: true,
        made: None,
        until: None,
        fingerprint: String::new(),
    }
}

#[tokio::test]
async fn a_closed_message_says_why_and_what_helps() {
    let numbers = numbers().await;
    let key = numbers[0];
    let own = || Own::Pgp(Fingerprint::V6([1; 32]));
    let around = || Around {
        key: Some(key),
        ..Around::default()
    };
    let kept = || Around {
        is_kept: true,
        ..around()
    };
    let choices: Vec<_> = numbers.iter().copied().map(choice).collect();
    let which = |tried| Around {
        choices: choices.clone(),
        tried,
        ..Around::default()
    };
    let unlock = |is_wrong| Notice::Unlock { key, is_wrong };
    let which_notice = |tried| Notice::WhichKey {
        choices: choices.clone(),
        tried,
    };
    for (why, around, told) in [
        (Closed::NotForUs, around(), Notice::NoKey),
        (
            Closed::PartElsewhere(Fingerprint::V6([1; 32])),
            around(),
            Notice::PartElsewhere,
        ),
        (Closed::Locked(own()), around(), unlock(false)),
        (Closed::WrongPassphrase(own()), around(), unlock(true)),
        (
            Closed::WrongPassphrase(own()),
            kept(),
            Notice::PassphraseGone,
        ),
        // The key went while the message was opened.
        (
            Closed::Locked(own()),
            Around::default(),
            Notice::KeyUnreadable,
        ),
        (
            Closed::WhichKey(Vec::new()),
            which(Vec::new()),
            which_notice(Vec::new()),
        ),
        // A chosen key didn't open it: another may.
        (Closed::Damaged, which(vec![key]), which_notice(vec![key])),
        (Closed::Damaged, around(), Notice::Damaged),
    ] {
        assert_eq!(closed(&why, around), told, "{why:?}");
    }
    for (why, told) in [
        (Closed::NoIntegrity, CannotOpen::NoIntegrity),
        (Closed::SharedPassphrase, CannotOpen::SharedPassphrase),
        (Closed::OnlyGnuPg, CannotOpen::OnlyGnuPg),
        (Closed::Unsupported, CannotOpen::Unsupported),
        (Closed::TooLarge, CannotOpen::TooLarge),
        (Closed::TooDeep, CannotOpen::TooDeep),
        (Closed::Unavailable, CannotOpen::NotHere),
    ] {
        assert_eq!(closed(&why, around()), Notice::CannotOpen(told));
    }
    let store = NoKey::Store(StoreError::KeyDamaged(KeyName::new(&[1; 32]).unwrap()));
    for (why, told) in [
        (None, Notice::KeyringLocked),
        (
            Some(NoPassphrase::Store(NoStore::Locked).into()),
            Notice::KeyringLocked,
        ),
        (
            Some(NoPassphrase::Store(NoStore::Unreadable).into()),
            Notice::KeyringLocked,
        ),
        (
            Some(NoPassphrase::Store(NoStore::Missing).into()),
            Notice::KeyringMissing,
        ),
        (Some(NoPassphrase::Gone.into()), Notice::PassphraseGone),
        (Some(NoPassphrase::Ask.into()), unlock(false)),
        (Some(NoKey::NotHere), Notice::KeyUnreadable),
        (Some(store), Notice::KeyUnreadable),
    ] {
        let around = Around {
            why: why.as_ref(),
            ..around()
        };
        let told_now = closed(&Closed::KeyUnavailable(own()), around);
        assert_eq!(told_now, told, "{why:?}");
    }
}

/// A new case in the other crates must not get words by accident.
#[test]
fn no_case_is_told_without_being_named() {
    let source = include_str!("say.rs");
    let arms = source.lines().map(str::trim_start);
    let loose: Vec<_> = arms
        .filter(|line| line.starts_with("_ =>") || line.starts_with("_ if"))
        .collect();
    assert!(loose.is_empty(), "{loose:?}");
}
