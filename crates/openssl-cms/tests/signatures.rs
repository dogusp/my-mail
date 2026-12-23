//! Signing, and checking what others signed, right and wrong.
#![allow(clippy::unwrap_used)]

mod common;

use common::{Person, text};
use my_mail_cms_envelope::Cipher;
use my_mail_openssl_cms::{Content, Digest, Error, KeyKind, State, Unfit, check};
use openssl::cms::{CMSOptions, CmsContentInfo};
use openssl::pkey::Private;
use openssl::stack::Stack;
use openssl::x509::X509;
use openssl::x509::extension::{ExtendedKeyUsage, KeyUsage};

fn states(message: &[u8], content: Content<'_>) -> Vec<State> {
    let checked = check(message, content, &[]).unwrap();
    checked.signers.iter().map(|one| one.state).collect()
}

/// Signed by OpenSSL's own function, with the content inside unless it is told otherwise.
fn by_openssl(person: &Person, content: &[u8], options: CMSOptions) -> Vec<u8> {
    let certificate = X509::from_der(&person.der).unwrap();
    CmsContentInfo::sign(
        Some(&certificate),
        Some(&person.key),
        None,
        Some(content),
        options | CMSOptions::BINARY,
    )
    .unwrap()
    .to_der()
    .unwrap()
}

#[test]
fn a_signature_fits_its_content_and_no_other() {
    let above = Person::rsa("Above");
    for (person, kind, bits) in [
        (Person::rsa("Mara"), KeyKind::Rsa, 2048),
        (Person::curve("Pia", "P-256"), KeyKind::Curve, 256),
        (Person::curve("Raul", "P-384"), KeyKind::Curve, 384),
    ] {
        for digest in [Digest::Sha256, Digest::Sha384, Digest::Sha512] {
            let text = text(200_000);
            let before = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs()
                .cast_signed();
            let signature = person
                .private()
                .sign(&text, &person.certificate(), &[above.certificate()], digest)
                .unwrap();
            let checked = check(&signature, Content::Beside(&text), &[]).unwrap();
            assert_eq!(checked.content, None);
            assert_eq!(checked.certificates.len(), 2);
            let [signer] = &checked.signers[..] else {
                unreachable!()
            };
            assert_eq!(signer.state, State::Fits);
            assert_eq!(signer.key, Some((kind, bits)));
            assert_eq!(signer.digest, Some(digest));
            assert!(!signer.is_bare);
            let der = signer.certificate.as_ref().unwrap().to_der().unwrap();
            assert_eq!(der, person.der);
            assert!((before..before + 10).contains(&signer.claimed_time.unwrap()));
            assert_eq!(
                signer.capabilities.ciphers,
                [
                    Cipher::Aes256Gcm,
                    Cipher::Aes128Gcm,
                    Cipher::Aes256Cbc,
                    Cipher::Aes128Cbc
                ]
            );

            let mut other = text.clone();
            other[100_000] ^= 1;
            assert_eq!(
                states(&signature, Content::Beside(&other)),
                [State::OtherContent]
            );
            assert_eq!(
                states(&signature, Content::Beside(b"")),
                [State::OtherContent]
            );
        }
    }
}

#[test]
fn nobody_signs_with_a_weak_hash_or_for_somebody_else() {
    let (mara, pia) = (Person::rsa("Mara"), Person::curve("Pia", "P-256"));
    for digest in [Digest::Md5, Digest::Sha1, Digest::Sha224] {
        let result = mara
            .private()
            .sign(b"text", &mara.certificate(), &[], digest);
        assert!(matches!(result, Err(Error::Unusable)));
    }
    let result = mara
        .private()
        .sign(b"text", &pia.certificate(), &[], Digest::Sha256);
    assert!(matches!(result, Err(Error::Unusable)));
    // Nor with a certificate that is for something else.
    let encrypts = KeyUsage::new().key_encipherment().build().unwrap();
    let web = ExtendedKeyUsage::new().server_auth().build().unwrap();
    for (extension, expected) in [(encrypts, Unfit::NotForThis), (web, Unfit::NotForMail)] {
        let one = Person::with(&mara.key, "Paul", mara.key.clone(), (0, 1), vec![extension]);
        let result = one
            .private()
            .sign(b"text", &one.certificate(), &[], Digest::Sha256);
        assert!(matches!(result, Err(Error::Signer(why)) if why == expected));
    }
}

#[test]
fn what_is_inside_comes_out_and_is_checked_as_openssl_checks_it() {
    let mara = Person::rsa("Mara");
    for options in [
        CMSOptions::empty(),
        // The hash of the content is signed directly.
        CMSOptions::NOATTR,
    ] {
        for length in [1, 70_000] {
            let text = text(length);
            let good = by_openssl(&mara, &text, options);
            let checked = check(&good, Content::Inside, &[]).unwrap();
            assert_eq!(checked.content.as_deref(), Some(&text[..]));
            assert_eq!(checked.signers[0].state, State::Fits);
            assert_eq!(checked.signers[0].is_bare, !options.is_empty());
            assert_eq!(
                checked.signers[0].claimed_time.is_some(),
                options.is_empty()
            );

            // Every kind of damage: OpenSSL's own verdict and ours are the same, or ours is stricter.
            let step = good.len() / 60 + 1;
            for at in (0..good.len()).step_by(step) {
                let mut bad = good.clone();
                bad[at] ^= 0x20;
                let theirs = CmsContentInfo::from_der(&bad).is_ok_and(|mut message| {
                    message
                        .verify(
                            None,
                            None,
                            None,
                            None,
                            CMSOptions::BINARY | CMSOptions::NO_SIGNER_CERT_VERIFY,
                        )
                        .is_ok()
                });
                let ours = check(&bad, Content::Inside, &[]);
                let fits = ours.as_ref().is_ok_and(|checked| {
                    checked.signers.iter().all(|one| one.state == State::Fits)
                });
                // Never more lenient; and what is stricter is our reader's refusal, not a false verdict.
                let refused = matches!(ours, Err(Error::NotMail | Error::Damaged));
                assert!(
                    fits == theirs || refused,
                    "byte {at} of {}: {ours:?}",
                    good.len()
                );
            }
        }
    }
}

#[test]
fn every_signature_is_judged_by_itself() {
    let (mara, pia) = (Person::rsa("Mara"), Person::curve("Pia", "P-256"));
    let text = text(1000);
    let one = by_openssl(&mara, &text, CMSOptions::DETACHED);
    let two = two_signers(&one, &pia, &text);
    assert_eq!(
        states(&two, Content::Beside(&text)),
        [State::Fits, State::Fits]
    );
    // The last bytes are those of one signature. It does not take the other down with it.
    let mut bad = two.clone();
    *bad.last_mut().unwrap() ^= 1;
    let mut found = states(&bad, Content::Beside(&text));
    found.sort_by_key(|state| *state != State::Fits);
    assert_eq!(found, [State::Fits, State::Wrong]);
}

/// Puts a second signature into a message with OpenSSL's own parts.
fn two_signers(message: &[u8], person: &Person, text: &[u8]) -> Vec<u8> {
    // Both are messages with one signature; the lists of hashes, certificates and signatures are put together.
    let other = by_openssl(person, text, CMSOptions::DETACHED);
    let (a, b) = (parts(message), parts(&other));
    let set = |tag, one: &[u8], two: &[u8]| {
        let mut both = [one.to_vec(), two.to_vec()];
        both.sort();
        wrap(tag, &both.concat())
    };
    let signed = wrap(
        0x30,
        &[
            a[0].1.clone(),
            // The same hash in both.
            a[1].1.clone(),
            a[2].1.clone(),
            set(0xa0, &a[3].0, &b[3].0),
            set(0x31, &a[4].0, &b[4].0),
        ]
        .concat(),
    );
    wrap(0x30, &[SIGNED, &wrap(0xa0, &signed)].concat())
}

/// The name of a signed message.
const SIGNED: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x07, 0x02];

fn head(bytes: &[u8]) -> (usize, usize) {
    match bytes[1] {
        short @ 0..=0x7f => (2, usize::from(short)),
        long => {
            let count = usize::from(long & 0x7f);
            let length = bytes[2..2 + count]
                .iter()
                .fold(0, |sum, digit| sum << 8 | usize::from(*digit));
            (2 + count, length)
        }
    }
}

/// The five parts of a signed message, each without and with its head.
fn parts(message: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let [_, wrapped] = &split(&split(message)[0].0)[..] else {
        unreachable!()
    };
    split(&split(&wrapped.0)[0].0)
}

/// What stands one after the other in here, each without and with its head.
fn split(bytes: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut rest = bytes;
    let mut found = Vec::new();
    while !rest.is_empty() {
        let (from, length) = head(rest);
        let (one, others) = rest.split_at(from + length);
        found.push((one[from..].to_vec(), one.to_vec()));
        rest = others;
    }
    found
}

fn wrap(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len()).unwrap().to_be_bytes();
    [&[tag, 0x84][..], &length, body].concat()
}

#[test]
fn a_missing_certificate_can_be_given() {
    let mara = Person::rsa("Mara");
    let message = by_openssl(&mara, b"text", CMSOptions::CMS_NOCERTS);
    let checked = check(&message, Content::Inside, &[]).unwrap();
    assert_eq!(checked.signers[0].state, State::NoCertificate);
    assert!(checked.signers[0].certificate.is_none() && checked.certificates.is_empty());
    let checked = check(&message, Content::Inside, &[mara.certificate()]).unwrap();
    assert_eq!(checked.signers[0].state, State::Fits);
    // Somebody else's changes nothing.
    let pia = Person::curve("Pia", "P-256").certificate();
    let checked = check(&message, Content::Inside, &[pia]).unwrap();
    assert_eq!(checked.signers[0].state, State::NoCertificate);
}

#[test]
fn what_is_no_signature_is_refused() {
    let mara = Person::rsa("Mara");
    let inside = by_openssl(&mara, b"text", CMSOptions::empty());
    let beside = by_openssl(&mara, b"text", CMSOptions::DETACHED);
    let nobody = CmsContentInfo::sign::<Private>(
        None,
        None,
        Some(&Stack::new().unwrap()),
        Some(b"text"),
        CMSOptions::BINARY,
    );
    let mut damaged = vec![Vec::new(), b"rubbish".to_vec(), beside[..50].to_vec()];
    damaged.extend(nobody.ok().and_then(|message| message.to_der().ok()));
    for message in &damaged {
        for content in [Content::Inside, Content::Beside(b"text")] {
            let result = check(message, content, &[]);
            assert!(matches!(result, Err(Error::Damaged)), "{result:?}");
        }
    }
    // The content in two places, or in none.
    for (message, content) in [
        (&inside, Content::Beside(b"text")),
        (&beside, Content::Inside),
    ] {
        let result = check(message, content, &[]);
        assert!(matches!(result, Err(Error::Damaged)));
    }
}
