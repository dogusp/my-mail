//! Files with keys in them.

use std::fmt;

use my_mail_confine::Secret;
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest as _, Sha256};
use zeroize::Zeroizing;

use super::armour::{self, Kind};
use super::packets::{
    self, PUBLIC_KEY, PUBLIC_SUBKEY, Packet, Packets, SECRET_KEY, SECRET_SUBKEY, SIGNATURE, TRUST,
    USER_ATTRIBUTE, USER_ID,
};
use super::{Refused, Subkey};
use crate::facts::Address;

/// The largest key file.
const FILE: usize = 5 * 1024 * 1024;
/// The most keys in a file.
const KEYS: usize = 1000;
/// The most signatures on one key. Whole floods of them were put on the keys of known people.
const SIGNATURES: usize = 1000;
/// The most names on one key.
const NAMES: usize = 100;
/// The most parts one key has below its first.
const PARTS: usize = 100;
/// The longest name.
const NAME: usize = 2048;

/// What names a key for certain: a hash over it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Fingerprint {
    /// Of a key of version 4, as nearly all are.
    V4([u8; 20]),
    /// Of a key of version 6.
    V6([u8; 32]),
}

impl Fingerprint {
    /// Its bytes.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::V4(bytes) => bytes,
            Self::V6(bytes) => bytes,
        }
    }

    /// The short name of the same key. **Not a proof of anything:** another key with the same one can be made.
    #[must_use]
    pub fn short(&self) -> [u8; 8] {
        let mut short = [0; 8];
        match self {
            Self::V4(bytes) => short.copy_from_slice(&bytes[12..]),
            Self::V6(bytes) => short.copy_from_slice(&bytes[..8]),
        }
        short
    }
}

/// In capital letters and without spaces, as other programs write it.
impl fmt::Display for Fingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.bytes()
            .iter()
            .try_for_each(|byte| write!(formatter, "{byte:02X}"))
    }
}

impl fmt::Debug for Fingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

/// How a message or a signature names a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyName {
    /// By its [short name](Fingerprint::short).
    Short([u8; 8]),
    /// By its fingerprint.
    Full(Fingerprint),
}

impl KeyName {
    /// Whether this may be the key.
    #[must_use]
    pub fn fits(&self, key: &Fingerprint) -> bool {
        match self {
            Self::Short(name) => *name == key.short(),
            Self::Full(name) => name == key,
        }
    }
}

/// Public keys with their names and signatures. Nothing about them has been judged. By default there are none.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PublicKeys(Vec<Vec<u8>>);

impl fmt::Debug for PublicKeys {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "PublicKeys({})", self.0.len())
    }
}

impl PublicKeys {
    /// Reads a file with one or more keys, written as text or not. Pictures on keys are left out.
    ///
    /// # Errors
    /// Any [`Refused`]; [`Refused::SomethingElse`] also for a file with a **private** key.
    pub fn read(file: &[u8]) -> Result<Self, Refused> {
        let mut keys = Vec::new();
        read(file, Kind::PublicKey, |key| keys.push(key.to_vec()))?;
        Ok(Self(keys))
    }

    /// All of these in one, in this order.
    #[must_use]
    pub fn together<'a>(keys: impl IntoIterator<Item = &'a Self>) -> Self {
        Self(keys.into_iter().flat_map(|one| one.0.clone()).collect())
    }

    /// Each of them, as packets.
    #[must_use]
    pub fn all(&self) -> &[Vec<u8>] {
        &self.0
    }

    /// Each by itself.
    #[must_use]
    pub fn each(&self) -> Vec<Self> {
        self.0.iter().map(|key| Self(vec![key.clone()])).collect()
    }

    /// The same keys with the names for this address alone, without those that have none. **Nothing says that the name is
    /// the key's own**: whether its owner confirmed it is said when the key is [looked at](crate::Seals::look_at).
    ///
    /// Who was asked for the key of one address must not bring in names for others on it.
    #[must_use]
    pub fn only_for(&self, address: &Address) -> Self {
        let with_name = |key: &Vec<u8>| only(key, address).filter(|(_, has_name)| *has_name);
        Self(
            self.0
                .iter()
                .filter_map(with_name)
                .map(|(key, _)| key)
                .collect(),
        )
    }

    /// All of these keys without the names for other addresses, and for each whether a name for this one is left. What a
    /// copy without any name says of its key counts all the same: that it was taken back, above all.
    #[must_use]
    pub fn without_others(&self, address: &Address) -> Vec<(Self, bool)> {
        let all = self.0.iter().filter_map(|key| only(key, address));
        all.map(|(key, has_name)| (Self(vec![key]), has_name))
            .collect()
    }

    /// The names on them, as they stand there.
    pub(crate) fn user_ids(&self) -> Vec<String> {
        self.0.iter().flat_map(|key| user_ids(key)).collect()
    }

    /// Puts two copies of one key together: everything that either has. What the key says later counts then, and what was
    /// taken back in one is so in both. `None` if they are not one key each, and the same, or have too much on them.
    #[must_use]
    pub fn merged(&self, other: &Self) -> Option<Self> {
        let ([one], [other]) = (&self.0[..], &other.0[..]) else {
            return None;
        };
        if name_of(one)? != name_of(other)? {
            return None;
        }
        let mut parts: Vec<Vec<Packet<'_>>> = Vec::new();
        for copy in [one, other] {
            let (mut packets, mut at) = (Packets::new(copy), 0);
            while let Some(packet) = packets.next().ok()? {
                if packet.tag == SIGNATURE {
                    let part = parts.get_mut(at)?;
                    if !part[1..].contains(&packet) {
                        part.push(packet);
                    }
                } else if let Some(known) = parts.iter().position(|part| part[0] == packet) {
                    at = known;
                } else {
                    at = parts.len();
                    parts.push(vec![packet]);
                }
            }
        }
        let mut out = Vec::new();
        for packet in parts.iter().flatten() {
            packets::write(&mut out, packet.tag, &[&packet.body]).ok()?;
        }
        Self::read(&out).ok()
    }

    /// The one key that is here with only those signatures whose places, counted from 0, are in `places`. A name or a part that has
    /// none left goes as well.
    pub(crate) fn only_signed(&self, places: &[u32]) -> Option<Self> {
        let [key] = &self.0[..] else {
            return None;
        };
        let (mut packets, mut out) = (Packets::new(key), Vec::new());
        // What is written only once something signed follows it.
        let mut waits: Option<Packet<'_>> = None;
        let mut place = 0;
        while let Some(packet) = packets.next().ok()? {
            match packet.tag {
                SIGNATURE => {
                    if places.contains(&place) {
                        if let Some(part) = waits.take() {
                            packets::write(&mut out, part.tag, &[&part.body]).ok()?;
                        }
                        packets::write(&mut out, packet.tag, &[&packet.body]).ok()?;
                    }
                    place += 1;
                }
                PUBLIC_KEY => packets::write(&mut out, packet.tag, &[&packet.body]).ok()?,
                _ => waits = Some(packet),
            }
        }
        Self::read(&out).ok()
    }

    /// One text with all of them, as other programs read it.
    #[must_use]
    pub fn to_text(&self) -> Vec<u8> {
        let mut text = armour::write(&self.0.concat(), Kind::PublicKey);
        std::mem::take(&mut *text)
    }

    /// The name of each, computed here. `None` for one of a kind this crate does not know.
    #[must_use]
    pub fn names(&self) -> Vec<Option<Fingerprint>> {
        self.0.iter().map(|key| name_of(key)).collect()
    }

    /// Every part of each key, by the names computed here. Nothing says that a part is good, or that it belongs to the key.
    ///
    /// # Errors
    /// The place of the first key that has a part of a kind this crate does not know.
    pub fn parts(&self) -> Result<Vec<Vec<Subkey>>, usize> {
        let of = |(at, key): (usize, &Vec<u8>)| parts(key).ok_or(at);
        self.0.iter().enumerate().map(of).collect()
    }
}

fn user_ids(key: &[u8]) -> Vec<String> {
    let (mut packets, mut found) = (Packets::new(key), Vec::new());
    while let Ok(Some(packet)) = packets.next() {
        if packet.tag == USER_ID {
            found.push(String::from_utf8_lossy(&packet.body).into_owned());
        }
    }
    found
}

/// The name of a key, which is that of its first part.
pub(crate) fn name_of(key: &[u8]) -> Option<Fingerprint> {
    let first = Packets::new(key).next().ok()??;
    let is_first = first.tag == PUBLIC_KEY;
    is_first.then(|| part(&first.body))?.map(|one| one.name)
}

/// A key without the names for other addresses and what was signed about them, and whether it has one for this address.
fn only(key: &[u8], address: &Address) -> Option<(Vec<u8>, bool)> {
    let (mut packets, mut out) = (Packets::new(key), Vec::new());
    let (mut is_kept, mut has_name) = (true, false);
    while let Some(packet) = packets.next().ok()? {
        match packet.tag {
            USER_ID => {
                is_kept = is_of(&packet.body, address);
                has_name |= is_kept;
            }
            SIGNATURE => {}
            _ => is_kept = true,
        }
        if is_kept {
            packets::write(&mut out, packet.tag, &[&packet.body]).ok()?;
        }
    }
    Some((out, has_name))
}

/// Whether a name on a key is for this address: `Mara Vogel <mara@example.org>`, or the address alone.
fn is_of(name: &[u8], address: &Address) -> bool {
    let Ok(name) = std::str::from_utf8(name) else {
        return false;
    };
    let inside = name
        .strip_suffix('>')
        .and_then(|name| name.rsplit_once('<'));
    let own = inside.map_or(name, |(_, own)| own);
    Address::read(own).as_ref() == Some(address)
}

fn parts(key: &[u8]) -> Option<Vec<Subkey>> {
    let (mut packets, mut found) = (Packets::new(key), Vec::new());
    while let Some(packet) = packets.next().ok()? {
        if matches!(packet.tag, PUBLIC_KEY | PUBLIC_SUBKEY) {
            found.push(part(&packet.body)?);
        }
    }
    Some(found)
}

/// The name of a part (RFC 9580, section 5.5.4). SHA-1 is a name here and proves nothing: the messages use it so.
fn part(body: &[u8]) -> Option<Subkey> {
    // The version, four bytes for when it was made, and the kind.
    let (&version, &algorithm) = (body.first()?, body.get(5)?);
    let name = match version {
        4 => {
            let length = u16::try_from(body.len()).ok()?.to_be_bytes();
            let hash = Sha1::new().chain_update([0x99]).chain_update(length);
            Fingerprint::V4(hash.chain_update(body).finalize().into())
        }
        6 => {
            let length = u32::try_from(body.len()).ok()?.to_be_bytes();
            let hash = Sha256::new().chain_update([0x9b]).chain_update(length);
            Fingerprint::V6(hash.chain_update(body).finalize().into())
        }
        _ => return None,
    };
    Some(Subkey { name, algorithm })
}

/// A private key, still under its passphrase, in memory that is wiped.
pub struct SecretKey(Secret);

impl fmt::Debug for SecretKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SecretKey(..)")
    }
}

impl SecretKey {
    /// Reads a file with one or more private keys. Whether each has a passphrase is seen only when it is used:
    /// without one it is refused, and only [taken](crate::Seals::take_pgp).
    ///
    /// All that was read is wiped but the keys that are given. **The file is the caller's to wipe.**
    ///
    /// # Errors
    /// Any [`Refused`]; [`Refused::SomethingElse`] also for a file with a public key only.
    pub fn read(file: &[u8]) -> Result<Vec<Self>, Refused> {
        let mut keys = Vec::new();
        read(file, Kind::SecretKey, |key| keys.push(Self(key.into())))?;
        Ok(keys)
    }

    /// The key as packets.
    #[must_use]
    pub fn packets(&self) -> &[u8] {
        &self.0
    }

    /// The key as text, as other programs read it from a file.
    #[must_use]
    pub fn to_text(&self) -> Secret {
        armour::write(&self.0, Kind::SecretKey)[..].into()
    }

    pub(crate) fn user_ids(&self) -> Vec<String> {
        user_ids(&self.0)
    }

    /// The [kind](kind_name) of each of its parts.
    #[must_use]
    pub fn kinds(&self) -> Vec<u8> {
        let (mut packets, mut found) = (Packets::new(&self.0), Vec::new());
        while let Ok(Some(packet)) = packets.next() {
            if matches!(packet.tag, SECRET_KEY | SECRET_SUBKEY) {
                found.extend(packet.body.get(5));
            }
        }
        found
    }
}

/// What people call a kind of key ([`Subkey::algorithm`]). `None` for a number nobody has given a meaning.
#[must_use]
pub fn kind_name(algorithm: u8) -> Option<&'static str> {
    Some(match algorithm {
        1..=3 => "RSA",
        16 | 20 => "ElGamal",
        17 => "DSA",
        18 => "ECDH",
        19 => "ECDSA",
        21 => "Diffie-Hellman",
        22 => "EdDSA",
        25 => "X25519",
        26 => "X448",
        27 => "Ed25519",
        28 => "Ed448",
        _ => return None,
    })
}

/// Divides a file into its keys, and writes each anew.
fn read(file: &[u8], kind: Kind, mut give: impl FnMut(&[u8])) -> Result<(), Refused> {
    if file.len() > FILE {
        return Err(Refused::TooLarge);
    }
    let bytes = armour::bytes(file, kind, true)?;
    let (own, below) = match kind {
        Kind::SecretKey => (SECRET_KEY, SECRET_SUBKEY),
        _ => (PUBLIC_KEY, PUBLIC_SUBKEY),
    };
    // Written anew, a packet of two bytes, the smallest, is one of six. So this never grows, which would leave a copy of a
    // private key behind.
    let mut keys = Zeroizing::new(Vec::with_capacity(3 * bytes.len()));
    let mut starts = Vec::new();
    let (mut signatures, mut names, mut parts, mut is_picture) = (0, 0, 0, false);
    let mut packets = Packets::new(&bytes);
    while let Some(packet) = packets.next()? {
        let Packet { tag, body } = &packet;
        if packet.may_be_skipped() || *tag == TRUST {
            continue;
        }
        if *tag == own {
            if starts.len() == KEYS {
                return Err(Refused::TooLarge);
            }
            (signatures, names, parts, is_picture) = (0, 0, 0, false);
            starts.push(keys.len());
        }
        if starts.is_empty() {
            let other = [PUBLIC_KEY, SECRET_KEY].contains(tag);
            return Err(if other {
                Refused::SomethingElse
            } else {
                Refused::Damaged
            });
        }
        match *tag {
            SIGNATURE => signatures += 1,
            USER_ID => names += 1,
            USER_ATTRIBUTE => {}
            tag if tag == below => parts += 1,
            tag if tag == own => {}
            _ => return Err(Refused::Damaged),
        }
        let is_flooded = signatures > SIGNATURES || names > NAMES || parts > PARTS;
        if is_flooded || (*tag == USER_ID && body.len() > NAME) {
            return Err(Refused::TooLarge);
        }
        // A picture goes, and with it the signatures that follow it.
        is_picture = *tag == USER_ATTRIBUTE || (is_picture && *tag == SIGNATURE);
        if !is_picture {
            packets::write(&mut keys, *tag, &[body])?;
        }
    }
    if starts.is_empty() {
        return Err(Refused::Damaged);
    }
    let ends = starts.iter().skip(1).copied().chain([keys.len()]);
    for (start, end) in starts.iter().zip(ends) {
        give(&keys[*start..end]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(packets: &[(u8, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (tag, body) in packets {
            packets::write(&mut out, *tag, &[body]).unwrap();
        }
        out
    }

    #[test]
    fn a_file_is_divided_into_its_keys() {
        let first = [
            (6, &[1][..]),
            (2, &[9]),
            (13, b"Mara"),
            (2, &[2]),
            (14, &[3]),
            (2, &[4]),
        ];
        let second = [(6, &[5][..]), (13, b"Oskar")];
        // Trust, a marker, and a picture with its signatures are left out.
        let extra = [
            (6, &[1][..]),
            (2, &[9]),
            (17, &[8]),
            (2, &[8]),
            (2, &[8]),
            (13, b"Mara"),
        ];
        let whole = [
            &extra[..],
            &[(2, &[2]), (12, &[0]), (10, b"PGP")],
            &first[4..],
            &second[..],
        ];
        let read = PublicKeys::read(&file(&whole.concat())).unwrap();
        assert_eq!(read.all(), [file(&first), file(&second)]);
        assert_eq!(format!("{read:?}"), "PublicKeys(2)");
    }

    #[test]
    fn names_for_other_addresses_are_dropped() {
        let head = [(6, &[1][..]), (2, &[9])];
        let mara = [(13, &b"Mara <Mara@Example.org>"[..]), (2, &[2]), (2, &[3])];
        let bare = [(13, &b"mara@example.org"[..]), (2, &[4])];
        let tail = [(14, &[3][..]), (2, &[5])];
        let others = [
            (13, &b"Mara <mara@example.net>"[..]),
            (2, &[6]),
            (13, b"mara@example.org <eve@example.org>"),
            (2, &[7]),
            (13, b"Mara"),
            (13, b"\xff <mara@example.org>"),
            (2, &[8]),
        ];
        let whole = [&head[..], &others, &mara, &others[..2], &bare, &tail].concat();
        let nobody = [&head[..], &others, &tail].concat();
        let keys = file(&[whole, nobody].concat());
        let keys = PublicKeys::read(&keys).unwrap();
        let address = Address::read("mara@example.org").unwrap();
        let only = keys.only_for(&address);
        assert_eq!(
            only.all(),
            [file(&[&head[..], &mara, &bare, &tail].concat())]
        );
        assert_eq!(PublicKeys::read(&only.to_text()).unwrap(), only);
        // The one without her name stays too, and it is said that it has none.
        let all = keys.without_others(&address);
        let bare = PublicKeys::read(&file(&[&head[..], &tail].concat())).unwrap();
        assert_eq!(all, [(only.clone(), true), (bare.clone(), false)]);
        let both = PublicKeys::together([&only, &bare]);
        assert_eq!(both.all(), [only.all(), bare.all()].concat());
    }

    #[test]
    fn two_copies_of_a_key_are_put_together() {
        let first = (6, &[4, 0, 0, 0, 0, 27][..]);
        let read = |packets: &[(u8, &[u8])]| PublicKeys::read(&file(packets)).unwrap();
        let one = read(&[
            first,
            (2, &[1]),
            (13, b"Mara"),
            (2, &[2]),
            (14, &[3]),
            (2, &[4]),
        ]);
        let other = read(&[
            first,
            (2, &[9]),
            (13, b"M"),
            (2, &[5]),
            (14, &[3]),
            (2, &[4]),
            (2, &[6]),
        ]);
        let whole = [
            first,
            (2, &[1]),
            (2, &[9]),
            (13, b"Mara"),
            (2, &[2]),
            (14, &[3]),
            (2, &[4]),
            (2, &[6]),
            (13, b"M"),
            (2, &[5]),
        ];
        assert_eq!(one.merged(&other), Some(read(&whole)));
        assert_eq!(one.merged(&one), Some(one.clone()));
        let stranger = read(&[(6, &[4, 0, 0, 0, 0, 22]), (13, b"Mara")]);
        assert_eq!(one.merged(&stranger), None);
        assert_eq!(one.merged(&PublicKeys::default()), None);
        assert_eq!(one.user_ids(), ["Mara"]);
        // More than a key may have.
        let many = |from: u16| {
            let all: Vec<_> = (from..from + 600).map(u16::to_be_bytes).collect();
            let all = all.iter().map(|one| (2, &one[..]));
            read(&[first].into_iter().chain(all).collect::<Vec<_>>())
        };
        assert_eq!(many(0).merged(&many(600)), None);
    }

    #[test]
    fn a_key_keeps_the_signatures_that_count() {
        let first = (6, &[4, 0, 0, 0, 0, 27][..]);
        let read = |packets: &[(u8, &[u8])]| PublicKeys::read(&file(packets)).unwrap();
        let key = read(&[
            first,
            (2, &[1]),
            (13, b"Mara"),
            (2, &[2]),
            (2, &[3]),
            (13, b"M"),
            (2, &[4]),
            (14, &[3]),
            (2, &[5]),
        ]);
        let left = [first, (13, b"Mara"), (2, &[3]), (14, &[3]), (2, &[5])];
        assert_eq!(key.only_signed(&[2, 4, 99]), Some(read(&left)));
        assert_eq!(key.only_signed(&[0, 1, 2, 3, 4]), Some(key.clone()));
        assert_eq!(key.only_signed(&[]), Some(read(&[first])));
        assert_eq!(PublicKeys::together([&key, &key]).only_signed(&[0]), None);
    }

    #[test]
    fn a_private_key_is_never_taken_for_a_public_one() {
        let private = file(&[(5, &[1]), (13, b"Mara"), (7, &[1])]);
        let public = file(&[(6, &[1]), (13, b"Mara")]);
        assert_eq!(PublicKeys::read(&private), Err(Refused::SomethingElse));
        assert_eq!(
            SecretKey::read(&public).unwrap_err(),
            Refused::SomethingElse
        );
        let read = SecretKey::read(&private).unwrap();
        assert_eq!((read.len(), read[0].packets()), (1, &private[..]));
        assert_eq!(format!("{read:?}"), "[SecretKey(..)]");
        let again = SecretKey::read(&read[0].to_text()).unwrap();
        assert_eq!(again[0].packets(), private);
        assert_eq!(again[0].kinds(), [0; 0]);
        let parts = file(&[(5, &[4, 0, 0, 0, 0, 17]), (7, &[4, 0, 0, 0, 0, 16])]);
        let kinds = SecretKey::read(&parts).unwrap()[0].kinds();
        let kinds: Vec<_> = kinds.into_iter().map(kind_name).collect();
        assert_eq!(kinds, [Some("DSA"), Some("ElGamal")]);
        assert_eq!(kind_name(99), None);
        // Nor hidden behind a public one.
        for tag in [5, 7] {
            let mixed = file(&[(6, &[1]), (tag, &[1])]);
            assert_eq!(PublicKeys::read(&mixed), Err(Refused::Damaged));
        }
        let mixed = file(&[(5, &[1]), (14, &[1])]);
        assert_eq!(SecretKey::read(&mixed).unwrap_err(), Refused::Damaged);
    }

    #[test]
    fn floods_are_refused() {
        let with = |tag: u8, body: &[u8], count: usize| {
            let mut packets = vec![(6, &[1][..])];
            packets.extend(vec![(tag, body); count]);
            PublicKeys::read(&file(&packets)).map(|keys| keys.all().len())
        };
        assert_eq!(with(2, &[1], SIGNATURES), Ok(1));
        assert_eq!(with(2, &[1], SIGNATURES + 1), Err(Refused::TooLarge));
        assert_eq!(with(13, &[1], NAMES), Ok(1));
        assert_eq!(with(13, &[1], NAMES + 1), Err(Refused::TooLarge));
        assert_eq!(with(14, &[1], PARTS), Ok(1));
        assert_eq!(with(14, &[1], PARTS + 1), Err(Refused::TooLarge));
        assert_eq!(with(13, &[1; NAME], 1), Ok(1));
        assert_eq!(with(13, &[1; NAME + 1], 1), Err(Refused::TooLarge));
        assert_eq!(with(6, &[1], KEYS - 1), Ok(KEYS));
        assert_eq!(with(6, &[1], KEYS), Err(Refused::TooLarge));
        assert_eq!(with(2, &vec![0; FILE], 1), Err(Refused::TooLarge));
        for bad in [&[][..], &file(&[(2, &[1])]), &file(&[(13, b"Mara")])] {
            assert_eq!(PublicKeys::read(bad), Err(Refused::Damaged));
        }
    }

    #[test]
    fn a_key_is_found_by_either_of_its_names() {
        let (mut old, mut new) = ([1; 20], [2; 32]);
        old[12..].copy_from_slice(b"12345678");
        new[..8].copy_from_slice(b"abcdefgh");
        let (old, new) = (Fingerprint::V4(old), Fingerprint::V6(new));
        assert_eq!((&old.short(), &new.short()), (b"12345678", b"abcdefgh"));
        assert!(KeyName::Short(*b"12345678").fits(&old) && KeyName::Full(new).fits(&new));
        assert!(!KeyName::Short(*b"12345678").fits(&new) && !KeyName::Full(new).fits(&old));
        assert_eq!(
            old.to_string(),
            format!("{}3132333435363738", "01".repeat(12))
        );
        assert_eq!(new.to_string().len(), 64);
    }
}
