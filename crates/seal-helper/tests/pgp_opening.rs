//! Messages of OpenPGP, opened as my-mail does it: by two real helpers without rights.
#![allow(clippy::unwrap_used, clippy::doc_markdown)]
#![cfg(all(feature = "program", target_os = "linux"))]

mod common;

use common::{Made, PASSPHRASE, Person, TEXT, locked, now, seal, seals, within};
use my_mail_seal::facts::PgpState;
use my_mail_seal::pgp::{Cipher, Lock, Message, Pick, PublicKeys};
use my_mail_seal::protocol::Why;
use my_mail_seal::{Error, Seals, Signers};
use sequoia_openpgp::Profile;
use sequoia_openpgp::cert::prelude::CipherSuite;

#[test]
fn what_is_sealed_is_opened_with_every_kind_of_key() {
    within(120, async {
        let mara = Person::new("Mara");
        for (suite, profile) in [
            (CipherSuite::Cv25519, Profile::RFC4880),
            (CipherSuite::Cv25519, Profile::RFC9580),
            (CipherSuite::Cv448, Profile::RFC9580),
            (CipherSuite::RSA3k, Profile::RFC4880),
            (CipherSuite::RSA2k, Profile::RFC9580),
            (CipherSuite::P256, Profile::RFC4880),
            (CipherSuite::P521, Profile::RFC4880),
        ] {
            let pia = Person::with("Pia", suite, profile);
            let sealed = seal(Some(mara.locked()), &[&pia]).await.unwrap();
            assert!(sealed.starts_with(b"-----BEGIN PGP MESSAGE-----"));
            let opened = pia.open(&sealed, &[&mara]).await.unwrap();
            assert!(opened.content == TEXT && opened.cipher == Cipher::Aes256);
            let [signature] = &opened.signatures[..] else {
                unreachable!()
            };
            assert_eq!(signature.state, PgpState::Fits, "{suite:?}");
            assert_eq!(signature.key, Some(mara.name()));
            assert_eq!(signature.addresses, ["mara@example.org"]);
            let lock = Message::read(&sealed).unwrap().lock();
            assert_eq!(lock == Lock::V1, profile == Profile::RFC4880);
        }
    });
}

#[test]
fn everybody_it_is_for_can_open_it_and_nobody_else() {
    within(60, async {
        let (mara, pia) = (
            Person::new("Mara"),
            Person::with("Pia", CipherSuite::Cv25519, Profile::RFC9580),
        );
        let sealed = seal(None, &[&mara, &pia]).await.unwrap();
        // One of them cannot read the newer lock, so nobody gets it.
        let read = Message::read(&sealed).unwrap();
        assert_eq!((read.lock(), read.readers()), (Lock::V1, 2));
        for person in [&mara, &pia] {
            let opened = person.open(&sealed, &[]).await.unwrap();
            assert!(opened.content == TEXT && opened.signatures.is_empty());
        }
        let oskar = Person::new("Oskar").look().await.subkeys;
        assert_eq!(read.pick(&oskar).unwrap(), Pick::Others);
    });
}

#[test]
fn what_others_make_is_opened_too() {
    within(120, async {
        let (mara, pia) = (Person::new("Mara"), Person::new("Pia"));
        for (cipher, is_old) in [
            (Cipher::Idea, true),
            (Cipher::TripleDes, true),
            (Cipher::Cast5, true),
            (Cipher::Aes128, false),
            (Cipher::Camellia256, false),
        ] {
            let sealed = Made {
                cipher: Some(cipher.number().into()),
                compressed: 1,
                signers: vec![&mara, &pia],
                ..Made::default()
            };
            let opened = pia.open(&sealed.seal(TEXT, &pia), &[&mara]).await.unwrap();
            assert!(opened.content == TEXT && opened.cipher == cipher);
            assert_eq!(opened.cipher.is_old(), is_old);
            assert_eq!(opened.signatures.len(), 2);
            assert!(
                opened
                    .signatures
                    .iter()
                    .all(|one| one.state == PgpState::Fits)
            );
        }
        // Larger than what Sequoia holds back until it has seen the end.
        let long: Vec<u8> = (0..30_000_000_u32).map(|at| (at * 7 % 251) as u8).collect();
        let sealed = Made::default().seal(&long, &pia);
        assert!(pia.open(&sealed, &[]).await.unwrap().content == long);
        let mut altered = sealed;
        let last = altered.len() - 1;
        altered[last] ^= 1;
        assert!(matches!(
            pia.open(&altered, &[]).await,
            Err(Error::Failed(_))
        ));
    });
}

#[test]
fn an_altered_message_is_not_opened_whatever_was_altered() {
    within(120, async {
        for profile in [Profile::RFC4880, Profile::RFC9580] {
            let pia = Person::with("Pia", CipherSuite::Cv25519, profile);
            let sealed = Made::default().seal(&TEXT.repeat(10), &pia);
            let whole = sealed.len();
            // From the back: the end, the middle, and the last byte of the entry's wrapped key.
            for at in [whole - 1, whole - 30, whole / 2 + 60, 100] {
                let mut altered = sealed.clone();
                altered[at] ^= 1;
                let Err(error) = pia.open(&altered, &[]).await else {
                    unreachable!()
                };
                assert_eq!(
                    error.to_string(),
                    "the encrypted message could not be opened"
                );
            }
            // And cut off, with a length that says so.
            assert!(Message::read(&sealed[..whole - 1]).is_err());
        }
    });
}

#[test]
fn an_entry_of_another_message_opens_nothing() {
    within(60, async {
        let pia = Person::new("Pia");
        let [first, second] =
            [b"one", b"two"].map(|text| Message::read(&Made::default().seal(text, &pia)).unwrap());
        let ours = pia.look().await.subkeys;
        let Pick::Ours { key, header } = second.pick(&ours).unwrap() else {
            unreachable!()
        };
        let signers = Signers {
            keys: pia.public(),
            readers: vec![],
        };
        let open = async |message, header| {
            let part = ours[key].name;
            seals()
                .open_pgp(message, header, pia.locked(), part, &signers, now())
                .await
        };
        assert!(matches!(
            open(&first, header.clone()).await,
            Err(Error::Failed(_))
        ));
        assert_eq!(open(&second, header).await.unwrap().content, b"two");
    });
}

#[test]
fn a_message_inside_a_message_gets_no_key() {
    within(30, async {
        let pia = Person::new("Pia");
        let twice = Made {
            times: 1,
            ..Made::default()
        };
        let opened = pia.open(&twice.seal(TEXT, &pia), &[]).await;
        assert!(matches!(opened, Err(Error::Failed(_))));
    });
}

#[test]
fn a_small_message_does_not_become_a_huge_one() {
    within(60, async {
        let pia = Person::new("Pia");
        let made = Made {
            compressed: 1,
            ..Made::default()
        };
        // A little more than it may become, and a little less.
        for (length, opens) in [(10_000_000, true), (11_000_000, false)] {
            let sealed = made.seal(&vec![b'a'; length], &pia);
            assert!(sealed.len() < 50_000);
            assert_eq!(pia.open(&sealed, &[]).await.is_ok(), opens);
        }
    });
}

#[test]
fn layers_come_to_an_end() {
    within(60, async {
        let pia = Person::new("Pia");
        // The encryption is the first of them.
        for (compressed, opens) in [(3, true), (4, false)] {
            let made = Made {
                compressed,
                ..Made::default()
            };
            let opened = pia.open(&made.seal(TEXT, &pia), &[]).await;
            assert_eq!(opened.is_ok(), opens, "{compressed}");
        }
    });
}

#[test]
fn a_hidden_reader_is_found_if_there_is_one_key_only() {
    within(30, async {
        let pia = Person::new("Pia");
        let hidden = Made {
            hidden: true,
            ..Made::default()
        };
        let sealed = hidden.seal(TEXT, &pia);
        assert_eq!(pia.open(&sealed, &[]).await.unwrap().content, TEXT);
        let mut ours = pia.look().await.subkeys;
        ours.extend(Person::new("Mara").look().await.subkeys);
        let read = Message::read(&sealed).unwrap().pick(&ours).unwrap();
        assert_eq!(read, Pick::Hidden(vec![0, 1]));
    });
}

#[test]
fn only_a_wrong_passphrase_is_told() {
    within(30, async {
        let pia = Person::new("Pia");
        let message = Message::read(&Made::default().seal(TEXT, &pia)).unwrap();
        let ours = pia.look().await.subkeys;
        let Pick::Ours { key, header } = message.pick(&ours).unwrap() else {
            unreachable!()
        };
        let signers = Signers {
            keys: PublicKeys::read(&common::public(&pia.0)).unwrap(),
            readers: vec![],
        };
        let open = async |seals: Seals, own| {
            let part = ours[key].name;
            let opened = seals.open_pgp(&message, header.clone(), own, part, &signers, now());
            opened.await.unwrap_err()
        };
        let wrong = open(seals(), locked(&pia.stored(), "wrong")).await;
        assert!(matches!(wrong, Error::Cannot(Why::Key)));
        // A key that was stored without a passphrase is not used at all.
        let bare = sequoia_openpgp::serialize::MarshalInto::to_vec(&pia.0.as_tsk()).unwrap();
        let bare = open(seals(), locked(&bare, PASSPHRASE)).await;
        assert!(matches!(bare, Error::Cannot(Why::Key)));
        // Without the program nothing is opened, and that is said.
        for program in ["/nowhere/my-mail-seal", "/usr/bin/true"] {
            let missing = open(Seals::at(program), pia.locked()).await;
            assert!(matches!(missing, Error::Unavailable(_)));
        }
    });
}
