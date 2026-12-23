//! A private key out of a file that anybody may have written, as my-mail hands it to the helper: no panic, and what is
//! taken is protected and can be read again. The input is the key itself, or changes to a good one.
//!
//! Only the Rust side is watched by the sanitizer; OpenSSL's own code is not.
#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use my_mail_seal::own::KeyFile;
use my_mail_seal::pgp::SecretKey;
use my_mail_seal_helper::fuzzing::take;
use sequoia_openpgp::cert::CertBuilder;
use sequoia_openpgp::serialize::MarshalInto;

static GOOD: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let cert = CertBuilder::general_purpose(["Mara <mara@example.org>"]);
    let cert = cert.generate().unwrap().0;
    cert.as_tsk().to_vec().unwrap()
});

fuzz_target!(|input: &[u8]| {
    let Some((&way, rest)) = input.split_first() else {
        return;
    };
    let mut file = rest.to_vec();
    if way < 128 {
        file.clone_from(&GOOD);
        for change in rest.chunks_exact(3) {
            let at = usize::from(u16::from_be_bytes([change[0], change[1]])) % file.len();
            file[at] = change[2];
        }
    }
    let Ok(KeyFile::Pgp(keys)) = KeyFile::read(&file) else {
        return;
    };
    for key in keys.iter().take(2) {
        let _ = key.kinds();
        let now = 2_000_000_000;
        if let Ok(own) = take(key, &b"x"[..].into(), now) {
            assert_eq!(SecretKey::read(&own.secret).unwrap().len(), 1);
            assert!(own.left_out.len() < key.kinds().len());
        }
    }
});
