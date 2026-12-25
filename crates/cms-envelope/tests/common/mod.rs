//! Encrypted messages put together by hand, as mail programs write them. Nothing in them is really encrypted.
#![allow(dead_code, unreachable_pub, clippy::unwrap_used)]

pub const ENVELOPED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 3];
pub const AUTHENTICATED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 16, 1, 23];
pub const SIGNED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 2];
pub const DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1];
pub const AES256_CBC: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 42];
pub const AES256_GCM: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 46];
const WRAP256: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 1, 45];
const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1];
const EC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 2, 1];
/// One-pass ECDH with SHA-256.
const ECDH: &[u8] = &[0x2b, 0x81, 4, 1, 11, 1];
const KEY_ID: &[u8] = &[0x55, 0x1d, 0x0e];

/// One value, its length as short as it can be.
pub fn der(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    let digits = body.len().to_be_bytes();
    let from = digits.iter().position(|digit| *digit != 0).unwrap_or(7);
    let mut all = vec![tag];
    if body.len() >= 0x80 {
        all.push(0x80 | u8::try_from(8 - from).unwrap());
    }
    all.extend_from_slice(&digits[from..]);
    all.extend_from_slice(&body);
    all
}

/// One value with its length left open.
pub fn open(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    [&[tag, 0x80][..], &parts.concat(), &[0, 0]].concat()
}

/// Whose certificate it is.
#[derive(Clone, Copy)]
pub struct Person {
    pub issuer: &'static [u8],
    pub serial: &'static [u8],
    pub key_id: Option<&'static [u8]>,
}

pub const MARA: Person = Person {
    issuer: b"An issuer",
    serial: &[1, 2, 3],
    key_id: Some(b"Mara's key"),
};
pub const OSKAR: Person = Person {
    issuer: b"An issuer",
    serial: &[1, 2, 4],
    key_id: None,
};

impl Person {
    fn issuer(&self) -> Vec<u8> {
        der(0x30, &[&der(0x0c, &[self.issuer])])
    }

    pub fn certificate(&self) -> Vec<u8> {
        self.with_usage(&[3, 1, 0])
    }

    /// With this as the value that says what its key is for.
    pub fn with_usage(&self, usage: &[u8]) -> Vec<u8> {
        self.with_usage_and(usage, &[])
    }

    /// The same, with this as the value that says whether it makes certificates, if there is one.
    pub fn with_usage_and(&self, usage: &[u8], constraints: &[u8]) -> Vec<u8> {
        let nothing = der(0x30, &[]);
        let constraints = if constraints.is_empty() {
            Vec::new()
        } else {
            der(
                0x30,
                &[
                    &der(6, &[&[0x55, 0x1d, 0x13]]),
                    &[1, 1, 0xff],
                    &der(4, &[constraints]),
                ],
            )
        };
        let usage = der(
            0x30,
            &[
                &der(6, &[&[0x55, 0x1d, 0x0f]]),
                &[1, 1, 0xff],
                &der(4, &[usage]),
            ],
        );
        let key_id = self.key_id.map_or_else(Vec::new, |key_id| {
            der(0x30, &[&der(6, &[KEY_ID]), &der(4, &[&der(4, &[key_id])])])
        });
        let fields = der(
            0x30,
            &[
                &der(0xa0, &[&[2, 1, 2]]),
                &der(2, &[self.serial]),
                &nothing,
                &self.issuer(),
                &nothing,
                &nothing,
                &nothing,
                &der(0xa3, &[&der(0x30, &[&usage, &constraints, &key_id])]),
            ],
        );
        der(0x30, &[&fields, &nothing, &der(3, &[&[0, 1]])])
    }

    pub fn by_number(&self) -> Vec<u8> {
        der(0x30, &[&self.issuer(), &der(2, &[self.serial])])
    }

    pub fn by_key(&self, tag: u8) -> Vec<u8> {
        match (tag, self.key_id.unwrap()) {
            (0x80, id) => der(0x80, &[id]),
            (tag, id) => der(tag, &[&der(4, &[id])]),
        }
    }
}

/// An entry for an RSA key.
pub fn rsa(name: &[u8], key: &[u8]) -> Vec<u8> {
    let way = der(0x30, &[&der(6, &[RSA]), &[5, 0]]);
    der(0x30, &[&[2, 1, 0], name, &way, &der(4, &[key])])
}

/// An entry for keys on a curve, one for each name.
pub fn curve(names: &[Vec<u8>], key: &[u8], point: &[u8]) -> Vec<u8> {
    let public = der(
        0xa1,
        &[&der(0x30, &[&der(6, &[EC_KEY])]), &der(3, &[&[0], point])],
    );
    let way = der(
        0x30,
        &[&der(6, &[ECDH]), &der(0x30, &[&der(6, &[WRAP256])])],
    );
    let readers: Vec<_> = names
        .iter()
        .map(|name| der(0x30, &[name, &der(4, &[key])]))
        .collect();
    der(
        0xa1,
        &[
            &[2, 1, 3],
            &der(0xa0, &[&public]),
            &der(0xa1, &[&der(4, &[b"mixed in"])]),
            &way,
            &der(0x30, &[&readers.concat()]),
        ],
    )
}

/// How the message is written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Form {
    /// At once, with every length.
    Whole,
    /// While it is encrypted, so that lengths are open and the content is in pieces.
    Streamed,
}

/// The content of every message here.
pub const CONTENT: &[u8] = b"sixteen bytes and sixteen more..";

pub fn cbc() -> Vec<u8> {
    der(0x30, &[&der(6, &[AES256_CBC]), &der(4, &[&[7; 16]])])
}

pub fn gcm() -> Vec<u8> {
    let values = der(0x30, &[&der(4, &[&[7; 12]]), &[2, 1, 16]]);
    der(0x30, &[&der(6, &[AES256_GCM]), &values])
}

/// A whole message; `after` is what stands behind the content.
pub fn message(
    kind: &[u8],
    form: Form,
    entries: &[Vec<u8>],
    cipher: &[u8],
    after: &[u8],
) -> Vec<u8> {
    let write = if form == Form::Whole { der } else { open };
    let content = match form {
        Form::Whole => der(0x80, &[CONTENT]),
        Form::Streamed => {
            let (one, two) = CONTENT.split_at(10);
            open(0xa0, &[&der(4, &[one]), &der(4, &[]), &der(4, &[two])])
        }
    };
    let content = write(0x30, &[&der(6, &[DATA]), cipher, &content]);
    let inner = write(
        0x30,
        &[
            &[2, 1, 2],
            &der(0x31, &[&entries.concat()]),
            &content,
            after,
        ],
    );
    write(0x30, &[&der(6, &[kind]), &write(0xa0, &[&inner])])
}

pub fn enveloped(form: Form, entries: &[Vec<u8>]) -> Vec<u8> {
    message(ENVELOPED, form, entries, &cbc(), &[])
}

/// A point as far as anybody looks at it here.
pub fn point() -> Vec<u8> {
    [&[4][..], &[9; 64]].concat()
}

const PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 13];
const PBKDF2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 12];
const PBMAC1: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 5, 14];
const ENCRYPTED: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 6];
const SHA256: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 1];
const X509: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 22, 1];

/// A number as it is written.
fn number(number: u32) -> Vec<u8> {
    let digits = number.to_be_bytes();
    let from = digits.iter().position(|digit| *digit != 0).unwrap_or(3);
    let zero: &[u8] = if digits[from] >= 0x80 { &[0] } else { &[] };
    der(2, &[zero, &digits[from..]])
}

fn derivation(rounds: u32) -> Vec<u8> {
    let values = der(0x30, &[&der(4, &[&[1; 8]]), &number(rounds)]);
    der(0x30, &[&der(6, &[PBKDF2]), &values])
}

/// How our own keys are encrypted.
pub fn way(rounds: u32) -> Vec<u8> {
    let cipher = der(0x30, &[&der(6, &[AES256_CBC]), &der(4, &[&[7; 16]])]);
    let values = der(0x30, &[&derivation(rounds), &cipher]);
    der(0x30, &[&der(6, &[PBES2]), &values])
}

/// How they were before: the last number says with what.
pub fn old_way(kind: u8, rounds: u32) -> Vec<u8> {
    let name = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 1, kind];
    let values = der(0x30, &[&der(4, &[&[1; 8]]), &number(rounds)]);
    der(0x30, &[&der(6, &[&name]), &values])
}

/// An encrypted private key.
pub fn key_file(rounds: u32) -> Vec<u8> {
    der(0x30, &[&way(rounds), &der(4, &[&[9; 48]])])
}

/// Something in a list: its kind is the last number of its name.
pub fn bag(kind: u8, value: &[u8]) -> Vec<u8> {
    let name = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 12, 10, 1, kind];
    der(0x30, &[&der(6, &[&name]), &der(0xa0, &[value])])
}

pub fn certificate_bag(certificate: &[u8]) -> Vec<u8> {
    let inside = der(0xa0, &[&der(4, &[certificate])]);
    bag(3, &der(0x30, &[&der(6, &[X509]), &inside]))
}

/// A part of a file in the open.
pub fn plain_part(content: &[u8]) -> Vec<u8> {
    let inside = der(0xa0, &[&der(4, &[content])]);
    der(0x30, &[&der(6, &[DATA]), &inside])
}

/// One that is encrypted. The content is the value as it stands there, with its tag.
pub fn locked_part(way: &[u8], content: &[u8]) -> Vec<u8> {
    let content = der(0x30, &[&der(6, &[DATA]), way, content]);
    let value = der(0x30, &[&der(2, &[&[0]]), &content]);
    der(0x30, &[&der(6, &[ENCRYPTED]), &der(0xa0, &[&value])])
}

/// The seal around a file, of the usual kind or the newest.
pub fn file_seal(is_new: bool, rounds: u32) -> Vec<u8> {
    let way = if is_new {
        let mac = der(0x30, &[&der(6, &[SHA256])]);
        let values = der(0x30, &[&derivation(rounds), &mac]);
        der(0x30, &[&der(6, &[PBMAC1]), &values])
    } else {
        der(0x30, &[&der(6, &[SHA256]), &der(5, &[])])
    };
    let digest = der(0x30, &[&way, &der(4, &[&[3; 32]])]);
    let rounds = number(if is_new { 1 } else { rounds });
    der(0x30, &[&digest, &der(4, &[&[2; 8]]), &rounds])
}

/// A file with keys.
pub fn key_store(parts: &[Vec<u8>], seal: &[u8]) -> Vec<u8> {
    let list = der(0x30, &[&parts.concat()]);
    der(0x30, &[&der(2, &[&[3]]), &plain_part(&list), seal])
}
