//! S/MIME through the real helper.
#![cfg(all(feature = "program", target_os = "linux"))]
#![allow(clippy::unwrap_used)]

mod common;
#[path = "../../openssl-cms/tests/common/mod.rs"]
mod people;

use common::{TEXT, now, seals, within};
use my_mail_cms_envelope::{Cipher, Digest, Envelope};
use my_mail_seal::facts::{KeyKind, SmimeState};
use my_mail_seal::protocol::{Locked, SmimeReader, Unfit, Why};
use my_mail_seal::{Error, OwnSmime};
use people::{PASSPHRASE, Person};

fn locked(person: &Person, passphrase: &[u8]) -> Locked {
    Locked {
        key: person.encrypted().into(),
        passphrase: passphrase.into(),
    }
}

async fn seal(people: &[&Person], cipher: Cipher) -> Result<Vec<u8>, Error> {
    let readers = people.iter().map(|one| SmimeReader {
        certificate: one.der.clone(),
        oaep: false,
    });
    let back = OwnSmime {
        own: locked(people[0], PASSPHRASE),
        certificate: people[0].der.clone(),
    };
    seals()
        .seal_smime(TEXT, readers.collect(), cipher, back, now())
        .await
}

async fn open(person: &Person, message: &[u8], passphrase: &[u8]) -> Result<Vec<u8>, Error> {
    let message = Envelope::read(message).unwrap();
    let header = message.for_owner(&person.owner()).unwrap().unwrap();
    let own = locked(person, passphrase);
    seals().open_smime(&message, header, own).await
}

#[test]
fn what_is_sealed_is_opened_and_nothing_else() {
    within(60, async {
        let (mara, pia) = (Person::rsa("Mara"), Person::curve("Pia", "P-256"));
        for cipher in [Cipher::Aes256Gcm, Cipher::Aes256Cbc] {
            let sealed = seal(&[&mara, &pia], cipher).await.unwrap();
            for person in [&mara, &pia] {
                assert_eq!(open(person, &sealed, PASSPHRASE).await.unwrap(), TEXT);
            }
        }
        let mut sealed = seal(&[&mara], Cipher::Aes256Gcm).await.unwrap();
        let wrong = open(&mara, &sealed, b"wrong").await;
        assert!(matches!(wrong, Err(Error::Cannot(Why::Key))));
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert!(matches!(
            open(&mara, &sealed, PASSPHRASE).await,
            Err(Error::Failed(_))
        ));
    });
}

#[test]
fn a_signature_is_checked_beside_the_content_and_around_it() {
    within(60, async {
        let mara = Person::rsa("Mara");
        let (own, der) = (locked(&mara, PASSPHRASE), mara.der.clone());
        let seals = seals();
        let made = seals.sign_smime(TEXT, own, der, vec![], Digest::Sha256);
        let made = made.await.unwrap();
        let checked = seals.check_smime(&made, Some(TEXT), vec![]).await.unwrap();
        let [signature] = &checked.signatures[..] else {
            unreachable!()
        };
        assert_eq!(signature.state, SmimeState::Fits);
        assert_eq!(signature.certificate.as_ref(), Some(&mara.der));
        assert_eq!(
            (signature.key, signature.digest),
            (Some((KeyKind::Rsa, 2048)), Some(Digest::Sha256))
        );
        assert!(!signature.is_bare && signature.capabilities.ciphers.contains(&Cipher::Aes256Gcm));
        assert_eq!(
            (checked.certificates, checked.content),
            (vec![mara.der.clone()], None)
        );

        // One that is damaged among those known before does not stop the others.
        let known = vec![vec![1, 2, 3], mara.der.clone()];
        let other = seals
            .check_smime(&made, Some(b"other"), known)
            .await
            .unwrap();
        assert_eq!(other.signatures[0].state, SmimeState::OtherContent);
        // There is nothing in it, and this is no signature.
        for (message, content) in [(&made[..], None), (b"nonsense", Some(TEXT))] {
            let bad = seals.check_smime(message, content, vec![]).await;
            assert!(matches!(bad, Err(Error::Cannot(Why::Damaged))));
        }
    });
}

#[test]
fn what_cannot_be_done_is_said() {
    within(60, async {
        let (mara, weak) = (Person::rsa("Mara"), Person::with_bits("Weak", 1024));
        let sealed = seal(&[&mara, &weak], Cipher::Aes256Gcm).await;
        let why = Why::Reader {
            at: 1,
            why: Unfit::Weak,
        };
        assert!(matches!(sealed, Err(Error::Cannot(found)) if found == why));
        let seals = seals();
        let to = |readers: Vec<Vec<u8>>, passphrase| {
            let back = OwnSmime {
                own: locked(&mara, passphrase),
                certificate: mara.der.clone(),
            };
            let oaep = false;
            let readers = readers.into_iter();
            let readers = readers.map(|certificate| SmimeReader { certificate, oaep });
            let cipher = Cipher::Aes256Gcm;
            seals.seal_smime(TEXT, readers.collect(), cipher, back, now())
        };
        // Nobody, and not us.
        for readers in [vec![], vec![Person::rsa("Pia").der]] {
            let sealed = to(readers, PASSPHRASE).await;
            assert!(matches!(sealed, Err(Error::Cannot(Why::Unusable))));
        }
        let sealed = to(vec![mara.der.clone()], b"wrong").await;
        assert!(matches!(sealed, Err(Error::Cannot(Why::Key))));
        let sealed = to(vec![vec![1]], PASSPHRASE);
        let why = Why::Reader {
            at: 0,
            why: Unfit::Damaged,
        };
        assert!(matches!(sealed.await, Err(Error::Cannot(found)) if found == why));
        let sign = async |passphrase: &[u8], der: &[u8]| {
            let own = locked(&mara, passphrase);
            let made = seals.sign_smime(TEXT, own, der.to_vec(), vec![], Digest::Sha256);
            made.await.unwrap_err()
        };
        assert!(matches!(
            sign(b"wrong", &mara.der).await,
            Error::Cannot(Why::Key)
        ));
        assert!(matches!(
            sign(PASSPHRASE, &weak.der).await,
            Error::Cannot(Why::Unusable)
        ));
        let damaged = Why::Signer(Unfit::Damaged);
        assert!(matches!(sign(PASSPHRASE, b"x").await, Error::Cannot(why) if why == damaged));
    });
}
