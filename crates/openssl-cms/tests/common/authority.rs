//! Somebody who makes certificates, and says which he has taken back.
#![allow(dead_code, unreachable_pub, clippy::unwrap_used)]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use openssl::asn1::Asn1Time;
use openssl::bn::BigNum;
use openssl::hash::MessageDigest;
use openssl::pkey::{PKey, Private};
use openssl::sign::Signer;
use openssl::x509::{X509, X509Builder, X509Extension, X509NameBuilder};

pub const DAY: i64 = 86_400;
/// `ecdsa-with-SHA256`.
const ECDSA: &[u8] = &[0x30, 10, 6, 8, 0x2a, 0x86, 0x48, 0xce, 0x3d, 4, 3, 2];

pub fn now() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap()
}

pub fn time(seconds: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(seconds.try_into().unwrap())
}

/// A certificate with its key.
#[derive(Clone)]
pub struct Authority {
    pub key: PKey<Private>,
    pub certificate: X509,
}

/// What a certificate is to say.
pub struct Wish<'a> {
    pub name: &'a str,
    pub key: PKey<Private>,
    /// Valid from then to then, in days from today.
    pub days: (i64, i64),
    /// Extensions as OpenSSL's settings write them.
    pub says: Vec<(&'a str, &'a str)>,
    pub hash: MessageDigest,
}

pub fn curve() -> PKey<Private> {
    PKey::ec_gen("prime256v1").unwrap()
}

impl<'a> Wish<'a> {
    pub fn authority(name: &'a str) -> Self {
        Self {
            name,
            key: curve(),
            days: (-1000, 1000),
            says: vec![
                ("basicConstraints", "critical,CA:TRUE"),
                ("keyUsage", "critical,keyCertSign,cRLSign"),
                ("subjectKeyIdentifier", "hash"),
            ],
            hash: MessageDigest::sha256(),
        }
    }

    pub fn person(name: &'a str) -> Self {
        Self {
            says: vec![
                ("basicConstraints", "CA:FALSE"),
                ("keyUsage", "digitalSignature,keyAgreement"),
                ("extendedKeyUsage", "emailProtection"),
                ("subjectAltName", "email:mara@example.org"),
            ],
            days: (-100, 100),
            ..Self::authority(name)
        }
    }

    /// It says this instead, or as well.
    pub fn says(mut self, name: &'a str, value: &'a str) -> Self {
        self.says.retain(|one| one.0 != name);
        self.says.push((name, value));
        self
    }

    pub fn days(mut self, from: i64, until: i64) -> Self {
        self.days = (from, until);
        self
    }

    /// A certificate that nobody else signed.
    pub fn alone(self) -> Authority {
        self.made(None).unwrap()
    }

    pub fn by(self, above: &Authority) -> Authority {
        self.made(Some(above)).unwrap()
    }

    /// The same, or `None` where the system does not let its library sign so.
    pub fn try_by(self, above: &Authority) -> Option<Authority> {
        self.made(Some(above))
    }

    #[allow(deprecated)] // There is no other way to write every extension.
    fn made(self, above: Option<&Authority>) -> Option<Authority> {
        let mut names = X509NameBuilder::new().unwrap();
        names.append_entry_by_text("O", self.name).unwrap();
        let names = names.build();
        let mut made: X509Builder = X509::builder().unwrap();
        made.set_version(2).unwrap();
        let mut serial = BigNum::new().unwrap();
        let one = openssl::bn::MsbOption::ONE;
        serial.pseudo_rand(100, one, false).unwrap();
        made.set_serial_number(&serial.to_asn1_integer().unwrap())
            .unwrap();
        made.set_subject_name(&names).unwrap();
        let issuer = above.map_or(&*names, |above| above.certificate.subject_name());
        made.set_issuer_name(issuer).unwrap();
        made.set_pubkey(&self.key).unwrap();
        let day = |days| Asn1Time::from_unix(now() + days * DAY).unwrap();
        made.set_not_before(&day(self.days.0)).unwrap();
        made.set_not_after(&day(self.days.1)).unwrap();
        for (name, value) in &self.says {
            let context = made.x509v3_context(above.map(|above| &*above.certificate), None);
            let one = X509Extension::new(None, Some(&context), name, value).unwrap();
            made.append_extension(one).unwrap();
        }
        let key = above.map_or(&self.key, |above| &above.key);
        made.sign(key, self.hash).ok()?;
        Some(Authority {
            certificate: made.build(),
            key: self.key,
        })
    }
}

/// One that was taken back: whose, when, and the reason's number.
pub type Entry<'a> = (&'a Authority, i64, Option<u8>);

fn write(tag: u8, body: &[u8]) -> Vec<u8> {
    let length = body.len();
    let head = match u8::try_from(length) {
        Ok(short) if short < 0x80 => vec![tag, short],
        Ok(long) => vec![tag, 0x81, long],
        _ => {
            let [.., high, low] = length.to_be_bytes();
            vec![tag, 0x82, high, low]
        }
    };
    [head, body.to_vec()].concat()
}

fn moment(seconds: i64) -> Vec<u8> {
    let text = Asn1Time::from_unix(seconds).unwrap().to_string();
    // `Dec 23 17:09:09 2026 GMT`.
    let mut parts = text.split_whitespace();
    let month = parts.next().unwrap();
    let months = "JanFebMarAprMayJunJulAugSepOctNovDec";
    let month = months.find(month).unwrap() / 3 + 1;
    let day: u8 = parts.next().unwrap().parse().unwrap();
    let clock = parts.next().unwrap().replace(':', "");
    let year = parts.next().unwrap();
    write(0x18, format!("{year}{month:02}{day:02}{clock}Z").as_bytes())
}

fn serial(of: &Authority) -> Vec<u8> {
    let number = of.certificate.serial_number().to_bn().unwrap().to_vec();
    // Never negative.
    write(
        2,
        &[&[0][..], &number].concat()[usize::from(number[0] < 0x80)..],
    )
}

/// An extension of a list that everybody has to know who reads it, by the last number of its name.
fn extension(name: u8, value: &[u8]) -> Vec<u8> {
    let inner = [&[6, 3, 0x55, 0x1d, name, 1, 1, 0xff][..], &write(4, value)];
    write(0x30, &inner.concat())
}

/// Of a list for some certificates alone (its "issuing distribution point").
fn scope(what: &[u8]) -> Vec<u8> {
    extension(28, &write(0x30, what))
}

/// For those that name this place.
pub fn only_at(place: &str) -> Vec<u8> {
    let name = write(0xa0, &write(0x86, place.as_bytes()));
    scope(&write(0xa0, &name))
}

/// For those of people.
pub fn only_people() -> Vec<u8> {
    scope(&[0x81, 1, 0xff])
}

/// For those of authorities.
pub fn only_authorities() -> Vec<u8> {
    scope(&[0x82, 1, 0xff])
}

/// For those whose key somebody else may have.
pub fn only_lost_keys() -> Vec<u8> {
    // The second bit of the reasons.
    scope(&[0x83, 2, 6, 0x40])
}

/// Of a list that has only what is new since the one with this number.
pub fn since(whole: u8, own: u8) -> Vec<u8> {
    let number = [&[6, 3, 0x55, 0x1d, 20][..], &write(4, &[2, 1, own])].concat();
    [write(0x30, &number), extension(27, &[2, 1, whole])].concat()
}

impl Authority {
    pub fn der(&self) -> Vec<u8> {
        self.certificate.to_der().unwrap()
    }

    fn signed(&self, what: &[u8], more: &[u8]) -> Vec<u8> {
        let mut signer = Signer::new(MessageDigest::sha256(), &self.key).unwrap();
        let signature = signer.sign_oneshot_to_vec(what).unwrap();
        let signature = write(3, &[&[0][..], &signature].concat());
        write(0x30, &[what, ECDSA, &signature, more].concat())
    }

    /// A list of those it has taken back, made then and good until then.
    pub fn list(&self, made: i64, until: Option<i64>, entries: &[Entry<'_>]) -> Vec<u8> {
        self.list_with(made, until, entries, &[])
    }

    /// The same with extensions, such as [`only_at`].
    pub fn list_with(
        &self,
        made: i64,
        until: Option<i64>,
        entries: &[Entry<'_>],
        extensions: &[u8],
    ) -> Vec<u8> {
        let entries = entries.iter().map(|(who, when, reason)| {
            let reason = reason.map(|reason| {
                let value = write(4, &[0x0a, 1, reason]);
                let one = write(0x30, &[&[6, 3, 0x55, 0x1d, 0x15][..], &value].concat());
                write(0x30, &one)
            });
            let entry = [serial(who), moment(*when), reason.unwrap_or_default()];
            write(0x30, &entry.concat())
        });
        let entries = entries.collect::<Vec<_>>().concat();
        let entries = if entries.is_empty() {
            entries
        } else {
            write(0x30, &entries)
        };
        let inner = [
            vec![2, 1, 1],
            ECDSA.to_vec(),
            self.certificate.subject_name().to_der().unwrap(),
            moment(made),
            until.map(moment).unwrap_or_default(),
            entries,
            if extensions.is_empty() {
                Vec::new()
            } else {
                write(0xa0, &write(0x30, extensions))
            },
        ];
        self.signed(&write(0x30, &inner.concat()), &[])
    }

    /// An answer about one certificate of `issuer`: good, or taken back then for this reason.
    pub fn answer(
        &self,
        issuer: &Authority,
        (who, made, until): (&Authority, i64, Option<i64>),
        back: Option<(i64, u8)>,
    ) -> Vec<u8> {
        let sha1 = |bytes: &[u8]| {
            let hash = openssl::hash::hash(MessageDigest::sha1(), bytes).unwrap();
            write(4, &hash)
        };
        let name = issuer.certificate.subject_name().to_der().unwrap();
        let key = issuer.key.ec_key().unwrap();
        let mut context = openssl::bn::BigNumContext::new().unwrap();
        let form = openssl::ec::PointConversionForm::UNCOMPRESSED;
        let point = key.public_key().to_bytes(key.group(), form, &mut context);
        let algorithm = [0x30, 9, 6, 5, 0x2b, 0x0e, 3, 2, 0x1a, 5, 0];
        let id = [
            algorithm.to_vec(),
            sha1(&name),
            sha1(&point.unwrap()),
            serial(who),
        ];
        let status = match back {
            None => vec![0x80, 0],
            Some((when, reason)) => {
                let reason = write(0xa0, &[0x0a, 1, reason]);
                write(0xa1, &[moment(when), reason].concat())
            }
        };
        let until = until.map(|until| write(0xa0, &moment(until)));
        let one = [
            write(0x30, &id.concat()),
            status,
            moment(made),
            until.unwrap_or_default(),
        ];
        let own = self.certificate.subject_name().to_der().unwrap();
        let all = write(0x30, &write(0x30, &one.concat()));
        let inner = [write(0xa1, &own), moment(made), all];
        let certificate = write(0xa0, &write(0x30, &self.der()));
        let basic = self.signed(&write(0x30, &inner.concat()), &certificate);
        let kind = [6, 9, 0x2b, 6, 1, 5, 5, 7, 0x30, 1, 1];
        let bytes = write(0x30, &[&kind[..], &write(4, &basic)].concat());
        write(0x30, &[&[0x0a, 1, 0][..], &write(0xa0, &bytes)].concat())
    }
}
