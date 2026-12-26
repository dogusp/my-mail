//! Key files (`.p12`) as other programs write them, and as nobody should.
#![allow(clippy::unwrap_used)]

use my_mail_openssl_cms::{Certificate, Digest, Error, KeyFile, LeftOut, PrivateKey};
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkcs12::Pkcs12;
use openssl::pkey::{PKey, PKeyRef, Private};
use openssl::provider::Provider;
use openssl::rsa::Rsa;
use openssl::stack::Stack;
use openssl::symm::Cipher;
use openssl::x509::X509;

mod common;
use common::Person;
#[path = "common/authority.rs"]
mod authority;
use authority::{Authority, Wish, curve};
#[path = "../../cms-envelope/tests/common/mod.rs"]
mod envelopes;
use envelopes::{DATA, der};

const WORDS: &str = "Gülten's passphrase";
const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 13];
const RC4: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 1, 1];

fn file(
    key: &PKeyRef<Private>,
    certificate: &X509,
    above: &[&Authority],
    ways: [Nid; 2],
    passphrase: &str,
) -> Vec<u8> {
    let mut others = Stack::new().unwrap();
    for one in above {
        others.push(one.certificate.clone()).unwrap();
    }
    Pkcs12::builder()
        .pkey(key)
        .cert(certificate)
        .ca(others)
        .key_algorithm(ways[0])
        .cert_algorithm(ways[1])
        .mac_md(MessageDigest::sha1())
        .build2(passphrase)
        .unwrap()
        .to_der()
        .unwrap()
}

/// One thing in a list.
fn bag(kind: u8, value: &[u8]) -> Vec<u8> {
    let kind = [
        &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 10, 1][..],
        &[kind],
    ]
    .concat();
    der(0x30, &[&der(6, &[&kind]), &der(0xa0, &[value])])
}

fn certificate(der_bytes: &[u8]) -> Vec<u8> {
    let x509 = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 22, 1];
    let inside = der(0xa0, &[&der(4, &[der_bytes])]);
    bag(3, &der(0x30, &[&der(6, &[&x509]), &inside]))
}

fn plain(key: &PKeyRef<Private>) -> Vec<u8> {
    bag(1, &key.private_key_to_pkcs8().unwrap())
}

/// A file without a seal, from these lists.
fn open_file(lists: &[Vec<u8>]) -> Vec<u8> {
    let info = |content: &[u8]| {
        der(
            0x30,
            &[&der(6, &[DATA]), &der(0xa0, &[&der(4, &[content])])],
        )
    };
    let lists: Vec<_> = lists.iter().map(|list| info(&der(0x30, &[list]))).collect();
    let content = info(&der(0x30, &[&lists.concat()]));
    der(0x30, &[&[2, 1, 3], &content])
}

fn mara() -> (Authority, Authority, Authority) {
    let root = Wish::authority("Root").alone();
    let middle = Wish::authority("Middle").by(&root);
    let mara = Wish::person("Mara").by(&middle);
    (root, middle, mara)
}

#[test]
fn files_of_every_age_are_opened() {
    let (root, middle, mara) = mara();
    let (aes, triple) = (Nid::AES_256_CBC, Nid::PBE_WITHSHA1AND3_KEY_TRIPLEDES_CBC);
    let old = Nid::PBE_WITHSHA1AND40BITRC2_CBC;
    let write = |ways| file(&mara.key, &mara.certificate, &[&root, &middle], ways, WORDS);
    let windows = {
        // Only to write one; what reads it has its own.
        let _old = Provider::try_load(None, "legacy", true).unwrap();
        write([triple, old])
    };
    assert!(my_mail_openssl_cms::prepare_old_key_files());
    for file in [write([aes, aes]), write([triple, triple]), windows] {
        let opened = KeyFile::open(&file, WORDS.as_bytes()).unwrap();
        assert_eq!((opened.keys.len(), &opened.left_out[..]), (1, &[][..]));
        let one = &opened.keys[0];
        assert_eq!(one.certificate.to_der().unwrap(), mara.der());
        let above: Vec<_> = one.above.iter().map(|one| one.to_der().unwrap()).collect();
        assert_eq!(above, [middle.der(), root.der()]);
        for wrong in ["", "gülten's passphrase", "\0"] {
            let opened = KeyFile::open(&file, wrong.as_bytes());
            assert!(matches!(opened, Err(Error::Key)), "{wrong}");
        }
    }
}

#[test]
fn a_file_without_a_passphrase_is_opened_with_an_empty_one() {
    let (_, _, mara) = mara();
    let aes = Nid::AES_256_CBC;
    let written = file(&mara.key, &mara.certificate, &[], [aes, aes], "");
    assert_eq!(KeyFile::open(&written, b"").unwrap().keys.len(), 1);
    assert!(matches!(KeyFile::open(&written, b"x"), Err(Error::Key)));
    // And one that is in the open altogether, whatever was typed.
    let written = open_file(&[[plain(&mara.key), certificate(&mara.der())].concat()]);
    assert_eq!(KeyFile::open(&written, b"").unwrap().keys.len(), 1);
}

#[test]
fn several_keys_and_every_certificate_of_each_are_found() {
    let above = Wish::authority("Root").alone();
    let new = Wish::person("Mara").by(&above);
    let wish = Wish::person("Mara").days(-1000, -200);
    let old = Wish {
        key: new.key.clone(),
        ..wish
    };
    let old = old.by(&above);
    let other = Wish {
        key: PKey::generate_ed25519().unwrap(),
        ..Wish::person("Oskar")
    };
    let other = other.by(&above);
    let lonely = curve();
    let inner = der(0x30, &[&plain(&other.key), &certificate(&other.der())]);
    let bags = [
        plain(&new.key),
        plain(&new.key),
        certificate(&new.der()),
        certificate(&old.der()),
        certificate(&new.der()),
        certificate(b"none"),
        plain(&lonely),
        // Something else, and a list in the list.
        bag(5, &[4, 1, 1]),
        bag(6, &inner),
    ];
    let opened = KeyFile::open(&open_file(&[bags.concat(), vec![]]), b"").unwrap();
    let found = opened.keys.iter();
    let found: Vec<_> = found.map(|one| one.certificate.to_der().unwrap()).collect();
    assert_eq!(found, [new.der(), old.der(), other.der()]);
    assert_eq!(opened.left_out, [LeftOut::NoCertificate]);
    // Certificates alone are no keys of ours.
    let file = open_file(&[certificate(&new.der())]);
    assert!(matches!(KeyFile::open(&file, b""), Err(Error::Certificate)));
}

#[test]
fn keys_that_cannot_be_used_are_named() {
    let kind = |key: &[u8]| {
        let file = open_file(&[bag(1, key)]);
        KeyFile::open(&file, b"").unwrap().left_out
    };
    let named = |kind: &str| vec![LeftOut::Kind(kind.into())];
    let dsa = openssl::dsa::Dsa::generate(1024).unwrap();
    let dsa = PKey::from_dsa(dsa).unwrap().private_key_to_pkcs8().unwrap();
    assert_eq!(kind(&dsa), named("1.2.840.10040.4.1"));
    // A curve of bitcoin's, and a kind nobody knows.
    let coin = PKey::ec_gen("secp256k1")
        .unwrap()
        .private_key_to_pkcs8()
        .unwrap();
    assert_eq!(kind(&coin), named("1.2.840.10045.2.1"));
    let nobody = der(
        0x30,
        &[&[2, 1, 0], &der(0x30, &[&[6, 3, 0x2a, 3, 4]]), &[4, 1, 1]],
    );
    assert_eq!(kind(&nobody), named("1.2.3.4"));
    let short = PKey::from_rsa(Rsa::generate(512).unwrap()).unwrap();
    assert_eq!(
        kind(&short.private_key_to_pkcs8().unwrap()),
        [LeftOut::Damaged]
    );
    let broken = der(
        0x30,
        &[
            &[2, 1, 0],
            &der(
                0x30,
                &[&[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1, 5, 0]],
            ),
            &[4, 1, 1],
        ],
    );
    assert_eq!(kind(&broken), [LeftOut::Damaged]);
    assert_eq!(kind(&[0x30, 0]), [LeftOut::Damaged]);
}

#[test]
fn a_key_whose_numbers_were_altered_is_not_taken() {
    // Whoever can change the file, but not read it, could have the first signature tell him the key (Klima and Rosa).
    let good = Rsa::generate(2048).unwrap();
    let own = |number: &openssl::bn::BigNumRef| number.to_owned().unwrap();
    let mut wrong = own(good.dmp1().unwrap());
    wrong.add_word(2).unwrap();
    let altered = Rsa::from_private_components(
        own(good.n()),
        own(good.e()),
        own(good.d()),
        own(good.p().unwrap()),
        own(good.q().unwrap()),
        wrong,
        own(good.dmq1().unwrap()),
        own(good.iqmp().unwrap()),
    );
    let altered = PKey::from_rsa(altered.unwrap()).unwrap();
    let file = open_file(&[plain(&altered)]);
    assert_eq!(
        KeyFile::open(&file, b"").unwrap().left_out,
        [LeftOut::Damaged]
    );
    // A curve's key beside the public half of another.
    let (one, two) = (curve().ec_key().unwrap(), curve().ec_key().unwrap());
    let mixed = openssl::ec::EcKey::from_private_components(
        one.group(),
        one.private_key(),
        two.public_key(),
    );
    if let Ok(mixed) = mixed.and_then(PKey::from_ec_key) {
        let file = open_file(&[plain(&mixed)]);
        assert_eq!(
            KeyFile::open(&file, b"").unwrap().left_out,
            [LeftOut::Damaged]
        );
    }
}

/// Where a number of rounds stands, as it is written there.
fn with_rounds(file: &[u8], from: &[u8], to: &[u8], at: usize) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut places = file.windows(from.len()).enumerate();
    let place = places
        .by_ref()
        .filter(|(_, one)| *one == from)
        .nth(at)
        .unwrap()
        .0;
    [&file[..place], to, &file[place + from.len()..]].concat()
}

#[test]
fn a_file_cannot_keep_the_processor_busy() {
    let (_, _, mara) = mara();
    let written = Pkcs12::builder()
        .pkey(&mara.key)
        .cert(&mara.certificate)
        .key_algorithm(Nid::AES_256_CBC)
        .cert_algorithm(Nid::AES_256_CBC)
        .key_iter(0x12_3456)
        .mac_iter(0x12_3456)
        .build2("x")
        .unwrap()
        .to_der()
        .unwrap();
    let rounds = [2, 3, 0x12, 0x34, 0x56];
    assert_eq!(KeyFile::open(&written, b"x").unwrap().keys.len(), 1);
    // Of the certificates and of the seal. The key's own are seen when the list with it is opened, which is in the open.
    for at in 0..3 {
        let slow = with_rounds(&written, &rounds, &[2, 3, 0x7f, 0xff, 0xff], at);
        let started = std::time::Instant::now();
        let opened = KeyFile::open(&slow, b"x");
        // The seal is looked at first, and does not fit an altered file.
        assert!(matches!(opened, Err(Error::Key)), "{at} {opened:?}");
        assert!(started.elapsed().as_secs() < 30);
    }
    // More than any file asks for, in one place or in all together.
    let locked = |rounds: &[u8]| {
        let plain = mara
            .key
            .private_key_to_pkcs8_passphrase(Cipher::aes_256_cbc(), b"x");
        with_rounds(&plain.unwrap(), &[2, 2, 8, 0], rounds, 0)
    };
    let huge = open_file(&[bag(2, &locked(&[2, 2, 0x80, 0]))]);
    assert!(matches!(KeyFile::open(&huge, b"x"), Err(Error::TooLarge)));
    let many = vec![bag(2, &locked(&[2, 2, 8, 0])); 1001].concat();
    assert!(matches!(
        KeyFile::open(&open_file(&[many]), b"x"),
        Err(Error::TooLarge)
    ));
}

/// To look whether the numbers of a key fit takes a while: only so many are looked at.
#[test]
fn a_file_with_very_many_keys_is_refused() {
    let (_, _, mara) = mara();
    let plain = mara.key.private_key_to_pkcs8().unwrap();
    let with = |count| {
        let bags = vec![bag(1, &plain); count].concat();
        KeyFile::open(&open_file(&[bags]), b"x")
    };
    let few = with(20);
    assert!(!matches!(few, Err(Error::TooLarge)), "{few:?}");
    assert!(matches!(with(21), Err(Error::TooLarge)));
}

#[test]
fn a_file_protected_in_a_way_nobody_uses_is_refused() {
    let way = |kind: &[u8], values: &[u8]| der(0x30, &[&der(6, &[kind]), values]);
    let old = der(0x30, &[&[4, 1, 1], &[2, 1, 1]]);
    for way in [way(RC4, &old), way(PBES2, &der(0x30, &[&way(DATA, &old)]))] {
        let file = open_file(&[bag(2, &der(0x30, &[&way, &[4, 1, 1]]))]);
        assert!(matches!(KeyFile::open(&file, b"x"), Err(Error::Unusable)));
    }
    for wrong in [&b""[..], b"-----BEGIN", &[0x30, 0]] {
        assert!(matches!(KeyFile::open(wrong, b"x"), Err(Error::Damaged)));
    }
    let large = vec![0; 6 * 1024 * 1024];
    assert!(matches!(KeyFile::open(&large, b"x"), Err(Error::TooLarge)));
}

#[test]
fn a_backup_is_what_it_was_made_of() {
    let (root, middle, mara) = mara();
    let own = |one: &Authority| Certificate::read(&one.der()).unwrap();
    let kept = PrivateKey::read(
        &mara
            .key
            .private_key_to_pkcs8_passphrase(Cipher::aes_256_cbc(), b"kept")
            .unwrap(),
        b"kept",
    );
    let kept = kept.unwrap();
    let above = [own(&middle), own(&root)];
    let file = kept
        .write_file(&own(&mara), &above, WORDS.as_bytes())
        .unwrap();
    let opened = KeyFile::open(&file, WORDS.as_bytes()).unwrap();
    let one = &opened.keys[0];
    assert_eq!(
        (one.certificate.to_der().unwrap(), one.above.len()),
        (mara.der(), 2)
    );
    // The other program's own way in too.
    let read = Pkcs12::from_der(&file).unwrap().parse2(WORDS).unwrap();
    assert!(read.pkey.unwrap().public_eq(&mara.key));
    // None of the old ways is in it: AES and SHA-256 alone.
    let old = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 1];
    assert!(!file.windows(9).any(|part| part == old));
    // A certificate of somebody else, and what is no passphrase.
    let other = own(&root);
    assert!(!kept.fits(&other) && kept.fits(&own(&mara)));
    for (certificate, passphrase) in [
        (&other, &b"x"[..]),
        (&own(&mara), b""),
        (&own(&mara), b"\xff"),
        (&own(&mara), b"a\0b"),
    ] {
        let made = kept.write_file(certificate, &[], passphrase);
        assert!(matches!(made, Err(Error::Unusable)));
    }
}

#[test]
fn a_key_is_written_as_it_is_read() {
    let mara = Person::curve("Mara", "P-256");
    let key = mara.private();
    let written = key.write(b"new").unwrap();
    my_mail_cms_envelope::check_key_file(&written).unwrap();
    // 600,000 rounds.
    assert!(written.windows(5).any(|part| part == [2, 3, 9, 0x27, 0xc0]));
    assert_ne!(written, key.write(b"new").unwrap());
    let again = PrivateKey::read(&written, b"new").unwrap();
    let signed = again.sign(b"text", &mara.certificate(), &[], Digest::Sha256);
    assert!(signed.is_ok() && again.fits(&mara.certificate()));
    assert!(matches!(
        PrivateKey::read(&written, common::PASSPHRASE),
        Err(Error::Key)
    ));
    for wrong in [&b""[..], &[b'x'; 1025]] {
        assert!(matches!(key.write(wrong), Err(Error::Unusable)));
    }
}

#[test]
fn all_the_rounds_of_a_file_count_together() {
    let (_, _, mara) = mara();
    // Allowed for each of the three that ask: the seal, the certificates and the key.
    let rounds = 8_000_000;
    let file = Pkcs12::builder()
        .pkey(&mara.key)
        .cert(&mara.certificate)
        .key_algorithm(Nid::AES_256_CBC)
        .cert_algorithm(Nid::AES_256_CBC)
        .key_iter(rounds)
        .mac_iter(rounds)
        .build2("x")
        .unwrap()
        .to_der()
        .unwrap();
    let opened = KeyFile::open(&file, b"x");
    assert!(matches!(opened, Err(Error::TooLarge)), "{opened:?}");
}
