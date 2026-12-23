//! Packets, which all of OpenPGP is made of (RFC 9580, section 4): a kind, a length, and what is in it.

use std::borrow::Cow;

use super::Refused;

pub(super) const KEY_FOR_ONE: u8 = 1;
pub(super) const SIGNATURE: u8 = 2;
pub(super) const KEY_FOR_PASSPHRASE: u8 = 3;
pub(super) const SECRET_KEY: u8 = 5;
pub(super) const PUBLIC_KEY: u8 = 6;
pub(super) const SECRET_SUBKEY: u8 = 7;
/// Encrypted without integrity.
pub(super) const ENCRYPTED: u8 = 9;
pub(super) const MARKER: u8 = 10;
pub(super) const TRUST: u8 = 12;
pub(super) const USER_ID: u8 = 13;
pub(super) const PUBLIC_SUBKEY: u8 = 14;
pub(super) const USER_ATTRIBUTE: u8 = 17;
pub(super) const SEALED: u8 = 18;
/// GnuPG's own encrypted packet, which was taken out of the standard.
pub(super) const GNUPG_SEALED: u8 = 20;
pub(super) const PADDING: u8 = 21;

/// The most packets that are read.
const PACKETS: usize = 10_000;
/// The least that a first piece has, by the standard.
const FIRST_PIECE: usize = 512;

/// One packet.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Packet<'a> {
    pub(super) tag: u8,
    pub(super) body: Cow<'a, [u8]>,
}

impl Packet<'_> {
    /// Whether it says nothing that anybody has to know: filling, or a kind from the range that may be skipped.
    pub(super) fn may_be_skipped(&self) -> bool {
        matches!(self.tag, MARKER | PADDING | 40..)
    }
}

/// Goes through packets one after the other.
pub(super) struct Packets<'a> {
    rest: &'a [u8],
    count: usize,
}

impl<'a> Packets<'a> {
    pub(super) fn new(bytes: &'a [u8]) -> Self {
        Self {
            rest: bytes,
            count: 0,
        }
    }

    fn take(&mut self, length: usize) -> Result<&'a [u8], Refused> {
        let (taken, rest) = self.rest.split_at_checked(length).ok_or(Refused::Damaged)?;
        self.rest = rest;
        Ok(taken)
    }

    fn number(&mut self, length: usize) -> Result<usize, Refused> {
        let bytes = self.take(length)?;
        Ok(bytes
            .iter()
            .fold(0, |sum, &byte| (sum << 8) | usize::from(byte)))
    }

    pub(super) fn next(&mut self) -> Result<Option<Packet<'a>>, Refused> {
        let Some((&first, rest)) = self.rest.split_first() else {
            return Ok(None);
        };
        self.count += 1;
        if self.count > PACKETS {
            return Err(Refused::TooLarge);
        }
        if first & 0x80 == 0 {
            return Err(Refused::Damaged);
        }
        self.rest = rest;
        if first & 0x40 != 0 {
            let tag = first & 0x3f;
            let body = self.new_form(tag)?;
            return Ok(Some(Packet { tag, body }));
        }
        let length = match first & 3 {
            0 => self.number(1)?,
            1 => self.number(2)?,
            2 => self.number(4)?,
            // "To the end". Only for what holds content, and none of that is read here.
            _ => return Err(Refused::Unsupported),
        };
        Ok(Some(Packet {
            tag: (first >> 2) & 0x0f,
            body: self.take(length)?.into(),
        }))
    }

    /// What is in a packet of the newer form, which may come in pieces.
    fn new_form(&mut self, tag: u8) -> Result<Cow<'a, [u8]>, Refused> {
        let mut whole: Option<Vec<u8>> = None;
        loop {
            let first = self.number(1)?;
            let (length, is_last) = match first {
                0..192 => (first, true),
                192..224 => (((first - 192) << 8) + self.number(1)? + 192, true),
                255 => (self.number(4)?, true),
                _ => (1 << (first & 0x1f), false),
            };
            let holds_content = matches!(tag, 8 | ENCRYPTED | 11 | SEALED | GNUPG_SEALED);
            let is_short = whole.is_none() && length < FIRST_PIECE;
            if !is_last && (!holds_content || is_short) {
                return Err(Refused::Damaged);
            }
            let piece = self.take(length)?;
            match &mut whole {
                None if is_last => return Ok(piece.into()),
                None => whole = Some(piece.to_vec()),
                Some(whole) => whole.extend_from_slice(piece),
            }
            if let Some(whole) = whole.take_if(|_| is_last) {
                return Ok(whole.into());
            }
        }
    }
}

/// Writes a packet, with a length in the one form that suits every size.
pub(super) fn write(out: &mut Vec<u8>, tag: u8, body: &[&[u8]]) -> Result<(), Refused> {
    let length = body.iter().map(|part| part.len()).sum::<usize>();
    let length = u32::try_from(length).map_err(|_| Refused::TooLarge)?;
    out.push(0xc0 | tag);
    out.push(0xff);
    out.extend_from_slice(&length.to_be_bytes());
    for part in body {
        out.extend_from_slice(part);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: u8 = 0xc0;
    const OLD: u8 = 0x80;

    fn all(bytes: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, Refused> {
        let mut packets = Packets::new(bytes);
        let mut found = Vec::new();
        while let Some(packet) = packets.next()? {
            found.push((packet.tag, packet.body.into_owned()));
        }
        Ok(found)
    }

    #[test]
    fn every_form_of_a_length_is_read() {
        let body = vec![7; 300];
        for head in [
            &[NEW | USER_ID, 192, 108][..],
            &[NEW | USER_ID, 255, 0, 0, 1, 44],
            &[OLD | USER_ID << 2 | 1, 1, 44],
            &[OLD | USER_ID << 2 | 2, 0, 0, 1, 44],
        ] {
            let bytes = [head, &body, &[NEW | PADDING, 1, 9]].concat();
            let read = all(&bytes).unwrap();
            assert_eq!(read, [(13, body.clone()), (21, vec![9])], "{head:?}");
        }
        assert_eq!(all(&[OLD | USER_ID << 2, 1, 5]).unwrap(), [(13, vec![5])]);
        let mut written = Vec::new();
        write(&mut written, 13, &[&body[..100], &body[..200]]).unwrap();
        assert_eq!(all(&written).unwrap(), [(13, body)]);
    }

    #[test]
    fn pieces_are_put_together() {
        let first = vec![1; 512];
        let bytes = [&[NEW | SEALED, 0xe9][..], &first, &[0xe1, 2, 3], &[2, 4, 5]].concat();
        let whole = [&first[..], &[2, 3, 4, 5]].concat();
        assert_eq!(all(&bytes).unwrap(), [(18, whole)]);
        // A short first piece, pieces of what has none, and no last one.
        let short = [&[NEW | SEALED, 0xe1, 1, 2][..], &[0]].concat();
        let kind = [&[NEW | USER_ID, 0xe9][..], &first, &[0]].concat();
        let open = [&[NEW | SEALED, 0xe9][..], &first].concat();
        for bad in [short, kind, open] {
            assert_eq!(all(&bad), Err(Refused::Damaged));
        }
    }

    #[test]
    fn what_is_cut_off_is_damaged() {
        for bad in [
            &[0x0d][..],
            &[0xcd],
            &[0xcd, 5, 1],
            &[0xcd, 200],
            &[0xcd, 255, 0, 0],
            &[0xcd, 255, 255, 255, 255, 255, 1],
        ] {
            assert_eq!(all(bad), Err(Refused::Damaged), "{bad:?}");
        }
        assert_eq!(all(&[OLD | USER_ID << 2 | 3, 1]), Err(Refused::Unsupported));
        assert_eq!(all(&[0xd5, 0].repeat(PACKETS)).unwrap().len(), PACKETS);
        assert_eq!(all(&[0xd5, 0].repeat(PACKETS + 1)), Err(Refused::TooLarge));
    }
}
