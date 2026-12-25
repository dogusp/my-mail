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
use crate::keys::workshop::{Fault, KeyFacts, Workshop as _};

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
