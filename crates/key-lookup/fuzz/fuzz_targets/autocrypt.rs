//! A header with a key from any mail: no panic, only the sender's address, and what is taken can be written and read again.
#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_key_lookup::autocrypt::{gossip, sender, write};
use my_mail_seal::facts::{Address, PgpKey};

fuzz_target!(|field: &str| {
    // Half of the inputs stand behind a good beginning.
    let field = match field.strip_prefix('+') {
        Some(rest) => {
            format!("addr=mara@example.org; keydata=xgcEAAAAABsBzRBtYXJhQGV4YW1wbGUub3Jn{rest}")
        }
        None => field.to_owned(),
    };
    let Some(mara) = Address::read("mara@example.org") else {
        return;
    };
    let found = sender([&field[..]], &mara);
    let others = gossip([&field[..]], std::slice::from_ref(&mara));
    assert_eq!(found.is_some(), others.len() == 1);
    let Some(key) = found else { return };
    let own = key.only_for(&mara);
    // A key of a kind that is not known has no name.
    let [Some(name)] = key.names()[..] else {
        return;
    };
    let facts = PgpKey {
        name,
        names: vec![],
        addresses: vec![],
        made: 0,
        ended: None,
        withdrawn: None,
        signs: true,
        encrypts: true,
        encrypts_until: None,
        said: None,
        subkeys: vec![],
        is_unclear: false,
    };
    match write("mara@example.org", &key, &facts) {
        Some(again) => assert_eq!(sender([&again[..]], &mara), Some(own)),
        None => assert!(own.all().is_empty() || again_is_long(&own)),
    }
});

/// A key that fills the longest header.
fn again_is_long(own: &my_mail_seal::pgp::PublicKeys) -> bool {
    own.all().concat().len() > 7000
}
