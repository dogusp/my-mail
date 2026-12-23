//! Files with keys, as programs write them, and what nobody waits for.
#![allow(clippy::unwrap_used)]

mod common;

use common::{
    MARA, bag, certificate_bag, der, file_seal, key_file, key_store, locked_part, old_way, open,
    plain_part, way,
};
use my_mail_cms_envelope::{Bag, KeyStore, Part, Refused, bags, check_key_file, private_key_kind};
use proptest::prelude::*;

/// More rounds than anybody waits for.
const ENDLESS: u32 = 10_000_001;

fn refused(parts: &[Vec<u8>], seal: &[u8]) -> Refused {
    KeyStore::read(&key_store(parts, seal)).err().unwrap()
}

/// A private key in the open, of the kind with this name.
fn key(kind: &[u8]) -> Vec<u8> {
    let way = der(0x30, &[&der(6, &[kind])]);
    der(0x30, &[&der(2, &[&[0]]), &way, &der(4, &[b"key"])])
}

#[test]
fn a_file_is_taken_apart() {
    let list = der(0x30, &[&certificate_bag(&MARA.certificate())]);
    let content = der(0x80, &[&[5; 32]]);
    let parts = [
        plain_part(&list),
        locked_part(&way(2048), &content),
        locked_part(&old_way(6, 2000), &content),
        locked_part(&old_way(3, 2000), &content),
    ];
    for seal in [file_seal(false, 2048), file_seal(true, 2048), vec![]] {
        let file = key_store(&parts, &seal);
        let store = KeyStore::read(&file).unwrap();
        // It is written anew, and was as short as can be before.
        assert_eq!(store.sealed, (!seal.is_empty()).then(|| file.clone()));
        let [
            Part::Open(open),
            Part::Locked(new),
            Part::Locked(rc2),
            Part::Locked(des),
        ] = &store.parts[..]
        else {
            unreachable!()
        };
        assert_eq!(*open, list);
        assert_eq!(
            (&new.way, new.rounds, new.is_old),
            (&way(2048), 2048, false)
        );
        assert_eq!(new.content, [5; 32]);
        assert_eq!(
            (&rc2.way, rc2.rounds, rc2.is_old),
            (&old_way(6, 2000), 2000, true)
        );
        assert!(!des.is_old);
        // Anything behind it.
        let longer = [&file[..], &[0]].concat();
        assert_eq!(KeyStore::read(&longer).err(), Some(Refused::Damaged));
    }
}

#[test]
fn values_in_pieces_are_put_together() {
    let pieces = |tag, parts: &[&[u8]]| {
        let parts: Vec<_> = parts.iter().map(|part| der(4, &[part])).collect();
        open(tag, &[&parts.concat()])
    };
    let list = der(0x30, &[&certificate_bag(b"one")]);
    let (first, second) = list.split_at(9);
    let part = open(
        0x30,
        &[
            &der(6, &[common::DATA]),
            &open(0xa0, &[&pieces(0x24, &[first, second])]),
        ],
    );
    let locked = locked_part(&way(1), &pieces(0xa0, &[&[1; 8], &[2; 8]]));
    let store = KeyStore::read(&key_store(&[part, locked], &[])).unwrap();
    let [Part::Open(open), Part::Locked(locked)] = &store.parts[..] else {
        unreachable!()
    };
    assert_eq!(*open, list);
    assert_eq!(locked.content, [[1; 8], [2; 8]].concat());
    // Pieces of pieces of pieces, and one that is something else.
    let deep = (0..5).fold(der(4, &[b"x"]), |value, _| der(0x24, &[&value]));
    for bad in [deep, der(0x24, &[&der(2, &[&[1]])]), der(2, &[&[1]])] {
        let part = der(0x30, &[&der(6, &[common::DATA]), &der(0xa0, &[&bad])]);
        assert_eq!(refused(&[part], &[]), Refused::Damaged);
    }
}

#[test]
fn what_nobody_waits_for_is_refused_everywhere() {
    let content = der(0x80, &[&[5; 32]]);
    for is_new in [false, true] {
        assert!(KeyStore::read(&key_store(&[], &file_seal(is_new, ENDLESS - 1))).is_ok());
        assert_eq!(refused(&[], &file_seal(is_new, ENDLESS)), Refused::TooLarge);
        assert_eq!(
            refused(&[], &file_seal(is_new, u32::MAX)),
            Refused::TooLarge
        );
    }
    for way in [way(ENDLESS), old_way(3, ENDLESS), old_way(5, ENDLESS)] {
        assert_eq!(
            refused(&[locked_part(&way, &content)], &[]),
            Refused::TooLarge
        );
        let list = der(0x30, &[&bag(2, &der(0x30, &[&way, &der(4, &[b"x"])]))]);
        assert_eq!(bags(&list).err(), Some(Refused::TooLarge));
    }
    // RC4, and one that has never been.
    for kind in [1, 2, 7] {
        let part = locked_part(&old_way(kind, 1), &content);
        assert_eq!(refused(&[part], &[]), Refused::Unsupported);
    }
    let many = vec![plain_part(&[0x30, 0]); 101];
    assert!(KeyStore::read(&key_store(&many[..100], &[])).is_ok());
    assert_eq!(refused(&many, &[]), Refused::TooLarge);
    let large = vec![0x30; 5 * 1024 * 1024 + 1];
    assert_eq!(KeyStore::read(&large).err(), Some(Refused::TooLarge));
}

#[test]
fn a_file_of_another_kind_is_named_so() {
    let old = der(0x30, &[&der(2, &[&[1]]), &plain_part(&[0x30, 0])]);
    assert_eq!(KeyStore::read(&old).err(), Some(Refused::Unsupported));
    // Signed instead of sealed, or encrypted for a certificate.
    let signed = der(
        0x30,
        &[&der(6, &[common::SIGNED]), &der(0xa0, &[&[0x30, 0]])],
    );
    let whole = der(0x30, &[&der(2, &[&[3]]), &signed]);
    assert_eq!(KeyStore::read(&whole).err(), Some(Refused::Unsupported));
    let sealed = der(
        0x30,
        &[&der(6, &[common::ENVELOPED]), &der(0xa0, &[&[0x30, 0]])],
    );
    assert_eq!(refused(&[sealed], &[]), Refused::Unsupported);
}

#[test]
fn lists_are_read_with_the_lists_in_them() {
    let rsa = key(&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1]);
    let inner = der(0x30, &[&bag(1, &rsa)]);
    let list = der(
        0x30,
        &[
            &bag(2, &key_file(2048)),
            &certificate_bag(b"one"),
            &bag(6, &inner),
            // A password, a list of what was taken back, and a kind with a name of its own.
            &bag(5, &[0x30, 0]),
            &bag(4, &[0x30, 0]),
            &der(0x30, &[&der(6, &[&[0x2a, 3]]), &der(0xa0, &[&[5, 0]])]),
        ],
    );
    let found = bags(&list).unwrap();
    let [Bag::Locked(locked), Bag::Certificate(one), Bag::Key(open)] = &found[..] else {
        unreachable!()
    };
    assert_eq!(
        (locked.rounds, &one[..], *open),
        (2048, &b"one"[..], &rsa[..])
    );

    let nested = |depth| (0..depth).fold(inner.clone(), |list, _| der(0x30, &[&bag(6, &list)]));
    assert!(bags(&nested(3)).is_ok());
    assert_eq!(bags(&nested(4)).err(), Some(Refused::TooLarge));
    let many = |count| der(0x30, &[&certificate_bag(b"").repeat(count)]);
    assert!(bags(&many(1000)).is_ok());
    assert_eq!(bags(&many(1001)).err(), Some(Refused::TooLarge));
    assert_eq!(bags(&der(0x30, &[&[5, 0]])).err(), Some(Refused::Damaged));
}

#[test]
fn the_kind_of_a_key_is_written_as_people_write_it() {
    let kind = |name: &[u8]| private_key_kind(&key(name));
    let rsa = kind(&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1]);
    assert_eq!(rsa.unwrap(), "1.2.840.113549.1.1.1");
    assert_eq!(kind(&[0x88, 0x37]).unwrap(), "2.999");
    assert_eq!(kind(&[0x2b]).unwrap(), "1.3");
    // One that breaks off, one without end, and nothing.
    assert_eq!(kind(&[0x2a, 0x86]), None);
    assert_eq!(kind(&[0xff; 12]), None);
    assert_eq!(kind(&[1; 65]), None);
    assert_eq!(kind(&[]), None);
    assert_eq!(private_key_kind(b"no key"), None);
}

#[test]
fn our_own_keys_have_the_one_form() {
    assert_eq!(check_key_file(&key_file(2048)), Ok(()));
    assert_eq!(check_key_file(&key_file(ENDLESS)), Err(Refused::TooLarge));
    let old = der(0x30, &[&old_way(3, 2048), &der(4, &[b"x"])]);
    assert_eq!(check_key_file(&old), Err(Refused::Unsupported));
}

proptest! {
    #[test]
    fn no_file_is_too_strange(
        changes in proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..6),
        cut in any::<prop::sample::Index>(),
        is_cut: bool,
    ) {
        let list = der(0x30, &[&bag(2, &key_file(9)), &certificate_bag(b"one"), &bag(6, &[0x30, 0])]);
        let locked = locked_part(&old_way(6, 9), &der(0x80, &[&[5; 32]]));
        let mut file = key_store(&[plain_part(&list), locked], &file_seal(true, 9));
        for (at, byte) in changes {
            let at = at.index(file.len());
            file[at] = byte;
        }
        if is_cut {
            file.truncate(cut.index(file.len()));
        }
        if let Ok(store) = KeyStore::read(&file) {
            for part in &store.parts {
                if let Part::Open(list) = part {
                    let _ = bags(list);
                }
            }
            // What is handed on is read as the same.
            if let Some(sealed) = &store.sealed {
                prop_assert!(KeyStore::read(sealed).unwrap() == store);
            }
        }
        let _ = bags(&file);
        let _ = private_key_kind(&file);
    }
}
