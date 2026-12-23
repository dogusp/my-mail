//! Signed messages that no program of ours can make, put together by hand and signed rightly with a real key.
#![allow(clippy::unwrap_used)]

mod common;

use std::time::{Duration, Instant};

use common::Person;
use my_mail_openssl_cms::{Content, Digest, Error, State, check};
use openssl::hash::{MessageDigest, hash};
use openssl::rsa::Padding;
use openssl::sign::Verifier;
use openssl::x509::X509;

/// The names, each with its tag and length.
const SIGNED: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 2];
const DATA: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1];
const TIMESTAMP: &[u8] = &[6, 11, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 16, 1, 4];
const CONTENT_TYPE: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 3];
const MESSAGE_DIGEST: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 4];
const RSA: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1];
const PSS: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 10];
const DSA: &[u8] = &[6, 7, 0x2a, 0x86, 0x48, 0xce, 0x38, 4, 3];
const SHA256: &[u8] = &[6, 9, 0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 1];
const SHA1: &[u8] = &[6, 5, 0x2b, 0x0e, 3, 2, 0x1a];
const MD5: &[u8] = &[6, 8, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 2, 5];
const RIPEMD160: &[u8] = &[6, 5, 0x2b, 0x24, 3, 2, 1];
const SHA1_WITH_RSA: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 5];
const MD5_WITH_RSA: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 4];
const SHA256_WITH_RSA: &[u8] = &[6, 9, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 11];

fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let digits = body.len().to_be_bytes();
    let from = digits.iter().position(|digit| *digit != 0).unwrap_or(7);
    let mut all = vec![tag];
    if body.len() >= 0x80 {
        all.push(0x80 | u8::try_from(8 - from).unwrap());
    }
    all.extend_from_slice(&digits[from..]);
    all.extend_from_slice(&body);
    all
}

fn algorithm(name: &[u8]) -> Vec<u8> {
    der(0x30, &[name, &[5, 0]])
}

fn attribute(name: &[u8], values: &[&[u8]]) -> Vec<u8> {
    der(0x30, &[name, &der(0x31, values)])
}

/// A message, everything about it to be changed.
struct Hand<'a> {
    person: &'a Person,
    text: &'a [u8],
    kind: &'a [u8],
    digest: (MessageDigest, &'a [u8]),
    /// As it is written: not always the right one.
    digest_written: &'a [u8],
    way: &'a [u8],
    /// `None` signs the content itself.
    attributes: Option<Vec<Vec<u8>>>,
    digests: Vec<u8>,
    certificates: Vec<u8>,
    signers: usize,
}

impl<'a> Hand<'a> {
    fn new(person: &'a Person, text: &'a [u8]) -> Self {
        Self {
            person,
            text,
            kind: DATA,
            digest: (MessageDigest::sha256(), SHA256),
            digest_written: SHA256,
            way: RSA,
            attributes: Some(vec![
                attribute(CONTENT_TYPE, &[DATA]),
                attribute(MESSAGE_DIGEST, &[&hashed(MessageDigest::sha256(), text)]),
            ]),
            digests: algorithm(SHA256),
            certificates: person.der.clone(),
            signers: 1,
        }
    }

    /// The signature itself. Without OpenSSL's own function, which some systems forbid old hashes.
    fn signature(&self, bytes: &[u8]) -> Vec<u8> {
        let (digest, name) = self.digest;
        let named = der(0x30, &[&algorithm(name), &hashed(digest, bytes)]);
        let rsa = self.person.key.rsa().unwrap();
        let mut signature = vec![0; rsa.size().try_into().unwrap()];
        rsa.private_encrypt(&named, &mut signature, Padding::PKCS1)
            .unwrap();
        signature
    }

    fn write(&self, inside: bool) -> Vec<u8> {
        let certificate = X509::from_der(&self.person.der).unwrap();
        let number = certificate.serial_number().to_bn().unwrap().to_vec();
        let number = der(2, &[&[0][usize::from(number[0] < 0x80)..], &number]);
        let name = certificate.issuer_name().to_der().unwrap();
        let (attributes, signed) = match &self.attributes {
            None => (vec![], self.text.to_vec()),
            Some(all) => (der(0xa0, &[&all.concat()]), der(0x31, &[&all.concat()])),
        };
        let entry = der(
            0x30,
            &[
                &[2, 1, 1],
                &der(0x30, &[&name, &number]),
                &algorithm(self.digest_written),
                &attributes,
                &algorithm(self.way),
                &der(4, &[&self.signature(&signed)]),
            ],
        );
        let content = if inside {
            der(0xa0, &[&der(4, &[self.text])])
        } else {
            vec![]
        };
        let all = der(
            0x30,
            &[
                &[2, 1, 1],
                &der(0x31, &[&self.digests]),
                &der(0x30, &[self.kind, &content]),
                &der(0xa0, &[&self.certificates]),
                &der(0x31, &[&entry.repeat(self.signers)]),
            ],
        );
        der(0x30, &[SIGNED, &der(0xa0, &[&all])])
    }

    /// What comes out, the same with the content inside and beside.
    fn check(&self) -> Result<Vec<(State, Option<Digest>, bool)>, Error> {
        let [inside, beside] = [(true, Content::Inside), (false, Content::Beside(self.text))].map(
            |(inside, content)| {
                check(&self.write(inside), content, &[]).map(|checked| {
                    let signers = checked.signers.iter();
                    signers
                        .map(|one| (one.state, one.digest, one.is_bare))
                        .collect::<Vec<_>>()
                })
            },
        );
        assert_eq!(format!("{inside:?}"), format!("{beside:?}"));
        inside
    }
}

fn hashed(digest: MessageDigest, bytes: &[u8]) -> Vec<u8> {
    der(4, &[&hash(digest, bytes).unwrap()])
}

const RIGHT: (State, Option<Digest>, bool) = (State::Fits, Some(Digest::Sha256), false);

#[test]
fn old_hashes_are_named_by_every_name_they_have() {
    let mara = Person::rsa("Mara");
    let (md5, sha1, sha256) = (
        MessageDigest::md5(),
        MessageDigest::sha1(),
        MessageDigest::sha256(),
    );
    for (digest, name, written, expected) in [
        (md5, MD5, MD5, Digest::Md5),
        (md5, MD5, MD5_WITH_RSA, Digest::Md5),
        (sha1, SHA1, SHA1, Digest::Sha1),
        (sha1, SHA1, SHA1_WITH_RSA, Digest::Sha1),
        (sha256, SHA256, SHA256, Digest::Sha256),
        (sha256, SHA256, SHA256_WITH_RSA, Digest::Sha256),
    ] {
        for bare in [false, true] {
            let mut hand = Hand::new(&mara, b"text");
            hand.digest = (digest, name);
            hand.digest_written = written;
            hand.digests = algorithm(written);
            hand.attributes = (!bare).then(|| {
                vec![
                    attribute(CONTENT_TYPE, &[DATA]),
                    attribute(MESSAGE_DIGEST, &[&hashed(digest, b"text")]),
                ]
            });
            // Some systems forbid their library SHA-1 in signatures (Fedora does), and OpenSSL 4 knows no hash by
            // the name of a signature. Ours does both.
            let state = if name != written && openssl::version::number() >= 0x4000_0000 {
                State::Unsupported
            } else if Verifier::new(digest, &mara.key).is_ok() {
                State::Fits
            } else {
                assert_eq!(expected, Digest::Sha1);
                State::Wrong
            };
            assert_eq!(hand.check().unwrap(), [(state, Some(expected), bare)]);
        }
    }
}

#[test]
fn what_my_mail_does_not_know_never_fits() {
    let mara = Person::rsa("Mara");
    let mut hand = Hand::new(&mara, b"text");
    hand.digest = (MessageDigest::ripemd160(), RIPEMD160);
    hand.digest_written = RIPEMD160;
    hand.digests = algorithm(RIPEMD160);
    hand.attributes = None;
    assert_eq!(hand.check().unwrap(), [(State::Unsupported, None, true)]);
    // One that not even OpenSSL knows, in the list or for the signature: the text is there all the same.
    for only_in_the_list in [true, false] {
        let mut hand = Hand::new(&mara, b"text");
        hand.digests = [algorithm(SHA256), algorithm(TIMESTAMP)].concat();
        if !only_in_the_list {
            hand.digest_written = TIMESTAMP;
        }
        let checked = check(&hand.write(true), Content::Inside, &[]).unwrap();
        assert_eq!(checked.content.unwrap(), b"text");
        assert_eq!(checked.signers[0].state, State::Unsupported);
    }
    let mut hand = Hand::new(&mara, b"text");
    hand.way = DSA;
    assert_eq!(
        hand.check().unwrap(),
        [(State::Unsupported, Some(Digest::Sha256), false)]
    );
    // Known, but not how this one was made.
    hand.way = PSS;
    assert_eq!(
        hand.check().unwrap(),
        [(State::Wrong, Some(Digest::Sha256), false)]
    );
}

#[test]
fn only_a_signature_over_mail_is_one() {
    let mara = Person::rsa("Mara");
    assert_eq!(Hand::new(&mara, b"text").check().unwrap(), [RIGHT]);
    // A timestamp, signed by somebody whose key we may well trust.
    let mut token = Hand::new(&mara, b"text");
    let digest = attribute(MESSAGE_DIGEST, &[&hashed(MessageDigest::sha256(), b"text")]);
    token.attributes = Some(vec![attribute(CONTENT_TYPE, &[TIMESTAMP]), digest.clone()]);
    token.kind = TIMESTAMP;
    assert!(matches!(token.check(), Err(Error::NotMail)));
    // The same called mail, and other lists that do not say once each what they have to.
    token.kind = DATA;
    let data = attribute(CONTENT_TYPE, &[DATA]);
    for attributes in [
        token.attributes.clone().unwrap(),
        vec![digest.clone()],
        vec![data.clone()],
        vec![data.clone(), data.clone(), digest.clone()],
        vec![attribute(CONTENT_TYPE, &[DATA, TIMESTAMP]), digest.clone()],
        vec![data.clone(), digest.clone(), digest.clone()],
        vec![],
    ] {
        token.attributes = Some(attributes);
        let result = token.check().unwrap();
        assert_eq!(result, [(State::Wrong, Some(Digest::Sha256), false)]);
    }
    // Mail in name, a timestamp in its attributes' place.
    token.attributes = Some(vec![data, digest]);
    token.kind = TIMESTAMP;
    assert!(matches!(token.check(), Err(Error::NotMail)));
}

#[test]
fn the_attributes_of_a_signature_are_not_a_message() {
    let mara = Person::rsa("Mara");
    let attributes = Hand::new(&mara, b"the real text").attributes.unwrap();
    // What Mara really signed, taken out and passed on as if it were what she wrote.
    let taken = der(0x31, &[&attributes.concat()]);
    let mut replayed = Hand::new(&mara, &taken);
    replayed.attributes = None;
    let result = replayed.check().unwrap();
    assert_eq!(result, [(State::Wrong, Some(Digest::Sha256), true)]);
    // Text that only begins with the same byte is text.
    let mut text = Hand::new(&mara, b"1st of May");
    text.attributes = None;
    let result = text.check().unwrap();
    assert_eq!(result, [(State::Fits, Some(Digest::Sha256), true)]);
    // And under attributes of its own it is only a strange file.
    assert_eq!(Hand::new(&mara, &taken).check().unwrap(), [RIGHT]);
}

#[test]
fn more_than_mail_has_is_refused_before_anything_is_computed() {
    let mara = Person::rsa("Mara");
    for (digests, certificates, signers, fine) in [
        (8, 100, 32, true),
        (9, 1, 1, false),
        (1, 101, 1, false),
        (1, 1, 33, false),
        (50_000, 1, 1, false),
    ] {
        let mut hand = Hand::new(&mara, b"text");
        hand.digests = algorithm(SHA256).repeat(digests);
        hand.certificates = mara.der.repeat(certificates);
        hand.signers = signers;
        let since = Instant::now();
        match hand.check() {
            Ok(result) => assert!(fine && result == vec![RIGHT; signers]),
            Err(Error::TooLarge) => assert!(!fine),
            other => unreachable!("{other:?}"),
        }
        assert!(since.elapsed() < Duration::from_secs(5));
    }
    let mut hand = Hand::new(&mara, b"text");
    let large = attribute(TIMESTAMP, &[&der(4, &[&vec![0; 64 * 1024]])]);
    hand.attributes.as_mut().unwrap().push(large);
    assert!(matches!(hand.check(), Err(Error::TooLarge)));
    let mut hand = Hand::new(&mara, b"text");
    hand.certificates = der(0x30, &[&vec![0; 64 * 1024]]);
    assert!(matches!(hand.check(), Err(Error::TooLarge)));
}
