//! The real helper, locked in, on **every** system: it makes keys, signs, encrypts, opens and checks. What it needs from the
//! system it has to have before the lock, and each system has its own ways to fail there. The other tests go further, and
//! run on Linux alone.
#![cfg(feature = "program")]
#![allow(clippy::unwrap_used)]

mod common;
#[path = "../../openssl-cms/tests/common/mod.rs"]
mod people;

use common::{TEXT, now, seals, within};
use my_mail_cms_envelope::{Cipher, Digest, Envelope};
use my_mail_seal::facts::{PgpState, SmimeState};
use my_mail_seal::own::{new_passphrase, usual_end};
use my_mail_seal::pgp::{Message, Pick};
use my_mail_seal::protocol::{Locked, SmimeReader};
use my_mail_seal::{OwnPgp, OwnSmime, Signers};
use tracing_subscriber::filter::LevelFilter;

/// The log says where in the helper something failed.
fn listen() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(LevelFilter::DEBUG)
        .with_test_writer()
        .try_init();
}

#[test]
fn a_key_is_made_signs_encrypts_and_opens() {
    listen();
    within(120, async {
        let seals = seals();
        let (now, passphrase) = (now(), new_passphrase().unwrap());
        let made = seals.make_pgp("Mara", "mara@example.org", &passphrase, usual_end(now), now);
        let own = made.await.unwrap();
        let locked = || Locked::pgp(&own.secret, passphrase.as_ref().into());
        let back = OwnPgp {
            own: locked(),
            parts: own.key.subkeys.clone(),
        };
        let sealed = seals.seal_pgp(TEXT, Some(locked()), &own.public, back, now);
        let sealed = Message::read(&sealed.await.unwrap()).unwrap();
        let Pick::Ours { key, header } = sealed.pick(&own.key.subkeys).unwrap() else {
            unreachable!()
        };
        let (part, signers) = (
            own.key.subkeys[key].name,
            Signers {
                keys: own.public.clone(),
                readers: vec![own.key.name],
            },
        );
        let opened = seals.open_pgp(&sealed, header, locked(), part, &signers, now);
        let opened = opened.await.unwrap();
        assert_eq!(opened.content, TEXT);
        assert_eq!(opened.signatures.len(), 1);
        assert_eq!(opened.signatures[0].state, PgpState::Fits);
    });
}

#[test]
fn a_certificate_signs_encrypts_and_opens() {
    listen();
    within(120, async {
        let seals = seals();
        for person in [
            people::Person::rsa("Mara"),
            people::Person::curve("Pia", "P-256"),
        ] {
            let locked = || Locked {
                key: person.encrypted().into(),
                passphrase: people::PASSPHRASE.into(),
            };
            let certificate = || person.der.clone();
            let signed = seals.sign_smime(TEXT, locked(), certificate(), vec![], Digest::Sha256);
            let signed = signed.await.unwrap();
            let checked = seals.check_smime(&signed, Some(TEXT), vec![]);
            assert_eq!(checked.await.unwrap().signatures[0].state, SmimeState::Fits);

            let reader = SmimeReader {
                certificate: certificate(),
                oaep: false,
            };
            let back = OwnSmime {
                own: locked(),
                certificate: certificate(),
            };
            let sealed = seals.seal_smime(TEXT, vec![reader], Cipher::Aes256Gcm, back, now());
            let sealed = sealed.await.unwrap();
            let message = Envelope::read(&sealed).unwrap();
            let header = message.for_owner(&person.owner()).unwrap().unwrap();
            let opened = seals.open_smime(&message, header, locked());
            assert_eq!(opened.await.unwrap(), TEXT);
        }
    });
}
