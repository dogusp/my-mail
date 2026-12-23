//! What a server gives as somebody's key: no panic, and only names for the wanted address are left.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_seal::facts::Address;
use my_mail_seal::pgp::PublicKeys;

const GOOD: &[u8] = b"\xc6\x07\x04\0\0\0\0\x1b\x01\xcd\x10mara@example.org\xc2\x02\x04\0\
    \xcd\x0feve@example.org\xc2\x02\x04\0\xce\x07\x04\0\0\0\0\x19\x01\xc2\x02\x04\0";

fuzz_target!(|input: &[u8]| {
    let Some((&way, rest)) = input.split_first() else {
        return;
    };
    let mut bytes = rest.to_vec();
    if way < 128 {
        bytes = GOOD.to_vec();
        for change in rest.chunks_exact(2) {
            let at = usize::from(change[0]) % bytes.len();
            bytes[at] = change[1];
        }
    }
    let (Ok(keys), Some(mara)) = (PublicKeys::read(&bytes), Address::read("mara@example.org"))
    else {
        return;
    };
    let own = keys.only_for(&mara);
    assert!(own.all().len() <= keys.all().len());
    // Once more changes nothing, and it is still a key.
    assert_eq!(own.only_for(&mara), own);
    if !own.all().is_empty() {
        assert_eq!(PublicKeys::read(&own.to_text()), Ok(own));
    }
});
