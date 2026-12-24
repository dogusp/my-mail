//! An encrypted message: who can open it, and how it is encrypted.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::armour::{self, Kind};
use super::packets::{
    self, ENCRYPTED, GNUPG_SEALED, KEY_FOR_ONE, KEY_FOR_PASSPHRASE, Packets, SEALED,
};
use super::{Fingerprint, KeyName, Refused};
use crate::MESSAGE;

/// The most people a message is encrypted for.
const READERS: usize = 1000;
/// The longest entry: one for a key against quantum computers.
const ENTRY: usize = 4096;
/// The longest number encrypted with RSA: one of 8192 bits.
const RSA: usize = 1024;
/// The shortest: one of 1024 bits, less the zeros it may begin with.
const RSA_SHORTEST: usize = 100;
/// The longest point on a curve of the older kind, one with 521 bits.
const POINT: usize = 133;
/// What a message with integrity of the first kind has at least: its version, a random start and the check sum.
const V1_SHORTEST: usize = 1 + 10 + 22;
/// The same for the second kind: its head and one seal.
const V2_HEAD: usize = 36;
const V2_SHORTEST: usize = V2_HEAD + 16;

/// How the content is encrypted. Only what the library can do; Twofish it cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(missing_docs)]
pub enum Cipher {
    Idea,
    TripleDes,
    Cast5,
    Aes128,
    Aes192,
    Aes256,
    Camellia128,
    Camellia192,
    Camellia256,
}

impl Cipher {
    const ALL: [Self; 9] = [
        Self::Idea,
        Self::TripleDes,
        Self::Cast5,
        Self::Aes128,
        Self::Aes192,
        Self::Aes256,
        Self::Camellia128,
        Self::Camellia192,
        Self::Camellia256,
    ];

    /// Its number in the standard.
    #[must_use]
    pub fn number(self) -> u8 {
        match self {
            Self::Idea => 1,
            Self::TripleDes => 2,
            Self::Cast5 => 3,
            Self::Aes128 => 7,
            Self::Aes192 => 8,
            Self::Aes256 => 9,
            Self::Camellia128 => 11,
            Self::Camellia192 => 12,
            Self::Camellia256 => 13,
        }
    }

    /// The cipher with this number.
    #[must_use]
    pub fn numbered(number: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|one| one.number() == number)
    }

    /// The length of its key in bytes.
    #[must_use]
    pub fn key_length(self) -> usize {
        match self {
            Self::Idea | Self::Cast5 | Self::Aes128 | Self::Camellia128 => 16,
            Self::TripleDes | Self::Aes192 | Self::Camellia192 => 24,
            Self::Aes256 | Self::Camellia256 => 32,
        }
    }

    /// Whether it is too old to be safe. Such a message is shown as plain text, and that is said.
    #[must_use]
    pub fn is_old(self) -> bool {
        matches!(self, Self::Idea | Self::TripleDes | Self::Cast5)
    }

    fn is_aes(self) -> bool {
        matches!(self, Self::Aes128 | Self::Aes192 | Self::Aes256)
    }
}

/// How pieces of the content are sealed, in messages with integrity of the second kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[allow(missing_docs)]
pub enum Aead {
    Ocb,
    Gcm,
}

/// How a message shows that it was altered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lock {
    /// A check sum inside of what is encrypted. The cipher is told with the message's key.
    V1,
    /// Every piece has a seal.
    V2 {
        /// The cipher.
        cipher: Cipher,
        /// The kind of seal.
        aead: Aead,
    },
}

/// The one entry the private key is used for, value by value.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Who it is for, or `None` if the sender hid that.
    pub to: Option<KeyName>,
    /// What is encrypted.
    pub values: Values,
}

/// What is in an entry, by the kind of key it is for. A cipher stands in it where the message has a [`Lock::V1`] and
/// the kind of key tells it openly.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Values {
    /// For an RSA key: one number, without zeros before it.
    Rsa(Vec<u8>),
    /// For a key on a curve, in the older form.
    Ecdh {
        /// The public key made for this message.
        point: Vec<u8>,
        /// The wrapped key.
        key: Vec<u8>,
    },
    /// For an X25519 key.
    X25519 {
        /// The public key made for this message, 32 bytes.
        point: Vec<u8>,
        /// The cipher.
        cipher: Option<Cipher>,
        /// The wrapped key.
        key: Vec<u8>,
    },
    /// For an X448 key.
    X448 {
        /// The public key made for this message, 56 bytes.
        point: Vec<u8>,
        /// The cipher.
        cipher: Option<Cipher>,
        /// The wrapped key.
        key: Vec<u8>,
    },
}

impl fmt::Debug for Entry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match &self.values {
            Values::Rsa(_) => "Rsa",
            Values::Ecdh { .. } => "Ecdh",
            Values::X25519 { .. } => "X25519",
            Values::X448 { .. } => "X448",
        };
        write!(formatter, "Entry({kind})")
    }
}

impl Values {
    /// The number of its kind of key in the standard.
    #[must_use]
    pub fn algorithm(&self) -> u8 {
        match self {
            Self::Rsa(_) => 1,
            Self::Ecdh { .. } => 18,
            Self::X25519 { .. } => 25,
            Self::X448 { .. } => 26,
        }
    }

    /// The cipher, where it stands openly.
    #[must_use]
    pub fn cipher(&self) -> Option<Cipher> {
        match self {
            Self::Rsa(_) | Self::Ecdh { .. } => None,
            Self::X25519 { cipher, .. } | Self::X448 { cipher, .. } => *cipher,
        }
    }
}

/// For the process with the private key: the one entry, and what the message says about the key in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyHeader {
    /// The entry.
    pub entry: Entry,
    /// How the message is locked.
    pub lock: Lock,
}

impl KeyHeader {
    /// The cipher, if the message says it openly.
    #[must_use]
    pub fn cipher(&self) -> Option<Cipher> {
        match self.lock {
            Lock::V1 => self.entry.values.cipher(),
            Lock::V2 { cipher, .. } => Some(cipher),
        }
    }

    /// All of it in one row, the same for the same entry.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = match self.lock {
            Lock::V1 => vec![1],
            Lock::V2 { cipher, aead } => vec![2, cipher.number(), aead as u8],
        };
        bytes.extend(self.entry.write(self.lock));
        bytes
    }
}

/// A key of ours that messages are encrypted for: the part of a certificate that does that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subkey {
    /// Its name.
    pub name: Fingerprint,
    /// The number of its kind in the standard.
    pub algorithm: u8,
}

/// What came of looking for our entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    /// This one is for this key of ours, the one in this place of the list.
    Ours {
        /// Which key.
        key: usize,
        /// Its entry.
        header: KeyHeader,
    },
    /// The sender hid who it is for, and more than one of our keys may fit. **They are not tried one after the
    /// other:** each message gets one attempt with a private key. The person says which.
    Hidden(Vec<usize>),
    /// It is for others.
    Others,
}

/// An encrypted message, read strictly. Nothing was decrypted.
#[derive(Clone)]
pub struct Message {
    lock: Lock,
    entries: Vec<Vec<u8>>,
    sealed: Vec<u8>,
}

impl fmt::Debug for Message {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Message")
            .field("lock", &self.lock)
            .field("readers", &self.entries.len())
            .finish_non_exhaustive()
    }
}

impl Message {
    /// Reads one, written as text or not.
    ///
    /// # Errors
    /// Any [`Refused`].
    pub fn read(text: &[u8]) -> Result<Self, Refused> {
        if text.len() > MESSAGE {
            return Err(Refused::TooLarge);
        }
        let bytes = armour::bytes(text, Kind::Message, false)?;
        let mut packets = Packets::new(&bytes);
        let (mut entries, mut has_passphrase) = (Vec::new(), false);
        let sealed = loop {
            let packet = packets.next()?.ok_or(Refused::Damaged)?;
            if packet.may_be_skipped() {
                continue;
            }
            match packet.tag {
                KEY_FOR_ONE if packet.body.len() > ENTRY || entries.len() == READERS => {
                    return Err(Refused::TooLarge);
                }
                KEY_FOR_ONE => entries.push(packet.body.into_owned()),
                // The way with a passphrase is not taken, also if the message has one beside ours.
                KEY_FOR_PASSPHRASE => has_passphrase = true,
                SEALED => break packet.body.into_owned(),
                ENCRYPTED => return Err(Refused::NoIntegrity),
                GNUPG_SEALED => return Err(Refused::OnlyGnuPg),
                _ if entries.is_empty() && !has_passphrase => return Err(Refused::SomethingElse),
                _ => return Err(Refused::Damaged),
            }
        };
        while let Some(packet) = packets.next()? {
            if !packet.may_be_skipped() {
                return Err(Refused::Damaged);
            }
        }
        let lock = Lock::read(&sealed)?;
        if entries.is_empty() {
            let why = if has_passphrase {
                Refused::Passphrase
            } else {
                Refused::Damaged
            };
            return Err(why);
        }
        Ok(Self {
            lock,
            entries,
            sealed,
        })
    }

    /// Picks **the one** entry for one of our keys, the first if there are several.
    ///
    /// # Errors
    /// [`Refused::Damaged`], [`Refused::TooLarge`] or [`Refused::Unsupported`] if our entry cannot be read. What is
    /// wrong with those of others is not looked at.
    pub fn pick(&self, ours: &[Subkey]) -> Result<Pick, Refused> {
        let version = self.version();
        let mut hidden = Vec::new();
        for entry in &self.entries {
            // An entry of the wrong version for this lock is nobody's.
            let Some((to, rest)) = head(entry, version) else {
                continue;
            };
            let Some(to) = to else {
                hidden.push(rest);
                continue;
            };
            if let Some(key) = ours.iter().position(|one| to.fits(&one.name)) {
                let header = self.header(Some(to), rest)?;
                return Ok(Pick::Ours { key, header });
            }
        }
        // The kind of key stands openly, so not every key of ours may fit.
        let may: Vec<_> = hidden
            .iter()
            .flat_map(|rest| {
                let fits = move |of: u8| rest.first().is_some_and(|&kind| same_kind(kind, of));
                ours.iter()
                    .enumerate()
                    .filter(move |(_, one)| fits(one.algorithm))
                    .map(move |(key, _)| (key, *rest))
            })
            .collect();
        match may[..] {
            [] => Ok(Pick::Others),
            [(key, rest)] => Ok(Pick::Ours {
                key,
                header: self.header(None, rest)?,
            }),
            _ => {
                let mut keys: Vec<_> = may.iter().map(|(key, _)| *key).collect();
                keys.sort_unstable();
                keys.dedup();
                Ok(Pick::Hidden(keys))
            }
        }
    }

    /// Whether it says that it is for this part of a key.
    #[must_use]
    pub fn names(&self, part: &Subkey) -> bool {
        let version = self.version();
        let to = |entry: &Vec<u8>| head(entry, version).and_then(|(to, _)| to);
        let mut all = self.entries.iter().filter_map(to);
        all.any(|to| to.fits(&part.name))
    }

    fn header(&self, to: Option<KeyName>, rest: &[u8]) -> Result<KeyHeader, Refused> {
        let values = Values::read(rest, self.lock)?;
        Ok(KeyHeader {
            entry: Entry { to, values },
            lock: self.lock,
        })
    }

    /// The message for the process without a private key, written anew with this one entry.
    ///
    /// # Errors
    /// [`Refused::TooLarge`], never for what was read here.
    pub fn for_content(&self, header: &KeyHeader) -> Result<Vec<u8>, Refused> {
        let mut out = Vec::with_capacity(self.sealed.len() + ENTRY);
        packets::write(&mut out, KEY_FOR_ONE, &[&header.entry.write(self.lock)])?;
        packets::write(&mut out, SEALED, &[&self.sealed])?;
        Ok(out)
    }

    /// The message written anew as text, for exactly these readers: the parts of each key. This is for one that **the
    /// helper made for us**: only what was read here gets into it, so nothing can stand beside what is encrypted.
    ///
    /// # Errors
    /// [`Refused::OtherReaders`] if it is for somebody else too, or not for one of them; [`Refused::Unsupported`] for
    /// another cipher than AES-256; any other [`Refused`] for what cannot be read.
    pub(crate) fn for_readers(&self, readers: &[Vec<Subkey>]) -> Result<Vec<u8>, Refused> {
        let mut found: Vec<Subkey> = Vec::new();
        let mut out = Vec::with_capacity(self.sealed.len() + self.entries.len() * ENTRY);
        for entry in &self.entries {
            let (to, rest) = head(entry, self.version()).ok_or(Refused::Damaged)?;
            // Hidden ones too: nobody asked for that.
            let to = to.ok_or(Refused::OtherReaders)?;
            let header = self.header(Some(to), rest)?;
            if header
                .cipher()
                .is_some_and(|cipher| cipher != Cipher::Aes256)
            {
                return Err(Refused::Unsupported);
            }
            let kind = header.entry.values.algorithm();
            let is_it = |part: &&Subkey| to.fits(&part.name) && same_kind(kind, part.algorithm);
            let part = readers.iter().flatten().find(is_it);
            let part = part.ok_or(Refused::OtherReaders)?;
            // One who is named twice has two entries, and needs one.
            if !found.contains(part) {
                found.push(*part);
                packets::write(&mut out, KEY_FOR_ONE, &[&header.entry.write(self.lock)])?;
            }
        }
        let is_there = |parts: &Vec<Subkey>| parts.iter().any(|part| found.contains(part));
        if !readers.iter().all(is_there) {
            return Err(Refused::OtherReaders);
        }
        packets::write(&mut out, SEALED, &[&self.sealed])?;
        let mut text = armour::write(&out, Kind::Message);
        Ok(std::mem::take(&mut *text))
    }

    /// The version of the entries that go with the lock.
    fn version(&self) -> u8 {
        match self.lock {
            Lock::V1 => 3,
            Lock::V2 { .. } => 6,
        }
    }

    /// How it is locked.
    #[must_use]
    pub fn lock(&self) -> Lock {
        self.lock
    }

    /// For how many people it is encrypted, as far as it says so.
    #[must_use]
    pub fn readers(&self) -> usize {
        self.entries.len()
    }
}

impl Lock {
    fn read(sealed: &[u8]) -> Result<Self, Refused> {
        match *sealed {
            [1, ..] if sealed.len() >= V1_SHORTEST => Ok(Self::V1),
            [2, cipher, aead, piece, ..] if sealed.len() >= V2_SHORTEST => {
                let cipher = Cipher::numbered(cipher).filter(|cipher| cipher.is_aes());
                let cipher = cipher.ok_or(Refused::Unsupported)?;
                let aead = match aead {
                    2 => Aead::Ocb,
                    3 => Aead::Gcm,
                    _ => return Err(Refused::Unsupported),
                };
                // The size of a piece, as a power of two. The standard has no larger one.
                if piece > 16 {
                    return Err(Refused::Damaged);
                }
                Ok(Self::V2 { cipher, aead })
            }
            [] | [1 | 2, ..] => Err(Refused::Damaged),
            _ => Err(Refused::Unsupported),
        }
    }
}

/// Whether an entry of this kind may be for a key of this kind. RSA has two numbers.
fn same_kind(entry: u8, key: u8) -> bool {
    entry == key || (matches!(entry, 1 | 2) && matches!(key, 1 | 2))
}

/// Who an entry of this version is for, and what comes after it. `None` for what cannot be read.
fn head(entry: &[u8], version: u8) -> Option<(Option<KeyName>, &[u8])> {
    let rest = entry.strip_prefix(&[version])?;
    if version == 3 {
        let (name, rest) = rest.split_first_chunk::<8>()?;
        let to = (*name != [0; 8]).then_some(KeyName::Short(*name));
        return Some((to, rest));
    }
    let (&length, rest) = rest.split_first()?;
    let (name, rest) = rest.split_at_checked(length.into())?;
    let name = match name {
        [] => return Some((None, rest)),
        [4, name @ ..] => Fingerprint::V4(name.try_into().ok()?),
        [6, name @ ..] => Fingerprint::V6(name.try_into().ok()?),
        _ => return None,
    };
    Some((Some(KeyName::Full(name)), rest))
}

/// A number as OpenPGP writes it: how many bits it has, and its bytes.
fn number(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (bits, rest) = bytes.split_first_chunk::<2>()?;
    let bits = usize::from(u16::from_be_bytes(*bits));
    let (number, rest) = rest.split_at_checked(bits.div_ceil(8))?;
    // Zeros before it would be a second way to write the same.
    let first = number.first()?;
    (8 * number.len() - first.leading_zeros() as usize == bits).then_some((number, rest))
}

fn write_number(out: &mut Vec<u8>, number: &[u8]) {
    let zeros = number.first().map_or(0, |first| first.leading_zeros());
    // At most 1024 bytes were read, so that it always fits.
    let bits = u16::try_from(8 * number.len()).unwrap_or(u16::MAX);
    let bits = bits.saturating_sub(u16::try_from(zeros).unwrap_or(0));
    out.extend_from_slice(&bits.to_be_bytes());
    out.extend_from_slice(number);
}

/// A length in one byte, and nothing after so many bytes.
fn last_part(bytes: &[u8]) -> Result<&[u8], Refused> {
    match bytes {
        [length, rest @ ..] if usize::from(*length) == rest.len() => Ok(rest),
        _ => Err(Refused::Damaged),
    }
}

/// A point, the cipher, and the wrapped key.
type Openly = (Vec<u8>, Option<Cipher>, Vec<u8>);

/// Whether a wrapped key can be so long: whole blocks, and one more than the key.
fn is_wrapped(key: &[u8], longest: usize) -> bool {
    key.len().is_multiple_of(8) && (24..=longest).contains(&key.len())
}

impl Values {
    /// Reads the values, beginning with the kind of key.
    fn read(bytes: &[u8], lock: Lock) -> Result<Self, Refused> {
        let (&kind, rest) = bytes.split_first().ok_or(Refused::Damaged)?;
        match kind {
            1 | 2 => {
                let (number, rest) = number(rest).ok_or(Refused::Damaged)?;
                if !rest.is_empty() || number.len() < RSA_SHORTEST {
                    return Err(Refused::Damaged);
                }
                if number.len() > RSA {
                    return Err(Refused::TooLarge);
                }
                Ok(Self::Rsa(number.to_vec()))
            }
            18 => {
                let (point, rest) = number(rest).ok_or(Refused::Damaged)?;
                let key = last_part(rest)?;
                // A point begins with its form: plain, or the one for X25519 in this older kind.
                let is_point =
                    (33..=POINT).contains(&point.len()) && matches!(point.first(), Some(4 | 0x40));
                // It is filled up to hide its length, but not beyond a byte's worth.
                if !is_point || !is_wrapped(key, 248) {
                    return Err(Refused::Damaged);
                }
                Ok(Self::Ecdh {
                    point: point.to_vec(),
                    key: key.to_vec(),
                })
            }
            25 => {
                let (point, cipher, key) = Self::openly(rest, 32, lock)?;
                Ok(Self::X25519 { point, cipher, key })
            }
            26 => {
                let (point, cipher, key) = Self::openly(rest, 56, lock)?;
                Ok(Self::X448 { point, cipher, key })
            }
            _ => Err(Refused::Unsupported),
        }
    }

    /// The values of the newer curves: a point of one length, the cipher, and the wrapped key.
    fn openly(bytes: &[u8], point: usize, lock: Lock) -> Result<Openly, Refused> {
        let (point, rest) = bytes.split_at_checked(point).ok_or(Refused::Damaged)?;
        let mut key = last_part(rest)?;
        let (cipher, length) = match lock {
            Lock::V1 => {
                let (&number, rest) = key.split_first().ok_or(Refused::Damaged)?;
                key = rest;
                let cipher = Cipher::numbered(number).ok_or(Refused::Unsupported)?;
                (Some(cipher), cipher.key_length())
            }
            Lock::V2 { cipher, .. } => (None, cipher.key_length()),
        };
        if key.len() != length + 8 {
            return Err(Refused::Damaged);
        }
        Ok((point.to_vec(), cipher, key.to_vec()))
    }

    fn write(&self) -> Vec<u8> {
        let mut out = vec![self.algorithm()];
        match self {
            Self::Rsa(number) => write_number(&mut out, number),
            Self::Ecdh { point, key } => {
                write_number(&mut out, point);
                write_last(&mut out, None, key);
            }
            Self::X25519 { point, cipher, key } | Self::X448 { point, cipher, key } => {
                out.extend_from_slice(point);
                write_last(&mut out, *cipher, key);
            }
        }
        out
    }
}

fn write_last(out: &mut Vec<u8>, cipher: Option<Cipher>, key: &[u8]) {
    let length = key.len() + usize::from(cipher.is_some());
    // At most 248 bytes were read.
    out.push(u8::try_from(length).unwrap_or(u8::MAX));
    out.extend(cipher.map(Cipher::number));
    out.extend_from_slice(key);
}

impl Entry {
    /// The inside of the packet, in the version that goes with the lock.
    fn write(&self, lock: Lock) -> Vec<u8> {
        let mut out = match (lock, self.to) {
            (Lock::V1, to) => {
                let name = to.map_or([0; 8], |to| match to {
                    KeyName::Short(name) => name,
                    KeyName::Full(name) => name.short(),
                });
                [&[3][..], &name].concat()
            }
            (Lock::V2 { .. }, Some(KeyName::Full(name))) => {
                let version = match name {
                    Fingerprint::V4(_) => 4,
                    Fingerprint::V6(_) => 6,
                };
                let name = name.bytes();
                // 20 or 32 bytes.
                let length = u8::try_from(name.len() + 1).unwrap_or(u8::MAX);
                [&[6, length, version], name].concat()
            }
            (Lock::V2 { .. }, _) => vec![6, 0],
        };
        out.extend_from_slice(&self.values.write());
        out
    }
}

#[cfg(test)]
mod tests;
