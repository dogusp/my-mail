//! What a stranger writes: no panic, and what is taken out of it can be written again, is small, and says the same.
//! The input is the message itself, or changes to a good one, so that the inner parts are reached too.
#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use my_mail_cms_envelope::{
    Capabilities, Envelope, Owner, Purposes, Signed, check_key_file, is_attributes, wrapped_key,
};

#[path = "../../tests/common/mod.rs"]
mod common;
use common::{AUTHENTICATED, Form, MARA, OSKAR, Person, curve, der, gcm, message, point, rsa};

/// The name a header gives when it is written again.
const ONCE: Person = Person {
    issuer: b"",
    serial: &[0],
    key_id: Some(b"once"),
};

static GOOD: LazyLock<Vec<Vec<u8>>> = LazyLock::new(|| {
    let entries = [
        curve(&[OSKAR.by_number(), MARA.by_number()], &[3; 40], &point()),
        rsa(&MARA.by_key(0x80), &[2; 256]),
    ];
    let seal = der(4, &[&[5; 16]]);
    let sealed = |form| message(AUTHENTICATED, form, &entries, &gcm(), &seal);
    vec![
        common::enveloped(Form::Whole, &entries),
        common::enveloped(Form::Streamed, &entries),
        sealed(Form::Whole),
        sealed(Form::Streamed),
    ]
});
static OWNERS: LazyLock<[Owner; 2]> =
    LazyLock::new(|| [&MARA, &ONCE].map(|one| Owner::of_certificate(&one.certificate()).unwrap()));

fuzz_target!(|input: &[u8]| {
    let Some((&way, rest)) = input.split_first() else {
        return;
    };
    let mut bytes = rest.to_vec();
    if let Some(good) = GOOD.get(usize::from(way)) {
        bytes.clone_from(good);
        for change in rest.chunks_exact(3) {
            let at = usize::from(u16::from_be_bytes([change[0], change[1]])) % bytes.len();
            bytes[at] = change[2];
        }
    }
    let _ = Owner::of_certificate(&bytes);
    let _ = Purposes::of_certificate(&bytes);
    let _ = Capabilities::read(&bytes);
    let _ = Signed::read(&bytes);
    let _ = check_key_file(&bytes);
    let _ = is_attributes(&bytes);
    let _ = wrapped_key(&bytes);
    let Ok(envelope) = Envelope::read(&bytes) else {
        return;
    };
    assert!(envelope.content().map(<[u8]>::len).sum::<usize>() <= bytes.len());
    let header = envelope.content_header();
    let wrapped = vec![1; header.cipher.key_length().bytes() + 8];
    let again = header.to_der(&wrapped).unwrap();
    assert_eq!(wrapped_key(&again), Some(&wrapped[..]));
    if let Ok(Some(found)) = envelope.for_owner(&OWNERS[0]) {
        let again = found.to_der().unwrap();
        assert!(again.len() < 1500);
        let again = Envelope::read(&again).unwrap().for_owner(&OWNERS[1]);
        assert_eq!(again, Ok(Some(found)));
    }
});
