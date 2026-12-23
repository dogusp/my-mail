//! Keys and certificates of nobody, made for each run and thrown away.
#![allow(dead_code, unreachable_pub, clippy::unwrap_used)]

use std::time::{SystemTime, UNIX_EPOCH};

use my_mail_cms_envelope::{Envelope, KeyHeader, Owner};
use my_mail_openssl_cms::{Certificate, Error, PrivateKey, Recipient};
use openssl::asn1::Asn1Time;
use openssl::bn::BigNum;
use openssl::hash::MessageDigest;
use openssl::pkcs5::pbkdf2_hmac;
use openssl::pkey::{PKey, Private};
use openssl::rsa::Rsa;
use openssl::symm::Cipher;
use openssl::x509::extension::SubjectKeyIdentifier;
use openssl::x509::{X509, X509Extension, X509NameBuilder};

pub const PASSPHRASE: &[u8] = b"a passphrase of the tests";

pub struct Person {
    pub key: PKey<Private>,
    pub der: Vec<u8>,
    encrypted: Vec<u8>,
}

impl Person {
    pub fn new(name: &str, key: PKey<Private>) -> Self {
        let by = key.clone();
        Self::with(&by, name, key, (0, 1), Vec::new())
    }

    /// With a certificate that another key has signed, valid from one day to another (0 is today), and with these
    /// extensions.
    pub fn with(
        by: &PKey<Private>,
        name: &str,
        key: PKey<Private>,
        days: (i64, i64),
        extensions: Vec<X509Extension>,
    ) -> Self {
        let mut names = X509NameBuilder::new().unwrap();
        names.append_entry_by_text("CN", name).unwrap();
        let names = names.build();
        let mut certificate = X509::builder().unwrap();
        certificate.set_version(2).unwrap();
        let mut serial = BigNum::new().unwrap();
        serial
            .pseudo_rand(100, openssl::bn::MsbOption::ONE, false)
            .unwrap();
        certificate
            .set_serial_number(&serial.to_asn1_integer().unwrap())
            .unwrap();
        certificate.set_subject_name(&names).unwrap();
        certificate.set_issuer_name(&names).unwrap();
        certificate.set_pubkey(&key).unwrap();
        certificate.set_not_before(&day(days.0)).unwrap();
        certificate.set_not_after(&day(days.1)).unwrap();
        let key_id = SubjectKeyIdentifier::new()
            .build(&certificate.x509v3_context(None, None))
            .unwrap();
        certificate.append_extension(key_id).unwrap();
        for extension in extensions {
            certificate.append_extension(extension).unwrap();
        }
        certificate.sign(by, MessageDigest::sha256()).unwrap();
        Self {
            encrypted: key
                .private_key_to_pkcs8_passphrase(Cipher::aes_256_cbc(), PASSPHRASE)
                .unwrap(),
            key,
            der: certificate.build().to_der().unwrap(),
        }
    }

    pub fn rsa(name: &str) -> Self {
        Self::with_bits(name, 2048)
    }

    pub fn with_bits(name: &str, bits: u32) -> Self {
        Self::new(name, PKey::from_rsa(Rsa::generate(bits).unwrap()).unwrap())
    }

    pub fn curve(name: &str, curve: &str) -> Self {
        Self::new(name, PKey::ec_gen(curve).unwrap())
    }

    pub fn encrypted(&self) -> &[u8] {
        &self.encrypted
    }

    pub fn private(&self) -> PrivateKey {
        PrivateKey::read(&self.encrypted, PASSPHRASE).unwrap()
    }

    pub fn certificate(&self) -> Certificate {
        Certificate::read(&self.der).unwrap()
    }

    pub fn owner(&self) -> Owner {
        Owner::of_certificate(&self.der).unwrap()
    }

    pub fn header(&self, message: &[u8]) -> KeyHeader {
        Envelope::read(message)
            .unwrap()
            .for_owner(&self.owner())
            .unwrap()
            .unwrap()
    }
}

/// Now, and so many days later or before.
fn day(days: i64) -> Asn1Time {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    Asn1Time::from_unix(now.as_secs().cast_signed() + days * 86_400).unwrap()
}

/// Encrypts now.
pub fn encrypt(
    content: &[u8],
    all: &[Recipient],
    cipher: my_mail_cms_envelope::Cipher,
) -> Result<Vec<u8>, Error> {
    my_mail_openssl_cms::encrypt(content, all, cipher, SystemTime::now())
}

/// Text that is no more than text, always the same.
pub fn text(length: usize) -> Vec<u8> {
    let mut text = vec![0; length.max(1)];
    pbkdf2_hmac(
        b"text",
        b"of the tests",
        1,
        MessageDigest::sha256(),
        &mut text,
    )
    .unwrap();
    text.truncate(length);
    text
}
