//! Certificates judged from end to end: signed and checked by the real helper, with roots, lists and senders.
#![cfg(all(feature = "program", target_os = "linux"))]
#![allow(clippy::unwrap_used)]

#[path = "../../openssl-cms/tests/common/authority.rs"]
mod authority;
mod common;

use std::sync::Arc;

use authority::{Authority, DAY, Wish, now};
use common::{TEXT, seals, within};
use my_mail_cms_envelope::Digest;
use my_mail_seal::facts::{Address, SmimeSignature, WhyWithdrawn};
use my_mail_seal::protocol::Locked;
use my_mail_seal::verdict::{Found, HowKnown, Record, Sender, Verdict};
use my_mail_trust::{Certified, Judge, Kept, Roots};

const LIST: &str = "http://example.org/list";
const ABOVE: &str = "http://example.org/above";

fn from(address: &str) -> Sender {
    Sender::new(Address::read(address).unwrap(), None)
}

fn mara() -> Sender {
    from("mara@example.org")
}

struct World {
    root: Authority,
    below: Authority,
    roots: Roots,
}

impl World {
    async fn new() -> Self {
        let root = Wish::authority("Root").alone();
        let above = format!("URI:{ABOVE}");
        let below = Wish::authority("Below").says("crlDistributionPoints", &above);
        let below = below.by(&root);
        let roots = Roots::load(vec![root.der()]).await;
        Self { root, below, roots }
    }

    async fn judge(&self, who: &Authority, arrived: i64, kept: &Kept) -> Certified {
        let signature = signed(who).await;
        let seals = seals();
        let judge = Judge {
            seals: &seals,
            roots: &self.roots,
            kept,
            now: now(),
        };
        let others = Arc::from([self.below.der()]);
        judge.signer(&signature, &others, arrived).await.unwrap()
    }
}

/// What the helper finds out about something signed with this certificate today.
async fn signed(who: &Authority) -> SmimeSignature {
    let cipher = openssl::symm::Cipher::aes_256_cbc();
    let key = who.key.private_key_to_pkcs8_passphrase(cipher, b"words");
    let own = Locked {
        key: key.unwrap().into(),
        passphrase: b"words"[..].into(),
    };
    let seals = seals();
    let made = seals.sign_smime(TEXT, own, who.der(), vec![], Digest::Sha256);
    let made = made.await.unwrap();
    let checked = seals.check_smime(&made, Some(TEXT), vec![]).await.unwrap();
    checked.signatures.into_iter().next().unwrap()
}

fn is_good(verdict: &Verdict) -> bool {
    matches!(verdict, Verdict::InOrder(good) if good.how_known() == HowKnown::Certified)
}

#[test]
fn a_certificate_is_believed_for_whom_it_names() {
    within(60, async {
        let world = World::new().await;
        let list = format!("URI:{LIST}");
        let who = Wish::person("Mara").says("crlDistributionPoints", &list);
        let who = who.by(&world.below);
        let nothing = Kept::default();
        let judged = world.judge(&who, now(), &nothing).await;
        // As it opens: nobody was asked, and it says where one could.
        let verdict = judged.verdict(&[], &mara());
        assert!(matches!(&verdict, Verdict::NotChecked(good) if good.who() == "mara@example.org"));
        let places: Vec<_> = judged.places().iter().flat_map(|one| &one.lists).collect();
        assert_eq!(places, [LIST, ABOVE]);
        assert_eq!(
            (judged.name(), judged.issuer()),
            ("Mara".into(), "Below".into())
        );
        assert_eq!(judged.addresses(), ["mara@example.org"]);
        let eve = judged.verdict(&[], &from("eve@example.org"));
        assert_eq!(eve, Verdict::OtherSender(vec!["mara@example.org".into()]));

        // Both lists were looked up.
        let mut kept = Kept::default();
        let until = Some(now() + 9 * DAY);
        kept.put_list(ABOVE.into(), world.root.list(now() - DAY, until, &[]));
        kept.put_list(LIST.into(), world.below.list(now() - DAY, until, &[]));
        let judged = world.judge(&who, now(), &kept).await;
        assert!(is_good(&judged.verdict(&[], &mara())));
        // She is on the second one.
        for (reason, why) in [
            (Some(1), WhyWithdrawn::Unsafe),
            (Some(4), WhyWithdrawn::Retired),
            // Nothing is said of her key.
            (None, WhyWithdrawn::Other),
        ] {
            let back = [(&who, now() - 2 * DAY, reason)];
            kept.put_list(LIST.into(), world.below.list(now() - DAY, until, &back));
            let judged = world.judge(&who, now(), &kept).await;
            let verdict = judged.verdict(&[], &mara());
            assert!(matches!(verdict, Verdict::Withdrawn(one) if one.why == why));
            assert_eq!(judged.chain().next().unwrap().1.unwrap().why, why);
        }
    });
}

/// Whoever sits on the way of plain HTTP gives something that is no list, one that a stranger made, or one from before.
#[test]
fn a_list_that_is_none_or_older_does_not_take_the_place_of_a_good_one() {
    within(60, async {
        let world = World::new().await;
        let list = format!("URI:{LIST}");
        let who = Wish::person("Mara").says("crlDistributionPoints", &list);
        let who = who.by(&world.below);
        let until = Some(now() + 9 * DAY);
        let back = [(&who, now() - 2 * DAY, Some(1))];
        let seals = seals();
        let sift = async |kept: &Kept, list: Vec<u8>| {
            let judged = world.judge(&who, now(), kept).await;
            let judge = Judge {
                seals: &seals,
                roots: &world.roots,
                kept,
                now: now(),
            };
            let mut news = Kept::default();
            news.put_list(LIST.into(), list);
            // One nobody asked for.
            news.put_list("http://example.org/else".into(), vec![0x30, 0]);
            let good = judge.sift(&judged, &news).await.unwrap();
            let mut now_kept = kept.clone();
            now_kept.add(good.clone());
            let judge = Judge {
                kept: &now_kept,
                ..judge
            };
            let again = judge.again(&judged).await.unwrap();
            (good, again)
        };
        let is_back = |judged: &Certified| matches!(judged.verdict(&[], &mara()), Verdict::Withdrawn(one) if one.why == WhyWithdrawn::Unsafe);
        let named = world.below.list(now() - 3 * DAY, until, &back);
        let (mut kept, judged) = sift(&Kept::default(), named.clone()).await;
        assert_eq!(kept.lists().collect::<Vec<_>>(), [(LIST, &named[..])]);
        assert!(is_back(&judged) && !judged.is_unknown());
        // What is for good is told for the certificate it was said of, and not for the one above it.
        let chain: Vec<_> = judged.chain().collect();
        assert_eq!(chain.len(), 2);
        let (own, above) = (who.der(), world.below.der());
        assert_eq!((chain[0].0, chain[1].0), (&own[..], &above[..]));
        let since = back[0].1;
        assert_eq!(chain[0].1.unwrap().when, Some(since));
        assert!(chain[1].1.is_none());

        let stranger = Wish::authority("Below").alone();
        for bad in [
            vec![0x30, 0],
            world.below.list(now() - 4 * DAY, until, &[]),
            stranger.list(now(), until, &[]),
            world.root.list(now(), until, &[]),
        ] {
            let (good, judged) = sift(&kept, bad.clone()).await;
            assert!(good.is_empty() && is_back(&judged));
            // Where nothing is here yet, nobody said anything of the one above.
            let (_, judged) = sift(&Kept::default(), bad).await;
            assert!(!is_back(&judged) && judged.is_unknown());
        }
        // A newer one does. By its issuer's word it was never taken back.
        let newer = world.below.list(now() - DAY, until, &[]);
        let (good, _) = sift(&kept, newer).await;
        kept.add(good);
        kept.put_list(ABOVE.into(), world.root.list(now() - DAY, until, &[]));
        let judged = world.judge(&who, now(), &kept).await;
        assert!(is_good(&judged.verdict(&[], &mara())) && !judged.is_unknown());
    });
}

#[test]
fn an_older_answer_does_not_take_the_place_of_a_newer_one() {
    within(60, async {
        let world = World::new().await;
        let who =
            Wish::person("Mara").says("authorityInfoAccess", "OCSP;URI:http://example.org/ask");
        let who = who.by(&world.below);
        let until = Some(now() + 9 * DAY);
        let judged = world.judge(&who, now(), &Kept::default()).await;
        let (address, question) = judged.places()[0].ask.clone().unwrap();
        let answer = |made, back| {
            let mut one = Kept::default();
            let answer = world.below.answer(&world.below, (&who, made, until), back);
            one.put_answer(address.clone(), question.clone(), answer);
            one
        };
        let kept = answer(now() - DAY, Some((now() - 2 * DAY, 1)));
        let seals = seals();
        let judge = Judge {
            seals: &seals,
            roots: &world.roots,
            kept: &kept,
            now: now(),
        };
        let old = judge.sift(&judged, &answer(now() - 2 * DAY, None)).await;
        assert!(old.unwrap().is_empty());
        let newer = judge.sift(&judged, &answer(now(), None)).await;
        assert_eq!(newer.unwrap().answers().count(), 1);
        let judged = judge.again(&judged).await.unwrap();
        assert!(matches!(
            judged.verdict(&[], &mara()),
            Verdict::Withdrawn(_)
        ));
    });
}

#[test]
fn what_the_person_found_counts_beside_the_chain() {
    within(60, async {
        let world = World::new().await;
        let kept = Kept::default();
        let alone = Wish::person("Mara").alone();
        let judged = world.judge(&alone, now(), &kept).await;
        assert_eq!(judged.verdict(&[], &mara()), Verdict::Untrusted);
        assert_eq!(judged.places().len(), 0);
        let key = judged.key().unwrap().to_vec();
        let found = |found| {
            let key = key.clone();
            judged.verdict(&[Record { key, found }], &mara())
        };
        assert_eq!(found(Found::Nothing), Verdict::Untrusted);
        assert_eq!(found(Found::Other), Verdict::NotTheirs);
        let Verdict::InOrder(good) = found(Found::Same) else {
            unreachable!()
        };
        assert_eq!(good.how_known(), HowKnown::Compared);
    });
}

#[test]
fn the_time_is_that_of_the_arrival() {
    within(60, async {
        let world = World::new().await;
        let kept = Kept::default();
        let who = Wish::person("Mara").days(-100, -10).by(&world.below);
        // It says today; the message arrived long ago, before the certificate ended.
        for (ago, is_ended) in [(20, false), (0, true)] {
            let judged = world.judge(&who, now() - ago * DAY, &kept).await;
            let verdict = judged.verdict(&[], &mara());
            assert_eq!(verdict == Verdict::Ended, is_ended, "{ago}");
            assert!(judged.until().unwrap() < now());
        }
    });
}

#[test]
fn somebody_is_written_to_only_with_a_certificate_for_that() {
    within(60, async {
        let world = World::new().await;
        let (seals, kept) = (seals(), Kept::default());
        let judge = Judge {
            seals: &seals,
            roots: &world.roots,
            kept: &kept,
            now: now(),
        };
        let others = [world.below.der()];
        let verdict = async |who: Wish<'_>| {
            let who = who.by(&world.below).der();
            let judged = judge.reader(&who, &others).await.unwrap();
            judged.verdict(&[], &mara())
        };
        let is_reader = |verdict| matches!(verdict, Verdict::NotChecked(_));
        assert!(is_reader(verdict(Wish::person("Mara")).await));
        let only = Wish::person("Mara").says("keyUsage", "keyAgreement");
        assert!(is_reader(verdict(only).await));
        let signs = Wish::person("Mara").says("keyUsage", "digitalSignature");
        assert_eq!(verdict(signs).await, Verdict::Untrusted);
        let old = Wish::person("Mara").days(-100, -1);
        assert_eq!(verdict(old).await, Verdict::Ended);
        let web = Wish::person("Mara").says("extendedKeyUsage", "serverAuth");
        assert_eq!(verdict(web).await, Verdict::Untrusted);
    });
}

#[test]
fn whoever_signs_for_another_is_named_himself() {
    within(60, async {
        let world = World::new().await;
        let kept = Kept::default();
        let who = Wish::person("Eve").says("subjectAltName", "email:eve@example.org");
        let judged = world.judge(&who.by(&world.below), now(), &kept).await;
        let address = |text| Address::read(text).unwrap();
        let (eve, mara) = (address("eve@example.org"), address("mara@example.org"));
        // Outside as the servers saw it, inside as he wrote it, and the other way round.
        for from in [
            Sender::new(eve.clone(), Some(mara.clone())),
            Sender::new(mara, Some(eve)),
        ] {
            let found = judged.verdict(&[], &from);
            assert_eq!(found, Verdict::OtherSender(vec!["eve@example.org".into()]));
        }
    });
}

#[test]
fn a_compared_certificate_has_its_time_too() {
    within(60, async {
        let world = World::new().await;
        let kept = Kept::default();
        for (from, until, is_good) in [(-100, 100, true), (-100, -10, false), (10, 100, false)] {
            let who = Wish::person("Mara").days(from, until).alone();
            let judged = world.judge(&who, now(), &kept).await;
            let record = Record {
                key: judged.key().unwrap().to_vec(),
                found: Found::Same,
            };
            let verdict = judged.verdict(&[record], &mara());
            assert_eq!(matches!(verdict, Verdict::InOrder(_)), is_good);
            assert_eq!(verdict == Verdict::Ended, !is_good);
        }
        // For a message that arrived while it was valid it still counts.
        let who = Wish::person("Mara").days(-100, -10).alone();
        let judged = world.judge(&who, now() - 20 * DAY, &kept).await;
        let key = judged.key().unwrap().to_vec();
        let found = Found::Same;
        let verdict = judged.verdict(&[Record { key, found }], &mara());
        assert!(matches!(verdict, Verdict::InOrder(_)));
    });
}

#[test]
fn whom_the_administrator_forbids_carries_nobody() {
    within(60, async {
        let world = World::new().await;
        let who = Wish::person("Mara").by(&world.below);
        let (seals, kept) = (seals(), Kept::default());
        let signature = signed(&who).await;
        for (forbidden, is_trusted) in [(vec![], true), (vec![world.below.der()], false)] {
            let roots = Roots::for_tests(vec![world.root.der()], forbidden);
            let judge = Judge {
                seals: &seals,
                roots: &roots,
                kept: &kept,
                now: now(),
            };
            let others = Arc::from([world.below.der()]);
            let judged = judge.signer(&signature, &others, now()).await.unwrap();
            let verdict = judged.verdict(&[], &mara());
            assert_eq!(verdict == Verdict::Untrusted, !is_trusted);
        }
    });
}

#[test]
fn nothing_is_good_while_one_in_the_chain_is_unknown() {
    within(60, async {
        let world = World::new().await;
        let list = format!("URI:{LIST}");
        let who = Wish::person("Mara").says("crlDistributionPoints", &list);
        let who = who.by(&world.below);
        let until = Some(now() + 9 * DAY);
        let own = world.below.list(now() - DAY, until, &[]);
        let above = world.root.list(now() - DAY, until, &[]);
        for (lists, is_known) in [
            (vec![(LIST, &own)], false),
            (vec![(ABOVE, &above)], false),
            (vec![(LIST, &own), (ABOVE, &above)], true),
        ] {
            let mut kept = Kept::default();
            for (at, list) in lists {
                kept.put_list(at.into(), list.clone());
            }
            let judged = world.judge(&who, now(), &kept).await;
            let verdict = judged.verdict(&[], &mara());
            assert_eq!(is_good(&verdict), is_known);
            assert_eq!(matches!(verdict, Verdict::NotChecked(_)), !is_known);
        }
    });
}
