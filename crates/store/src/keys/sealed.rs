//! Whether a private key is under a passphrase, and whether a public one is public, seen from their form alone.
//!
//! `my-mail-seal` makes no other, and tries each private one by opening it. This is the last look before it is on the disk,
//! where a readable one could never be taken back for certain. It opens nothing. **What it doesn't know is refused**: a packet
//! nobody expects, a cipher without a name, a way from the passphrase to the key it hasn't heard of. So a newer way has to be
//! written down here first.

use super::KeyKind;

/// Packets of OpenPGP (RFC 9580, 5).
const SIGNATURE: u8 = 2;
const SECRET_KEY: u8 = 5;
const PUBLIC_KEY: u8 = 6;
const SECRET_SUBKEY: u8 = 7;
const USER_ID: u8 = 13;
const PUBLIC_SUBKEY: u8 = 14;
const USER_ATTRIBUTE: u8 = 17;
/// How the secret part of one is protected: with a check for changes (253, 254), and GNU's note that it is not here (`S2K`
/// 101), which other programs also write with the older 255.
const AEAD: u8 = 253;
const CFB: u8 = 254;
const OLD_CFB: u8 = 255;
const NOT_HERE: u8 = 101;
/// The end of what was encrypted is the check for changes: 16 bytes, or a SHA-1 of 20.
const TAG: usize = 16;
const SHA1: usize = 20;

/// Whether nothing in it can be read without its passphrase.
pub(super) fn is_sealed(kind: KeyKind, key: &[u8]) -> bool {
    match kind {
        KeyKind::OpenPgp => is_sealed_pgp(key).unwrap_or(false),
        KeyKind::Smime => is_sealed_pkcs8(key).unwrap_or(false),
    }
}

/// Whether it has the form of a public key, or a certificate, and holds nothing else.
pub(super) fn is_public(kind: KeyKind, key: &[u8]) -> bool {
    match kind {
        KeyKind::OpenPgp => is_public_pgp(key).unwrap_or(false),
        KeyKind::Smime => is_certificate(key).unwrap_or(false),
    }
}

/// One structure of DER from the start: what is in it, and what comes after it. Only a `SEQUENCE`, in the one way DER writes
/// its length.
pub(super) fn structure(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    element(bytes, 0x30)
}

fn element(bytes: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (&first, rest) = bytes.split_first()?;
    let (&short, rest) = rest.split_first()?;
    if first != tag {
        return None;
    }
    let (length, rest) = match short {
        0..=0x7f => (usize::from(short), rest),
        0x81..=0x84 => {
            let (digits, rest) = rest.split_at_checked(usize::from(short & 0x7f))?;
            let length = digits
                .iter()
                .fold(0_usize, |length, digit| length << 8 | usize::from(*digit));
            if digits[0] == 0 || length < 0x80 {
                return None;
            }
            (length, rest)
        }
        _ => return None,
    };
    rest.split_at_checked(length)
}

/// `Certificate` (RFC 5280): what is said, how it is signed, and the signature. A private key starts with a number.
fn is_certificate(bytes: &[u8]) -> Option<bool> {
    let (inside, after) = structure(bytes)?;
    let (_, inside) = structure(inside)?;
    let (_, inside) = structure(inside)?;
    let (_, rest) = element(inside, 0x03)?;
    Some(rest.is_empty() && after.is_empty())
}

/// `EncryptedPrivateKeyInfo` (RFC 5958): how, by PBES2 with PBKDF2 and AES, which is what my-mail writes, and then what came
/// out. A readable `PrivateKeyInfo` starts with a number.
fn is_sealed_pkcs8(key: &[u8]) -> Option<bool> {
    /// 1.2.840.113549.1.5.13 and .12
    const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];
    const PBKDF2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0c];
    /// 2.16.840.1.101.3.4.1, and then 2, 22 or 42: AES in CBC with 128, 192 or 256 bits.
    const AES: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01];
    const BLOCK: usize = 16;
    let (inside, after) = structure(key)?;
    let (how, inside) = structure(inside)?;
    let (what, rest) = element(inside, 0x04)?;
    let (name, how) = element(how, 0x06)?;
    let (ways, more) = structure(how)?;
    let (derivation, ways) = structure(ways)?;
    let (cipher, none) = structure(ways)?;
    let (from, derivation) = element(derivation, 0x06)?;
    let (values, last) = structure(derivation)?;
    let (cipher, start) = element(cipher, 0x06)?;
    let (start, end) = element(start, 0x04)?;
    let is_aes = matches!(cipher.strip_prefix(AES), Some([0x02 | 0x16 | 0x2a]));
    let is_all = [after, rest, more, none, last, end]
        .iter()
        .all(|rest| rest.is_empty());
    Some(
        is_all
            && name == PBES2
            && from == PBKDF2
            && !values.is_empty()
            && is_aes
            && start.len() == BLOCK
            && !what.is_empty()
            && what.len().is_multiple_of(BLOCK),
    )
}

/// The whole key: a private one first, every private part under the passphrase, and beside them only what is public in any key.
fn is_sealed_pgp(mut key: &[u8]) -> Option<bool> {
    let mut is_first = true;
    while !key.is_empty() {
        let (tag, body, rest) = packet(key)?;
        let is_fine = match tag {
            SECRET_KEY if is_first => is_sealed_part(body)?,
            SECRET_SUBKEY if !is_first => is_sealed_part(body)?,
            _ => !is_first && is_public_beside(tag),
        };
        if !is_fine {
            return Some(false);
        }
        (is_first, key) = (false, rest);
    }
    Some(!is_first)
}

fn is_public_pgp(mut key: &[u8]) -> Option<bool> {
    let mut is_first = true;
    while !key.is_empty() {
        let (tag, _, rest) = packet(key)?;
        let is_fine = if is_first {
            tag == PUBLIC_KEY
        } else {
            is_public_beside(tag)
        };
        if !is_fine {
            return Some(false);
        }
        (is_first, key) = (false, rest);
    }
    Some(!is_first)
}

/// What may stand after the first packet of any key.
fn is_public_beside(tag: u8) -> bool {
    matches!(tag, SIGNATURE | USER_ID | PUBLIC_SUBKEY | USER_ATTRIBUTE)
}

/// A packet in the newer form, the only one `my-mail-seal` writes, with its length said in one piece.
fn packet(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&head, rest) = bytes.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (length, rest) = match first {
        0..=191 => (usize::from(first), rest),
        192..=223 => {
            let (&second, rest) = rest.split_first()?;
            (
                ((usize::from(first) - 192) << 8) + usize::from(second) + 192,
                rest,
            )
        }
        224..=254 => return None,
        255 => {
            let (length, rest) = rest.split_first_chunk::<4>()?;
            (usize::try_from(u32::from_be_bytes(*length)).ok()?, rest)
        }
    };
    let (body, rest) = rest.split_at_checked(length)?;
    (head & 0xc0 == 0xc0).then_some((head & 0x3f, body, rest))
}

/// Skips a number of OpenPGP: two bytes with its length in bits, then the number.
fn number(bytes: &[u8]) -> Option<&[u8]> {
    let (bits, rest) = bytes.split_first_chunk::<2>()?;
    rest.get(usize::from(u16::from_be_bytes(*bits)).div_ceil(8)..)
}

/// Skips something with its length in one byte before it: a curve's name, or how to derive a key.
fn short(bytes: &[u8]) -> Option<&[u8]> {
    let (&length, rest) = bytes.split_first()?;
    rest.get(usize::from(length)..)
}

fn is_sealed_part(body: &[u8]) -> Option<bool> {
    let (&version, rest) = body.split_first()?;
    let rest = rest.get(4..)?; // When it was made.
    let (&algorithm, rest) = rest.split_first()?;
    let secret = match version {
        4 => match algorithm {
            1..=3 => number(number(rest)?)?,
            16 | 20 => number(number(number(rest)?)?)?,
            17 => number(number(number(number(rest)?)?)?)?,
            18 => short(number(short(rest)?)?)?,
            19 | 22 => number(short(rest)?)?,
            25 | 27 => rest.get(32..)?,
            26 => rest.get(56..)?,
            28 => rest.get(57..)?,
            _ => return None,
        },
        6 => {
            let (length, rest) = rest.split_first_chunk::<4>()?;
            rest.get(usize::try_from(u32::from_be_bytes(*length)).ok()?..)?
        }
        _ => return None,
    };
    let (&usage, how) = secret.split_first()?;
    if is_not_here(version, usage, how) {
        return Some(true);
    }
    // Version 6 says how long all of this is, and then how long the way from the passphrase is.
    let how = if version == 6 { how.get(1..)? } else { how };
    let (&cipher, how) = how.split_first()?;
    let (start, check, how) = match usage {
        AEAD => {
            let (&mode, how) = how.split_first()?;
            // The start for EAX, OCB and GCM (RFC 9580, 9.6).
            let start = match mode {
                1 => 16,
                2 => 15,
                3 => 12,
                _ => return Some(false),
            };
            (start, TAG, how)
        }
        CFB => (16, SHA1, how),
        _ => return Some(false),
    };
    let how = if version == 6 { how.get(1..)? } else { how };
    let (&derivation, how) = how.split_first()?;
    // Hashed many times with a salt, or Argon2 (RFC 9580, 3.7.1).
    let derivation = match derivation {
        3 => 1 + 8 + 1,
        4 => 16 + 3,
        _ => return Some(false),
    };
    let sealed = how.get(derivation + start..)?;
    // AES, with 128, 192 or 256 bits.
    Some(matches!(cipher, 7..=9) && sealed.len() > check)
}

/// GNU's note in place of a private part: it is somewhere else (1), or on a card, whose number follows (2). There is nothing
/// after it.
fn is_not_here(version: u8, usage: u8, how: &[u8]) -> bool {
    let is_one = version == 4 && matches!(usage, CFB | OLD_CFB);
    // After the cipher, whatever it is, and a hash that is none.
    let note = how
        .get(1..)
        .and_then(|how| how.strip_prefix(&[NOT_HERE]))
        .and_then(|how| how.get(1..))
        .and_then(|how| how.strip_prefix(b"GNU"));
    is_one
        && match note {
            Some([1]) => true,
            Some([2, length, card @ ..]) => card.len() <= 16 && card.len() == usize::from(*length),
            _ => false,
        }
}

#[cfg(test)]
pub(super) mod tests {
    use proptest::prelude::*;

    use super::*;

    /// A structure of DER.
    pub(in crate::keys) fn der(tag: u8, inside: &[u8]) -> Vec<u8> {
        let length = inside.len();
        let mut bytes = vec![tag];
        if length < 0x80 {
            bytes.push(u8::try_from(length).unwrap());
        } else {
            let digits = length.to_be_bytes();
            let digits = &digits[digits.iter().position(|digit| *digit != 0).unwrap()..];
            bytes.push(0x80 | u8::try_from(digits.len()).unwrap());
            bytes.extend(digits);
        }
        bytes.extend(inside);
        bytes
    }

    const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 13];
    const PBKDF2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 12];
    const AES: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 42];

    /// PKCS #8 under a passphrase, in this way: its name, how the key is derived, and the cipher with its start.
    fn pkcs8_by(way: &[u8], from: &[u8], cipher: &[u8], start: &[u8], inside: &[u8]) -> Vec<u8> {
        let salt = der(0x30, &[der(4, &[1; 16]), der(2, &[8, 0])].concat());
        let from = der(0x30, &[der(6, from), salt].concat());
        let cipher = der(0x30, &[der(6, cipher), der(4, start)].concat());
        let how = [der(6, way), der(0x30, &[from, cipher].concat())].concat();
        der(0x30, &[der(0x30, &how), der(4, inside)].concat())
    }

    /// The form of a sealed key of S/MIME, with this in the place of what was sealed.
    pub(in crate::keys) fn pkcs8(inside: &[u8]) -> Vec<u8> {
        let mut inside = inside.to_vec();
        inside.resize(inside.len().next_multiple_of(16), b' ');
        pkcs8_by(PBES2, PBKDF2, AES, &[2; 16], &inside)
    }

    /// The form of a certificate, with this in it.
    pub(in crate::keys) fn certificate(inside: &[u8]) -> Vec<u8> {
        let said = der(0x30, &der(4, inside));
        der(0x30, &[said, der(0x30, &[]), der(3, &[0, 1])].concat())
    }

    /// How a part is sealed, with this in the place of what was sealed: with Argon2 and OCB, as my-mail does it.
    fn sealed_by(cipher: u8, inside: &[u8]) -> Vec<u8> {
        [
            &[AEAD, cipher, 2, 4][..],
            &[1; 16 + 3],
            &[2; 15],
            inside,
            &[3; TAG],
        ]
        .concat()
    }

    /// The older way, which my-mail writes for other programs.
    fn sealed_older() -> Vec<u8> {
        [&[CFB, 9, 3, 8][..], &[1; 9], &[2; 16], &[4; SHA1 + 1]].concat()
    }

    fn part(tag: u8, public: &[u8], secret: &[u8]) -> Vec<u8> {
        packet_of(tag, &[&[4, 0, 0, 0, 1], public, secret].concat())
    }

    pub(in crate::keys) fn packet_of(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut packet = vec![0xc0 | tag, 0xff];
        packet.extend(u32::try_from(body.len()).unwrap().to_be_bytes());
        packet.extend(body);
        packet
    }

    /// The same for OpenPGP: a key with one part below it.
    pub(in crate::keys) fn pgp(inside: &[u8]) -> Vec<u8> {
        let secret = sealed_by(9, if inside.is_empty() { b"-" } else { inside });
        let ed25519 = [&[27][..], &[7; 32]].concat();
        let x25519 = [&[25][..], &[8; 32]].concat();
        [
            part(SECRET_KEY, &ed25519, &secret),
            vec![0xc0 | 0x0d, 3, b'a', b'@', b'b'],
            part(SECRET_SUBKEY, &x25519, &secret),
        ]
        .concat()
    }

    /// The form of a public key, with this as whose it is.
    pub(in crate::keys) fn public(inside: &[u8]) -> Vec<u8> {
        let key = [&[27][..], &[7; 32]].concat();
        let below = [&[25][..], &[8; 32]].concat();
        [
            part(PUBLIC_KEY, &key, &[]),
            packet_of(USER_ID, inside),
            packet_of(SIGNATURE, &[4, 0x13]),
            part(PUBLIC_SUBKEY, &below, &[]),
        ]
        .concat()
    }

    /// The public half of every kind.
    fn kinds() -> Vec<Vec<u8>> {
        let number = &[0, 9, 1, 255][..];
        let curve = &[3, 1, 2, 3][..];
        vec![
            [&[1], number, number].concat(),
            [&[16], number, number, number].concat(),
            [&[17], number, number, number, number].concat(),
            [&[18], curve, number, &[2, 8, 7]].concat(),
            [&[19], curve, number].concat(),
            [&[22], curve, number].concat(),
            [&[25][..], &[1; 32]].concat(),
            [&[26][..], &[1; 56]].concat(),
            [&[27][..], &[1; 32]].concat(),
            [&[28][..], &[1; 57]].concat(),
        ]
    }

    #[test]
    fn a_part_that_can_be_read_is_found_in_every_kind_of_key() {
        let note = |usage, rest: &[u8]| [&[usage, 0, NOT_HERE, 0][..], b"GNU", rest].concat();
        for public in kinds() {
            let key = |secret: &[u8]| part(SECRET_KEY, &public, secret);
            let below = |secret: &[u8]| part(SECRET_SUBKEY, &public, secret);
            let good = [
                sealed_by(7, b"-"),
                sealed_by(9, b"-"),
                sealed_older(),
                note(OLD_CFB, &[1]),
                note(CFB, &[1]),
                note(CFB, &[2, 3, 1, 2, 3]),
            ];
            for sealed in &good {
                assert!(is_sealed(KeyKind::OpenPgp, &key(sealed)), "{public:?}");
                let two = [key(&good[0]), below(sealed)].concat();
                assert!(is_sealed(KeyKind::OpenPgp, &two), "{public:?}");
            }
            for open in [
                // In the open; under a bare cipher; and cut off.
                vec![0, 1, 2],
                vec![9, 1],
                vec![AEAD],
                Vec::new(),
                // The older way that says nothing about changes, and the same with a note nobody knows.
                [&[OLD_CFB, 9, 3, 8][..], &[1; 60]].concat(),
                note(OLD_CFB, &[3]),
                note(OLD_CFB, &[1, 0]),
                note(OLD_CFB, &[2, 3, 1, 2, 3, 4]),
                note(OLD_CFB, &[&[2, 17][..], &[1; 17]].concat()),
                note(AEAD, &[1]),
                [&[CFB, 0, NOT_HERE, 0][..], b"GNX", &[1]].concat(),
                // Without a cipher, with one nobody uses, without a mode, and without a way from the passphrase.
                sealed_by(0, b"-"),
                sealed_by(1, b"-"),
                sealed_by(10, b"-"),
                [&[AEAD, 9, 0, 4][..], &[1; 60]].concat(),
                [&[AEAD, 9, 2, 0][..], &[1; 60]].concat(),
                [&[CFB, 0, 3, 8][..], &[1; 60]].concat(),
                [&[CFB, 9, 0, 8][..], &[1; 60]].concat(),
                // With nothing in it.
                sealed_by(9, b""),
            ] {
                assert!(
                    !is_sealed(KeyKind::OpenPgp, &key(&open)),
                    "{public:?} {open:?}"
                );
                // One such part among others is enough, above or below.
                for two in [
                    [pgp(b"x"), below(&open)].concat(),
                    [key(&open), below(&good[0])].concat(),
                ] {
                    assert!(!is_sealed(KeyKind::OpenPgp, &two), "{public:?} {open:?}");
                }
            }
        }
    }

    #[test]
    fn version_6_says_how_long_its_halves_are() {
        let key = |secret: &[u8]| {
            let mut body = vec![6, 0, 0, 0, 1, 27, 0, 0, 0, 32];
            body.extend([1; 32]);
            body.extend(secret);
            packet_of(SECRET_KEY, &body)
        };
        let aead = |cipher: u8, from: u8| {
            let how = [&[cipher, 2, 20, from][..], &[1; 19], &[2; 15]].concat();
            let length = u8::try_from(how.len()).unwrap();
            [&[AEAD, length][..], &how, &[3; TAG + 1]].concat()
        };
        assert!(is_sealed(KeyKind::OpenPgp, &key(&aead(9, 4))));
        for open in [
            aead(0, 4),
            aead(9, 0),
            vec![0, 1, 2],
            vec![9, 1, 2],
            [&[OLD_CFB, 0, NOT_HERE, 0][..], b"GNU", &[1]].concat(),
        ] {
            assert!(!is_sealed(KeyKind::OpenPgp, &key(&open)), "{open:?}");
        }
    }

    #[test]
    fn nothing_else_goes_along_with_a_key() {
        let secret = b"in the open";
        for tag in 0..64 {
            let more = packet_of(tag, secret);
            let is_known = [SIGNATURE, USER_ID, PUBLIC_SUBKEY, USER_ATTRIBUTE].contains(&tag);
            let beside = |key: Vec<u8>| [key, more.clone()].concat();
            assert_eq!(
                is_sealed(KeyKind::OpenPgp, &beside(pgp(b"x"))),
                is_known,
                "{tag}"
            );
            assert_eq!(
                is_public(KeyKind::OpenPgp, &beside(public(b"x"))),
                is_known,
                "{tag}"
            );
            // And nothing comes before it.
            let before = [more, pgp(b"x")].concat();
            assert!(!is_sealed(KeyKind::OpenPgp, &before), "{tag}");
            let before = [packet_of(tag, secret), public(b"x")].concat();
            assert!(!is_public(KeyKind::OpenPgp, &before), "{tag}");
        }
        for wrong in [pgp(b"x"), b"public".to_vec(), Vec::new(), pkcs8(b"x")] {
            assert!(!is_public(KeyKind::OpenPgp, &wrong));
        }
        assert!(!is_sealed(KeyKind::OpenPgp, &public(b"x")));
        assert!(!is_sealed(KeyKind::OpenPgp, &[]));
        // A key below another with none above it.
        let below = part(
            SECRET_SUBKEY,
            &[&[27][..], &[7; 32]].concat(),
            &sealed_by(9, b"-"),
        );
        assert!(!is_sealed(KeyKind::OpenPgp, &below));
    }

    #[test]
    fn only_a_certificate_is_the_public_half_of_smime() {
        assert!(is_public(KeyKind::Smime, &certificate(b"x")));
        let number = der(2, &[0]);
        let open = der(0x30, &[number, der(0x30, &[]), der(4, &[7; 40])].concat());
        for wrong in [
            open,
            pkcs8(b"x"),
            [certificate(b"x"), vec![0]].concat(),
            [certificate(b"x"), certificate(b"y")].concat(),
            der(0x30, &[]),
            der(
                0x30,
                &[der(0x30, &[]), der(0x30, &[]), der(3, &[0]), der(4, &[7])].concat(),
            ),
            der(
                0x30,
                &[der(0x30, &[]), der(0x30, &[]), der(4, &[7])].concat(),
            ),
            Vec::new(),
        ] {
            assert!(!is_public(KeyKind::Smime, &wrong), "{wrong:?}");
        }
    }

    #[test]
    fn only_an_encrypted_key_of_smime_is_taken() {
        assert!(is_sealed(KeyKind::Smime, &pkcs8(&[7; 300])));
        let number = der(2, &[0]);
        let open = der(0x30, &[number, der(0x30, &[]), der(4, &[7; 40])].concat());
        let nameless = der(
            0x30,
            &[der(0x30, &der(6, PBES2)), der(4, &[7; 16])].concat(),
        );
        // PKCS #12's own ways, which old programs used, are none of my-mail's.
        let old = der(0x30, &[der(0x30, &der(6, &[42, 1])), der(4, b"x")].concat());
        let more = [pkcs8(b"x"), vec![0]].concat();
        let by = |way, from, cipher, start: &[u8], inside: &[u8]| {
            pkcs8_by(way, from, cipher, start, inside)
        };
        let des = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 3, 7][..];
        for wrong in [
            open,
            nameless,
            old,
            more,
            pkcs8(b""),
            by(&PBES2[..8], PBKDF2, AES, &[2; 16], &[7; 16]),
            by(PBES2, &PBKDF2[..8], AES, &[2; 16], &[7; 16]),
            by(PBES2, PBKDF2, des, &[2; 8], &[7; 16]),
            by(PBES2, PBKDF2, &AES[..8], &[2; 16], &[7; 16]),
            by(PBES2, PBKDF2, AES, &[2; 15], &[7; 16]),
            by(PBES2, PBKDF2, AES, &[2; 16], &[7; 17]),
            Vec::new(),
            b"-----BEGIN".to_vec(),
        ] {
            assert!(!is_sealed(KeyKind::Smime, &wrong), "{wrong:?}");
        }
        assert!(!is_sealed(KeyKind::OpenPgp, &pkcs8(b"x")));
        assert!(!is_sealed(KeyKind::Smime, &pgp(b"x")));
    }

    #[test]
    fn lengths_are_read_in_the_one_way_they_are_written() {
        for length in [0, 127, 128, 255, 256, 70_000] {
            let whole = der(0x30, &vec![1; length]);
            let (inside, rest) = structure(&whole).unwrap();
            assert_eq!((inside.len(), rest.len()), (length, 0));
            assert!(structure(&whole[..whole.len() - 1]).is_none());
        }
        for wrong in [
            &[0x30, 0x81, 1, 0][..],
            &[0x30, 0x80, 0, 0],
            &[0x30, 0x82, 0, 128],
            &[0x31, 0],
        ] {
            assert!(structure(wrong).is_none());
        }
    }

    proptest! {
        /// Whatever it is given, it says something.
        #[test]
        fn nothing_makes_it_panic(bytes in proptest::collection::vec(any::<u8>(), 0..200)) {
            let _ = (is_sealed(KeyKind::OpenPgp, &bytes), is_sealed(KeyKind::Smime, &bytes));
            let _ = (is_public(KeyKind::OpenPgp, &bytes), is_public(KeyKind::Smime, &bytes));
        }

        #[test]
        fn a_changed_key_does_not_panic_either(at in 0_usize..150, byte in any::<u8>()) {
            for mut key in [pgp(b"inside"), pkcs8(b"inside")] {
                let at = at % key.len();
                key[at] = byte;
                let _ = (is_sealed(KeyKind::OpenPgp, &key), is_sealed(KeyKind::Smime, &key));
            }
        }
    }
}
