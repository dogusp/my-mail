use proptest::prelude::*;

use super::super::packets::{PADDING, SIGNATURE, write};
use super::*;

const MARA: Fingerprint = Fingerprint::V4(*b"mara mara ma12345678");
const PIA: Fingerprint = Fingerprint::V6(*b"abcdefgh pia pia pia pia pia pia");

fn ours(algorithm: u8) -> [Subkey; 2] {
    [MARA, PIA].map(|name| Subkey { name, algorithm })
}

/// An entry of the older version: for whom, the kind, and the rest.
fn old(to: [u8; 8], kind: u8, rest: &[u8]) -> Vec<u8> {
    [&[3][..], &to, &[kind], rest].concat()
}

fn new(to: Option<Fingerprint>, kind: u8, rest: &[u8]) -> Vec<u8> {
    let head = match to {
        None => vec![6, 0],
        Some(name) => {
            let length = u8::try_from(name.bytes().len()).unwrap();
            [
                &[6, length + 1, if length == 20 { 4 } else { 6 }],
                name.bytes(),
            ]
            .concat()
        }
    };
    [&head[..], &[kind], rest].concat()
}

fn rsa() -> Vec<u8> {
    [&[4, 0][..], &[0x80; 128]].concat()
}

fn x25519(cipher: Option<u8>, key: usize) -> Vec<u8> {
    let length = u8::try_from(key + usize::from(cipher.is_some())).unwrap();
    let cipher = cipher.map_or(vec![], |cipher| vec![cipher]);
    [&[5; 32][..], &[length], &cipher, &vec![6; key]].concat()
}

fn ecdh(point: &[u8], key: usize) -> Vec<u8> {
    let mut out = Vec::new();
    write_number(&mut out, point);
    out.push(u8::try_from(key).unwrap());
    out.extend(vec![7; key]);
    out
}

fn v1() -> Vec<u8> {
    [&[1][..], &[9; 60]].concat()
}

fn v2() -> Vec<u8> {
    [&[2, 9, 2, 6][..], &[8; 32], &[9; 60]].concat()
}

fn message(entries: &[Vec<u8>], sealed: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in entries {
        write(&mut out, KEY_FOR_ONE, &[entry]).unwrap();
    }
    write(&mut out, SEALED, &[sealed]).unwrap();
    out
}

fn pick(entries: &[Vec<u8>], sealed: &[u8], algorithm: u8) -> Result<Pick, Refused> {
    Message::read(&message(entries, sealed))?.pick(&ours(algorithm))
}

#[test]
fn our_entry_is_picked_and_written_anew() {
    let (short, long) = (MARA.short(), PIA.short());
    let other = |rest: &[u8]| [old([1; 8], 1, rest), old([2; 8], 77, b"?")];
    let wide = [&[4][..], &[1; 64]].concat();
    for (key, kind, entry, sealed) in [
        (0, 1, old(short, 1, &rsa()), v1()),
        (1, 1, old(long, 1, &rsa()), v1()),
        (0, 18, old(short, 18, &ecdh(&wide, 48)), v1()),
        (0, 25, old(short, 25, &x25519(Some(9), 40)), v1()),
        (0, 25, old(short, 25, &x25519(Some(7), 24)), v1()),
        (0, 25, new(Some(MARA), 25, &x25519(None, 40)), v2()),
        (1, 25, new(Some(PIA), 25, &x25519(None, 40)), v2()),
        (1, 1, new(Some(PIA), 1, &rsa()), v2()),
    ] {
        // Those of others are not looked at, whatever is in them.
        let mut entries = other(b"nonsense").to_vec();
        entries.push(entry.clone());
        // A second one for the same key changes nothing.
        entries.push(old(short, 1, b"nonsense"));
        let read = Message::read(&message(&entries, &sealed)).unwrap();
        assert_eq!(read.readers(), 4);
        let Pick::Ours { key: found, header } = read.pick(&ours(kind)).unwrap() else {
            unreachable!()
        };
        assert_eq!((found, header.entry.values.algorithm()), (key, kind));
        assert_eq!(
            read.for_content(&header).unwrap(),
            message(&[entry], &sealed)
        );
        let cipher = (kind == 25 || sealed[0] == 2).then_some(());
        assert_eq!(header.cipher().map(|_| ()), cipher);
    }
}

#[test]
fn a_hidden_reader_is_one_only_if_there_is_no_choice() {
    let hidden = |kind, rest: &[u8]| old([0; 8], kind, rest);
    let entry = hidden(25, &x25519(Some(9), 40));
    let read = Message::read(&message(&[entry.clone(), hidden(1, &rsa())], &v1())).unwrap();
    let one = |algorithm| {
        let [mara, _] = ours(algorithm);
        read.pick(&[mara]).unwrap()
    };
    let Pick::Ours { key: 0, header } = one(25) else {
        unreachable!()
    };
    assert_eq!(header.entry.to, None);
    assert_eq!(
        read.for_content(&header).unwrap(),
        message(std::slice::from_ref(&entry), &v1())
    );
    assert!(matches!(one(1), Pick::Ours { .. }) && matches!(one(2), Pick::Ours { .. }));
    assert_eq!(one(18), Pick::Others);
    // Two keys that may fit, or two entries: nothing is tried.
    assert_eq!(read.pick(&ours(25)).unwrap(), Pick::Hidden(vec![0, 1]));
    let twice = Message::read(&message(&[entry.clone(), entry], &v1())).unwrap();
    assert_eq!(twice.pick(&ours(25)[..1]).unwrap(), Pick::Hidden(vec![0]));
    // The newer version has no name at all.
    let entry = new(None, 25, &x25519(None, 40));
    let read = Message::read(&message(std::slice::from_ref(&entry), &v2())).unwrap();
    let Pick::Ours { header, .. } = read.pick(&ours(25)[1..]).unwrap() else {
        unreachable!()
    };
    assert_eq!(read.for_content(&header).unwrap(), message(&[entry], &v2()));
}

#[test]
fn what_was_made_is_written_anew_for_its_readers_alone() {
    let readers = ours(25).map(|one| vec![one]);
    let mara = old(MARA.short(), 25, &x25519(Some(9), 40));
    let pia = old(PIA.short(), 25, &x25519(Some(9), 40));
    let both = [mara.clone(), pia.clone()];
    let again = |bytes: &[u8]| {
        let made = Message::read(bytes).unwrap().for_readers(&readers)?;
        armour::bytes(&made, Kind::Message, false).map(|made| made.to_vec())
    };
    let good = message(&both, &v1());
    assert_eq!(again(&good).unwrap(), good);
    // What could carry the text past everybody: a passphrase, filling, a comment, an entry twice.
    let mut more = Vec::new();
    for (tag, body) in [(3, b"way"), (PADDING, b"the"), (60, b"tex")] {
        write(&mut more, tag, &[body]).unwrap();
    }
    more.extend(message(&[&both[..], &both].concat(), &v1()));
    write(&mut more, PADDING, &[b"the text"]).unwrap();
    assert_eq!(again(&more).unwrap(), good);
    let text = String::from_utf8(armour::write(&more, Kind::Message).to_vec()).unwrap();
    let text = text.replacen("\n\n", "\nComment: the text\n\n", 1);
    assert_eq!(again(text.as_bytes()).unwrap(), good);

    let new = [MARA, PIA].map(|name| new(Some(name), 25, &x25519(None, 40)));
    assert_eq!(again(&message(&new, &v2())).unwrap(), message(&new, &v2()));

    let stranger = old([1; 8], 25, &x25519(Some(9), 40));
    let hidden = old([0; 8], 25, &x25519(Some(9), 40));
    let other_kind = old(PIA.short(), 1, &rsa());
    let weak = old(PIA.short(), 25, &x25519(Some(7), 24));
    let weak_lock = [&[2, 7, 2, 6][..], &[8; 32], &[9; 60]].concat();
    let short_keys = [MARA, PIA].map(|name| super::tests::new(Some(name), 25, &x25519(None, 24)));
    for (bytes, why) in [
        (message(&both[..1], &v1()), Refused::OtherReaders),
        (
            message(&[mara.clone(), pia.clone(), stranger], &v1()),
            Refused::OtherReaders,
        ),
        (
            message(&[mara.clone(), pia.clone(), hidden], &v1()),
            Refused::OtherReaders,
        ),
        (
            message(&[mara.clone(), other_kind], &v1()),
            Refused::OtherReaders,
        ),
        (
            message(&[mara.clone(), vec![3, 1]], &v1()),
            Refused::Damaged,
        ),
        (message(&[mara, weak], &v1()), Refused::Unsupported),
        (message(&short_keys, &weak_lock), Refused::Unsupported),
    ] {
        assert_eq!(again(&bytes), Err(why));
    }
}

#[test]
fn an_entry_that_does_not_go_with_the_lock_is_nobodys() {
    let short = MARA.short();
    for (entry, sealed) in [
        (old(short, 25, &x25519(Some(9), 40)), v2()),
        (new(Some(MARA), 25, &x25519(None, 40)), v1()),
        (vec![4, 4, 4], v1()),
        (vec![], v1()),
        (vec![3, 1], v1()),
        (vec![6, 21, 9], v2()),
        ([&[6, 21, 5][..], &[1; 20], &[25]].concat(), v2()),
    ] {
        assert_eq!(pick(&[entry], &sealed, 25), Ok(Pick::Others));
    }
}

#[test]
fn a_damaged_entry_of_ours_is_refused() {
    let short = MARA.short();
    let wide = [&[4][..], &[1; 64]].concat();
    let rest = |bytes: &[u8], more: &[u8]| [bytes, more].concat();
    for (kind, bad, why) in [
        (1, vec![], Refused::Damaged),
        (1, vec![4, 0, 0x80], Refused::Damaged),
        // Zeros before the number, more bits than said, something after it, and sizes nobody has.
        (1, rest(&[4, 0, 0], &[0x80; 127]), Refused::Damaged),
        (1, rest(&[3, 249], &[0x80; 128]), Refused::Damaged),
        (1, rest(&rsa(), &[0]), Refused::Damaged),
        (1, rest(&[0, 8], &[0x80]), Refused::Damaged),
        (1, vec![0, 0], Refused::Damaged),
        (1, rest(&[0x20, 8], &[0x80; 1025]), Refused::TooLarge),
        (18, ecdh(&wide, 47), Refused::Damaged),
        (18, ecdh(&wide, 16), Refused::Damaged),
        (18, ecdh(&[5; 65], 48), Refused::Damaged),
        (18, ecdh(&[4; 20], 48), Refused::Damaged),
        (18, ecdh(&[4; 200], 48), Refused::Damaged),
        (18, rest(&ecdh(&wide, 48), &[0]), Refused::Damaged),
        (25, vec![5; 31], Refused::Damaged),
        (25, vec![0; 33], Refused::Damaged),
        (25, x25519(Some(9), 24), Refused::Damaged),
        (25, x25519(Some(10), 40), Refused::Unsupported),
        (25, rest(&x25519(Some(9), 40), &[0]), Refused::Damaged),
        (16, rsa(), Refused::Unsupported),
        (35, rsa(), Refused::Unsupported),
    ] {
        assert_eq!(
            pick(&[old(short, kind, &bad)], &v1(), kind),
            Err(why),
            "{kind} {bad:?}"
        );
    }
    let entry = new(Some(MARA), 25, &x25519(Some(9), 40));
    assert_eq!(pick(&[entry], &v2(), 25), Err(Refused::Damaged));
    let entry = new(Some(MARA), 26, &[&[5; 56][..], &[40], &[6; 40]].concat());
    assert!(matches!(pick(&[entry], &v2(), 26), Ok(Pick::Ours { .. })));
}

#[test]
fn every_other_message_is_refused_by_its_name() {
    let ours = old(MARA.short(), 1, &rsa());
    let with = |tags: &[(u8, &[u8])]| {
        let mut out = Vec::new();
        for (tag, body) in tags {
            write(&mut out, *tag, &[body]).unwrap();
        }
        Message::read(&out).map(|read| read.lock())
    };
    let (one, sealed) = ((KEY_FOR_ONE, &ours[..]), v1());
    let sealed = (SEALED, &sealed[..]);
    assert_eq!(with(&[one, sealed]), Ok(Lock::V1));
    // Filling, a marker, what may be skipped, and a way with a passphrase beside ours.
    let more = [(PADDING, &[1][..]), (10, b"PGP"), (60, b"new"), (3, b"way")];
    let both = [&more[..], &[one, sealed], &more[..3]].concat();
    assert_eq!(with(&both), Ok(Lock::V1));
    for (packets, why) in [
        (&[][..], Refused::Damaged),
        (&[one], Refused::Damaged),
        (&[sealed], Refused::Damaged),
        (&[(3, b"way"), sealed], Refused::Passphrase),
        (&[one, (ENCRYPTED, &[9; 60])], Refused::NoIntegrity),
        (&[(ENCRYPTED, &[9; 60])], Refused::NoIntegrity),
        (&[one, (GNUPG_SEALED, &[1; 60])], Refused::OnlyGnuPg),
        (&[(8, &[0])], Refused::SomethingElse),
        (&[(SIGNATURE, &[4, 0])], Refused::SomethingElse),
        (&[one, (SIGNATURE, &[4, 0]), sealed], Refused::Damaged),
        // Whatever comes after it would belong to nobody.
        (&[one, sealed, sealed], Refused::Damaged),
        (&[one, sealed, (11, b"text")], Refused::Damaged),
        (&[one, (SEALED, &[1; V1_SHORTEST - 1])], Refused::Damaged),
        (&[one, (SEALED, &[])], Refused::Damaged),
        (&[one, (SEALED, &[3; 90])], Refused::Unsupported),
    ] {
        assert_eq!(with(packets), Err(why));
    }
}

#[test]
fn the_newer_lock_says_how_it_is_made() {
    let with = |change: &[(usize, u8)]| {
        let mut sealed = v2();
        for &(at, value) in change {
            sealed[at] = value;
        }
        let entry = new(Some(MARA), 25, &x25519(None, 40));
        Message::read(&message(&[entry], &sealed)).map(|read| read.lock())
    };
    let lock = |cipher, aead| Ok(Lock::V2 { cipher, aead });
    assert_eq!(with(&[]), lock(Cipher::Aes256, Aead::Ocb));
    assert_eq!(
        with(&[(1, 7), (2, 3), (3, 16)]),
        lock(Cipher::Aes128, Aead::Gcm)
    );
    assert_eq!(with(&[(3, 17)]), Err(Refused::Damaged));
    // EAX, another cipher, and none.
    for change in [(2, 1), (1, 11), (1, 2), (1, 0)] {
        assert_eq!(with(&[change]), Err(Refused::Unsupported));
    }
    let short = &v2()[..V2_SHORTEST - 1];
    assert_eq!(pick(&[vec![6, 0]], short, 25), Err(Refused::Damaged));
}

#[test]
fn floods_are_refused() {
    let entry = old([1; 8], 1, &rsa());
    let count = |count| pick(&vec![entry.clone(); count], &v1(), 1);
    assert_eq!(count(READERS), Ok(Pick::Others));
    assert_eq!(count(READERS + 1), Err(Refused::TooLarge));
    let long = |length| pick(&[vec![3; length]], &v1(), 1);
    assert_eq!(long(ENTRY), Ok(Pick::Others));
    assert_eq!(long(ENTRY + 1), Err(Refused::TooLarge));
    assert_eq!(
        Message::read(&vec![0xc0; MESSAGE + 1]).unwrap_err(),
        Refused::TooLarge
    );
}

#[test]
fn every_cipher_has_its_number() {
    for number in 0..=255 {
        if let Some(cipher) = Cipher::numbered(number) {
            assert_eq!(cipher.number(), number);
            assert!([16, 24, 32].contains(&cipher.key_length()));
        }
    }
    assert_eq!(Cipher::ALL.iter().filter(|one| one.is_old()).count(), 3);
}

proptest! {
    /// Whatever a stranger writes, nothing panics, and what is picked is written the way it is read again.
    #[test]
    fn what_is_written_anew_is_read_the_same(
        change in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..4),
        which in 0..3,
    ) {
        let (entry, sealed) = match which {
            0 => (old(MARA.short(), 1, &rsa()), v1()),
            1 => (old(MARA.short(), 25, &x25519(Some(9), 40)), v1()),
            _ => (new(Some(PIA), 25, &x25519(None, 40)), v2()),
        };
        let mut bytes = message(&[entry], &sealed);
        for (at, value) in change {
            let at = at.index(bytes.len());
            bytes[at] = value;
        }
        for kind in [1, 25] {
            let Ok(read) = Message::read(&bytes) else { continue };
            let Ok(Pick::Ours { key, header }) = read.pick(&ours(kind)) else { continue };
            let again = Message::read(&read.for_content(&header).unwrap()).unwrap();
            prop_assert_eq!(again.pick(&ours(kind)), Ok(Pick::Ours { key, header }));
        }
    }

    #[test]
    fn any_bytes_are_survived(bytes in proptest::collection::vec(any::<u8>(), 0..300)) {
        let _ = Message::read(&bytes);
        let _ = super::super::Signatures::read(&bytes);
        let _ = super::super::PublicKeys::read(&bytes);
        let _ = super::super::SecretKey::read(&bytes);
    }
}
