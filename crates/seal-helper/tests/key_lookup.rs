//! Whole searches for somebody's key: servers that do as they like, and the real helper that looks at what they gave.
#![cfg(all(feature = "program", target_os = "linux"))]
#![allow(clippy::unwrap_used)]

mod common;
#[path = "../../key-lookup/tests/common/mod.rs"]
mod internet;

use common::{Person, days, now, seals, within};
use internet::{Internet, Page};
use my_mail_key_lookup::{Over, Place, Problem, Search, autocrypt, offers};
use my_mail_seal::facts::Address;
use my_mail_seal::own::OwnKey;
use my_mail_seal::own::{Stored, new_passphrase, usual_end};
use my_mail_seal::pgp::PublicKeys;
use my_mail_seal::protocol::Withdraw;
use my_mail_seal::verdict::{Found, Known, Record};
use sequoia_openpgp::Cert;
use sequoia_openpgp::cert::{
    CertBuilder, CipherSuite, SubkeyRevocationBuilder, UserIDRevocationBuilder,
};
use sequoia_openpgp::packet::UserID;
use sequoia_openpgp::packet::signature::SignatureBuilder;
use sequoia_openpgp::packet::{Packet, Signature};
use sequoia_openpgp::parse::Parse;
use sequoia_openpgp::serialize::MarshalInto;
use sequoia_openpgp::types::SignatureType;

const ADDRESS: &str = "mara@example.org";
/// Where her key is: checked by the draft's own example in the crate itself.
const DOMAIN: &str = "openpgpkey.example.org/.well-known/openpgpkey/example.org/hu/";
const LIST: &str = "keys.openpgp.org/vks/v1/by-email/mara@example.org";

fn address() -> Address {
    Address::read(ADDRESS).unwrap()
}

/// Puts an answer where the domain has the key, which it learns by being asked once.
async fn at_domain(internet: &Internet, page: Page) {
    look(internet).await;
    let asked = internet.asked();
    let place = asked[0].strip_prefix("GET ").unwrap();
    assert!(place.starts_with(DOMAIN), "{place}");
    internet.put(place, page);
}

async fn look(internet: &Internet) -> Search {
    let found = internet.lookup().find(&seals(), ADDRESS, now()).await;
    found.unwrap()
}

#[test]
fn what_the_domain_has_is_offered_and_the_list_is_asked_too() {
    within(60, async {
        let internet = Internet::usual().await;
        // With a name for somebody else on it.
        let made = CertBuilder::new()
            .set_cipher_suite(CipherSuite::Cv25519)
            .add_userid("Mara <mara@example.org>")
            .add_userid("Boss <boss@example.org>")
            .add_signing_subkey()
            .add_transport_encryption_subkey();
        let cert = made.generate().unwrap().0;
        at_domain(&internet, Page::File(cert.to_vec().unwrap())).await;
        let found = look(&internet).await;
        assert_eq!(internet.asked().len(), 2);
        assert_eq!(found.problems, []);
        let [offer] = &found.offers[..] else {
            unreachable!()
        };
        assert_eq!(offer.place, Place::Domain);
        assert_eq!(offer.key.name.to_string(), cert.fingerprint().to_hex());
        assert_eq!(offer.key.names, ["Mara <mara@example.org>"]);
        assert!(!offer.public.all()[0].windows(4).any(|part| part == b"boss"));

        // It stands beside what is known, and takes the place of nothing.
        let other = Person::new("Mara");
        let record = |key, found| Record { key, found };
        for (records, known) in [
            (vec![], Known::First),
            (vec![record(offer.key.name, Found::Nothing)], Known::Seen),
            (vec![record(other.name(), Found::Same)], Known::Changed),
            (vec![record(offer.key.name, Found::Other)], Known::Denied),
        ] {
            assert_eq!(offer.known(&records), known);
        }
    });
}

#[test]
fn the_list_is_asked_if_the_domain_has_nothing_to_offer() {
    within(60, async {
        let internet = Internet::usual().await;
        let mara = Person::new("Mara");
        let text = mara
            .0
            .clone()
            .strip_secret_key_material()
            .armored()
            .to_vec()
            .unwrap();
        internet.put(LIST, Page::File(text));
        let found = look(&internet).await;
        assert_eq!(
            (found.offers.len(), found.offers[0].place),
            (1, Place::PublicList)
        );
        assert_eq!(found.offers[0].key.name, mara.name());

        // The domain only knows that the key was taken back.
        let passphrase = new_passphrase().unwrap();
        let (seals, then) = (seals(), now() - days(5));
        let old = seals
            .make_pgp("", ADDRESS, &passphrase, usual_end(now()), then)
            .await
            .unwrap();
        let own = Stored {
            secret: &old.secret,
            public: &old.public,
            missing: &[],
            passphrase: &passphrase,
        };
        let back = seals
            .withdraw_pgp(own, Withdraw::Unsafe, now())
            .await
            .unwrap();
        at_domain(&internet, Page::File(back.public.all()[0].clone())).await;
        let found = look(&internet).await;
        assert_eq!((found.offers.len(), found.over.len()), (1, 1));
        assert_eq!(found.over[0].key.name, old.key.name);
        assert!(found.over[0].key.withdrawn.is_some());
        // Something was wrong there: that is said beside the offer.
        at_domain(&internet, Page::Status(500)).await;
        let found = look(&internet).await;
        assert_eq!(found.offers.len(), 1);
        assert_eq!(found.problems, [(Place::Domain, Problem::Unexpected)]);
    });
}

#[test]
fn a_name_that_somebody_else_put_on_a_key_is_no_name() {
    within(60, async {
        let internet = Internet::usual().await;
        // Eve's key, with Mara's address on it that Eve's key never signed.
        let eve = Person::new("Eve");
        let public = eve.0.clone().strip_secret_key_material();
        let name = Packet::from(UserID::from("Mara <mara@example.org>"));
        let packets = public.into_packets().chain([name]);
        let mut file = Vec::new();
        for packet in packets {
            file.extend(packet.to_vec().unwrap());
        }
        at_domain(&internet, Page::File(file)).await;
        let found = look(&internet).await;
        assert!(found.offers.is_empty() && found.over.is_empty());
    });
}

#[test]
fn a_key_in_a_mail_is_offered_like_any_other() {
    within(60, async {
        let mara = Person::new("Mara");
        let field = autocrypt::write(ADDRESS, &mara.public(), &mara.look().await).unwrap();
        let keys = autocrypt::sender([&field[..]], &address()).unwrap();
        let found = offers(&seals(), &keys, &address(), Place::Mail, now()).await;
        let found = found.unwrap();
        assert_eq!(found.offers[0].key.name, mara.name());
        assert_eq!(found.offers[0].place, Place::Mail);
        // The same key many times is one offer.
        let many = PublicKeys::read(&keys.all()[0].repeat(12)).unwrap();
        let found = offers(&seals(), &many, &address(), Place::Domain, now()).await;
        assert_eq!(found.unwrap().offers.len(), 1);
    });
}

/// A key of hers from some days ago, and the same after she took it back.
async fn taken_back() -> (OwnKey, OwnKey) {
    let (seals, passphrase) = (seals(), new_passphrase().unwrap());
    let then = now() - days(5);
    let old = seals
        .make_pgp("", ADDRESS, &passphrase, usual_end(now()), then)
        .await
        .unwrap();
    let own = Stored {
        secret: &old.secret,
        public: &old.public,
        missing: &[],
        passphrase: &passphrase,
    };
    let back = seals.withdraw_pgp(own, Withdraw::Unsafe, now()).await;
    (old, back.unwrap())
}

#[test]
fn a_key_that_is_over_is_offered_by_nobody() {
    within(60, async {
        let internet = Internet::usual().await;
        let (old, back) = taken_back().await;
        // The domain knows that it was taken back, and the list has it as it was.
        at_domain(&internet, Page::File(back.public.all()[0].clone())).await;
        internet.put(LIST, Page::File(old.public.to_text()));
        let found = look(&internet).await;
        assert_eq!((found.offers.len(), found.over.len()), (0, 1));

        // Both in one answer, in either order; the list is asked then, and has nothing new.
        let (old, back) = (&old.public.all()[0][..], &back.public.all()[0][..]);
        for file in [[old, back].concat(), [back, old].concat()] {
            at_domain(&internet, Page::File(file)).await;
            let found = look(&internet).await;
            assert_eq!((found.offers.len(), found.over.len()), (0, 1));
            assert_eq!(internet.asked().len(), 2);
        }
    });
}

#[test]
fn other_keys_do_not_hide_the_one_that_works() {
    within(60, async {
        let mara = Person::new("Mara").public().all()[0].clone();
        // Keys with her address on them that never said so themselves.
        let name = Packet::from(UserID::from("Mara <mara@example.org>"));
        let name = name.to_vec().unwrap();
        let mut empty = Vec::new();
        for _ in 0..99 {
            let made = CertBuilder::new().generate().unwrap().0;
            let first = made.primary_key().key().clone();
            empty.extend(Packet::from(first).to_vec().unwrap());
            empty.extend(&name);
        }
        let find = async |file: Vec<u8>| {
            let keys = PublicKeys::read(&file).unwrap();
            let found = offers(&seals(), &keys, &address(), Place::Domain, now()).await;
            found.unwrap()
        };
        let found = find([&empty[..], &mara].concat()).await;
        assert_eq!((found.offers.len(), found.problems), (1, vec![]));
        // More than anybody has: that is said, and none is passed over in silence.
        let found = find([&empty[..], &mara, &mara].concat()).await;
        assert!(found.offers.is_empty());
        assert_eq!(found.problems, [(Place::Domain, Problem::Unexpected)]);
    });
}

#[test]
fn a_renewed_key_is_found_behind_its_copy_that_has_ended() {
    within(100, async {
        let internet = Internet::usual().await;
        let (seals, passphrase) = (seals(), new_passphrase().unwrap());
        let ended = seals
            .make_pgp("", ADDRESS, &passphrase, now() - days(2), now() - days(9))
            .await
            .unwrap();
        let own = Stored {
            secret: &ended.secret,
            public: &ended.public,
            missing: &[],
            passphrase: &passphrase,
        };
        let renewed = seals.renew_pgp(own, usual_end(now()), now()).await.unwrap();
        at_domain(&internet, Page::File(ended.public.all()[0].clone())).await;
        // Nobody has more than the one that has ended.
        internet.put(LIST, Page::File(ended.public.to_text()));
        let found = look(&internet).await;
        assert!(found.offers.is_empty() && found.over.len() == 2);
        let end = ended.key.ended.unwrap();
        for (over, place) in found.over.iter().zip([Place::Domain, Place::PublicList]) {
            assert_eq!(
                (over.over(now()), over.place),
                (Some(Over::Ended(end)), place)
            );
        }

        internet.put(LIST, Page::File(renewed.public.to_text()));
        internet.asked();
        let found = look(&internet).await;
        assert_eq!(internet.asked().len(), 2);
        let [offer] = &found.offers[..] else {
            unreachable!()
        };
        assert_eq!(offer.place, Place::PublicList);
        assert_eq!(offer.key.name, ended.key.name);
        assert_eq!(offer.key, renewed.key);
        // The copy at the domain is told of: it is older.
        let [over] = &found.over[..] else {
            unreachable!()
        };
        assert_eq!(
            (over.over(now()), over.place),
            (Some(Over::Ended(end)), Place::Domain)
        );
        assert!(over.key.said < offer.key.said);

        // Another key at the domain stands before it, though the old copy of this one came first.
        let other = Person::new("Mara").public().all()[0].clone();
        let both = [&ended.public.all()[0][..], &other].concat();
        at_domain(&internet, Page::File(both)).await;
        let places = look(&internet).await.offers.into_iter();
        let places: Vec<_> = places.map(|one| one.place).collect();
        assert_eq!(places, [Place::Domain, Place::PublicList]);

        // Taken back is for good, whichever place says so.
        let back = seals.withdraw_pgp(own, Withdraw::Replaced, now()).await;
        let back = back.unwrap().public;
        for (domain, list) in [(&back, &renewed.public), (&ended.public, &back)] {
            at_domain(&internet, Page::File(domain.all()[0].clone())).await;
            internet.put(LIST, Page::File(list.to_text()));
            let found = look(&internet).await;
            assert!(found.offers.is_empty());
            assert!(found.over.iter().any(|one| one.key.withdrawn.is_some()));
        }
        // Three copies in one answer.
        let all = [&back, &renewed.public, &ended.public];
        let all: Vec<_> = all.iter().flat_map(|one| one.all().concat()).collect();
        let all = PublicKeys::read(&all).unwrap();
        let found = offers(&seals, &all, &address(), Place::Domain, now()).await;
        assert!(found.unwrap().offers.is_empty());
    });
}

/// What comes of these copies in one answer.
async fn sort(copies: &[&PublicKeys]) -> Search {
    let all: Vec<_> = copies.iter().flat_map(|one| one.all().concat()).collect();
    let all = PublicKeys::read(&all).unwrap();
    let found = offers(&seals(), &all, &address(), Place::Domain, now()).await;
    found.unwrap()
}

#[test]
fn the_later_word_of_two_copies_counts() {
    within(100, async {
        let (seals, passphrase) = (seals(), new_passphrase().unwrap());
        let made = seals.make_pgp("", ADDRESS, &passphrase, usual_end(now()), now() - days(9));
        let made = made.await.unwrap();
        let own = Stored {
            secret: &made.secret,
            public: &made.public,
            missing: &[],
            passphrase: &passphrase,
        };
        let renew = async |until, at| seals.renew_pgp(own, until, at).await.unwrap().public;
        // Its owner had it end sooner: the copy from before that is no renewed one.
        let then = now() - days(3);
        let sooner = renew(now() - days(1), then).await;
        for copies in [[&made.public, &sooner], [&sooner, &made.public]] {
            let found = sort(&copies).await;
            assert!(found.offers.is_empty() && found.unclear.is_empty());
            assert_eq!(found.over.len(), 1);
        }
        // Two words of the same moment.
        let later = renew(usual_end(now()), then).await;
        let at = sort(&[&later]).await.offers[0].key.said;
        for copies in [&[&later, &sooner][..], &[&made.public, &later, &sooner]] {
            let found = sort(copies).await;
            assert!(found.offers.is_empty() && found.over.len() == 1);
            assert_eq!(found.unclear.len(), 1);
        }
        // Two copies that both go on are one offer, of the later.
        for copies in [[&made.public, &later], [&later, &made.public]] {
            let found = sort(&copies).await;
            assert_eq!(found.offers.len(), 1);
            assert_eq!(found.offers[0].key.said, at);
        }
    });
}

#[test]
fn a_part_that_was_taken_back_stays_so() {
    within(60, async {
        let mara = Person::new("Mara");
        let key = mara.0.primary_key().key().clone().parts_into_secret();
        let mut pair = key.unwrap().into_keypair().unwrap();
        let part = mara.0.keys().subkeys();
        let mut part = part.filter(|one| one.key().pk_algo().for_encryption());
        let part = part.next().unwrap().key().clone();
        let back = SubkeyRevocationBuilder::new()
            .build(&mut pair, &mara.0, &part, None)
            .unwrap();
        let back = mara.0.clone().insert_packets(back).unwrap().0;
        let back = PublicKeys::read(&common::public(&back)).unwrap();
        for copies in [[&mara.public(), &back], [&back, &mara.public()]] {
            let found = sort(&copies).await;
            assert!(found.offers.is_empty() && found.unclear.is_empty());
            assert_eq!(found.over[0].over(now()), Some(Over::NotForMail));
        }
        // A copy that a server took the parts from does not stand in the way of the whole one.
        let bare = mara.0.clone().retain_subkeys(|_| false);
        let bare = PublicKeys::read(&common::public(&bare)).unwrap();
        let found = sort(&[&bare, &mara.public()]).await;
        assert_eq!((found.offers.len(), found.over.len()), (1, 1));
    });
}

#[test]
fn a_name_that_was_taken_back_stays_so() {
    within(60, async {
        let mara = Person::new("Mara");
        let key = mara.0.primary_key().key().clone().parts_into_secret();
        let mut pair = key.unwrap().into_keypair().unwrap();
        let name = mara.0.userids().next().unwrap().userid().clone();
        let back = UserIDRevocationBuilder::new()
            .build(&mut pair, &mara.0, &name, None)
            .unwrap();
        let back = mara.0.clone().insert_packets(back).unwrap().0;
        let back = PublicKeys::read(&common::public(&back)).unwrap();
        for copies in [[&mara.public(), &back], [&back, &mara.public()]] {
            let found = sort(&copies).await;
            assert!(found.offers.is_empty() && found.over.is_empty());
        }
        assert_eq!(
            sort(&[&mara.public(), &mara.public()]).await.offers.len(),
            1
        );
    });
}

#[test]
fn a_key_that_works_at_the_domain_is_over_if_the_list_says_so() {
    within(60, async {
        let internet = Internet::usual().await;
        let (old, back) = taken_back().await;
        at_domain(&internet, Page::File(old.public.all()[0].clone())).await;
        internet.put(LIST, Page::File(back.public.to_text()));
        let found = look(&internet).await;
        assert!(found.offers.is_empty() && found.unclear.is_empty());
        let [over] = &found.over[..] else {
            unreachable!()
        };
        assert_eq!(over.place, Place::PublicList);
        assert!(matches!(over.over(now()), Some(Over::Withdrawn(_))));

        // The list cannot be asked: the key is offered, and that is said with it.
        for (page, why) in [
            (Page::Status(500), Problem::Unexpected),
            (Page::Status(429), Problem::Busy),
        ] {
            internet.put(LIST, page);
            let found = look(&internet).await;
            assert_eq!(found.offers.len(), 1);
            assert_eq!(found.offers[0].place, Place::Domain);
            assert_eq!(found.problems, [(Place::PublicList, why)]);
        }
    });
}

#[test]
fn the_key_of_the_domain_stands_first() {
    within(60, async {
        let internet = Internet::usual().await;
        // Another key on the list, whose word is later.
        let (old, _) = taken_back().await;
        at_domain(&internet, Page::File(old.public.all()[0].clone())).await;
        let passphrase = new_passphrase().unwrap();
        let other = seals()
            .make_pgp("", ADDRESS, &passphrase, usual_end(now()), now())
            .await
            .unwrap();
        internet.put(LIST, Page::File(other.public.to_text()));
        let found = look(&internet).await;
        let places: Vec<_> = found.offers.iter().map(|one| one.place).collect();
        assert_eq!(places, [Place::Domain, Place::PublicList]);
        assert!(found.offers[0].key.said < found.offers[1].key.said);
        // The same copy in both places is one offer.
        internet.put(LIST, Page::File(old.public.to_text()));
        let found = look(&internet).await;
        assert_eq!(found.offers.len(), 1);
        assert_eq!(found.offers[0].place, Place::Domain);
    });
}

/// The packets of a key that this lets through.
fn only_packets(key: &PublicKeys, keep: impl Fn(&Packet) -> bool) -> PublicKeys {
    let cert = Cert::from_bytes(&key.all()[0]).unwrap();
    let kept = cert.into_packets().filter(|one| keep(one));
    let bytes: Vec<_> = kept.flat_map(|one| one.to_vec().unwrap()).collect();
    PublicKeys::read(&bytes).unwrap()
}

/// As the public list gives a key whose address nobody confirmed: the key and its withdrawal, and nobody's name.
fn nameless(back: &PublicKeys) -> PublicKeys {
    only_packets(back, |one| match one {
        Packet::PublicKey(_) => true,
        Packet::Signature(one) => one.typ() == SignatureType::KeyRevocation,
        _ => false,
    })
}

#[test]
fn a_withdrawal_that_names_nobody_counts() {
    within(100, async {
        let internet = Internet::usual().await;
        let (old, back) = taken_back().await;
        let (old, bare) = (&old.public, &nameless(&back.public));
        let is_known = |found: &Search| {
            assert!(found.offers.is_empty() && found.unclear.is_empty());
            // It is told, so that a key that is in use already is over.
            let [over] = &found.over[..] else {
                unreachable!()
            };
            assert!(over.key.withdrawn.is_some());
            assert_eq!(over.key.addresses, [ADDRESS]);
            over.place
        };
        for copies in [[old, bare], [bare, old]] {
            assert_eq!(is_known(&sort(&copies).await), Place::Domain);
        }
        for (domain, list, place) in [(old, bare, Place::PublicList), (bare, old, Place::Domain)] {
            at_domain(&internet, Page::File(domain.all()[0].clone())).await;
            internet.put(LIST, Page::File(list.to_text()));
            assert_eq!(is_known(&look(&internet).await), place);
        }
        // By itself it is about nobody, and what is about another key changes nothing.
        let found = sort(&[bare]).await;
        assert!(found.offers.is_empty() && found.over.is_empty());
        let mara = Person::new("Mara").public();
        assert_eq!(sort(&[bare, &mara]).await.offers.len(), 1);
        // Many others' keys beside it hide nothing and stand in nobody's way.
        let many = PublicKeys::read(&bare.all()[0].repeat(150)).unwrap();
        assert_eq!(sort(&[&many, &mara]).await.offers.len(), 1);
        // Nor does the same withdrawal so many times count as too much.
        let found = sort(&[&many, old]).await;
        assert_eq!(found.problems, []);
        is_known(&found);
    });
}

#[test]
fn a_copy_of_old_and_new_words_does_not_hide_the_renewed_key() {
    within(100, async {
        let internet = Internet::usual().await;
        let (seals, passphrase) = (seals(), new_passphrase().unwrap());
        let ended = seals
            .make_pgp("", ADDRESS, &passphrase, now() - days(2), now() - days(9))
            .await
            .unwrap();
        let own = Stored {
            secret: &ended.secret,
            public: &ended.public,
            missing: &[],
            passphrase: &passphrase,
        };
        let renewed = seals.renew_pgp(own, usual_end(now()), now()).await.unwrap();
        // A server took the new word of the key and left that of its part.
        let mixed = only_packets(&renewed.public, |one| {
            !matches!(one, Packet::Signature(one) if one.typ() == SignatureType::SubkeyBinding
                && one.signature_creation_time().unwrap() > now() - days(1))
        });
        for copies in [[&mixed, &renewed.public], [&renewed.public, &mixed]] {
            let found = sort(&copies).await;
            assert_eq!((found.offers.len(), found.unclear.len()), (1, 0));
            assert_eq!(found.offers[0].key, renewed.key);
        }
        at_domain(&internet, Page::File(mixed.all()[0].clone())).await;
        internet.put(LIST, Page::File(renewed.public.to_text()));
        let found = look(&internet).await;
        assert_eq!((found.offers.len(), found.unclear.len()), (1, 0));
        assert_eq!(found.offers[0].place, Place::PublicList);
        // Two halves of the news make a whole.
        let other = only_packets(&renewed.public, |one| {
            !matches!(one, Packet::Signature(one) if one.typ() != SignatureType::SubkeyBinding
                && one.signature_creation_time().unwrap() > now() - days(1))
        });
        assert_eq!(sort(&[&mixed]).await.offers.len(), 0);
        assert_eq!(sort(&[&other]).await.offers.len(), 0);
        assert_eq!(sort(&[&mixed, &other]).await.offers.len(), 1);
    });
}

#[test]
fn a_part_that_says_two_things_at_once_is_unclear_unless_another_does_its_work() {
    within(60, async {
        let one = Person::new("Mara");
        let two = common::builder("Mara").add_transport_encryption_subkey();
        let two = Person::made(two);
        for (mara, offered) in [(one, 0), (two, 1)] {
            let cert = &mara.0;
            let key = cert.primary_key().key().clone().parts_into_secret();
            let mut pair = key.unwrap().into_keypair().unwrap();
            let mut parts = cert.keys().subkeys();
            let part = parts.find(|one| one.key().pk_algo().for_encryption());
            let part = part.unwrap();
            let word = part.self_signatures().next().unwrap().clone();
            let at = word.signature_creation_time().unwrap();
            let over = SignatureBuilder::from(word)
                .set_signature_creation_time(at)
                .unwrap()
                .set_key_validity_period(std::time::Duration::from_hours(24))
                .unwrap();
            let over = part.key().bind(&mut pair, cert, over).unwrap();
            let both = cert.clone().insert_packets(over).unwrap().0;
            let both = PublicKeys::read(&common::public(&both)).unwrap();
            let found = sort(&[&both]).await;
            let told = (found.offers.len(), found.unclear.len());
            assert_eq!(told, (offered, 1 - offered));
        }
    });
}

#[test]
fn a_key_that_says_two_things_at_once_is_unclear_and_one_that_ended_is_over() {
    within(60, async {
        let mara = Person::new("Mara").0;
        let key = mara.primary_key().key().clone().parts_into_secret();
        let mut pair = key.unwrap().into_keypair().unwrap();
        // The same word once more, but that the key ended after a day.
        let ended = |word: &Signature, at| {
            SignatureBuilder::from(word.clone())
                .set_signature_creation_time(at)
                .unwrap()
                .set_key_validity_period(std::time::Duration::from_hours(24))
                .unwrap()
        };
        let made = |word: &Signature| word.signature_creation_time().unwrap();
        let first = mara.primary_key().self_signatures().next().unwrap().clone();
        let name = mara.userids().next().unwrap();
        let about_name = name.self_signatures().next().unwrap().clone();
        let parts = mara.keys().subkeys();
        let mut parts = parts.filter(|one| one.key().pk_algo().for_encryption());
        let part = parts.next().unwrap();
        let about_part = part.self_signatures().next().unwrap().clone();

        // Where the key says it itself, and where it says so with its name alone, as GnuPG has it.
        let itself = ended(&first, made(&first));
        let itself = itself.sign_direct_key(&mut pair, None).unwrap();
        let both = mara.clone().insert_packets(itself).unwrap().0;
        let with_name = ended(&about_name, made(&about_name));
        let with_name = name.userid().bind(&mut pair, &mara, with_name).unwrap();
        let by_name = mara.clone().insert_packets(with_name).unwrap().0;
        let by_name = PublicKeys::read(&common::public(&by_name)).unwrap();
        let by_name = only_packets(
            &by_name,
            |one| !matches!(one, Packet::Signature(one) if one.typ() == SignatureType::DirectKey),
        );
        let itself = PublicKeys::read(&common::public(&both)).unwrap();
        for (how, copy) in [("itself", itself), ("by name", by_name)] {
            let found = sort(&[&copy]).await;
            let told = (found.offers.len(), found.unclear.len());
            assert_eq!(told, (0, 1), "{how}");
        }

        // The key ended by a later word. What a part of it says changes nothing then.
        let later = ended(&first, now() - days(50));
        let later = later.sign_direct_key(&mut pair, None).unwrap();
        let of_part = ended(&about_part, made(&about_part));
        let of_part = part.key().bind(&mut pair, &mara, of_part).unwrap();
        let over = mara.insert_packets([later, of_part]).unwrap().0;
        let over = PublicKeys::read(&common::public(&over)).unwrap();
        let found = sort(&[&over]).await;
        assert!(found.offers.is_empty() && found.unclear.is_empty());
        assert_eq!(found.over.len(), 1);
    });
}
