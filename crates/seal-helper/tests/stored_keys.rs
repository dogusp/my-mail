//! Our own keys from the real helper into my-mail's database and back: the store takes each as sealed, and what it gives back
//! opens. The store's own tests have only made-up ones.
#![cfg(all(feature = "program", target_os = "linux"))]
#![allow(clippy::unwrap_used, clippy::doc_markdown, clippy::panic)]

#[path = "../../openssl-cms/tests/common/authority.rs"]
mod authority;
mod common;

use authority::{Authority, Wish};
use common::{PASSPHRASE, Person, now, seals, within};
use my_mail_confine::Secret;
use my_mail_model::Timestamp;
use my_mail_seal::own::{KeyFile, OwnKey, usual_end};
use my_mail_seal::pgp::SecretKey;
use my_mail_seal::protocol::Locked;
use my_mail_store::{
    AddedKey, KeyForm, KeyName, KeyPart, KeyRef, KeyStore, NewOwnKey, NewPassphrase, StoreError,
    StoredForm,
};
use openssl::hash::MessageDigest;
use openssl::nid::Nid;
use openssl::pkcs12::Pkcs12;
use sequoia_openpgp::Profile;
use sequoia_openpgp::packet::Packet;
use sequoia_openpgp::serialize::MarshalInto as _;

const NEW: &str = "twelve or more characters";

fn words(text: &str) -> Secret {
    text.to_owned().into()
}

fn form(own: &OwnKey) -> KeyForm {
    let part = |is_missing| {
        move |part: &my_mail_seal::pgp::Subkey| KeyPart {
            name: KeyName::new(part.name.bytes()).unwrap(),
            algorithm: part.algorithm,
            is_missing,
        }
    };
    let here = own.key.subkeys.iter().map(part(false));
    KeyForm {
        sealed: own.secret.packets().to_vec(),
        public: own.public.all().concat(),
        above: Vec::new(),
        parts: here.chain(own.missing.iter().map(part(true))).collect(),
    }
}

/// Into the database, and out of it after another start.
async fn through(key: KeyRef, form: KeyForm) -> StoredForm {
    let folder = tempfile::tempdir().unwrap();
    let store = KeyStore::open(folder.path()).await.unwrap();
    let new = NewOwnKey {
        key,
        form: form.clone(),
        addresses: vec!["mara@example.org".parse().unwrap()],
        passphrase: NewPassphrase::Asked,
        is_made_here: true,
        at: Timestamp::now(),
    };
    let AddedKey::Ready { key, .. } = store.add_own_key(new).await.unwrap() else {
        panic!("it is new, and asked for")
    };
    store.close().await.unwrap();
    let store = KeyStore::open(folder.path()).await.unwrap();
    let stored = store.own_key(key).await.unwrap();
    assert_eq!(stored.form, form);
    store.close().await.unwrap();
    stored
}

fn pgp(own: &OwnKey) -> KeyRef {
    KeyRef::openpgp(KeyName::new(own.key.name.bytes()).unwrap())
}

async fn opens(stored: &StoredForm, passphrase: &Secret, own: &OwnKey) {
    let secret = SecretKey::read(&stored.form.sealed).unwrap().remove(0);
    let own_key = Locked::pgp(&secret, passphrase[..].into());
    let looked = seals().look_at_own(own_key, now()).await.unwrap();
    assert_eq!(looked.key.name, own.key.name);
    assert_eq!(looked.missing, own.missing);
}

#[test]
fn a_key_made_here_comes_back_and_opens() {
    within(100, async {
        let passphrase = words(NEW);
        let own = seals()
            .make_pgp(
                "Mara",
                "mara@example.org",
                &passphrase,
                usual_end(now()),
                now(),
            )
            .await
            .unwrap();
        opens(&through(pgp(&own), form(&own)).await, &passphrase, &own).await;
    });
}

/// Of either version, and with a part that is kept elsewhere, as GnuPG notes it.
#[test]
fn keys_brought_in_come_back_and_open() {
    within(200, async {
        let mara = Person::new("Mara");
        let suite = sequoia_openpgp::cert::CipherSuite::Cv25519;
        let pia = Person::with("Pia", suite, Profile::RFC9580);
        let rsa = sequoia_openpgp::cert::CipherSuite::RSA2k;
        let oskar = Person::with("Oskar", rsa, Profile::RFC4880);
        let curve = sequoia_openpgp::cert::CipherSuite::P256;
        let ines = Person::with("Ines", curve, Profile::RFC4880);
        let parts: Vec<Packet> = {
            let below = mara.0.keys().subkeys().secret();
            below.map(|one| one.key().clone().into()).collect()
        };
        let without = mara.0.clone().strip_secret_key_material();
        let without = without.insert_packets(parts).unwrap().0;
        let stubs = without.as_tsk().emit_secret_key_stubs(true).to_vec();
        for (file, password, is_whole) in [
            (mara.stored(), PASSPHRASE, true),
            (pia.stored(), PASSPHRASE, true),
            (oskar.stored(), PASSPHRASE, true),
            (ines.stored(), PASSPHRASE, true),
            (stubs.unwrap(), "", false),
        ] {
            let KeyFile::Pgp(keys) = KeyFile::read(&file).unwrap() else {
                unreachable!()
            };
            let own = seals()
                .take_pgp(&keys[0], &words(password), &words(NEW), now())
                .await
                .unwrap();
            assert_eq!(own.is_whole(), is_whole);
            opens(&through(pgp(&own), form(&own)).await, &words(NEW), &own).await;
        }
    });
}

/// As it was in the file of another program it can be read, and the store takes none of it.
#[test]
fn the_same_keys_in_the_open_are_refused() {
    within(100, async {
        let folder = tempfile::tempdir().unwrap();
        let store = KeyStore::open(folder.path()).await.unwrap();
        let suite = sequoia_openpgp::cert::CipherSuite::Cv25519;
        let mara = Wish::person("Mara").by(&Wish::authority("Root").alone());
        let mut open = vec![(
            KeyRef::smime(&mara.key.public_key_to_der().unwrap(), &mara.der()),
            mara.key.private_key_to_pkcs8().unwrap(),
            mara.der(),
        )];
        for profile in [Profile::RFC4880, Profile::RFC9580] {
            let person = Person::with("Pia", suite, profile);
            let file = person.0.as_tsk().to_vec().unwrap();
            let secret = SecretKey::read(&file).unwrap().remove(0);
            let name = KeyName::new(person.name().bytes()).unwrap();
            let public = person.public().all().concat();
            open.push((KeyRef::openpgp(name), secret.packets().to_vec(), public));
        }
        for (key, sealed, public) in open {
            let new = NewOwnKey {
                key,
                form: KeyForm {
                    sealed,
                    public,
                    above: Vec::new(),
                    parts: Vec::new(),
                },
                addresses: Vec::new(),
                passphrase: NewPassphrase::Asked,
                is_made_here: false,
                at: Timestamp::now(),
            };
            let refused = store.add_own_key(new).await;
            assert!(
                matches!(refused, Err(StoreError::KeyNotSealed)),
                "{refused:?}"
            );
        }
    });
}

fn p12(one: &Authority) -> Vec<u8> {
    Pkcs12::builder()
        .pkey(&one.key)
        .cert(&one.certificate)
        .key_algorithm(Nid::AES_256_CBC)
        .cert_algorithm(Nid::AES_256_CBC)
        .mac_md(MessageDigest::sha256())
        .build2("x")
        .unwrap()
        .to_der()
        .unwrap()
}

#[test]
fn a_certificate_and_its_key_come_back_and_open() {
    within(100, async {
        let root = Wish::authority("Root").alone();
        let mara = Wish::person("Mara").by(&root);
        let (seals, first, second) = (seals(), words(NEW), words("another long passphrase"));
        let taken = seals.take_smime(&p12(&mara), &words("x"), &first).await;
        let key = taken.unwrap().keys.remove(0).key;
        let locked = |key: &[u8], passphrase: &Secret| Locked {
            key: key.into(),
            passphrase: passphrase[..].into(),
        };
        let changed = seals
            .lock_smime(locked(&key, &first), &mara.der(), &second)
            .await
            .unwrap();
        for (sealed, passphrase) in [(&key, &first), (&changed, &second)] {
            let form = KeyForm {
                sealed: sealed.to_vec(),
                public: mara.der(),
                above: vec![root.der()],
                parts: Vec::new(),
            };
            let identity = my_mail_cms_envelope::Identity::of_certificate(&mara.der()).unwrap();
            let key = KeyRef::smime(&identity.key, &mara.der());
            let stored = through(key, form).await;
            seals
                .try_smime(locked(&stored.form.sealed, passphrase), &stored.form.public)
                .await
                .unwrap();
        }
    });
}
