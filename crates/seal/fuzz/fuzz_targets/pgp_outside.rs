//! What a stranger writes, before any library sees it: no panic, and what is written anew is read the same again.
//! The input is the thing itself, or changes to a good message.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_seal::facts::{Address, clean_name};
use my_mail_seal::pgp::{Fingerprint, Message, Pick, PublicKeys, SecretKey, Signatures, Subkey};

const NAME: [u8; 20] = [7; 20];

/// Messages for one key: RSA, both kinds of curve, and with either lock.
fn good(which: u8) -> Vec<u8> {
    let short = [&[3][..], &NAME[12..]].concat();
    let long = [&[6, 21, 4][..], &NAME].concat();
    let v1 = [&[1][..], &[9; 60]].concat();
    let v2 = [&[2, 9, 2, 6][..], &[8; 92]].concat();
    let (entry, sealed) = match which % 4 {
        0 => ([&short[..], &[1, 4, 0], &[0x80; 128]].concat(), v1),
        1 => (
            [&short[..], &[25], &[5; 32], &[41, 9], &[6; 40]].concat(),
            v1,
        ),
        2 => (
            [&short[..], &[18, 1, 7, 0x40], &[5; 32], &[48], &[6; 48]].concat(),
            v1,
        ),
        _ => ([&long[..], &[25], &[5; 32], &[40], &[6; 40]].concat(), v2),
    };
    let length = |bytes: &[u8]| u8::try_from(bytes.len()).unwrap();
    [
        &[0xc1, length(&entry)],
        &entry[..],
        &[0xd2, length(&sealed)],
        &sealed,
    ]
    .concat()
}

fuzz_target!(|input: &[u8]| {
    let Some((&way, rest)) = input.split_first() else {
        return;
    };
    let mut bytes = rest.to_vec();
    if way < 128 {
        bytes = good(way);
        for change in rest.chunks_exact(2) {
            let at = usize::from(change[0]) % bytes.len();
            bytes[at] = change[1];
        }
    }
    if let Ok(message) = Message::read(&bytes) {
        for algorithm in [1, 18, 25, 26] {
            let ours = [Subkey {
                name: Fingerprint::V4(NAME),
                algorithm,
            }];
            if let Ok(Pick::Ours { key, header }) = message.pick(&ours) {
                let anew = message.for_content(&header).unwrap();
                let again = Message::read(&anew).unwrap();
                assert_eq!((again.lock(), again.readers()), (message.lock(), 1));
                assert_eq!(again.pick(&ours), Ok(Pick::Ours { key, header }));
            }
        }
    }
    if let Ok(read) = Signatures::read(&bytes) {
        let again = Signatures::read(read.packets()).unwrap();
        assert_eq!((again.packets(), again.unknown()), (read.packets(), 0));
    }
    if let Ok(read) = PublicKeys::read(&bytes) {
        assert_eq!(PublicKeys::read(&read.all().concat()).unwrap(), read);
        assert!(SecretKey::read(&bytes).is_err());
    }
    if let Ok(read) = SecretKey::read(&bytes) {
        for key in &read {
            assert_eq!(SecretKey::read(key.packets()).unwrap().len(), 1);
        }
    }
    if let Ok(text) = std::str::from_utf8(&bytes) {
        let clean = clean_name(text);
        assert!(clean.chars().count() <= 200 && !clean.contains(char::is_control));
        assert_eq!(clean_name(&clean).trim(), clean.trim());
        let _ = Address::read(text);
    }
});
