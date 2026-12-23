//! Memory for a key or a passphrase: kept out of the swap space where the system allows it, and wiped.

use std::fmt;
use std::ops::{Deref, DerefMut, Range};

use serde::de::{Error as _, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::{Zeroize, Zeroizing};

use crate::sys;

/// The most that is kept out of the swap space at once. A user may lock only a few megabytes altogether, and a key
/// or a passphrase is much smaller than this.
const LOCKED: usize = 64 * 1024;

/// A key, a passphrase, or anything else of a few kilobytes that nobody else may see.
///
/// Its memory is locked, so that the system does not write it into the swap space, and wiped when it is dropped.
/// In a request it goes from one side to the other without being anywhere else but in memory of the same kind and
/// in the pipe.
///
/// **What this does not promise.** The system may refuse the lock ([`is_locked`](Self::is_locked)): it is used all
/// the same. When a computer hibernates, *all* memory is written to the disk, locked or not. Copies that a library
/// makes while it computes are the library's. Only an encrypted disk protects from somebody who gets the disk.
pub struct Secret {
    memory: Zeroizing<Vec<u8>>,
    /// Where in `memory` it is. The pages it lies on hold nothing else, or unlocking them would unlock that too.
    place: Range<usize>,
    locked: bool,
}

impl Secret {
    /// So many zeros, to be filled.
    #[must_use]
    pub fn zeros(length: usize) -> Self {
        let page = sys::page();
        if length == 0 || length > LOCKED {
            return Self::plain(length);
        }
        let pages = length.next_multiple_of(page);
        let memory = Zeroizing::new(vec![0; pages + page]);
        let from = memory.as_ptr().addr().next_multiple_of(page) - memory.as_ptr().addr();
        let locked = sys::keep(&memory[from..from + pages]);
        Self {
            memory,
            place: from..from + length,
            locked,
        }
    }

    /// The same without the lock, for what is no secret but travels the same way.
    pub(crate) fn plain(length: usize) -> Self {
        Self {
            memory: Zeroizing::new(vec![0; length]),
            place: 0..length,
            locked: false,
        }
    }

    /// Whether the system keeps it out of the swap space.
    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// The bytes of a [`plain`](Self::plain) one, without copying them.
    pub(crate) fn into_plain(mut self) -> Vec<u8> {
        if self.locked || self.place != (0..self.memory.len()) {
            return self.to_vec();
        }
        self.place = 0..0;
        std::mem::take(&mut *self.memory)
    }
}

impl From<&[u8]> for Secret {
    /// A copy. The original is the caller's to wipe.
    fn from(bytes: &[u8]) -> Self {
        let mut secret = Self::zeros(bytes.len());
        secret.copy_from_slice(bytes);
        secret
    }
}

impl From<Vec<u8>> for Secret {
    /// Takes the bytes over and wipes where they were.
    fn from(mut bytes: Vec<u8>) -> Self {
        let secret = Self::from(&bytes[..]);
        bytes.zeroize();
        secret
    }
}

impl From<String> for Secret {
    /// Takes the text over and wipes where it was.
    fn from(text: String) -> Self {
        text.into_bytes().into()
    }
}

impl Deref for Secret {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.memory[self.place.clone()]
    }
}

impl DerefMut for Secret {
    fn deref_mut(&mut self) -> &mut [u8] {
        let place = self.place.clone();
        &mut self.memory[place]
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // Wiped before the lock is taken off.
        self.memory.as_mut_slice().zeroize();
        if self.locked {
            let from = self.place.start;
            let pages = self.place.len().next_multiple_of(sys::page());
            sys::let_go(&self.memory[from..from + pages]);
        }
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Secret(..)")
    }
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(self)
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Bytes;

        impl<'de> Visitor<'de> for Bytes {
            type Value = Secret;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("bytes")
            }

            fn visit_bytes<E>(self, bytes: &[u8]) -> Result<Secret, E> {
                Ok(bytes.into())
            }

            fn visit_byte_buf<E>(self, bytes: Vec<u8>) -> Result<Secret, E> {
                Ok(bytes.into())
            }

            fn visit_seq<A: SeqAccess<'de>>(self, _: A) -> Result<Secret, A::Error> {
                // It would leave a copy at every growth.
                Err(A::Error::custom("a secret is written as bytes"))
            }
        }

        // The form of the channel hands over a piece of the frame, which is locked itself.
        deserializer.deserialize_bytes(Bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_holds_what_it_was_given_and_shows_nothing() {
        for length in [0, 1, 4095, 4096, 4097, LOCKED, LOCKED + 1] {
            let bytes: Vec<u8> = (0..=250).cycle().take(length).collect();
            let mut secret = Secret::from(bytes.clone());
            assert_eq!(&secret[..], &bytes[..]);
            assert_eq!(format!("{secret:?}"), "Secret(..)");
            let packed = postcard::to_allocvec(&secret).unwrap();
            let back: Secret = postcard::from_bytes(&packed).unwrap();
            assert_eq!(back[..], bytes[..]);
            if length > 0 {
                secret[length - 1] = 7;
                assert_eq!(secret.last(), Some(&7));
            }
            assert_eq!(secret.into_plain().len(), length);
        }
        assert_eq!(&Secret::from("words".to_owned())[..], b"words");
        assert_eq!(Secret::plain(9).into_plain(), [0; 9]);
    }

    /// What the kernel says of the pages, and that a lock ends with its secret alone.
    #[cfg(target_os = "linux")]
    #[test]
    fn it_is_kept_out_of_the_swap_space() {
        let is_locked = |secret: &Secret| {
            let place = secret.as_ptr().addr();
            let maps = std::fs::read_to_string("/proc/self/smaps").unwrap();
            let mut inside = false;
            for line in maps.lines() {
                let ends = line
                    .split_once(' ')
                    .and_then(|(ends, _)| ends.split_once('-'));
                if let Some((from, to)) = ends {
                    let number = |text| usize::from_str_radix(text, 16).unwrap();
                    inside = (number(from)..number(to)).contains(&place);
                } else if let Some(flags) = line.strip_prefix("VmFlags:").filter(|_| inside) {
                    return flags.split_whitespace().any(|flag| flag == "lo");
                }
            }
            panic!("no such memory");
        };
        let one = Secret::zeros(32);
        let other = Secret::zeros(5000);
        assert!(one.is_locked() && other.is_locked());
        assert!(is_locked(&one) && is_locked(&other));
        assert!(!is_locked(&Secret::plain(32)));
        drop(one);
        assert!(is_locked(&other));
    }
}
