//! The encrypted private key as we keep it (PKCS #8, RFC 8018).

use crate::Refused;
use crate::der::{Element, INTEGER, OCTETS, OID, Reader, SEQUENCE};

const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];
pub(crate) const PBKDF2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0c];
/// The most rounds from a passphrase to a key: some seconds.
const ROUNDS: u32 = 10_000_000;

/// Whether the key can be opened in some seconds, in the one form my-mail writes (PBES2 with PBKDF2). The number of
/// rounds is in the file, and one with two thousand million would keep a processor busy for a quarter of an hour.
///
/// # Errors
/// [`Refused::Damaged`], [`Refused::Unsupported`] for another form, and [`Refused::TooLarge`] for more rounds.
pub fn check_key_file(encrypted: &[u8]) -> Result<(), Refused> {
    let mut reader = Reader::new(encrypted);
    let mut outer = reader.expect(SEQUENCE)?.inside();
    reader.end()?;
    let way = outer.expect(SEQUENCE)?.inside();
    outer.expect(OCTETS)?;
    outer.end()?;
    check_way(way).map(|_| ())
}

/// The rounds of PBES2 with PBKDF2, from its `AlgorithmIdentifier`.
pub(crate) fn check_way(mut way: Reader<'_>) -> Result<u32, Refused> {
    if way.expect(OID)?.body != PBES2 {
        return Err(Refused::Unsupported);
    }
    let mut derivation = way.expect(SEQUENCE)?.inside().expect(SEQUENCE)?.inside();
    if derivation.expect(OID)?.body != PBKDF2 {
        return Err(Refused::Unsupported);
    }
    check_derivation(derivation)
}

/// The rounds of PBKDF2, from what stands behind its name.
pub(crate) fn check_derivation(mut derivation: Reader<'_>) -> Result<u32, Refused> {
    let mut values = derivation.expect(SEQUENCE)?.inside();
    values.expect(OCTETS)?;
    rounds(values.expect(INTEGER)?)
}

/// A number of rounds, if it is one somebody would wait for.
pub(crate) fn rounds(number: Element<'_>) -> Result<u32, Refused> {
    let digits = number.body;
    // A number below zero, or of more than four bytes without the zero in front.
    if digits.first().is_none_or(|first| *first >= 0x80) || digits.len() > 5 {
        return Err(Refused::TooLarge);
    }
    let rounds = digits
        .iter()
        .fold(0_u64, |sum, digit| sum << 8 | u64::from(*digit));
    match u32::try_from(rounds) {
        Ok(rounds @ 1..=ROUNDS) => Ok(rounds),
        _ => Err(Refused::TooLarge),
    }
}
