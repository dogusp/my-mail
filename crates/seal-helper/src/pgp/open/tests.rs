#![allow(clippy::unwrap_used, clippy::naive_bytecount)]

use my_mail_seal::pgp::{Aead, Entry};
use proptest::prelude::*;
use sequoia_openpgp::packet::Key;
use sequoia_openpgp::packet::key::{Key4, SecretParts, SubordinateRole, UnspecifiedRole};
use sequoia_openpgp::types::Curve;

use super::*;

const V2: Lock = Lock::V2 {
    cipher: Cipher::Aes256,
    aead: Aead::Ocb,
};

struct Own {
    locked: Locked,
    name: Fingerprint,
    open: Key<SecretParts, UnspecifiedRole>,
}

/// A key as it is stored, and in the open.
fn own(key: Key<SecretParts, SubordinateRole>) -> Own {
    use openpgp::cert::CertBuilder;
    use openpgp::packet::signature::SignatureBuilder;
    use openpgp::types::SignatureType;

    let open = key.clone().role_into_unspecified();
    let cert = CertBuilder::new().generate().unwrap().0;
    let mut signer = cert
        .primary_key()
        .key()
        .clone()
        .parts_into_secret()
        .unwrap()
        .into_keypair()
        .unwrap();
    let bound = SignatureBuilder::new(SignatureType::SubkeyBinding);
    let bound = key.bind(&mut signer, &cert, bound).unwrap();
    let name = super::super::check::name(&key.fingerprint()).unwrap();
    let key = key.encrypt_secret(&"words".into()).unwrap();
    let cert = cert
        .insert_packets([openpgp::Packet::from(key), bound.into()])
        .unwrap()
        .0;
    let locked = Locked {
        key: cert.as_tsk().to_vec().unwrap().into(),
        passphrase: "words".to_owned().into(),
    };
    Own { locked, name, open }
}

fn rsa() -> Own {
    own(Key4::generate_rsa(2048).unwrap().into())
}

fn x25519() -> Own {
    own(Key4::generate_x25519().unwrap().into())
}

fn ecdh() -> Own {
    own(Key4::generate_ecc(false, Curve::NistP256).unwrap().into())
}

impl Own {
    fn unlock(&self, values: Values, lock: Lock) -> Secret {
        let entry = Entry { to: None, values };
        let header = KeyHeader { entry, lock };
        // Trying the passphrase is what takes long. The way with it is taken in `the_right_entry_gives_the_key`.
        ticket(&mut self.open.clone().into_keypair().unwrap(), &header).unwrap()
    }

    /// An entry with this in it, whatever it is.
    fn entry(&self, plain: &[u8], cipher: Option<Cipher>) -> Values {
        match self.open.encrypt(&plain.into()).unwrap() {
            Ciphertext::RSA { c } => Values::Rsa(c.value().to_vec()),
            Ciphertext::ECDH { e, key } => Values::Ecdh {
                point: e.value().to_vec(),
                key: key.to_vec(),
            },
            Ciphertext::X25519 { e, key } => Values::X25519 {
                point: e.to_vec(),
                cipher,
                key: key.to_vec(),
            },
            _ => unreachable!(),
        }
    }
}

/// What stands in an RSA or ECDH entry: the cipher if there is one, the key, and the sum of its bytes.
fn plain(cipher: Option<u8>, key: &[u8]) -> Vec<u8> {
    let sum = key.iter().map(|&byte| u16::from(byte)).sum::<u16>();
    [cipher.as_slice(), key, &sum.to_be_bytes()].concat()
}

#[test]
fn the_right_entry_gives_the_key() {
    for person in [rsa(), ecdh()] {
        let entry = person.entry(&plain(Some(9), &[7; 32]), None);
        assert_eq!(
            person.unlock(entry, Lock::V1)[..],
            [&[9][..], &[7; 32]].concat()
        );
        let entry = person.entry(&plain(Some(7), &[7; 16]), None);
        assert_eq!(
            person.unlock(entry, Lock::V1)[..],
            [&[7][..], &[7; 16], &[0; 16]].concat()
        );
        let entry = person.entry(&plain(None, &[7; 32]), None);
        assert_eq!(person.unlock(entry, V2)[..], [&[9][..], &[7; 32]].concat());
    }
    let person = x25519();
    let entry = person.entry(&[7; 16], Some(Cipher::Aes128));
    let header = KeyHeader {
        entry: Entry {
            to: None,
            values: entry.clone(),
        },
        lock: Lock::V1,
    };
    let stored = unlock(&person.locked, &person.name, &header).unwrap();
    assert_eq!(stored[..], person.unlock(entry.clone(), Lock::V1)[..]);
    assert_eq!(
        person.unlock(entry, Lock::V1)[..],
        [&[7][..], &[7; 16], &[0; 16]].concat()
    );
    let entry = person.entry(&[7; 32], None);
    assert_eq!(person.unlock(entry, V2)[..], [&[9][..], &[7; 32]].concat());
}

/// Whether a ticket is the one for an entry that does not fit: a full key for the usual cipher, not the one that
/// was in the entry, and the same when asked again.
fn is_instead(person: &Own, entry: &Values, lock: Lock) -> bool {
    let first = person.unlock(entry.clone(), lock);
    let again = person.unlock(entry.clone(), lock);
    first.len() == PGP_TICKET
        && first[0] == 9
        && first[1..] != [7; 32]
        && first[1..].iter().filter(|&&byte| byte == 0).count() < 8
        && first[..] == again[..]
}

#[test]
fn an_entry_that_does_not_fit_looks_like_any_other() {
    for person in [rsa(), ecdh()] {
        let mut wrong_sum = plain(Some(9), &[7; 32]);
        *wrong_sum.last_mut().unwrap() ^= 1;
        for bad in [
            wrong_sum,
            // No such cipher, one my-mail does not have, a key of another length, and next to nothing.
            plain(Some(99), &[7; 32]),
            plain(Some(10), &[7; 32]),
            plain(Some(9), &[7; 16]),
            plain(Some(9), &[7; 31]),
            vec![9],
            vec![0, 0],
            vec![0, 0, 0],
        ] {
            assert!(
                is_instead(&person, &person.entry(&bad, None), Lock::V1),
                "{bad:?}"
            );
        }
        // With the newer lock the cipher does not stand in it.
        let entry = person.entry(&plain(Some(9), &[7; 32]), None);
        assert!(is_instead(&person, &entry, V2));
        assert!(is_instead(
            &person,
            &person.entry(&plain(None, &[7; 16]), None),
            V2
        ));
    }
    let person = x25519();
    let entry = person.entry(&[7; 16], Some(Cipher::Aes256));
    assert!(is_instead(&person, &entry, Lock::V1));
    // An entry for another kind of key, and for another person.
    assert!(is_instead(
        &person,
        &rsa().entry(&plain(Some(9), &[7; 32]), None),
        Lock::V1
    ));
    assert!(is_instead(&person, &x25519().entry(&[7; 32], None), V2));
}

#[test]
fn signatures_come_to_an_end() {
    use std::io::Write;

    use openpgp::cert::CertBuilder;
    use openpgp::serialize::stream::{Encryptor, LiteralWriter, Message, Signer};

    let made = CertBuilder::general_purpose(["mara@example.org"]);
    let mara = made.generate().unwrap().0;
    let policy = policy();
    let keys = || mara.keys().with_policy(&policy, None);
    let pair = keys().secret().for_signing().next().unwrap();
    let pair = pair.key().clone().into_keypair().unwrap();
    for (count, opens) in [(32, true), (33, false)] {
        let mut sealed = Vec::new();
        let made = Encryptor::with_session_key(
            Message::new(&mut sealed),
            SymmetricAlgorithm::AES256,
            vec![7; 32].into(),
        );
        let to = keys().for_transport_encryption();
        let made = made.unwrap().add_recipients(to).build().unwrap();
        let mut signer = Signer::new(made, pair.clone()).unwrap();
        for _ in 1..count {
            signer = signer.add_signer(pair.clone()).unwrap();
        }
        let mut made = LiteralWriter::new(signer.build().unwrap()).build().unwrap();
        made.write_all(b"text").unwrap();
        made.finalize().unwrap();
        let ticket = [&[9][..], &[7; 32]].concat().into();
        let public = mara.clone().strip_secret_key_material().to_vec().unwrap();
        let now = super::super::check::seconds(std::time::SystemTime::now()) + 1;
        let opened = open(&ticket, &[public], Vec::new(), now, &sealed);
        assert_eq!(opened.is_some(), opens);
        assert!(opened.is_none_or(|(_, _, found)| found.len() == count));
    }
}

/// The seal of the older lock is a packet at the end. Without it, or with a wrong one, nothing comes out.
#[test]
fn a_message_that_lost_its_seal_is_not_opened() {
    use openpgp::PacketPile;
    use openpgp::cert::CertBuilder;
    use openpgp::packet::Literal;
    use openpgp::serialize::stream::{Encryptor, Message};
    use openpgp::types::DataFormat;
    use openssl::symm::{Cipher as Way, encrypt};

    // Only the older lock has it.
    let older = openpgp::types::Features::empty().set_seipdv1();
    let made = CertBuilder::general_purpose(["mara@example.org"]);
    let made = made.set_features(older).unwrap();
    let mara = made.generate().unwrap().0;
    let (policy, key) = (policy(), [7; 32]);
    let mut whole = Vec::new();
    let made = Message::new(&mut whole);
    let lock = Encryptor::with_session_key(made, SymmetricAlgorithm::AES256, key.to_vec().into());
    let keys = mara.keys().with_policy(&policy, None);
    let lock = lock
        .unwrap()
        .add_recipients(keys.for_transport_encryption());
    lock.build().unwrap().finalize().unwrap();
    let entry = PacketPile::from_bytes(&whole).unwrap();
    let entry = entry.children().next().unwrap().to_vec().unwrap();

    let mut text = Literal::new(DataFormat::Binary);
    text.set_body(b"text".to_vec());
    let text = Packet::from(text).to_vec().unwrap();
    // 16 random bytes, the last two again, the text, and the hash of it all.
    let start = [&[1; 14][..], &[2, 3, 2, 3]].concat();
    let sealed = [&start[..], &text, &[0xd3, 20]].concat();
    let seal = openssl::sha::sha1(&sealed);
    let now = super::super::check::seconds(std::time::SystemTime::now()) + 1;
    let opened = |inside: &[u8]| {
        let locked = encrypt(Way::aes_256_cfb128(), &key, Some(&[0; 16]), inside).unwrap();
        let length = u8::try_from(locked.len() + 1).unwrap();
        let message = [&entry[..], &[0xd2, length, 1], &locked].concat();
        let ticket = [&[9][..], &key].concat().into();
        open(&ticket, &[], Vec::new(), now, &message).map(|(text, ..)| text)
    };
    assert_eq!(opened(&[&sealed[..], &seal].concat()).unwrap(), b"text");
    assert_eq!(opened(&[&start[..], &text].concat()), None);
    assert_eq!(opened(&sealed), None);
    assert_eq!(opened(&[&sealed[..], &[0; 20]].concat()), None);
    // Something after the seal, and a seal that is not the last thing.
    assert_eq!(opened(&[&sealed[..], &seal, &text].concat()), None);
}

/// Whoever writes a message can lock another one inside it with the same key.
#[test]
fn the_key_opens_one_lock() {
    use std::io::Write;

    use openpgp::cert::CertBuilder;
    use openpgp::serialize::stream::{Encryptor, LiteralWriter, Message};

    let made = CertBuilder::general_purpose(["mara@example.org"]);
    let mara = made.generate().unwrap().0;
    let policy = policy();
    for (locks, opens) in [(1, true), (2, false)] {
        let mut sealed = Vec::new();
        let mut made = Message::new(&mut sealed);
        for _ in 0..locks {
            let key = vec![7; 32].into();
            let lock = Encryptor::with_session_key(made, SymmetricAlgorithm::AES256, key);
            let keys = mara.keys().with_policy(&policy, None);
            let lock = lock
                .unwrap()
                .add_recipients(keys.for_transport_encryption());
            made = lock.build().unwrap();
        }
        let mut made = LiteralWriter::new(made).build().unwrap();
        made.write_all(b"text").unwrap();
        made.finalize().unwrap();
        let ticket = [&[9][..], &[7; 32]].concat().into();
        let now = super::super::check::seconds(std::time::SystemTime::now()) + 1;
        assert_eq!(
            open(&ticket, &[], Vec::new(), now, &sealed).is_some(),
            opens
        );
    }
}

#[test]
fn text_that_was_not_checked_to_its_end_is_not_given() {
    let mut text = &b"text"[..];
    assert_eq!(whole(&mut text, 4, |_| false), None);
    let mut text = &b"text"[..];
    assert_eq!(
        whole(&mut text, 4, |rest| rest.is_empty()).unwrap(),
        b"text"
    );
    let mut text = &b"text"[..];
    assert_eq!(whole(&mut text, 3, |_| true), None);
}

/// Sequoia's side of it: it says that it is not through while it still has something to check.
#[test]
fn a_long_message_is_not_through_at_its_beginning() {
    use std::io::Write;

    use openpgp::cert::CertBuilder;
    use openpgp::serialize::stream::{Encryptor, LiteralWriter, Message};

    let made = CertBuilder::general_purpose(["mara@example.org"]);
    let mara = made.generate().unwrap().0;
    let policy = policy();
    // More than the 25 MiB that it holds back.
    let text = vec![b'a'; 26 * 1024 * 1024];
    let mut sealed = Vec::new();
    let made = Message::new(&mut sealed);
    let key = vec![7; 32].into();
    let lock = Encryptor::with_session_key(made, SymmetricAlgorithm::AES256, key);
    let keys = mara.keys().with_policy(&policy, None);
    let lock = lock
        .unwrap()
        .add_recipients(keys.for_transport_encryption());
    let mut made = LiteralWriter::new(lock.build().unwrap()).build().unwrap();
    made.write_all(&text).unwrap();
    made.finalize().unwrap();
    let now = super::super::check::seconds(std::time::SystemTime::now()) + 1;
    let helper = Opener {
        signers: Signers::new(&[], Vec::new(), time(now).unwrap()),
        key: Some((Cipher::Aes256, vec![7; 32].into())),
        signatures: Vec::new(),
        before: Vec::new(),
        has_begun: false,
    };
    let opened = DecryptorBuilder::from_bytes(&sealed).unwrap();
    let mut opened = opened.with_policy(&policy, time(now), helper).unwrap();
    opened.read_exact(&mut [0; 1000]).unwrap();
    assert!(!opened.message_processed());
    // The end is altered: the beginning was given, and the whole is not.
    drop(opened);
    let ticket = [&[9][..], &[7; 32]].concat().into();
    assert!(open(&ticket, &[], Vec::new(), now, &sealed).is_some());
    let last = sealed.len() - 1;
    sealed[last] ^= 1;
    assert!(open(&ticket, &[], Vec::new(), now, &sealed).is_none());
}

#[test]
fn a_library_that_trips_gives_no_key() {
    assert_eq!(unless_it_trips(|| Some(1)), Some(1));
    assert_eq!(unless_it_trips(|| [0_u8; 0].first().copied()), None);
    assert_eq!(
        unless_it_trips(|| -> Option<u8> { panic!("tripped") }),
        None
    );
}

#[test]
fn nobody_can_foresee_what_stands_there_instead() {
    let (one, other) = (rsa(), rsa());
    let bad = |last| Values::Rsa([&[1; 255][..], &[last]].concat());
    let ticket = one.unlock(bad(1), Lock::V1);
    // It depends on the entry, on the way the message is locked, and on the private key.
    assert_ne!(ticket[..], one.unlock(bad(2), Lock::V1)[..]);
    assert_ne!(ticket[..], one.unlock(bad(1), V2)[..]);
    assert_ne!(ticket[..], other.unlock(bad(1), Lock::V1)[..]);
}

/// The same entry in other clothes: the ticket is the same whether it fits or not, or the difference would tell.
#[test]
fn one_entry_written_in_two_ways_does_not_tell_whether_it_fits() {
    let named = |to, values: &Values| Entry {
        to,
        values: values.clone(),
    };
    let nobody = |values: &Values| named(None, values);
    let ask = |own: &Own, entry: Entry, lock| {
        let mut pair = own.open.clone().into_keypair().unwrap();
        ticket(&mut pair, &KeyHeader { entry, lock }).unwrap()[..].to_vec()
    };
    let somebody = Some(my_mail_seal::pgp::KeyName::Short([5; 8]));
    let v2 = |aead| Lock::V2 {
        cipher: Cipher::Aes256,
        aead,
    };
    let (rsa, ecdh, x25519) = (rsa(), ecdh(), x25519());
    let key = [7; 32];
    let rubbish = [3; 256];

    let entry = rsa.entry(&plain(Some(9), &key), None);
    for values in [entry, Values::Rsa(rubbish.to_vec())] {
        let Values::Rsa(number) = &values else {
            unreachable!()
        };
        let longer = Values::Rsa([&[0, 0][..], number].concat());
        let one = ask(&rsa, nobody(&values), Lock::V1);
        assert_eq!(one, ask(&rsa, named(somebody, &values), Lock::V1));
        assert_eq!(one, ask(&rsa, nobody(&longer), Lock::V1));
    }
    // Neither kind of seal says anything about the entry.
    let entry = rsa.entry(&plain(None, &key), None);
    for values in [entry, Values::Rsa(rubbish.to_vec())] {
        let one = ask(&rsa, nobody(&values), v2(Aead::Ocb));
        assert_eq!(one, ask(&rsa, nobody(&values), v2(Aead::Gcm)));
    }
    // Two points on the curve have the same shared key.
    let Values::Ecdh { point, key: good } = ecdh.entry(&plain(Some(9), &key), None) else {
        unreachable!()
    };
    let group = openssl::ec::EcGroup::from_curve_name(openssl::nid::Nid::X9_62_PRIME256V1).unwrap();
    let mut numbers = openssl::bn::BigNumContext::new().unwrap();
    let mut mirrored = openssl::ec::EcPoint::from_bytes(&group, &point, &mut numbers).unwrap();
    mirrored.invert2(&group, &mut numbers).unwrap();
    let form = openssl::ec::PointConversionForm::UNCOMPRESSED;
    let mirrored = mirrored.to_bytes(&group, form, &mut numbers).unwrap();
    let mut bad = good.clone();
    bad[20] ^= 1;
    for key in [good, bad] {
        let ask = |point: &[u8]| {
            let (point, key) = (point.to_vec(), key.clone());
            ask(&ecdh, nobody(&Values::Ecdh { point, key }), Lock::V1)
        };
        assert_eq!(ask(&point), ask(&mirrored));
    }
    // Where the cipher stands beside the key, both kinds of message can have the same entry.
    let entry = x25519.entry(&key, None);
    let Values::X25519 {
        point, key: good, ..
    } = entry
    else {
        unreachable!()
    };
    let mut bad = good.clone();
    bad[20] ^= 1;
    for key in [good, bad] {
        let ask = |cipher, lock| {
            let (point, key) = (point.clone(), key.clone());
            ask(
                &x25519,
                nobody(&Values::X25519 { point, cipher, key }),
                lock,
            )
        };
        assert_eq!(ask(Some(Cipher::Aes256), Lock::V1), ask(None, V2));
    }
}

/// The older keys of this kind leave the last bit of a point out, and some numbers can be written in two ways.
#[test]
fn an_old_x25519_point_with_its_last_bit_set_is_the_same() {
    let person = own(Key4::generate_ecc(false, Curve::Cv25519).unwrap().into());
    let Values::Ecdh { point, key } = person.entry(&plain(Some(9), &[7; 32]), None) else {
        unreachable!()
    };
    let mut twin = point.clone();
    *twin.last_mut().unwrap() ^= 0x80;
    let ask = |point: &[u8], key: &[u8]| {
        let (point, key) = (point.to_vec(), key.to_vec());
        person.unlock(Values::Ecdh { point, key }, Lock::V1)[..].to_vec()
    };
    for key in [&key[..], &[1; 40]] {
        assert_eq!(ask(&point, key), ask(&twin, key));
    }
    // 3 and 2^255 - 16.
    let small = [&[0x40, 3][..], &[0; 31]].concat();
    let large = [&[0x40, 0xf0][..], &[0xff; 30], &[0x7f]].concat();
    assert_eq!(ask(&small, &[1; 40]), ask(&large, &[1; 40]));
    let last = [&[0x40, 0xec][..], &[0xff; 30], &[0x7f]].concat();
    assert_eq!(one_number(&last).unwrap(), last);
}

#[test]
fn a_shorter_cipher_that_is_said_openly_is_kept() {
    let person = x25519();
    let entry = person.entry(&[7; 32], Some(Cipher::Aes128));
    let ticket = person.unlock(entry, Lock::V1);
    assert_eq!((ticket[0], &ticket[17..]), (7, &[0; 16][..]));
    assert_ne!(ticket[1..17], [7; 16]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Whatever stands in an entry, there is a ticket.
    #[test]
    fn there_is_always_a_ticket(point in proptest::collection::vec(any::<u8>(), 0..140), key in proptest::collection::vec(any::<u8>(), 0..70)) {
        thread_local!(static ALL: [Own; 3] = [rsa(), ecdh(), x25519()]);
        let entries = [
            Values::Rsa(point.clone()),
            Values::Ecdh { point: point.clone(), key: key.clone() },
            Values::X25519 { point: point.clone(), cipher: Some(Cipher::Aes256), key: key.clone() },
            Values::X25519 { point: [&point[..], &[1; 32]].concat()[..32].to_vec(), cipher: None, key: key.clone() },
            Values::X448 { point, cipher: None, key },
        ];
        ALL.with(|all| {
            for person in all {
                for entry in &entries {
                    for lock in [Lock::V1, V2] {
                        assert!(is_instead(person, entry, lock) || entry.cipher().is_none());
                    }
                }
            }
        });
    }
}
