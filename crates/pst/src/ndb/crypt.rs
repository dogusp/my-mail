//! The two ways data blocks are encoded ([MS-PST] 5.1 and 5.2). Neither keeps a secret: the tables and the
//! key are in the document and in the file.

use super::tables::{I, R, S};

/// How data blocks are encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Crypt {
    /// Not at all.
    None,
    /// Byte by byte through a table (`NDB_CRYPT_PERMUTE`), what Outlook uses.
    Permute,
    /// Through three tables with the number of the block (`NDB_CRYPT_CYCLIC`).
    Cyclic,
}

impl Crypt {
    /// Decodes a block in place.
    pub(crate) fn decode(self, bytes: &mut [u8], bid: u64) {
        match self {
            Self::None => {}
            Self::Permute => {
                for byte in bytes {
                    *byte = I[usize::from(*byte)];
                }
            }
            Self::Cyclic => cyclic(bytes, bid),
        }
    }
}

/// The cyclic encoding. It undoes itself.
fn cyclic(bytes: &mut [u8], bid: u64) {
    #[expect(clippy::cast_possible_truncation, reason = "the key is the lower half")]
    let key = bid as u32;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "both halves, one on the other"
    )]
    let mut word = (key ^ (key >> 16)) as u16;
    for byte in bytes {
        let [low, high] = word.to_le_bytes();
        let first = R[usize::from(byte.wrapping_add(low))];
        let second = S[usize::from(first.wrapping_add(high))];
        let third = I[usize::from(second.wrapping_sub(high))];
        *byte = third.wrapping_sub(low);
        word = word.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn the_tables_fit_together() {
        for value in 0..=255_u8 {
            assert_eq!(I[usize::from(R[usize::from(value)])], value);
            assert_eq!(S[usize::from(S[usize::from(value)])], value);
        }
    }

    proptest! {
        #[test]
        fn cyclic_twice_is_nothing(
            bytes in proptest::collection::vec(any::<u8>(), 0..300),
            bid in any::<u64>(),
        ) {
            let mut twice = bytes.clone();
            Crypt::Cyclic.decode(&mut twice, bid);
            prop_assert!(bytes.len() < 8 || twice != bytes);
            Crypt::Cyclic.decode(&mut twice, bid);
            prop_assert_eq!(twice, bytes);
        }
    }

    #[test]
    fn not_encoded_stays() {
        let mut bytes = *b"as it is";
        Crypt::None.decode(&mut bytes, 4);
        assert_eq!(&bytes, b"as it is");
    }
}
