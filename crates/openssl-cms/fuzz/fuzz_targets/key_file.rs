//! A file with keys (PKCS #12) that anybody may have written, with the right passphrase, through OpenSSL. The input is the
//! file itself, or changes to a good one without a seal, so that they are not all caught by it.
//!
//! Only the Rust side is watched by the sanitizer, and every allocation; OpenSSL's own code is not.
#![no_main]
#![allow(dead_code)]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use my_mail_openssl_cms::KeyFile;
use openssl::pkcs12::Pkcs12;

#[path = "../../tests/common/mod.rs"]
mod common;
use common::Person;

static GOOD: LazyLock<[Vec<u8>; 2]> = LazyLock::new(|| {
    [Person::rsa("Mara"), Person::curve("Pia", "P-256")].map(|one| {
        let certificate = one.certificate();
        let file = one.private().write_file(&certificate, &[], b"x").unwrap();
        assert!(Pkcs12::from_der(&file).is_ok());
        file
    })
});

fuzz_target!(|input: &[u8]| {
    let Some((&way, rest)) = input.split_first() else {
        return;
    };
    let mut file = rest.to_vec();
    if let Some(good) = GOOD.get(usize::from(way)) {
        file.clone_from(good);
        for change in rest.chunks_exact(3) {
            let at = usize::from(u16::from_be_bytes([change[0], change[1]])) % file.len();
            file[at] = change[2];
        }
    }
    for passphrase in [&b"x"[..], b""] {
        let Ok(read) = KeyFile::open(&file, passphrase) else {
            continue;
        };
        for one in read.keys {
            assert!(one.key.fits(&one.certificate));
        }
    }
});
