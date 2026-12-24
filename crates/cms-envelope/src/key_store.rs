//! Files with private keys and their certificates, `.p12` or `.pfx` (PKCS #12, RFC 7292), as far as they can be read
//! without computing.
//!
//! Such a file is a list of parts, most of them encrypted, and each part is a list of keys and certificates, of which
//! the keys may be encrypted once more. How often a passphrase is hashed stands in each of these places, and whoever
//! made the file chose it.

use crate::Refused;
use crate::der::{
    CONSTRUCTED, Element, INTEGER, OCTETS, OID, Reader, SEQUENCE, context, is_strict,
    plain_context, write,
};
use crate::key_file::{PBKDF2, check_derivation, check_way, rounds};

/// The largest file.
const FILE: usize = 5 * 1024 * 1024;
/// The most parts of a file, and the most keys and certificates in a list.
const PARTS: usize = 100;
const BAGS: usize = 1000;
/// How deep lists may lie in each other, and pieces of one value.
const DEPTH: u8 = 4;

const DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1];
const ENCRYPTED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 6];
/// What is in a list, and the ways to encrypt from before PBES2: which one, is one more number.
const BAG: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 10, 1];
const OLD_WAY: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 1];
const X509: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 22, 1];
/// The seal of files made by the newest programs. It says its rounds in a place of its own.
const PBMAC1: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 14];

/// A file with keys, taken apart. Nothing in it is opened yet, and nothing says that it is good.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyStore {
    /// The file written anew, for the library that checks its seal. `None` if it has no seal: then a wrong passphrase is
    /// only seen when nothing comes out.
    pub sealed: Option<Vec<u8>>,
    /// How often the passphrase is hashed to check the seal.
    pub seal_rounds: u32,
    /// Its parts.
    pub parts: Vec<Part>,
}

/// One part of a [`KeyStore`].
#[derive(Clone, PartialEq, Eq)]
pub enum Part {
    /// In the open: a list, for [`bags`].
    Open(Vec<u8>),
    /// Encrypted. Opened, it is a list too.
    Locked(Protected),
}

/// Something under a passphrase.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Protected {
    /// In what way (`AlgorithmIdentifier`, DER), one that OpenSSL knows.
    pub way: Vec<u8>,
    /// What is encrypted.
    pub content: Vec<u8>,
    /// How often the passphrase is hashed.
    pub rounds: u32,
    /// Windows made it long ago, with RC2, for which OpenSSL needs its module of old ciphers.
    pub is_old: bool,
}

/// Something in a list.
#[derive(Clone, PartialEq, Eq)]
pub enum Bag<'a> {
    /// A private key in the open (PKCS #8).
    Key(&'a [u8]),
    /// One under the passphrase.
    Locked(Protected),
    /// A certificate.
    Certificate(Vec<u8>),
}

impl KeyStore {
    /// Takes a file apart.
    ///
    /// # Errors
    /// [`Refused::Damaged`]; [`Refused::TooLarge`] also when trying the passphrase would take far too long; and
    /// [`Refused::Unsupported`] for a file that is protected with a certificate, or in a way nobody uses any more.
    pub fn read(file: &[u8]) -> Result<Self, Refused> {
        if file.len() > FILE {
            return Err(Refused::TooLarge);
        }
        let mut reader = Reader::new(file);
        let mut outer = reader.expect(SEQUENCE)?.inside();
        reader.end()?;
        if outer.expect(INTEGER)?.body != [3] {
            return Err(Refused::Unsupported);
        }
        let content = data(outer.expect(SEQUENCE)?)?;
        let mut seal_rounds = 0;
        let sealed = match outer.maybe(SEQUENCE)? {
            None => None,
            Some(seal) => {
                seal_rounds = rounds_of_seal(seal)?;
                let inside = write(context(0), &[&write(OCTETS, &[&content])]);
                let info = write(SEQUENCE, &[&write(OID, &[DATA]), &inside]);
                let whole = [&write(INTEGER, &[&[3]])[..], &info, seal.whole];
                Some(write(SEQUENCE, &whole))
            }
        };
        outer.end()?;
        let mut reader = Reader::new(&content);
        let mut list = reader.expect(SEQUENCE)?.inside();
        reader.end()?;
        let mut parts = Vec::new();
        while let Some(info) = list.next()? {
            if parts.len() == PARTS {
                return Err(Refused::TooLarge);
            }
            parts.push(part(info)?);
        }
        Ok(Self {
            sealed,
            seal_rounds,
            parts,
        })
    }
}

/// The keys and certificates in an opened part, with those of lists in it. What else can lie there is passed over.
///
/// # Errors
/// As for [`KeyStore::read`]. A key that is encrypted in a way nobody uses is an error, not left out: its owner would
/// miss it.
pub fn bags(list: &[u8]) -> Result<Vec<Bag<'_>>, Refused> {
    let mut found = Vec::new();
    let mut reader = Reader::new(list);
    let list = reader.expect(SEQUENCE)?;
    reader.end()?;
    collect(list, DEPTH, &mut found)?;
    Ok(found)
}

fn collect<'a>(list: Element<'a>, depth: u8, found: &mut Vec<Bag<'a>>) -> Result<(), Refused> {
    let depth = depth.checked_sub(1).ok_or(Refused::TooLarge)?;
    let mut list = list.inside();
    while let Some(bag) = list.next()? {
        let mut bag = Some(bag)
            .filter(|bag| bag.is(SEQUENCE))
            .ok_or(Refused::Damaged)?
            .inside();
        let kind = bag.expect(OID)?.body;
        let mut value = bag.expect(context(0))?.inside();
        match kind.strip_prefix(BAG) {
            Some([1]) => found.push(Bag::Key(value.expect(SEQUENCE)?.whole)),
            Some([2]) => {
                let mut key = value.expect(SEQUENCE)?.inside();
                let way = key.expect(SEQUENCE)?;
                found.push(Bag::Locked(protected(way, octets(key.next()?, OCTETS)?)?));
                key.end()?;
            }
            Some([3]) => {
                let mut certificate = value.expect(SEQUENCE)?.inside();
                if certificate.expect(OID)?.body == X509 {
                    let mut inside = certificate.expect(context(0))?.inside();
                    found.push(Bag::Certificate(octets(inside.next()?, OCTETS)?));
                    inside.end()?;
                }
            }
            Some([6]) => collect(value.expect(SEQUENCE)?, depth, found)?,
            // Lists of what was taken back, passwords, and what nobody has named.
            _ => {}
        }
        if found.len() > BAGS {
            return Err(Refused::TooLarge);
        }
    }
    Ok(())
}

/// What kind of key it is, as its number is written: `1.2.840.113549.1.1.1`. `None` if that cannot be read.
#[must_use]
pub fn private_key_kind(key: &[u8]) -> Option<String> {
    let mut key = Reader::new(key).expect(SEQUENCE).ok()?.inside();
    key.expect(INTEGER).ok()?;
    let kind = key.expect(SEQUENCE).ok()?.inside().expect(OID).ok()?.body;
    let (mut numbers, mut number) = (Vec::new(), 0_u64);
    for byte in kind {
        number = number.checked_mul(128)? + u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            if numbers.is_empty() {
                let first = (number / 40).min(2);
                numbers.push(first);
                number -= first * 40;
            }
            numbers.push(number);
            number = 0;
        }
    }
    let is_whole = kind.last().is_some_and(|last| last & 0x80 == 0) && kind.len() <= 64;
    let numbers: Vec<_> = numbers.iter().map(u64::to_string).collect();
    is_whole.then(|| numbers.join("."))
}

/// What is in a `ContentInfo` that is in the open.
fn data(info: Element<'_>) -> Result<Vec<u8>, Refused> {
    let mut info = info.inside();
    if info.expect(OID)?.body != DATA {
        // Signed, or encrypted for a certificate: no program that people have makes such a file.
        return Err(Refused::Unsupported);
    }
    let mut inside = info.expect(context(0))?.inside();
    info.end()?;
    let content = octets(inside.next()?, OCTETS)?;
    inside.end()?;
    Ok(content)
}

fn part(info: Element<'_>) -> Result<Part, Refused> {
    if !info.is(SEQUENCE) {
        return Err(Refused::Damaged);
    }
    let mut encrypted = info.inside();
    if encrypted.expect(OID)?.body != ENCRYPTED {
        return data(info).map(Part::Open);
    }
    let mut outer = encrypted.expect(context(0))?.inside();
    let mut value = outer.expect(SEQUENCE)?.inside();
    outer.end()?;
    value.expect(INTEGER)?;
    let mut content = value.expect(SEQUENCE)?.inside();
    if content.expect(OID)?.body != DATA {
        return Err(Refused::Unsupported);
    }
    let way = content.expect(SEQUENCE)?;
    let bytes = octets(content.next()?, plain_context(0))?;
    content.end()?;
    protected(way, bytes).map(Part::Locked)
}

/// The bytes of a value that may come in pieces, with `tag` for one that does not.
fn octets(value: Option<Element<'_>>, tag: u8) -> Result<Vec<u8>, Refused> {
    fn add(value: Element<'_>, tag: u8, depth: u8, out: &mut Vec<u8>) -> Result<(), Refused> {
        if value.is(tag) {
            out.extend_from_slice(value.body);
            return Ok(());
        }
        let depth = depth.checked_sub(1).ok_or(Refused::Damaged)?;
        if !value.is(tag | CONSTRUCTED) {
            return Err(Refused::Damaged);
        }
        let mut pieces = value.inside();
        while let Some(piece) = pieces.next()? {
            add(piece, OCTETS, depth, out)?;
        }
        Ok(())
    }
    let mut out = Vec::new();
    add(value.ok_or(Refused::Damaged)?, tag, DEPTH, &mut out)?;
    Ok(out)
}

fn protected(way: Element<'_>, content: Vec<u8>) -> Result<Protected, Refused> {
    let mut inside = way.inside();
    let old = inside.expect(OID)?.body.strip_prefix(OLD_WAY);
    let (rounds, is_old) = match old {
        // Triple DES with a long and a short key, and RC2 with a long and a short key. RC4 is gone from OpenSSL.
        Some([kind @ 3..=6]) => {
            let mut values = inside.expect(SEQUENCE)?.inside();
            values.expect(OCTETS)?;
            let rounds = rounds(values.expect(INTEGER)?)?;
            values.end()?;
            inside.end()?;
            (rounds, *kind >= 5)
        }
        Some(_) => return Err(Refused::Unsupported),
        None => (check_way(way.inside())?, false),
    };
    if !is_strict(way.whole, 9) {
        return Err(Refused::Damaged);
    }
    Ok(Protected {
        way: way.whole.to_vec(),
        content,
        rounds,
        is_old,
    })
}

/// How long checking the seal takes, in rounds.
fn rounds_of_seal(seal: Element<'_>) -> Result<u32, Refused> {
    // There is one in any case, and it can be named in two places.
    let mut sum = 1_u32;
    let mut inside = seal.inside();
    let mut digest = inside.expect(SEQUENCE)?.inside();
    let mut way = digest.expect(SEQUENCE)?.inside();
    if way.expect(OID)?.body == PBMAC1 {
        let mut values = way.expect(SEQUENCE)?.inside();
        let mut derivation = values.expect(SEQUENCE)?.inside();
        if derivation.expect(OID)?.body != PBKDF2 {
            return Err(Refused::Unsupported);
        }
        sum = sum.saturating_add(check_derivation(derivation)?);
    }
    digest.expect(OCTETS)?;
    digest.end()?;
    inside.expect(OCTETS)?;
    if let Some(number) = inside.maybe(INTEGER)? {
        sum = sum.saturating_add(rounds(number)?);
    }
    inside.end()?;
    if is_strict(seal.whole, 9) {
        Ok(sum)
    } else {
        Err(Refused::Damaged)
    }
}
