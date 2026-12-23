//! Our own keys through the real helper: made, brought in, renewed, taken back, backed up.
#![cfg(all(feature = "program", target_os = "linux"))]
#![allow(clippy::unwrap_used, clippy::doc_markdown, clippy::panic)]

#[path = "../../openssl-cms/tests/common/authority.rs"]
mod authority;
mod common;

use std::time::SystemTime;

use authority::{Authority, Wish};
use common::{PASSPHRASE, POLICY, Person, TEXT, days, everybody, now, seals, within};
use my_mail_confine::Secret;
use my_mail_seal::facts::WhyWithdrawn;
use my_mail_seal::own::{KeyFile, OwnKey, Stored, new_passphrase, usual_end};
use my_mail_seal::pgp::{Fingerprint, PublicKeys, Refused, SecretKey};
use my_mail_seal::protocol::{LeftOut, Locked, Why, Withdraw};
use my_mail_seal::{Error, OwnPgp, Signers};
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkcs12::Pkcs12;
use openssl::stack::Stack;
use sequoia_openpgp::cert::{CertBuilder, Preferences as _};
use sequoia_openpgp::crypto::{S2K, mpi};
use sequoia_openpgp::packet::key::{Key4, SecretKeyMaterial, SecretParts, SubordinateRole};
use sequoia_openpgp::packet::signature::SignatureBuilder;
use sequoia_openpgp::packet::{Key, Packet};
use sequoia_openpgp::parse::Parse;
use sequoia_openpgp::serialize::MarshalInto;
use sequoia_openpgp::types::{KeyFlags, PublicKeyAlgorithm, SignatureType};
use sequoia_openpgp::{Cert, Profile};

const ADDRESS: &str = "mara@example.org";
const NEW: &str = "twelve or more characters";

fn words(text: &str) -> Secret {
    text.to_owned().into()
}

fn stored<'a>(own: &'a OwnKey, passphrase: &'a Secret) -> Stored<'a> {
    Stored {
        secret: &own.secret,
        public: &own.public,
        passphrase,
    }
}

fn seconds(time: SystemTime) -> i64 {
    let since = time.duration_since(SystemTime::UNIX_EPOCH).unwrap();
    since.as_secs().cast_signed()
}

fn why<T>(result: Result<T, Error>) -> Why {
    match result {
        Err(Error::Cannot(why)) => why,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("it was done"),
    }
}

/// The ways the parts of a private key are protected in.
fn ways(secret: &[u8]) -> Vec<S2K> {
    let cert = Cert::from_bytes(secret).unwrap();
    let ways = cert.keys().secret().map(|one| match one.key().secret() {
        SecretKeyMaterial::Encrypted(secret) => secret.s2k().clone(),
        SecretKeyMaterial::Unencrypted(_) => panic!("in the open"),
    });
    ways.collect()
}

async fn made_then(ago: u64, until: SystemTime) -> (OwnKey, Secret) {
    let passphrase = new_passphrase().unwrap();
    let made = seals()
        .make_pgp("Mara", ADDRESS, &passphrase, until, now() - days(ago))
        .await
        .unwrap();
    (made, passphrase)
}

/// Signs, encrypts for itself, and opens it again.
async fn round(own: &OwnKey, passphrase: &Secret) -> Result<Vec<u8>, Error> {
    let locked = || Locked::pgp(&own.secret, passphrase[..].into());
    let back = OwnPgp {
        own: locked(),
        parts: own.key.subkeys.clone(),
    };
    seals()
        .seal_pgp(TEXT, Some(locked()), &own.public, back, now())
        .await
}

async fn open(own: &OwnKey, passphrase: &Secret, sealed: &[u8]) -> Vec<u8> {
    let message = my_mail_seal::pgp::Message::read(sealed).unwrap();
    let parts = &own.key.subkeys;
    let my_mail_seal::pgp::Pick::Ours { key, header } = message.pick(parts).unwrap() else {
        unreachable!()
    };
    let signers = Signers {
        keys: own.public.clone(),
        readers: vec![],
    };
    let locked = Locked::pgp(&own.secret, passphrase[..].into());
    let opened = seals()
        .open_pgp(&message, header, locked, parts[key].name, &signers, now())
        .await;
    opened.unwrap().content
}

#[test]
fn a_new_key_can_do_everything() {
    within(100, async {
        let (passphrase, until) = (new_passphrase().unwrap(), usual_end(now()));
        assert_eq!(passphrase.len(), 43);
        assert_ne!(passphrase[..], new_passphrase().unwrap()[..]);
        let named = async |name: &str| {
            seals()
                .make_pgp(name, ADDRESS, &passphrase, until, now())
                .await
                .unwrap()
        };
        let own = named("Mara Vogel").await;
        assert_eq!(own.key.names, ["Mara Vogel <mara@example.org>"]);
        assert_eq!(own.key.addresses, [ADDRESS]);
        assert_eq!(own.key.ended, Some(seconds(until)));
        // The older kind, which every program reads: EdDSA for the key itself and what signs, ECDH.
        assert!(matches!(own.key.name, Fingerprint::V4(_)));
        assert_eq!(own.secret.kinds(), [22, 22, 18]);
        assert!(own.is_whole && own.left_out.is_empty());
        assert_eq!(own.key.subkeys.len(), 1);
        let cert = Cert::from_bytes(&own.public.all()[0]).unwrap();
        let valid = cert.with_policy(&*POLICY, now()).unwrap();
        assert!(!valid.features().unwrap().supports_seipdv2());
        assert!(!cert.is_tsk());
        for way in ways(own.secret.packets()) {
            assert!(matches!(
                way,
                S2K::Argon2 {
                    t: 3,
                    p: 4,
                    m: 16,
                    ..
                }
            ));
        }
        assert!(round(&own, &passphrase).await.is_ok());
        assert_eq!(why(round(&own, &words("other")).await), Why::Key);

        // Whatever somebody is called, the address stays the one address.
        for (name, shown) in [
            ("", "<mara@example.org>"),
            ("Gülten Şahin", "Gülten Şahin <mara@example.org>"),
            ("Vogel, Mara (home)", "Vogel, Mara home <mara@example.org>"),
            (
                "Mara\n<boss@example.org>",
                "Mara boss example.org <mara@example.org>",
            ),
        ] {
            let own = named(name).await;
            assert_eq!(own.key.names, [shown]);
            assert_eq!(own.key.addresses, [ADDRESS]);
        }
        let refused = async |address: &str, passphrase: &str, until| {
            let made = seals()
                .make_pgp("Mara", address, &words(passphrase), until, now())
                .await;
            why(made)
        };
        assert_eq!(refused("mara", NEW, until).await, Why::Unusable);
        assert_eq!(
            refused("a@example.org>, <b@example.org", NEW, until).await,
            Why::Unusable
        );
        assert_eq!(refused(ADDRESS, "", until).await, Why::Unusable);
        assert_eq!(refused(ADDRESS, NEW, now()).await, Why::Unusable);
    });
}

#[test]
fn a_backup_is_the_key_and_opens_elsewhere() {
    within(100, async {
        let (own, passphrase) = made_then(1, usual_end(now())).await;
        let (new, seals) = (words(NEW), seals());
        let file = seals
            .back_up_pgp(stored(&own, &passphrase), &new, now())
            .await
            .unwrap();
        assert!(file.starts_with(b"-----BEGIN PGP PRIVATE KEY BLOCK-----\n"));
        for way in ways(&file) {
            assert!(matches!(way, S2K::Iterated { .. }));
        }
        let check = async |file: &[u8], words: &Secret, public: &PublicKeys| {
            seals.check_backup_pgp(file, words, public, now()).await
        };
        check(&file, &new, &own.public).await.unwrap();
        assert_eq!(why(check(&file, &passphrase, &own.public).await), Why::Key);
        let other = Person::new("Oskar").public();
        assert_eq!(why(check(&file, &new, &other).await), Why::BadFile);
        assert_eq!(
            why(check(&file[..500], &new, &own.public).await),
            Why::BadFile
        );
        let two = [&file[..], &file].concat();
        assert_eq!(why(check(&two, &new, &own.public).await), Why::BadFile);
        for short in ["", "elevenchars", "\u{e9}levenchars"] {
            let made = seals
                .back_up_pgp(stored(&own, &passphrase), &words(short), now())
                .await;
            assert_eq!(why(made), Why::Unusable, "{short}");
        }
        let wrong = seals.back_up_pgp(stored(&own, &new), &new, now()).await;
        assert_eq!(why(wrong), Why::Key);

        // Somebody brings it in on another computer.
        let KeyFile::Pgp(keys) = KeyFile::read(&file).unwrap() else {
            unreachable!()
        };
        let ours = new_passphrase().unwrap();
        let taken = seals.take_pgp(&keys[0], &new, &ours, now()).await.unwrap();
        assert_eq!((&taken.key, &taken.public), (&own.key, &own.public));
        let sealed = round(&own, &passphrase).await.unwrap();
        assert_eq!(open(&taken, &ours, &sealed).await, TEXT);
    });
}

#[test]
fn a_key_is_renewed_before_and_after_its_end() {
    within(100, async {
        for (ago, ended) in [(700, now() + days(31)), (740, now() - days(9))] {
            let (own, passphrase) = made_then(ago, ended).await;
            let is_over = ended < now();
            let looked = seals().look_at(&own.public, now()).await.unwrap();
            assert_eq!(looked[0].as_ref().unwrap().signs, !is_over);
            let until = usual_end(now());
            let renewed = seals()
                .renew_pgp(stored(&own, &passphrase), until, now())
                .await
                .unwrap();
            assert_eq!(renewed.key.ended, Some(seconds(until)));
            assert!(renewed.key.signs && renewed.key.encrypts);
            assert_eq!(renewed.key.name, own.key.name);
            assert_eq!(renewed.key.names, own.key.names);
            assert!(round(&renewed, &passphrase).await.is_ok());
            // Sooner than before, too.
            let soon = now() + days(3);
            if is_over {
                continue;
            }
            let sooner = seals()
                .renew_pgp(stored(&own, &passphrase), soon, now())
                .await;
            assert_eq!(sooner.unwrap().key.ended, Some(seconds(soon)));
            let past = seals()
                .renew_pgp(stored(&own, &passphrase), now(), now())
                .await;
            assert_eq!(why(past), Why::Unusable);
            let again = seals()
                .renew_pgp(stored(&renewed, &passphrase), soon, now() - days(1))
                .await;
            assert_eq!(why(again), Why::Unusable, "a clock that was put back");
            let wrong = seals()
                .renew_pgp(stored(&own, &words("x")), until, now())
                .await;
            assert_eq!(why(wrong), Why::Key);
        }
    });
}

/// Brings in a key of another program.
async fn take(file: &[u8], password: &str) -> Result<OwnKey, Error> {
    let KeyFile::Pgp(keys) = KeyFile::read(file).unwrap() else {
        unreachable!()
    };
    seals()
        .take_pgp(&keys[0], &words(password), &words(NEW), now())
        .await
}

#[test]
fn a_part_that_was_replaced_stays_over() {
    within(100, async {
        let flags = KeyFlags::empty().set_transport_encryption();
        let made = CertBuilder::new()
            .add_userid("Mara <mara@example.org>")
            .set_creation_time(now() - days(400))
            .set_validity_period(days(390))
            .add_subkey(KeyFlags::empty().set_signing(), days(390), None)
            .add_subkey(flags.clone(), days(100), None)
            .generate()
            .unwrap()
            .0;
        // The one that replaced it.
        let pair = made.primary_key().key().clone();
        let mut pair = pair.parts_into_secret().unwrap().into_keypair().unwrap();
        let later = now() - days(200);
        let mut new = Key4::<SecretParts, SubordinateRole>::generate_ecc(
            false,
            sequoia_openpgp::types::Curve::Cv25519,
        )
        .unwrap();
        new.set_creation_time(later).unwrap();
        let new = Key::V4(new);
        let bind = SignatureBuilder::new(SignatureType::SubkeyBinding)
            .set_signature_creation_time(later)
            .and_then(|one| one.set_key_flags(flags))
            .and_then(|one| one.set_key_validity_period(days(190)))
            .unwrap();
        let bind = new.bind(&mut pair, &made, bind).unwrap();
        let (old_name, new_name) = {
            let old = made.keys().subkeys().nth(1).unwrap().key().fingerprint();
            (old, new.fingerprint())
        };
        let packets: [Packet; 2] = [new.into(), bind.into()];
        let made = made.insert_packets(packets).unwrap().0;
        let own = take(&made.as_tsk().to_vec().unwrap(), "").await.unwrap();
        assert!(!own.key.signs && !own.key.encrypts);
        let (passphrase, until) = (words(NEW), usual_end(now()));
        let own = seals()
            .renew_pgp(stored(&own, &passphrase), until, now())
            .await
            .unwrap();
        assert!(own.key.signs && own.key.encrypts);
        let cert = Cert::from_bytes(&own.public.all()[0]).unwrap();
        let valid = cert.with_policy(&*POLICY, now()).unwrap();
        let is_alive = |name| {
            let mut all = valid.keys();
            let found = all.find(|one| one.key().fingerprint() == name).unwrap();
            found.alive().is_ok()
        };
        assert!(is_alive(new_name) && !is_alive(old_name));
        // Both still open what was for them.
        assert_eq!(own.key.subkeys.len(), 2);
    });
}

#[test]
fn a_key_that_was_taken_back_only_opens_old_mail() {
    within(100, async {
        let (own, passphrase) = made_then(10, usual_end(now())).await;
        let sealed = round(&own, &passphrase).await.unwrap();
        for (why_back, told) in [
            (Withdraw::Unsafe, WhyWithdrawn::Unsafe),
            (Withdraw::Replaced, WhyWithdrawn::Retired),
            (Withdraw::Unused, WhyWithdrawn::Retired),
        ] {
            let at = now();
            let back = seals()
                .withdraw_pgp(stored(&own, &passphrase), why_back, at)
                .await
                .unwrap();
            let said = back.key.withdrawn.unwrap();
            assert_eq!((said.why, said.when), (told, Some(seconds(at))));
            assert!(!back.key.signs && !back.key.encrypts);
            assert!(round(&back, &passphrase).await.is_err());
            assert_eq!(open(&back, &passphrase, &sealed).await, TEXT);
            // Others learn it from the public key.
            let looked = seals().look_at(&back.public, now()).await.unwrap();
            assert_eq!(looked[0].as_ref().unwrap().withdrawn, Some(said));
            // For good.
            let again = seals()
                .renew_pgp(stored(&back, &passphrase), usual_end(now()), now())
                .await;
            assert_eq!(why(again), Why::Unusable);
        }
    });
}

#[test]
fn another_passphrase_shuts_out_the_old_one() {
    within(100, async {
        let (own, passphrase) = made_then(1, usual_end(now())).await;
        let new = words("short");
        let lock = async |old: &Secret, new: &Secret| {
            seals().lock_pgp(stored(&own, old), new, now()).await
        };
        let changed = lock(&passphrase, &new).await.unwrap();
        assert_eq!((&changed.key, &changed.public), (&own.key, &own.public));
        assert!(round(&changed, &new).await.is_ok());
        assert_eq!(why(round(&changed, &passphrase).await), Why::Key);
        assert_eq!(why(lock(&new, &new).await), Why::Key);
        assert_eq!(why(lock(&passphrase, &words("")).await), Why::Unusable);
    });
}

#[test]
fn keys_of_other_programs_are_brought_in() {
    within(200, async {
        // Under a passphrase, and in the open, which our own keys never are; of either version.
        let mara = Person::new("Mara");
        let newer = Person::with(
            "Pia",
            sequoia_openpgp::cert::CipherSuite::Cv25519,
            Profile::RFC9580,
        );
        let open_file = newer.0.as_tsk().armored().to_vec().unwrap();
        for (person, file, password) in [
            (&mara, mara.stored(), PASSPHRASE),
            (&newer, open_file, ""),
            (&newer, newer.stored(), PASSPHRASE),
        ] {
            let own = take(&file, password).await.unwrap();
            assert_eq!(own.key.name, person.name());
            assert!(own.is_whole && own.left_out.is_empty());
            assert!(
                ways(own.secret.packets())
                    .iter()
                    .all(|way| matches!(way, S2K::Argon2 { .. }))
            );
            assert!(round(&own, &words(NEW)).await.is_ok());
        }
        assert_eq!(why(take(&mara.stored(), "").await), Why::Key);
        assert_eq!(why(take(&mara.stored(), "other").await), Why::Key);

        // Several in one file, each by itself.
        let oskar = Person::new("Oskar");
        let file = [mara.stored(), oskar.stored()].concat();
        let KeyFile::Pgp(keys) = KeyFile::read(&file).unwrap() else {
            unreachable!()
        };
        let mut names = Vec::new();
        for key in &keys {
            let own = seals()
                .take_pgp(key, &words(PASSPHRASE), &words(NEW), now())
                .await;
            names.push(own.unwrap().key.name);
        }
        assert_eq!(names, [mara.name(), oskar.name()]);

        // What is no key file for us.
        let public = everybody(&[&mara]).all().concat();
        assert_eq!(KeyFile::read(&public).unwrap_err(), Refused::SomethingElse);
        let server = b"-----BEGIN PRIVATE KEY-----\nMC4C\n-----END PRIVATE KEY-----\n";
        assert_eq!(KeyFile::read(server).unwrap_err(), Refused::Unsupported);
        assert_eq!(KeyFile::read(b"").unwrap_err(), Refused::Damaged);
        assert_eq!(
            KeyFile::read(&vec![0x30; 6 << 20]).unwrap_err(),
            Refused::TooLarge
        );
        assert!(matches!(KeyFile::read(&[0x30, 0]), Ok(KeyFile::Smime)));
    });
}

#[test]
fn a_key_whose_first_part_is_kept_elsewhere_works_and_stays() {
    within(100, async {
        // GnuPG writes a file so with `--export-secret-subkeys`.
        let mara = Person::new("Mara");
        let parts: Vec<Packet> = mara
            .0
            .keys()
            .subkeys()
            .secret()
            .map(|one| one.key().clone().into())
            .collect();
        let without = mara.0.clone().strip_secret_key_material();
        let without = without.insert_packets(parts).unwrap().0;
        let file = without
            .as_tsk()
            .emit_secret_key_stubs(true)
            .to_vec()
            .unwrap();
        let own = take(&file, "").await.unwrap();
        assert!(!own.is_whole && own.key.signs && own.key.encrypts);
        let passphrase = words(NEW);
        assert!(round(&own, &passphrase).await.is_ok());
        let own = stored(&own, &passphrase);
        let renewed = seals().renew_pgp(own, usual_end(now()), now()).await;
        assert_eq!(why(renewed), Why::NoKey);
        let back = seals().withdraw_pgp(own, Withdraw::Unused, now()).await;
        assert_eq!(why(back), Why::NoKey);
        assert!(seals().back_up_pgp(own, &passphrase, now()).await.is_ok());

        let nothing = mara.0.clone().strip_secret_key_material();
        let nothing = Cert::from_packets(nothing.into_packets()).unwrap();
        let nothing = nothing
            .as_tsk()
            .emit_secret_key_stubs(true)
            .to_vec()
            .unwrap();
        // All of it elsewhere: some write only the first part so, and then it is a public key.
        match KeyFile::read(&nothing) {
            Ok(_) => assert_eq!(why(take(&nothing, "").await), Why::NoKey),
            Err(refused) => assert_eq!(refused, Refused::SomethingElse),
        }
    });
}

/// The kind of a part nobody uses any more.
#[allow(deprecated)]
const ELGAMAL: PublicKeyAlgorithm = PublicKeyAlgorithm::ElGamalEncrypt;

/// Such a part.
fn elgamal() -> Key<SecretParts, SubordinateRole> {
    let number = |byte: u8| mpi::MPI::new(&[byte; 256]);
    let public = mpi::PublicKey::ElGamal {
        p: number(0xff),
        g: number(3),
        y: number(5),
    };
    let secret = mpi::SecretKeyMaterial::ElGamal {
        x: mpi::ProtectedMPI::from(vec![7; 32]),
    };
    let key = Key4::with_secret(now() - days(90), ELGAMAL, public, secret.into());
    Key::V4(key.unwrap())
}

#[test]
fn parts_of_unknown_kinds_are_named() {
    within(100, async {
        let mara = Person::new("Mara");
        let mut pair = mara
            .0
            .primary_key()
            .key()
            .clone()
            .parts_into_secret()
            .unwrap()
            .into_keypair()
            .unwrap();
        let part = elgamal();
        let bind = SignatureBuilder::new(SignatureType::SubkeyBinding)
            .set_key_flags(KeyFlags::empty().set_transport_encryption())
            .unwrap();
        let bind = part.bind(&mut pair, &mara.0, bind).unwrap();
        let packets: [Packet; 2] = [part.into(), bind.into()];
        let cert = mara.0.clone().insert_packets(packets).unwrap().0;
        let own = take(&cert.as_tsk().to_vec().unwrap(), "").await.unwrap();
        let kinds: Vec<_> = own
            .left_out
            .iter()
            .map(|one| my_mail_seal::pgp::kind_name(one.algorithm))
            .collect();
        assert_eq!(kinds, [Some("ElGamal")]);
        assert!(round(&own, &words(NEW)).await.is_ok());

        // Nothing but such parts: what they are is seen without the helper.
        let only: Vec<Packet> = cert
            .keys()
            .subkeys()
            .secret()
            .filter(|one| one.key().pk_algo() == ELGAMAL)
            .map(|one| one.key().clone().into())
            .collect();
        let only = cert
            .clone()
            .strip_secret_key_material()
            .insert_packets(only)
            .unwrap()
            .0;
        let file = only.as_tsk().emit_secret_key_stubs(true).to_vec().unwrap();
        assert_eq!(why(take(&file, "").await), Why::Unusable);
        assert!(SecretKey::read(&file).unwrap()[0].kinds().contains(&16));
    });
}

#[test]
fn a_hostile_file_gets_nothing() {
    within(100, async {
        // The private half of another key beside the public one.
        let (mara, eve) = (Person::new("Mara"), Person::new("Eve"));
        let secret = |who: &Person| {
            let key = who.0.keys().subkeys().next().unwrap().key().clone();
            key.parts_into_secret().unwrap().take_secret().1
        };
        let key = mara.0.keys().subkeys().next().unwrap().key().clone();
        let (key, _) = key.parts_into_secret().unwrap().take_secret();
        let mixed: Packet = key.add_secret(secret(&eve)).0.into();
        let cert = mara.0.clone().insert_packets([mixed]).unwrap().0;
        let file = cert.as_tsk().to_vec().unwrap();
        assert_eq!(why(take(&file, "").await), Why::BadFile);

        // A passphrase that would take all the memory there is.
        let key = mara
            .0
            .primary_key()
            .key()
            .clone()
            .parts_into_secret()
            .unwrap();
        let (public, secret) = key.take_secret();
        let SecretKeyMaterial::Unencrypted(secret) = secret else {
            unreachable!()
        };
        let locked = secret.encrypt_with(
            &public,
            S2K::argon2(1, 1, 10).unwrap(),
            sequoia_openpgp::types::SymmetricAlgorithm::AES256,
            Some(sequoia_openpgp::types::AEADAlgorithm::OCB),
            &"x".into(),
        );
        let locked: Packet = public.add_secret(locked.unwrap().into()).0.into();
        let file = mara.0.clone().insert_packets([locked]).unwrap().0;
        let file = file.as_tsk().to_vec().unwrap();
        assert!(take(&file, "x").await.is_ok());
        // Version, time, kind, and the numbers of the way: once, one row, and two to the so many kilobytes.
        let way = file.windows(3).position(|one| one == [1, 1, 10]).unwrap();
        let mut huge = file.clone();
        huge[way + 2] = 31;
        assert_eq!(why(take(&huge, "x").await), Why::TooLarge);

        let floods = [&file[..], &[0xc2, 1, 4].repeat(2000)].concat();
        assert_eq!(KeyFile::read(&floods).unwrap_err(), Refused::TooLarge);
        // What is nothing Sequoia reads.
        let nothing = [&[0xc5, 6, 4, 0, 0, 0, 0, 99][..], b"\xcd\x04Mara"].concat();
        assert!(matches!(
            why(take(&nothing, "").await),
            Why::BadFile | Why::Unusable
        ));
    });
}

fn p12(one: &Authority, above: &Authority, passphrase: &str) -> Vec<u8> {
    let mut others = Stack::new().unwrap();
    others.push(above.certificate.clone()).unwrap();
    Pkcs12::builder()
        .pkey(&one.key)
        .cert(&one.certificate)
        .ca(others)
        .key_algorithm(Nid::PBE_WITHSHA1AND3_KEY_TRIPLEDES_CBC)
        .cert_algorithm(Nid::PBE_WITHSHA1AND3_KEY_TRIPLEDES_CBC)
        .mac_md(MessageDigest::sha1())
        .build2(passphrase)
        .unwrap()
        .to_der()
        .unwrap()
}

#[test]
fn keys_for_smime_come_and_go_with_their_certificates() {
    within(100, async {
        let root = Wish::authority("Root").alone();
        let mara = Wish::person("Mara").by(&root);
        let (seals, ours) = (seals(), new_passphrase().unwrap());
        let file = p12(&mara, &root, "Übergang");
        let take = async |file: &[u8], password: &str| {
            seals.take_smime(file, &words(password), &ours).await
        };
        let taken = take(&file, "Übergang").await.unwrap();
        let [one] = &taken.keys[..] else {
            unreachable!()
        };
        assert_eq!(one.certificate, mara.der());
        assert_eq!(one.above, [root.der()]);
        assert_eq!(taken.left_out, []);
        assert_eq!(why(take(&file, "").await), Why::Key);
        assert_eq!(why(take(b"0", "").await), Why::BadFile);
        assert_eq!(why(take(&vec![0x30; 6 << 20], "").await), Why::TooLarge);

        let own = |key: &Secret, passphrase: &Secret| Locked {
            key: key[..].into(),
            passphrase: passphrase[..].into(),
        };
        let signed = seals
            .sign_smime(
                TEXT,
                own(&one.key, &ours),
                mara.der(),
                vec![],
                my_mail_cms_envelope::Digest::Sha256,
            )
            .await;
        assert!(signed.is_ok());
        seals
            .try_smime(own(&one.key, &ours), &mara.der())
            .await
            .unwrap();
        let other = seals.try_smime(own(&one.key, &ours), &root.der()).await;
        assert_eq!(why(other), Why::Unusable);

        let new = words(NEW);
        let changed = seals
            .lock_smime(own(&one.key, &ours), &mara.der(), &new)
            .await
            .unwrap();
        seals
            .try_smime(own(&changed, &new), &mara.der())
            .await
            .unwrap();
        assert_eq!(
            why(seals.try_smime(own(&changed, &ours), &mara.der()).await),
            Why::Key
        );
        let empty = seals
            .lock_smime(own(&one.key, &ours), &mara.der(), &words(""))
            .await;
        assert_eq!(why(empty), Why::Unusable);
        let other = seals
            .lock_smime(own(&one.key, &ours), &root.der(), &new)
            .await;
        assert_eq!(why(other), Why::Unusable);

        let back = seals
            .back_up_smime(own(&one.key, &ours), &mara.der(), one.above.clone(), &new)
            .await;
        let back = back.unwrap();
        let read = Pkcs12::from_der(&back).unwrap().parse2(NEW).unwrap();
        assert!(read.pkey.unwrap().public_eq(&mara.key));
        assert_eq!(
            why(seals.check_backup_smime(&back, &ours, &mara.der()).await),
            Why::Key
        );
        assert_eq!(
            why(seals.check_backup_smime(&back, &new, &root.der()).await),
            Why::BadFile
        );
        let short = seals
            .back_up_smime(
                own(&one.key, &ours),
                &mara.der(),
                vec![],
                &words("elevenchars"),
            )
            .await;
        assert_eq!(why(short), Why::Unusable);
    });
}

#[test]
fn a_file_of_old_windows_is_read_by_the_locked_in_helper() {
    within(100, async {
        let root = Wish::authority("Root").alone();
        let mara = Wish::person("Mara").by(&root);
        let file = {
            let _old = openssl::provider::Provider::try_load(None, "legacy", true).unwrap();
            Pkcs12::builder()
                .pkey(&mara.key)
                .cert(&mara.certificate)
                .key_algorithm(Nid::PBE_WITHSHA1AND3_KEY_TRIPLEDES_CBC)
                .cert_algorithm(Nid::PBE_WITHSHA1AND40BITRC2_CBC)
                .mac_md(MessageDigest::sha1())
                .build2("x")
                .unwrap()
                .to_der()
                .unwrap()
        };
        let taken = seals()
            .take_smime(&file, &words("x"), &words(NEW))
            .await
            .unwrap();
        assert_eq!(taken.keys.len(), 1);
        // A key alone.
        let lonely = Pkcs12::builder()
            .pkey(&mara.key)
            .build2("x")
            .unwrap()
            .to_der()
            .unwrap();
        let taken = seals()
            .take_smime(&lonely, &words("x"), &words(NEW))
            .await
            .unwrap();
        assert_eq!(taken.left_out, [LeftOut::NoCertificate]);
        assert!(taken.keys.is_empty());
    });
}
