//! Encrypting, and opening in two steps, with every way and cipher my-mail reads.
#![allow(clippy::unwrap_used)]

mod common;

use common::{PASSPHRASE, Person, encrypt, text};
use my_mail_cms_envelope::{Cipher, Envelope, Hash, KeyHeader, Refused, Way};
use my_mail_openssl_cms::{Error, Failed, PrivateKey, Recipient, Ticket, Unfit, open};
use openssl::aes::{AesKey, unwrap_key};
use openssl::md::Md;
use openssl::pkey::PKey;
use openssl::pkey_ctx::PkeyCtx;
use openssl::rsa::{Padding, Rsa};
use openssl::x509::extension::{ExtendedKeyUsage, KeyUsage};

const CIPHERS: [Cipher; 6] = [
    Cipher::Aes128Cbc,
    Cipher::Aes192Cbc,
    Cipher::Aes256Cbc,
    Cipher::Aes128Gcm,
    Cipher::Aes192Gcm,
    Cipher::Aes256Gcm,
];

fn to(person: &Person, oaep: bool) -> Recipient {
    Recipient {
        certificate: person.certificate(),
        oaep,
    }
}

/// As my-mail does it: the header to one process, the content to the other.
fn open_as(person: &Person, message: &[u8]) -> Result<Vec<u8>, Failed> {
    let ticket = person.private().unlock(&person.header(message)).unwrap();
    open_with(&ticket, message)
}

fn open_with(ticket: &Ticket, message: &[u8]) -> Result<Vec<u8>, Failed> {
    let envelope = Envelope::read(message).unwrap();
    let content: Vec<u8> = envelope.content().flatten().copied().collect();
    open(envelope.content_header(), ticket, &content).map(|text| text.to_vec())
}

#[test]
fn every_reader_opens_it_with_every_cipher() {
    let people = [
        (Person::rsa("Mara"), false),
        (Person::rsa("Oskar"), true),
        (Person::curve("Pia", "P-256"), false),
        (Person::curve("Raul", "P-384"), false),
        (Person::curve("Tilda", "P-521"), false),
    ];
    let all: Vec<_> = people.iter().map(|(one, oaep)| to(one, *oaep)).collect();
    for cipher in CIPHERS {
        for length in [0, 1, 15, 16, 17, 100_000] {
            let text = text(length);
            let message = encrypt(&text, &all, cipher).unwrap();
            assert_eq!(
                Envelope::read(&message).unwrap().content_header().cipher,
                cipher
            );
            for (one, _) in &people {
                assert_eq!(open_as(one, &message).unwrap(), text, "{cipher:?} {length}");
            }
        }
    }
    // The way that was asked for is the one that was taken.
    let message = encrypt(b"text", &all, Cipher::Aes256Cbc).unwrap();
    let ways: Vec<_> = people
        .iter()
        .map(|(one, _)| match one.header(&message).way {
            Way::Rsa { padding, .. } => format!("{padding:?}"),
            Way::Curve { agreement, .. } => format!("{:?}", agreement.hash),
        })
        .collect();
    assert_eq!(
        ways,
        [
            "Pkcs1",
            "Oaep { hash: Sha256, mask: Sha256 }",
            "Sha256",
            "Sha256",
            "Sha256"
        ]
    );
}

#[test]
fn what_the_private_key_sees_is_small_and_has_nothing_of_the_content() {
    let (mara, pia) = (Person::rsa("Mara"), Person::curve("Pia", "P-256"));
    let text = text(1_000_000);
    let all = [to(&mara, false), to(&pia, false)];
    let message = encrypt(&text, &all, Cipher::Aes256Gcm).unwrap();
    let envelope = Envelope::read(&message).unwrap();
    let content: Vec<u8> = envelope.content().flatten().copied().collect();
    for one in [&mara, &pia] {
        let header = one.header(&message).to_der().unwrap();
        assert!(header.len() < 700, "{}", header.len());
        let has = |part: &[u8]| header.windows(part.len()).any(|window| window == part);
        assert!(!has(&content[..16]) && !has(&envelope.content_header().start));
        // Nor whom it is for.
        assert!(!has(b"Mara") && !has(b"Pia"));
    }
}

#[test]
fn a_wrong_key_looks_like_a_right_one_until_the_content_is_opened() {
    let (mara, oskar) = (Person::rsa("Mara"), Person::rsa("Oskar"));
    let (pia, raul) = (
        Person::curve("Pia", "P-256"),
        Person::curve("Raul", "P-256"),
    );
    for (right, wrong) in [(&mara, &oskar), (&pia, &raul), (&mara, &pia), (&pia, &mara)] {
        for cipher in [Cipher::Aes256Gcm, Cipher::Aes128Gcm] {
            let message = encrypt(b"text", &[to(right, false)], cipher).unwrap();
            let header = right.header(&message);
            let mut tickets: Vec<_> = (0..2)
                .map(|_| wrong.private().unlock(&header).unwrap())
                .collect();
            tickets.push(right.private().unlock(&header).unwrap());
            assert!(tickets.iter().all(|one| one.as_bytes().len() == 72));
            // It is wrapped anew every time, and what is not needed of it is not zero.
            assert_ne!(tickets[0].as_bytes(), tickets[1].as_bytes());
            assert!(tickets.iter().all(|one| one.as_bytes()[56..] != [0; 16]));
            let results: Vec<_> = tickets.iter().map(|one| open_with(one, &message)).collect();
            assert_eq!(results, [Err(Failed), Err(Failed), Ok(b"text".to_vec())]);
        }
    }
}

#[test]
fn a_damaged_key_gives_a_ticket_too() {
    for person in [Person::rsa("Mara"), Person::curve("Pia", "P-256")] {
        let message = encrypt(b"text", &[to(&person, false)], Cipher::Aes256Gcm).unwrap();
        let good = person.header(&message);
        for at in [0, 1, 20] {
            let mut header = good.clone();
            match &mut header.way {
                Way::Rsa { key, .. } | Way::Curve { key, .. } => key[at] ^= 1,
            }
            let ticket = person.private().unlock(&header).unwrap();
            assert_eq!(open_with(&ticket, &message), Err(Failed));
        }
        // A point that is not on the curve, and a header no envelope would give.
        let mut header = good.clone();
        match &mut header.way {
            Way::Rsa { key, .. } => key.clear(),
            Way::Curve { point, .. } => point[1..].fill(0),
        }
        let ticket = person.private().unlock(&header).unwrap();
        assert_eq!(open_with(&ticket, &message), Err(Failed));
    }
}

#[test]
fn with_a_seal_nothing_can_be_altered() {
    let mara = Person::rsa("Mara");
    let text = text(5000);
    let message = encrypt(&text, &[to(&mara, false)], Cipher::Aes256Gcm).unwrap();
    let ticket = mara.private().unlock(&mara.header(&message)).unwrap();
    let envelope = Envelope::read(&message).unwrap();
    let content: Vec<u8> = envelope.content().flatten().copied().collect();
    let header = envelope.content_header();
    let result = |header: &_, content: &[u8]| open(header, &ticket, content).map(|text| text.len());
    assert_eq!(result(header, &content), Ok(5000));
    for at in [0, 2500, content.len() - 1] {
        let mut content = content.clone();
        content[at] ^= 1;
        assert_eq!(result(header, &content), Err(Failed));
    }
    assert_eq!(result(header, &content[..4999]), Err(Failed));
    assert_eq!(result(header, &[]), Err(Failed));
    let mut other = header.clone();
    other.start[0] ^= 1;
    assert_eq!(result(&other, &content), Err(Failed));
    let mut other = header.clone();
    other.seal.as_mut().unwrap().bytes[0] ^= 1;
    assert_eq!(result(&other, &content), Err(Failed));
    // Without the seal, or called something else, it is not opened "all the same".
    let mut other = header.clone();
    other.seal = None;
    assert_eq!(result(&other, &content), Err(Failed));
    other.cipher = Cipher::Aes256Cbc;
    other.start = vec![0; 16];
    assert_eq!(result(&other, &content), Err(Failed));
}

/// A stranger puts the entry of an older message, which he only recorded, into one of his own. The private key opens
/// it, as nothing in it says where it is from. What keeps the harm small is that this is one entry for one opening.
#[test]
fn an_entry_of_another_message_opens_that_one_and_no_more() {
    let mara = Person::rsa("Mara");
    let secret = |text: &[u8]| encrypt(text, &[to(&mara, false)], Cipher::Aes256Gcm).unwrap();
    let (old, new) = (secret(b"an old secret"), secret(b"something new"));
    let ticket = mara.private().unlock(&mara.header(&old)).unwrap();
    assert_eq!(open_with(&ticket, &old).unwrap(), b"an old secret");
    assert_eq!(open_with(&ticket, &new), Err(Failed));
    // `unlock` takes the key: a second attempt with the same one does not compile.
}

#[test]
fn old_mail_with_triple_des_is_read_and_never_written() {
    use openssl::cms::{CMSOptions, CmsContentInfo};
    use openssl::stack::Stack;
    use openssl::x509::X509;

    let mara = Person::rsa("Mara");
    let refused = encrypt(b"text", &[to(&mara, false)], Cipher::TripleDesCbc);
    assert!(matches!(refused, Err(Error::Unusable)));
    let mut readers = Stack::new().unwrap();
    readers.push(X509::from_der(&mara.der).unwrap()).unwrap();
    let cipher = openssl::symm::Cipher::des_ede3_cbc();
    let old = CmsContentInfo::encrypt(&readers, b"an old text", cipher, CMSOptions::BINARY);
    let old = old.unwrap().to_der().unwrap();
    assert_eq!(open_as(&mara, &old).unwrap(), b"an old text");
}

#[test]
fn what_we_write_openssl_opens_in_its_own_way() {
    use openssl::cms::CmsContentInfo;
    use openssl::x509::X509;

    let people = [Person::rsa("Mara"), Person::curve("Pia", "P-256")];
    let all: Vec<_> = people.iter().map(|one| to(one, true)).collect();
    for cipher in [Cipher::Aes256Cbc, Cipher::Aes256Gcm] {
        let message = encrypt(b"text", &all, cipher).unwrap();
        for one in &people {
            let certificate = X509::from_der(&one.der).unwrap();
            let message = CmsContentInfo::from_der(&message).unwrap();
            assert_eq!(message.decrypt(&one.key, &certificate).unwrap(), b"text");
        }
    }
}

#[test]
fn a_certificate_that_is_not_for_this_is_refused_by_name() {
    let mara = Person::rsa("Mara");
    let usage =
        |set: fn(&mut KeyUsage) -> &mut KeyUsage| set(KeyUsage::new().critical()).build().unwrap();
    let extended = |set: fn(&mut ExtendedKeyUsage) -> &mut ExtendedKeyUsage| {
        set(&mut ExtendedKeyUsage::new()).build().unwrap()
    };
    let rsa = |days, extensions| {
        let key = PKey::from_rsa(Rsa::generate(2048).unwrap()).unwrap();
        Person::with(&mara.key, "Paul", key, days, extensions)
    };
    let curve = |extensions| {
        Person::with(
            &mara.key,
            "Pia",
            PKey::ec_gen("P-256").unwrap(),
            (0, 1),
            extensions,
        )
    };
    let signs = || usage(|usage| usage.digital_signature().non_repudiation());
    let wraps = || usage(|usage| usage.key_encipherment());
    let agrees = || usage(|usage| usage.key_agreement());
    let web = || extended(|usage| usage.server_auth());
    let mail = || extended(|usage| usage.client_auth().email_protection());
    let any = || extended(|usage| usage.other("2.5.29.37.0"));
    for (person, expected) in [
        (Person::with_bits("Weak", 1024), Err(Unfit::Weak)),
        (Person::curve("Strange", "secp256k1"), Err(Unfit::OtherKind)),
        (
            Person::with(
                &mara.key,
                "Signs",
                PKey::generate_ed25519().unwrap(),
                (0, 1),
                vec![],
            ),
            Err(Unfit::OtherKind),
        ),
        (rsa((0, 1), vec![signs()]), Err(Unfit::NotForThis)),
        (
            rsa(
                (0, 1),
                vec![usage(|usage| usage.key_cert_sign().crl_sign())],
            ),
            Err(Unfit::NotForThis),
        ),
        // Each kind of key has its own word for it.
        (rsa((0, 1), vec![agrees()]), Err(Unfit::NotForThis)),
        (curve(vec![wraps()]), Err(Unfit::NotForThis)),
        (curve(vec![signs()]), Err(Unfit::NotForThis)),
        (rsa((0, 1), vec![web()]), Err(Unfit::NotForMail)),
        (rsa((0, 1), vec![wraps(), web()]), Err(Unfit::NotForMail)),
        (rsa((-10, -1), vec![]), Err(Unfit::Expired)),
        (rsa((1, 10), vec![]), Err(Unfit::NotYet)),
        (rsa((0, 1), vec![wraps(), mail()]), Ok(())),
        (rsa((0, 1), vec![any()]), Ok(())),
        (curve(vec![agrees(), mail()]), Ok(())),
    ] {
        let all = [to(&mara, false), to(&person, false)];
        match (encrypt(b"text", &all, Cipher::Aes256Cbc), expected) {
            (Ok(message), Ok(())) => assert_eq!(open_as(&person, &message).unwrap(), b"text"),
            (Err(Error::Recipient { at: 1, why }), Err(expected)) => assert_eq!(why, expected),
            other => unreachable!("{other:?}"),
        }
    }
    let nobody = encrypt(b"text", &[], Cipher::Aes256Cbc);
    assert!(matches!(nobody, Err(Error::Unusable)));
}

/// The message's key as the other process sees it, or what it takes for one.
fn key_in(ticket: &Ticket, length: usize) -> Option<Vec<u8>> {
    let (once, wrapped) = ticket.as_bytes().split_at(32);
    let once = AesKey::new_decrypt(once).unwrap();
    let mut key = vec![0; length];
    unwrap_key(&once, None, &mut key, &wrapped[..length + 8]).ok()?;
    Some(key)
}

#[test]
fn even_an_open_ticket_does_not_tell_whether_the_entry_fitted() {
    // A process that was taken over opens the ticket itself. Could it tell, it would be the oracle that Bleichenbacher
    // needs, one question for each message.
    let (mara, pia) = (Person::rsa("Mara"), Person::curve("Pia", "P-256"));
    let rsa = mara.key.rsa().unwrap();
    for cipher in [Cipher::Aes256Gcm, Cipher::Aes128Cbc, Cipher::Aes192Cbc] {
        let length = cipher.key_length().bytes();
        let message = encrypt(b"text", &[to(&mara, false), to(&pia, false)], cipher).unwrap();
        let mut headers = vec![];
        for person in [&mara, &pia] {
            let good = person.header(&message);
            let mut bad = good.clone();
            match &mut bad.way {
                Way::Rsa { key, .. } | Way::Curve { key, .. } => key[20] ^= 1,
            }
            headers.extend([(person, good), (person, bad)]);
        }
        // Rightly padded, but of a length that is not this message's.
        for other in [0, 1, 16, 24, 31, 32, 40]
            .into_iter()
            .filter(|other| *other != length)
        {
            let mut header = mara.header(&message);
            let Way::Rsa { key, .. } = &mut header.way else {
                unreachable!()
            };
            key.fill(0);
            rsa.public_encrypt(&vec![7; other], key, Padding::PKCS1)
                .unwrap();
            headers.push((&mara, header));
        }
        let mut seen = vec![];
        for (person, header) in &headers {
            let key = || key_in(&person.private().unlock(header).unwrap(), length).unwrap();
            let one = key();
            // Nor by asking twice.
            assert_eq!(one, key());
            seen.push(one);
        }
        // The two entries that are right have the same key, and no other has.
        assert_eq!(seen[0], seen[2]);
        seen.swap_remove(2);
        let count = seen.len();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), count);
        // It is another for another private key, so nobody else can compute it.
        let header = mara.header(&message);
        let other = Person::rsa("Oskar").private().unlock(&header).unwrap();
        assert!(!seen.contains(&key_in(&other, length).unwrap()));
        let (_, bad) = &headers[3];
        let other = Person::curve("Raul", "P-256")
            .private()
            .unlock(bad)
            .unwrap();
        assert!(!seen.contains(&key_in(&other, length).unwrap()));
    }
}

#[test]
fn one_entry_written_in_two_ways_does_not_tell_whether_it_fits() {
    let (mara, pia) = (Person::rsa("Mara"), Person::curve("Pia", "P-256"));
    let same = |person: &Person, header: &KeyHeader, twin: &KeyHeader| {
        let key = |header| key_in(&person.private().unlock(header).unwrap(), 32).unwrap();
        assert_eq!(key(header), key(twin));
        // The same for the entry when it does not fit.
        let broken = |header: &KeyHeader| {
            let mut header = header.clone();
            match &mut header.way {
                Way::Rsa { key, .. } | Way::Curve { key, .. } => *key.last_mut().unwrap() ^= 1,
            }
            header
        };
        let (header_bad, twin_bad) = (broken(header), broken(twin));
        let (bad, bad_twin) = (key(&header_bad), key(&twin_bad));
        assert_ne!(bad, key(header));
        assert_eq!(bad, bad_twin);
    };
    // A zero before the number, which one in 256 has by itself.
    let sealed = |person| encrypt(b"text", &[to(person, false)], Cipher::Aes256Gcm).unwrap();
    let (header, twin) = (0..20_000)
        .find_map(|_| {
            let header = mara.header(&sealed(&mara));
            let mut twin = header.clone();
            let Way::Rsa { key, .. } = &mut twin.way else {
                unreachable!()
            };
            (key[0] == 0).then(|| key.remove(0))?;
            Some((header, twin))
        })
        .unwrap();
    same(&mara, &header, &twin);
    // The other point with the same distance from the axis gives the same shared key; so does the shorter way to
    // write either.
    let header = pia.header(&sealed(&pia));
    let Way::Curve { point, .. } = &header.way else {
        unreachable!()
    };
    let (x, y) = (&point[1..33], &point[33..]);
    let group = openssl::ec::EcGroup::from_curve_name(openssl::nid::Nid::X9_62_PRIME256V1).unwrap();
    let mut numbers = openssl::bn::BigNumContext::new().unwrap();
    let mut prime = openssl::bn::BigNum::new().unwrap();
    let (mut a, mut b) = (
        openssl::bn::BigNum::new().unwrap(),
        openssl::bn::BigNum::new().unwrap(),
    );
    group
        .components_gfp(&mut prime, &mut a, &mut b, &mut numbers)
        .unwrap();
    let other = &prime - &openssl::bn::BigNum::from_slice(y).unwrap();
    let other = other.to_vec_padded(32).unwrap();
    for other in [
        [&[4], x, &other].concat(),
        [&[2], x].concat(),
        [&[3], x].concat(),
    ] {
        let mut twin = header.clone();
        let Way::Curve { point, .. } = &mut twin.way else {
            unreachable!()
        };
        *point = other;
        same(&pia, &header, &twin);
    }
    // Two names for what is the same on this curve.
    let mut twin = header.clone();
    let Way::Curve { agreement, .. } = &mut twin.way else {
        unreachable!()
    };
    agreement.cofactor ^= true;
    same(&pia, &header, &twin);
}

#[test]
fn a_key_encrypted_with_two_hashes_is_read_with_both() {
    // The label's hash and the mask's need not be the same.
    let mara = Person::rsa("Mara");
    let message = encrypt(b"text", &[to(&mara, true)], Cipher::Aes256Gcm).unwrap();
    let mut header = mara.header(&message);
    let key = key_in(&mara.private().unlock(&header).unwrap(), 32).unwrap();
    for (hash, mask, label_md, mask_md) in [
        (Hash::Sha256, Hash::Sha1, Md::sha256(), Md::sha1()),
        (Hash::Sha1, Hash::Sha1, Md::sha1(), Md::sha1()),
        (Hash::Sha512, Hash::Sha256, Md::sha512(), Md::sha256()),
    ] {
        let mut context = PkeyCtx::new(&mara.key).unwrap();
        context.encrypt_init().unwrap();
        context.set_rsa_padding(Padding::PKCS1_OAEP).unwrap();
        context.set_rsa_oaep_md(label_md).unwrap();
        context.set_rsa_mgf1_md(mask_md).unwrap();
        let mut encrypted = vec![];
        context.encrypt_to_vec(&key, &mut encrypted).unwrap();
        header.way = Way::Rsa {
            padding: my_mail_cms_envelope::Padding::Oaep { hash, mask },
            key: encrypted,
        };
        let ticket = mara.private().unlock(&header).unwrap();
        assert_eq!(
            open_with(&ticket, &message).unwrap(),
            b"text",
            "{hash:?} {mask:?}"
        );
    }
}

#[test]
fn a_key_opens_with_its_passphrase_alone() {
    let mara = Person::rsa("Mara");
    let long = [b'x'; 5000];
    // One that does not fit is a wrong one, not an empty one.
    let cipher = openssl::symm::Cipher::aes_256_cbc();
    let empty = mara
        .key
        .private_key_to_pkcs8_passphrase(cipher, b"")
        .unwrap();
    assert!(PrivateKey::read(&empty, b"").is_ok());
    assert!(matches!(PrivateKey::read(&empty, &long), Err(Error::Key)));
    let cut = &PASSPHRASE[..PASSPHRASE.len() - 1];
    for wrong in [&b""[..], b"wrong", cut, &long] {
        let result = PrivateKey::read(mara.encrypted(), wrong);
        assert!(matches!(result, Err(Error::Key)));
    }
    let open = mara.key.private_key_to_pkcs8().unwrap();
    for no_key in [&open[..], b"", b"rubbish", &mara.der] {
        let result = PrivateKey::read(no_key, PASSPHRASE);
        assert!(matches!(result, Err(Error::Key)));
    }
    assert!(mara.private().is_rsa());
    assert_eq!(format!("{:?}", mara.private()), "PrivateKey(..)");
}

#[test]
fn a_signed_message_is_no_encrypted_one() {
    let mara = Person::rsa("Mara");
    let signed = mara
        .private()
        .sign(
            b"text",
            &mara.certificate(),
            &[],
            my_mail_openssl_cms::Digest::Sha256,
        )
        .unwrap();
    assert_eq!(Envelope::read(&signed).unwrap_err(), Refused::NotEncrypted);
}

#[test]
fn a_key_that_takes_too_long_to_open_is_refused_at_once() {
    let mara = Person::rsa("Mara");
    let file = mara.encrypted();
    let at = file
        .windows(4)
        .position(|part| part == [2, 2, 8, 0])
        .unwrap();
    // As many rounds as fit into the same two bytes are fine.
    let mut more = file.to_vec();
    more[at + 2] = 0x7f;
    assert!(matches!(
        PrivateKey::read(&more, PASSPHRASE),
        Err(Error::Key)
    ));
    let since = std::time::Instant::now();
    let endless = with_rounds(file, 0x7fff_ffff);
    assert!(matches!(
        PrivateKey::read(&endless, PASSPHRASE),
        Err(Error::Key)
    ));
    assert!(since.elapsed() < std::time::Duration::from_secs(1));
}

/// The same key file, saying another number of rounds.
fn with_rounds(file: &[u8], rounds: u32) -> Vec<u8> {
    fn value(tag: u8, body: &[u8]) -> Vec<u8> {
        let length = u16::try_from(body.len()).unwrap().to_be_bytes();
        [&[tag, 0x82][..], &length, body].concat()
    }
    fn rewrite(mut bytes: &[u8], rounds: u32) -> Vec<u8> {
        let mut all = Vec::new();
        while let [tag, first, ..] = *bytes {
            let head = if first < 0x80 {
                2
            } else {
                2 + usize::from(first & 0x7f)
            };
            let long = bytes[2..head]
                .iter()
                .fold(0, |sum, digit| sum << 8 | usize::from(*digit));
            let length = if first < 0x80 {
                usize::from(first)
            } else {
                long
            };
            let (one, rest) = bytes.split_at(head + length);
            all.extend(match (tag, &one[head..]) {
                (0x30, body) => value(tag, &rewrite(body, rounds)),
                (2, [8, 0]) => value(tag, &rounds.to_be_bytes()),
                (_, body) => value(tag, body),
            });
            bytes = rest;
        }
        all
    }
    rewrite(file, rounds)
}
