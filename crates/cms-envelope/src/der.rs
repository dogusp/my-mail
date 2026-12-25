//! ASN.1 as far as it is needed: reading BER and DER, writing DER.
//!
//! BER because mail programs write an encrypted message while they encrypt it, before they know how long it gets:
//! lengths are then left open and ended by two zeros, and the content comes in pieces.

use crate::Refused;

pub(crate) const BOOLEAN: u8 = 0x01;
pub(crate) const INTEGER: u8 = 0x02;
pub(crate) const BITS: u8 = 0x03;
pub(crate) const OCTETS: u8 = 0x04;
pub(crate) const NULL: u8 = 0x05;
pub(crate) const OID: u8 = 0x06;
pub(crate) const SEQUENCE: u8 = 0x30;
pub(crate) const SET: u8 = 0x31;

/// `[number]` around something else, or in place of a tag that is constructed.
pub(crate) const fn context(number: u8) -> u8 {
    0xa0 | number
}

/// `[number]` in place of a tag that is not constructed.
pub(crate) const fn plain_context(number: u8) -> u8 {
    0x80 | number
}

pub(crate) const CONSTRUCTED: u8 = 0x20;
/// How deep open lengths may lie in each other. Every level is read once more.
const DEPTH: u8 = 12;

/// One value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Element<'a> {
    pub(crate) tag: u8,
    /// What is in it, without an open length's end.
    pub(crate) body: &'a [u8],
    /// All of it, tag and length included.
    pub(crate) whole: &'a [u8],
}

impl<'a> Element<'a> {
    pub(crate) fn is(&self, tag: u8) -> bool {
        self.tag == tag
    }

    /// The values in it.
    pub(crate) fn inside(&self) -> Reader<'a> {
        Reader { rest: self.body }
    }
}

/// Reads one value after the other.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    /// The next value, or `None` at the end.
    pub(crate) fn next(&mut self) -> Result<Option<Element<'a>>, Refused> {
        if self.rest.is_empty() {
            return Ok(None);
        }
        let size = measure(self.rest, DEPTH)?;
        let (whole, rest) = self.rest.split_at(size.whole);
        self.rest = rest;
        Ok(Some(Element {
            tag: whole[0],
            body: &whole[size.head..size.head + size.body],
            whole,
        }))
    }

    /// The next value, which has to be there and to have this tag.
    pub(crate) fn expect(&mut self, tag: u8) -> Result<Element<'a>, Refused> {
        self.next()?
            .filter(|element| element.is(tag))
            .ok_or(Refused::Damaged)
    }

    /// The next value if it has this tag; otherwise it stays.
    pub(crate) fn maybe(&mut self, tag: u8) -> Result<Option<Element<'a>>, Refused> {
        if self.rest.first() == Some(&tag) {
            self.next()
        } else {
            Ok(None)
        }
    }

    /// That nothing is left.
    pub(crate) fn end(self) -> Result<(), Refused> {
        if self.is_empty() {
            Ok(())
        } else {
            Err(Refused::Damaged)
        }
    }
}

struct Size {
    head: usize,
    body: usize,
    whole: usize,
}

/// How long the value at the beginning is.
fn measure(bytes: &[u8], depth: u8) -> Result<Size, Refused> {
    let (&tag, rest) = bytes.split_first().ok_or(Refused::Damaged)?;
    // Tags of more than one byte are for numbers no mail has. A zero is the end of an open length, not a value.
    if tag & 0x1f == 0x1f || tag == 0 {
        return Err(Refused::Damaged);
    }
    let (&first, rest) = rest.split_first().ok_or(Refused::Damaged)?;
    let (head, body) = match first {
        0..=0x7f => (2, usize::from(first)),
        0x80 => {
            if tag & CONSTRUCTED == 0 {
                return Err(Refused::Damaged);
            }
            let depth = depth.checked_sub(1).ok_or(Refused::Damaged)?;
            let mut body = 0;
            while !rest[body..].starts_with(&[0, 0]) {
                body += measure(&rest[body..], depth)?.whole;
            }
            return Ok(Size {
                head: 2,
                body,
                whole: 2 + body + 2,
            });
        }
        0x81..=0x84 => {
            let count = usize::from(first & 0x7f);
            let digits = rest.get(..count).ok_or(Refused::Damaged)?;
            let length = digits
                .iter()
                .fold(0_u64, |length, digit| length << 8 | u64::from(*digit));
            let length = usize::try_from(length).map_err(|_| Refused::Damaged)?;
            (2 + count, length)
        }
        _ => return Err(Refused::Damaged),
    };
    let whole = head.checked_add(body).ok_or(Refused::Damaged)?;
    if whole > bytes.len() {
        return Err(Refused::Damaged);
    }
    Ok(Size { head, body, whole })
}

/// That a value and everything in it is written as DER writes it, as far as lengths go: none is open, and none is
/// longer than it has to be.
pub(crate) fn is_strict(whole: &[u8], depth: u8) -> bool {
    let (Some(depth), Ok(size)) = (depth.checked_sub(1), measure(whole, 0)) else {
        return false;
    };
    let shortest = write_head(whole[0], size.body);
    if size.whole != whole.len() || whole[..size.head] != shortest[..] {
        return false;
    }
    if whole[0] & CONSTRUCTED == 0 {
        return true;
    }
    let mut rest = &whole[size.head..];
    while !rest.is_empty() {
        let Ok(size) = measure(rest, 0) else {
            return false;
        };
        let (one, others) = rest.split_at(size.whole);
        if !is_strict(one, depth) {
            return false;
        }
        rest = others;
    }
    true
}

fn write_head(tag: u8, length: usize) -> Vec<u8> {
    let mut head = vec![tag];
    let digits = length.to_be_bytes();
    let from = digits
        .iter()
        .position(|digit| *digit != 0)
        .unwrap_or(digits.len() - 1);
    let digits = &digits[from..];
    if length >= 0x80 {
        // At most eight.
        head.push(0x80 | digits.len().to_le_bytes()[0]);
    }
    head.extend_from_slice(digits);
    head
}

/// One value out of its parts.
pub(crate) fn write(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let length = parts.iter().map(|part| part.len()).sum();
    let mut whole = write_head(tag, length);
    whole.reserve(length);
    for part in parts {
        whole.extend_from_slice(part);
    }
    whole
}

/// A small number.
pub(crate) fn number(value: u8) -> Vec<u8> {
    // From 128 on a zero in front keeps it from being negative.
    let digits: &[u8] = if value < 0x80 { &[value] } else { &[0, value] };
    write(INTEGER, &[digits])
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn one(bytes: &[u8]) -> Result<Element<'_>, Refused> {
        let mut reader = Reader::new(bytes);
        let element = reader.next()?.ok_or(Refused::Damaged)?;
        reader.end()?;
        Ok(element)
    }

    #[test]
    fn every_length_is_read_as_it_is_written() {
        for length in [0, 1, 127, 128, 255, 256, 65_535, 65_536, 20_000_000] {
            let body = vec![7; length];
            let whole = write(OCTETS, &[&body]);
            let element = one(&whole).unwrap();
            assert_eq!((element.tag, element.body.len()), (OCTETS, length));
            assert_eq!(element.whole, whole);
            assert!(is_strict(&whole, 1));
        }
    }

    #[test]
    fn open_lengths_end_where_their_own_zeros_are() {
        let inner = [0x24, 0x80, 4, 2, 0, 0, 4, 1, 9, 0, 0];
        let outer = [&[0x30, 0x80][..], &inner, &[2, 1, 5], &[0, 0]].concat();
        let element = one(&outer).unwrap();
        let mut inside = element.inside();
        assert_eq!(inside.next().unwrap().unwrap().body, &inner[2..9]);
        assert_eq!(inside.next().unwrap().unwrap().body, [5]);
        inside.end().unwrap();
        assert!(!is_strict(&outer, 9));
    }

    #[test]
    fn what_is_no_value_is_refused() {
        for wrong in [
            &[][..],
            &[4],
            &[4, 1],
            &[4, 0x80, 0, 0],
            &[4, 0x81],
            &[4, 0x85, 0, 0, 0, 0, 0],
            &[4, 0x84, 0xff, 0xff, 0xff, 0xff],
            &[4, 0xff],
            &[0x1f, 1, 1],
            &[0, 0],
            &[0x30, 0x80],
            &[0x30, 0x80, 0],
            &[0x30, 0x80, 4, 1],
            &[4, 0, 0],
        ] {
            assert_eq!(one(wrong), Err(Refused::Damaged), "{wrong:x?}");
        }
        let deep = [[0x30, 0x80].repeat(100_000), vec![0; 200_000]].concat();
        assert_eq!(one(&deep), Err(Refused::Damaged));
    }

    #[test]
    fn a_length_that_could_be_shorter_is_not_strict() {
        for (bytes, strict) in [
            (&[4, 1, 0][..], true),
            (&[4, 0x81, 1, 0], false),
            (&[0x30, 3, 4, 1, 0], true),
            (&[0x30, 4, 4, 0x81, 1, 0], false),
            (&[0x30, 1, 4], false),
            (&[4, 1, 0, 0], false),
        ] {
            assert_eq!(is_strict(bytes, 5), strict, "{bytes:x?}");
        }
        assert!(!is_strict(&[0x30, 2, 0x30, 0], 1));
    }

    #[test]
    fn numbers_are_never_negative() {
        assert_eq!(number(16), [2, 1, 16]);
        assert_eq!(number(200), [2, 2, 0, 200]);
    }

    proptest! {
        #[test]
        fn nothing_makes_it_panic(bytes in proptest::collection::vec(any::<u8>(), 0..200)) {
            let mut reader = Reader::new(&bytes);
            while let Ok(Some(element)) = reader.next() {
                prop_assert!(element.body.len() < element.whole.len());
            }
            is_strict(&bytes, 9);
        }
    }
}
