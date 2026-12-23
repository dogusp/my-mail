//! What a stranger writes, through Sequoia and our own calls into it: the inside of an encrypted message, which only
//! he and the reader see, signatures, and keys. The input is the thing itself, or changes to a good one.
//!
//! Only the Rust side is watched by the sanitizer; OpenSSL's own code is not.
#![no_main]

use std::io::Write;
use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use my_mail_seal::facts::PgpState;
use my_mail_seal_helper::fuzzing::{check, look_at, open};
use sequoia_openpgp::Cert;
use sequoia_openpgp::cert::CertBuilder;
use sequoia_openpgp::crypto::SessionKey;
use sequoia_openpgp::policy::StandardPolicy;
use sequoia_openpgp::serialize::MarshalInto;
use sequoia_openpgp::serialize::stream::{Encryptor, LiteralWriter, Message, Signer};
use sequoia_openpgp::types::SymmetricAlgorithm;

const KEY: [u8; 32] = [7; 32];
const TEXT: &[u8] = b"signed by nobody";

struct Good {
    cert: Cert,
    public: Vec<u8>,
    inside: Vec<u8>,
    signature: Vec<u8>,
    now: i64,
}

fn signed(cert: &Cert, is_beside: bool) -> Vec<u8> {
    let policy = StandardPolicy::new();
    let key = cert
        .keys()
        .with_policy(&policy, None)
        .secret()
        .for_signing();
    let pair = key.last().unwrap().key().clone().into_keypair().unwrap();
    let mut out = Vec::new();
    let signer = Signer::new(Message::new(&mut out), pair).unwrap();
    if is_beside {
        let mut signer = signer.detached().build().unwrap();
        signer.write_all(TEXT).unwrap();
        signer.finalize().unwrap();
    } else {
        let mut text = LiteralWriter::new(signer.build().unwrap()).build().unwrap();
        text.write_all(TEXT).unwrap();
        text.finalize().unwrap();
    }
    out
}

static GOOD: LazyLock<Good> = LazyLock::new(|| {
    let cert = CertBuilder::general_purpose(["Mara <mara@example.org>"]);
    let cert = cert.generate().unwrap().0;
    let since = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap();
    Good {
        public: cert.clone().strip_secret_key_material().to_vec().unwrap(),
        inside: signed(&cert, false),
        signature: signed(&cert, true),
        now: i64::try_from(since.as_secs()).unwrap() + 60,
        cert,
    }
});

/// Encrypts any bytes as if they were packets.
fn sealed(inside: &[u8]) -> Vec<u8> {
    let policy = StandardPolicy::new();
    let keys = GOOD.cert.keys().with_policy(&policy, None);
    let mut out = Vec::new();
    let message = Message::new(&mut out);
    let session: SessionKey = KEY[..].into();
    let made = Encryptor::with_session_key(message, SymmetricAlgorithm::AES256, session);
    let made = made
        .unwrap()
        .add_recipients(keys.for_transport_encryption());
    let mut made = made.build().unwrap();
    made.write_all(inside).unwrap();
    made.finalize().unwrap();
    out
}

fuzz_target!(|input: &[u8]| {
    let Some((&way, rest)) = input.split_first() else {
        return;
    };
    let good = match way % 3 {
        0 => &GOOD.inside,
        1 => &GOOD.signature,
        _ => &GOOD.public,
    };
    let mut bytes = rest.to_vec();
    if way < 128 {
        bytes.clone_from(good);
        for change in rest.chunks_exact(3) {
            let at = usize::from(u16::from_be_bytes([change[0], change[1]])) % bytes.len();
            bytes[at] = change[2];
        }
    }
    let keys = [GOOD.public.clone()];
    let signatures = match way % 3 {
        0 => {
            let ticket = [&[9][..], &KEY].concat().into();
            let message = sealed(&bytes);
            match open(&ticket, &keys, Vec::new(), GOOD.now, &message) {
                Some((text, _, signatures)) => {
                    // Whoever fits here signed this and nothing else.
                    let fits = signatures.iter().any(|one| one.state == PgpState::Fits);
                    assert!(!fits || text == TEXT);
                    signatures
                }
                None => return,
            }
        }
        1 => check(&bytes, &keys, Vec::new(), GOOD.now, TEXT).unwrap_or_default(),
        _ => {
            let _ = look_at(&[bytes.clone(), GOOD.public.clone()], GOOD.now);
            return;
        }
    };
    assert!(signatures.len() <= 32);
    for one in signatures {
        assert!(one.state != PgpState::Fits || one.key.is_some());
    }
});
