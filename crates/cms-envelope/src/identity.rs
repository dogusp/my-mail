//! Whom a certificate names, who says so, and for how long.

use crate::Refused;
use crate::der::{OID, Reader, SEQUENCE, SET, context, plain_context};
use crate::owner::{Fields, extensions};

const OTHER_NAMES: &[u8] = &[0x55, 0x1d, 0x11];
/// An address with letters of every language before the `@` (RFC 9598).
const ANY_ADDRESS: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x08, 0x09];
/// Where addresses stood in old certificates.
const OLD_ADDRESS: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x01];
const COMMON_NAME: &[u8] = &[0x55, 0x04, 0x03];
const ORGANISATION: &[u8] = &[0x55, 0x04, 0x0a];

const UTF8: u8 = 0x0c;
const PRINTABLE: u8 = 0x13;
const T61: u8 = 0x14;
const IA5: u8 = 0x16;
const UTC: u8 = 0x17;
const GENERALIZED: u8 = 0x18;
const UNIVERSAL: u8 = 0x1c;
const BMP: u8 = 0x1e;

/// What stands in a certificate about the person it is for. **A claim:** it is worth what the chain above it is.
///
/// The texts are as whoever made the certificate wrote them. Before one is shown it has to be cleaned.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Identity {
    /// Every address it names.
    pub addresses: Vec<String>,
    /// The person's or the company's name, empty if there is none.
    pub name: String,
    /// Who made it: the company, or whatever name it has.
    pub issuer: String,
    /// The first second it is valid, since 1970.
    pub from: i64,
    /// The last.
    pub until: i64,
    /// The public key, as it stands there. Two certificates of one person often have the same.
    pub key: Vec<u8>,
}

impl Identity {
    /// Reads it from a certificate (DER).
    ///
    /// # Errors
    /// [`Refused::Damaged`] if this is no certificate, or a part of it cannot be read.
    pub fn of_certificate(certificate: &[u8]) -> Result<Self, Refused> {
        let fields = Fields::read(certificate)?;
        let mut rest = fields.rest;
        let mut times = rest.expect(SEQUENCE)?.inside();
        let (from, until) = (time(&mut times)?, time(&mut times)?);
        times.end()?;
        let subject = Names::read(rest.expect(SEQUENCE)?.inside())?;
        let key = rest.expect(SEQUENCE)?.whole.to_vec();
        let mut issuer = Reader::new(fields.issuer);
        let issuer = Names::read(issuer.expect(SEQUENCE)?.inside())?;
        let mut addresses = subject.addresses;
        for (name, value) in extensions(certificate)? {
            if name == OTHER_NAMES {
                read_other_names(value, &mut addresses)?;
            }
        }
        Ok(Self {
            addresses,
            name: subject.person.or(subject.organisation).unwrap_or_default(),
            issuer: issuer.organisation.or(issuer.person).unwrap_or_default(),
            from,
            until,
            key,
        })
    }
}

impl Identity {
    /// A moment as certificates write it, `20261223000000Z` or `261223000000Z`, in seconds since 1970.
    #[must_use]
    pub fn moment(text: &str) -> Option<i64> {
        let tag = if text.len() == 13 { UTC } else { GENERALIZED };
        read_time(tag, text.as_bytes()).ok()
    }
}

#[derive(Default)]
struct Names {
    person: Option<String>,
    organisation: Option<String>,
    addresses: Vec<String>,
}

impl Names {
    fn read(mut list: Reader<'_>) -> Result<Self, Refused> {
        let mut found = Self::default();
        while let Some(set) = list.next()? {
            if !set.is(SET) {
                return Err(Refused::Damaged);
            }
            let mut set = set.inside();
            while let Some(one) = set.next()? {
                let mut one = one.inside();
                let kind = one.expect(OID)?.body;
                let value = one.next()?.ok_or(Refused::Damaged)?;
                let Some(value) = text(value.tag, value.body) else {
                    continue;
                };
                match kind {
                    // The last one is the closest to the person.
                    COMMON_NAME => found.person = Some(value),
                    ORGANISATION => found.organisation = Some(value),
                    OLD_ADDRESS => found.addresses.push(value),
                    _ => {}
                }
            }
        }
        Ok(found)
    }
}

fn read_other_names(value: &[u8], addresses: &mut Vec<String>) -> Result<(), Refused> {
    let mut outer = Reader::new(value);
    let mut list = outer.expect(SEQUENCE)?.inside();
    outer.end()?;
    while let Some(name) = list.next()? {
        if name.is(plain_context(1)) {
            addresses.extend(text(IA5, name.body));
        } else if name.is(context(0)) {
            let mut other = name.inside();
            if other.expect(OID)?.body == ANY_ADDRESS {
                let mut value = other.expect(context(0))?.inside();
                addresses.extend(text(UTF8, value.expect(UTF8)?.body));
            }
        }
    }
    Ok(())
}

/// Text in one of the ways certificates have. `None` for what is none: a name nobody can read is no name.
fn text(tag: u8, bytes: &[u8]) -> Option<String> {
    match tag {
        UTF8 => std::str::from_utf8(bytes).ok().map(str::to_owned),
        PRINTABLE | IA5 => bytes
            .is_ascii()
            .then(|| String::from_utf8_lossy(bytes).into_owned()),
        // Whoever writes it means Latin 1, whatever the standard says.
        T61 => Some(bytes.iter().copied().map(char::from).collect()),
        BMP => {
            let (pairs, rest) = bytes.as_chunks::<2>();
            let units = pairs.iter().map(|pair| u16::from_be_bytes(*pair));
            let text = char::decode_utf16(units).collect::<Result<_, _>>();
            text.ok().filter(|_| rest.is_empty())
        }
        UNIVERSAL => {
            let (fours, rest) = bytes.as_chunks::<4>();
            let text = fours
                .iter()
                .map(|four| char::from_u32(u32::from_be_bytes(*four)));
            text.collect::<Option<_>>().filter(|_| rest.is_empty())
        }
        _ => None,
    }
}

/// `YYMMDDHHMMSSZ` or `YYYYMMDDHHMMSSZ`, the only ways RFC 5280 allows, in seconds since 1970.
fn time(reader: &mut Reader<'_>) -> Result<i64, Refused> {
    let element = reader.next()?.ok_or(Refused::Damaged)?;
    read_time(element.tag, element.body)
}

fn read_time(tag: u8, text: &[u8]) -> Result<i64, Refused> {
    let digits = text.strip_suffix(b"Z").ok_or(Refused::Damaged)?;
    if !digits.iter().all(u8::is_ascii_digit) {
        return Err(Refused::Damaged);
    }
    let pairs: Vec<_> = digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[tens, ones]| i64::from(tens - b'0') * 10 + i64::from(ones - b'0'))
        .collect();
    let (year, rest) = match (tag, digits.len(), &pairs[..]) {
        (UTC, 12, [year, rest @ ..]) => (year + if *year < 50 { 2000 } else { 1900 }, rest),
        (GENERALIZED, 14, [century, year, rest @ ..]) => (century * 100 + year, rest),
        _ => return Err(Refused::Damaged),
    };
    let &[month, day, hour, minute, second] = rest else {
        return Err(Refused::Damaged);
    };
    let is_leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap => 29,
        2 => 28,
        _ => return Err(Refused::Damaged),
    };
    if !(1..=days).contains(&day) || hour > 23 || minute > 59 || second > 59 {
        return Err(Refused::Damaged);
    }
    // Days since 1970, with years that begin in March, so that the 29th of February is the last day of one.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let leaps = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    let days = 365 * year + leaps + (153 * month + 2) / 5 + day - 1 - 719_468;
    Ok(((days * 24 + hour) * 60 + minute) * 60 + second)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;

    use super::*;
    use crate::der::{INTEGER, OCTETS, write};

    fn name(parts: &[(&[u8], u8, &[u8])]) -> Vec<u8> {
        let sets = parts.iter().map(|(kind, tag, value)| {
            let one = write(SEQUENCE, &[&write(OID, &[kind]), &write(*tag, &[value])]);
            write(SET, &[&one])
        });
        write(SEQUENCE, &[&sets.collect::<Vec<_>>().concat()])
    }

    fn certificate(issuer: &[u8], subject: &[u8], other_names: &[u8]) -> Vec<u8> {
        let empty = write(SEQUENCE, &[]);
        let times = write(
            SEQUENCE,
            &[
                &write(UTC, &[b"261223000000Z"]),
                &write(GENERALIZED, &[b"20500301120000Z"]),
            ],
        );
        let extension = write(
            SEQUENCE,
            &[
                &write(OID, &[OTHER_NAMES]),
                &write(OCTETS, &[&write(SEQUENCE, &[other_names])]),
            ],
        );
        let extensions = write(context(3), &[&write(SEQUENCE, &[&extension])]);
        let number = write(INTEGER, &[&[1]]);
        let inner: [&[u8]; 7] = [
            &number,
            &empty,
            issuer,
            &times,
            subject,
            &empty,
            &extensions,
        ];
        write(SEQUENCE, &[&write(SEQUENCE, &inner)])
    }

    #[test]
    fn a_certificate_says_who_and_how_long() {
        let issuer = name(&[
            (COMMON_NAME, UTF8, b"CA 1"),
            (ORGANISATION, T61, b"Caf\xe9"),
        ]);
        let subject = name(&[
            (ORGANISATION, PRINTABLE, b"Example Ltd"),
            (COMMON_NAME, BMP, &[0, b'M', 0x01, 0x41]),
            (OLD_ADDRESS, IA5, b"old@example.org"),
        ]);
        let any = write(
            context(0),
            &[
                &write(OID, &[ANY_ADDRESS]),
                &write(
                    context(0),
                    &[&write(UTF8, &["mära@example.org".as_bytes()])],
                ),
            ],
        );
        let web = write(plain_context(2), &[b"www.example.org"]);
        let mail = write(plain_context(1), &[b"mara@example.org"]);
        let read =
            Identity::of_certificate(&certificate(&issuer, &subject, &[web, mail, any].concat()))
                .unwrap();
        assert_eq!(
            read.addresses,
            ["old@example.org", "mara@example.org", "mära@example.org"]
        );
        assert_eq!((&*read.name, &*read.issuer), ("MŁ", "Café"));
        assert_eq!((read.from, read.until), (1_797_984_000, 2_529_748_800));
        assert_eq!(read.key, write(SEQUENCE, &[]));
    }

    #[test]
    fn what_cannot_be_read_is_no_name() {
        assert_eq!(text(UTF8, &[0xff]), None);
        assert_eq!(text(IA5, &[0xe9]), None);
        assert_eq!(text(BMP, &[0, b'M', 0]), None);
        assert_eq!(text(BMP, &[0xd8, 0]), None);
        assert_eq!(text(UNIVERSAL, &[0, 0, 0, b'M']).unwrap(), "M");
        assert_eq!(text(UNIVERSAL, &[0, 0x11, 0, 0]), None);
        assert_eq!(text(0x02, b"M"), None);
        let nobody = name(&[]);
        let read = Identity::of_certificate(&certificate(&nobody, &nobody, &[])).unwrap();
        assert!(read.name.is_empty() && read.issuer.is_empty() && read.addresses.is_empty());
    }

    #[test]
    fn only_real_times_are_times() {
        let read = |tag, text: &str| time(&mut Reader::new(&write(tag, &[text.as_bytes()])));
        assert_eq!(read(UTC, "700101000000Z"), Ok(0));
        assert_eq!(read(UTC, "500101000000Z"), Ok(-631_152_000));
        assert_eq!(read(GENERALIZED, "20240229235959Z"), Ok(1_709_251_199));
        for bad in [
            "20230229000000Z",
            "20231301000000Z",
            "20230001000000Z",
            "20230100000000Z",
            "20230101240000Z",
            "20230101006000Z",
            "20230101000060Z",
            "20230101000000",
            "2023010100000aZ",
            "230101000000Z",
        ] {
            assert_eq!(read(GENERALIZED, bad), Err(Refused::Damaged), "{bad}");
        }
        assert_eq!(read(UTF8, "700101000000Z"), Err(Refused::Damaged));
        assert_eq!(Identity::moment("700101000001Z"), Some(1));
        assert_eq!(Identity::moment("19700101000001Z"), Some(1));
        assert_eq!(Identity::moment("soon"), None);
    }

    proptest! {
        #[test]
        fn nothing_breaks_it(bytes: Vec<u8>, at: usize, byte: u8) {
            let _ = Identity::of_certificate(&bytes);
            let mara = name(&[(COMMON_NAME, UTF8, b"Mara")]);
            let mut good = certificate(&mara, &mara, &write(plain_context(1), &[b"a@example.org"]));
            let at = at % good.len();
            good[at] = byte;
            let _ = Identity::of_certificate(&good);
        }
    }
}
