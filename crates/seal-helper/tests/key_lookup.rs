//! Whole searches for somebody's key: servers that do as they like, and the real helper that looks at what they gave.
#![cfg(all(feature = "program", target_os = "linux"))]
#![allow(clippy::unwrap_used)]

mod common;
#[path = "../../key-lookup/tests/common/mod.rs"]
mod internet;

use common::{Person, days, now, seals, within};
use internet::{Internet, Page};
use my_mail_key_lookup::{Place, Problem, Search, autocrypt, offers};
use my_mail_seal::facts::Address;
use my_mail_seal::own::{Stored, new_passphrase, usual_end};
use my_mail_seal::pgp::PublicKeys;
use my_mail_seal::protocol::Withdraw;
use my_mail_seal::verdict::{Found, Known, Record};
use sequoia_openpgp::cert::{CertBuilder, CipherSuite};
use sequoia_openpgp::packet::Packet;
use sequoia_openpgp::packet::UserID;
use sequoia_openpgp::serialize::MarshalInto;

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
fn what_the_domain_has_is_offered_and_nobody_else_is_asked() {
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
        assert_eq!(internet.asked().len(), 1);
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
        let field = autocrypt::write(ADDRESS, &mara.public()).unwrap();
        let keys = autocrypt::sender([&field[..]], &address()).unwrap();
        let found = offers(&seals(), &keys, &address(), Place::Mail, now()).await;
        let found = found.unwrap();
        assert_eq!(found.offers[0].key.name, mara.name());
        assert_eq!(found.offers[0].place, Place::Mail);
        // However many a server gives, ten are looked at.
        let many = PublicKeys::read(&keys.all()[0].repeat(12)).unwrap();
        let found = offers(&seals(), &many, &address(), Place::Domain, now()).await;
        assert_eq!(found.unwrap().offers.len(), 10);
    });
}
