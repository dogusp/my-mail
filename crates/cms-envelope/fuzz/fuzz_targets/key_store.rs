//! A file with keys that anybody may have written: no panic, nothing that would take hours, and what is handed on to
//! OpenSSL is read as the same. The input is the file itself, or changes to a good one.
#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use my_mail_cms_envelope::{Bag, KeyStore, Part, Protected, bags, private_key_kind};

#[path = "../../tests/common/mod.rs"]
mod common;
use common::{
    bag, certificate_bag, der, file_seal, key_file, key_store, locked_part, old_way, plain_part,
};

static GOOD: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let inner = der(0x30, &[&certificate_bag(b"two")]);
    let parts = [
        &bag(2, &key_file(9))[..],
        &certificate_bag(b"one"),
        &bag(6, &inner),
    ];
    let locked = locked_part(&old_way(6, 9), &der(0x80, &[&[5; 32]]));
    key_store(
        &[plain_part(&der(0x30, &parts)), locked],
        &file_seal(true, 9),
    )
});

fn check(one: &Protected) {
    assert!((1..=10_000_000).contains(&one.rounds));
}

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
    let _ = private_key_kind(&file);
    let mut lists = vec![file.clone()];
    if let Ok(store) = KeyStore::read(&file) {
        if let Some(sealed) = &store.sealed {
            assert!(KeyStore::read(sealed).unwrap() == store);
        }
        for part in store.parts {
            match part {
                Part::Open(list) => lists.push(list),
                Part::Locked(one) => check(&one),
            }
        }
    }
    for bag in lists.iter().filter_map(|list| bags(list).ok()).flatten() {
        if let Bag::Locked(one) = bag {
            check(&one);
        }
    }
});
