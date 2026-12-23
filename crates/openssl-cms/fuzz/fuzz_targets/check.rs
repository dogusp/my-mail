//! Signed messages from a stranger, through OpenSSL and our own calls into it. The input is the message itself, or
//! changes to a good one, so that its inner parts are reached.
//!
//! Only the Rust side is watched by the sanitizer, and every allocation; OpenSSL's own code is not.
#![no_main]
#![allow(dead_code)]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use my_mail_cms_envelope::Signed;
use my_mail_openssl_cms::{Content, Digest, State, check};

#[path = "../../tests/common/mod.rs"]
mod common;
use common::Person;

const TEXT: &[u8] = b"signed by nobody";

static GOOD: LazyLock<[Vec<u8>; 2]> = LazyLock::new(|| {
    [Person::rsa("Mara"), Person::curve("Pia", "P-256")].map(|one| {
        let certificate = one.certificate();
        one.private()
            .sign(TEXT, &certificate, &[], Digest::Sha256)
            .unwrap()
    })
});

fuzz_target!(|input: &[u8]| {
    let Some((&way, rest)) = input.split_first() else {
        return;
    };
    let mut message = rest.to_vec();
    if let Some(good) = GOOD.get(usize::from(way)) {
        message.clone_from(good);
        for change in rest.chunks_exact(3) {
            let at = usize::from(u16::from_be_bytes([change[0], change[1]])) % message.len();
            message[at] = change[2];
        }
    }
    if let Ok(checked) = check(&message, Content::Beside(TEXT), &[]) {
        assert!(!checked.signers.is_empty() && checked.content.is_none());
        for signer in &checked.signers {
            if signer.state == State::Fits {
                assert!(signer.certificate.is_some() && signer.digest.is_some());
            }
        }
    }
    // And its safe reader, which takes the same bytes from it as the check.
    let read = Signed::read(&message).map(|read| read.signatures.len());
    if let Ok(checked) = check(&message, Content::Inside, &[]) {
        assert_eq!(read, Ok(checked.signers.len()));
        assert!(!checked.signers.is_empty() && checked.content.is_some());
    }
});
