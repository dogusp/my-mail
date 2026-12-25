//! The same with the real helper, on Linux: a key is made, kept, opened, backed up, removed and brought in again.

use std::sync::Arc;
use std::time::SystemTime;

use my_mail_auth::Ask;
use my_mail_store::{KeyKind, KeyStore};
use tokio::sync::Mutex;

use super::bench::{ME, WORDS, secret};
use crate::accounts::tests::support::FakeVault;
use crate::keys::entries::Entries;
use crate::keys::locksmith::{Helper, Locksmith};
use crate::keys::own::{Came, Keys, NotDone, addresses};
use crate::keys::workshop::{Fault, Found, KeyFacts, Workshop as _};

fn helper() -> Helper {
    Helper::at(env!(
        "MY_MAIL_SEAL",
        "the program: cargo build -p my-mail-seal-helper --features program"
    ))
}

#[tokio::test]
async fn a_real_key_lives_its_whole_life() {
    let folder = tempfile::tempdir().unwrap();
    let store = KeyStore::open(folder.path()).await.unwrap();
    let vault = Arc::new(FakeVault::default());
    let entries = Entries::new(Arc::clone(&vault), Arc::new(Mutex::new(())));
    let smith = Locksmith::new(store.clone(), entries, helper());
    let keys = Keys::new(store.clone(), Arc::new(smith));
    assert_eq!(keys.smith.helper_trouble().await, None);

    let key = keys.make("Alex", ME, None).await.unwrap();
    let listed = keys.list().await.unwrap();
    let facts = listed[0].facts.clone().unwrap();
    assert!(facts.signs && facts.encrypts && facts.can_be_renewed);
    assert_eq!(facts.addresses, addresses([ME]));
    assert_eq!(facts.kind, KeyKind::OpenPgp);
    let renewed = keys.renew(key, Ask::User).await.unwrap();
    assert!(renewed.until >= facts.until);

    let to = folder.path().join("backup.asc");
    let short = keys.back_up(key, &secret("short"), to.clone()).await;
    assert!(matches!(short, Err(NotDone::Fault(Fault::TooShort))));
    keys.back_up(key, &secret(WORDS), to.clone()).await.unwrap();
    keys.remove(key).await.unwrap();
    assert_eq!(vault.passphrases(), 0);

    let file = std::fs::read(&to).unwrap()[..].into();
    let (mine, other, words) = (addresses([ME]), secret("something else"), secret(WORDS));
    let wrong = keys.bring_in(&file, &other, None, &mine).await;
    assert!(matches!(wrong, Err(NotDone::Fault(Fault::WrongPassphrase))));
    let came = keys.bring_in(&file, &words, None, &mine).await.unwrap();
    // The same key has the same number again.
    assert!(matches!(came.keys[..], [Came::Here(again)] if again == key));
    let again = keys.list().await.unwrap();
    let names = |facts: &KeyFacts| facts.fingerprint.clone();
    assert_eq!(again[0].facts.as_ref().map(names), Some(names(&facts)));
    store.close().await.unwrap();
}

#[tokio::test]
async fn a_helper_that_is_not_there_is_said_so() {
    let missing = Helper::at("/nowhere/my-mail-seal");
    let words = secret(WORDS);
    let made = missing.make("Alex", ME, &words, SystemTime::now()).await;
    assert!(matches!(made, Err(Fault::NotHere(_))));
    assert!(matches!(missing.probe().await, Err(Fault::NotHere(_))));
}

/// What a file has is read by the real helper: a public key of OpenPGP for its address only, and a private one not at all.
#[tokio::test]
async fn public_keys_are_read_out_of_a_file() {
    let (work, now) = (helper(), SystemTime::now());
    let words = secret(WORDS);
    let made = work.make("Alex", ME, &words, now).await.unwrap();
    let public = &made.form.public;
    let found = work.read_public(public, ME, now).await.unwrap();
    assert_eq!(found.offers.len(), 1);
    assert_eq!(found.offers[0].key, made.key);
    assert_eq!(found.offers[0].over, None);
    let kind = made.key.kind();
    let merged = work.merged(kind, public, &found.offers[0].public).unwrap();
    let again = work.read_public(&merged, ME, now).await.unwrap();
    assert_eq!(again.offers[0].key, made.key);
    let other = work.read_public(public, "sam@example.org", now).await;
    assert_eq!(other.unwrap(), Found::default());
    let bad = work.read_public(b"nothing", ME, now).await;
    assert!(matches!(bad, Err(Fault::BadFile)));
}

/// The page of others' keys: whose keys a file has, and what each says, with nothing asked outside.
#[tokio::test]
async fn whose_keys_a_file_has_is_read() {
    let (work, now) = (helper(), SystemTime::now());
    let words = secret(WORDS);
    let mara = "mara@example.org";
    let one = work
        .make("Alex", ME, &words, now)
        .await
        .unwrap()
        .form
        .public;
    let two = work
        .make("Mara Vogel", mara, &words, now)
        .await
        .unwrap()
        .form
        .public;
    let both = [&*one, &*two].concat();
    let whose = work.whose(&both, now).await.unwrap();
    let mut wanted = addresses([ME, mara]);
    wanted.sort();
    assert_eq!(whose.people, wanted);
    assert!(whose.authorities.is_empty() && !whose.are_certificates);
    let keys = [
        (KeyKind::OpenPgp, &*one),
        (KeyKind::OpenPgp, b"no".as_slice()),
        (KeyKind::OpenPgp, &*two),
    ];
    let facts = work.look_at_all(&keys, now).await.unwrap();
    assert!(facts[1].is_none());
    let names = |at: usize| facts[at].as_ref().unwrap().names.clone();
    assert_eq!(names(0)[0].0.as_str(), "Alex");
    assert_eq!(
        (names(2)[0].0.as_str(), names(2)[0].1.as_str()),
        ("Mara Vogel", mara)
    );
    assert_eq!(facts[2].as_ref().unwrap().over, None);
    assert!(matches!(
        work.whose(b"nothing", now).await,
        Err(Fault::BadFile)
    ));
    let file = work.public_file(KeyKind::OpenPgp, &two).unwrap();
    assert!(file.starts_with(b"-----BEGIN PGP PUBLIC KEY BLOCK-----"));
    assert_eq!(
        work.whose(&file, now).await.unwrap().people,
        addresses([mara])
    );
}
