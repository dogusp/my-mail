//! Keys in the headers of mail: [Autocrypt](https://docs.autocrypt.org/level1.html), level 1. Nothing here uses the network.
//!
//! **It is read, and decides nothing.** Whoever can write a mail in somebody's name can put a key into it, so what is found is an
//! [offer](crate::offers) like any other; it switches no encryption on and takes the place of no key. The wish of the other
//! side to get encrypted mail (`prefer-encrypt`) is passed over for the same reason, and none of ours is written. The
//! message for carrying a key to another computer is not supported: my-mail has its own backup.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_seal::facts::{Address, PgpKey};
use my_mail_seal::pgp::PublicKeys;

use crate::offer::for_others;

/// The header with the sender's key.
pub const HEADER: &str = "Autocrypt";
/// The one inside of encrypted mail with a key of one of its readers, so that they can answer each other.
pub const GOSSIP: &str = "Autocrypt-Gossip";

/// The longest header.
const LENGTH: usize = 10 * 1024;
/// The most headers of a message that are looked at.
const HEADERS: usize = 100;
/// How long the lines of a key are, so that a header can be folded between them.
const LINE: usize = 72;

/// The sender's key in his mail, from all its [`HEADER`] fields. `from` is the address of the only sender; a message with several
/// has no such key, and neither has a report of a mail server.
///
/// `None` also if there are several: the standard has it so, as nobody knows which counts.
#[must_use]
pub fn sender<'a>(fields: impl IntoIterator<Item = &'a str>, from: &Address) -> Option<PublicKeys> {
    let fields = fields.into_iter().take(HEADERS).filter_map(read);
    let mut own = fields.filter(|(address, _)| address == from);
    let (_, key) = own.next()?;
    own.next().is_none().then_some(key)
}

/// The keys of others in an encrypted message, from the [`GOSSIP`] fields **inside** of it. Only those of its readers
/// count, whose addresses are in `To` and `Cc`.
#[must_use]
pub fn gossip<'a>(
    fields: impl IntoIterator<Item = &'a str>,
    readers: &[Address],
) -> Vec<(Address, PublicKeys)> {
    let fields = fields.into_iter().take(HEADERS).filter_map(read);
    fields
        .filter(|(address, _)| readers.contains(address))
        .collect()
}

/// Reads one field. One with something in it that is not known is not taken, unless its name begins with `_`.
fn read(field: &str) -> Option<(Address, PublicKeys)> {
    if field.len() > LENGTH {
        return None;
    }
    let (mut address, mut key) = (None, None);
    let parts = field.split(';').map(str::trim);
    for part in parts.filter(|part| !part.is_empty()) {
        let (name, value) = part.split_once('=')?;
        let (name, value) = (name.trim_end(), value.trim_start());
        let place = match name {
            "addr" => &mut address,
            "keydata" => &mut key,
            "prefer-encrypt" => continue,
            _ if name.starts_with('_') => continue,
            _ => return None,
        };
        if place.replace(value).is_some() {
            return None;
        }
    }
    let address = Address::read(address?)?;
    let key: String = key?.split_ascii_whitespace().collect();
    let key = PublicKeys::read(&STANDARD.decode(key).ok()?).ok()?;
    (key.all().len() == 1).then_some((address, key))
}

/// The value of our own [`HEADER`], for signed and encrypted mail of an account with a key. It can be folded at each space.
///
/// `own` is what [`Seals::look_at_own`](my_mail_seal::Seals::look_at_own) says of the key. `None` if mail for it could not be read
/// here, if it has no name for the address, or is too long for a header, as those with thousands of signatures are.
#[must_use]
pub fn write(address: &str, key: &PublicKeys, own: &PgpKey) -> Option<String> {
    let key = for_others(key, own, &Address::read(address)?)?;
    let text = STANDARD.encode(key.all().concat());
    let mut value = format!("addr={address}; keydata=");
    let mut rest = &text[..];
    while !rest.is_empty() {
        // Base64 is ASCII.
        let (line, others) = rest.split_at(LINE.min(rest.len()));
        value.push(' ');
        value.push_str(line);
        rest = others;
    }
    (value.len() <= LENGTH).then_some(value)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// A key as far as it is read here: a part, a name and a signature.
    fn key(name: &str) -> Vec<u8> {
        let packet = |tag: u8, body: &[u8]| {
            let length = u8::try_from(body.len()).unwrap();
            [&[0xc0 | tag, length][..], body].concat()
        };
        let parts = [
            packet(6, &[4, 0, 0, 0, 0, 27, 1]),
            packet(13, name.as_bytes()),
            packet(2, &[4; 90]),
        ];
        parts.concat()
    }

    /// The same as it is after reading.
    fn read_key(bytes: &[u8]) -> PublicKeys {
        PublicKeys::read(bytes).unwrap()
    }

    fn mara() -> Address {
        Address::read("mara@example.org").unwrap()
    }

    fn data() -> String {
        STANDARD.encode(key("Mara <mara@example.org>"))
    }

    #[test]
    fn the_key_of_the_sender_is_read() {
        let data = data();
        let (start, end) = data.split_at(30);
        let good = [
            format!("addr=mara@example.org; keydata={data}"),
            format!("addr=Mara@Example.org; prefer-encrypt=mutual; keydata={start}\r\n {end}"),
            format!(
                " _new=x; prefer-encrypt=who knows; keydata = {start} {end};addr = mara@example.org ;"
            ),
        ];
        for field in &good {
            let found = sender([&field[..]], &mara()).unwrap();
            assert_eq!(found, read_key(&key("Mara <mara@example.org>")), "{field}");
        }
        let eve = format!("addr=eve@example.org; keydata={data}");
        // One for somebody else beside it is passed over; two of his own are none.
        assert!(sender([&eve[..], &good[0]], &mara()).is_some());
        assert!(sender([&good[0][..], &good[0]], &mara()).is_none());
        assert!(sender([], &mara()).is_none());
        let two = STANDARD.encode([key("a"), key("b")].concat());
        for bad in [
            eve,
            format!("keydata={data}"),
            "addr=mara@example.org".to_owned(),
            format!("addr=mara@example.org; new=x; keydata={data}"),
            format!("addr=mara@example.org; addr=mara@example.org; keydata={data}"),
            format!("addr=mara@example.org; something; keydata={data}"),
            "addr=mara@example.org; keydata=????".to_owned(),
            "addr=mara@example.org; keydata=TWFyYQ==".to_owned(),
            format!("addr=mara@example.org; keydata={two}"),
            format!(
                "addr=mara@example.org; _x={}; keydata={data}",
                "x".repeat(LENGTH)
            ),
        ] {
            assert!(sender([&bad[..]], &mara()).is_none(), "{bad:.80}");
        }
    }

    #[test]
    fn keys_of_other_readers_only() {
        let oskar = Address::read("oskar@example.org").unwrap();
        let of = |who: &str| format!("addr={who}@example.org; keydata={}", data());
        let fields = [of("mara"), of("eve"), of("oskar")];
        let found = gossip(fields.iter().map(|one| &one[..]), &[mara(), oskar.clone()]);
        let names: Vec<_> = found.into_iter().map(|(address, _)| address).collect();
        assert_eq!(names, [mara(), oskar]);
        let many = vec![&fields[0][..]; HEADERS + 5];
        assert_eq!(gossip(many, &[mara()]).len(), HEADERS);
    }

    #[test]
    fn our_own_key_is_written_with_the_one_name() {
        let packet =
            |name: &str| [&[0xcd, u8::try_from(name.len()).unwrap()], name.as_bytes()].concat();
        let own = key("Mara <mara@example.org>");
        let other = [&own[..], &packet("Mara <mara@example.net>")].concat();
        let keys = read_key(&other);
        let mut facts = PgpKey {
            name: keys.names()[0].unwrap(),
            names: vec![],
            addresses: vec![],
            made: 0,
            ended: None,
            withdrawn: None,
            signs: true,
            encrypts: true,
            encrypts_until: None,
            said: None,
            is_unclear: false,
            subkeys: vec![],
        };
        let field = write("mara@example.org", &keys, &facts).unwrap();
        assert!(field.starts_with("addr=mara@example.org; keydata= "));
        assert!(!field.contains("prefer-encrypt"));
        assert!(field.split(' ').all(|word| word.len() <= LINE));
        assert_eq!(sender([&field[..]], &mara()), Some(read_key(&own)));
        assert_eq!(write("eve@example.org", &keys, &facts), None);
        assert_eq!(write("nobody", &keys, &facts), None);
        let signatures = [&[0xc2, 90][..], &[4; 90]].concat().repeat(100);
        let long = [&key("mara@example.org")[..], &signatures].concat();
        let long = read_key(&long);
        assert_eq!(long.names(), keys.names());
        assert_eq!(write("mara@example.org", &long, &facts), None);
        // One that mail cannot be read with here.
        facts.encrypts = false;
        assert_eq!(write("mara@example.org", &keys, &facts), None);
    }

    proptest! {
        #[test]
        fn no_field_is_too_strange(field in "\\PC{0,200}", at in 0_usize..100, more in "[a-z_=; ]{0,20}") {
            let _ = sender([&field[..]], &mara());
            let mut good = format!("addr=mara@example.org; keydata={}", data());
            good.insert_str(at, &more);
            for (address, _) in gossip([&good[..]], &[mara()]) {
                prop_assert_eq!(address, mara());
            }
        }
    }
}
