//! What the user is told of a trouble, what a log may show, and who may start the helper.

use std::path::{Path, PathBuf};

use my_mail_store::StoreError;

use super::bench::{Made, WORDS, World, secret, today};
use crate::accounts::TypedPassword;
use crate::keys::backup::NotWritten;
use crate::keys::entries::NoStore;
use crate::keys::locksmith::NoPassphrase;
use crate::keys::own::NotDone;
use crate::keys::view::{FileTrouble, KeyTrouble, KeysCommand};
use crate::keys::workshop::{Easy, Fault};

#[test]
fn every_trouble_has_words_of_its_own() {
    let path = || PathBuf::from("/data/keys.db");
    let store = NotDone::Store;
    for (why, told) in [
        (Fault::WrongPassphrase.into(), KeyTrouble::WrongPassphrase),
        (
            Fault::Easy(Easy::Common).into(),
            KeyTrouble::Easy(Easy::Common),
        ),
        (Fault::TooShort.into(), KeyTrouble::TooShort),
        (Fault::BadFile.into(), KeyTrouble::BadFile),
        (Fault::OnlyPublic.into(), KeyTrouble::OnlyPublic),
        (Fault::KeptElsewhere.into(), KeyTrouble::KeptElsewhere),
        (Fault::TooLarge.into(), KeyTrouble::TooLarge),
        (
            Fault::Unusable(vec![16]).into(),
            KeyTrouble::Unusable(vec![16]),
        ),
        (
            Fault::NotHere("no".into()).into(),
            KeyTrouble::NotHere("no".into()),
        ),
        (Fault::Broken.into(), KeyTrouble::Failed),
        (NoPassphrase::Ask.into(), KeyTrouble::Ask),
        (NoPassphrase::Gone.into(), KeyTrouble::PassphraseGone),
        (
            NoPassphrase::Store(NoStore::Locked).into(),
            KeyTrouble::KeyringLocked,
        ),
        (
            NoPassphrase::Store(NoStore::Missing).into(),
            KeyTrouble::KeyringMissing,
        ),
        (
            NotDone::NotSaved(NoStore::Locked),
            KeyTrouble::KeyringLocked,
        ),
        (
            NotDone::NotSaved(NoStore::Missing),
            KeyTrouble::KeyringMissing,
        ),
        // It said "saved" and has something else. The key is as it was, so nothing is gone.
        (NotDone::NotSaved(NoStore::Unreadable), KeyTrouble::Failed),
        (NotDone::NoWords, KeyTrouble::NoPassphrase),
        (NotDone::Changed, KeyTrouble::Changed),
        (StoreError::KeyNotFound.into(), KeyTrouble::Changed),
        (StoreError::KeyChanged.into(), KeyTrouble::Changed),
        (NotWritten::DiskFull.into(), KeyTrouble::DiskFull),
        (
            NotWritten::NotAllowed.into(),
            KeyTrouble::File(FileTrouble::NotAllowed),
        ),
        (
            NotWritten::NoFolder.into(),
            KeyTrouble::File(FileTrouble::NotFound),
        ),
        (
            store(StoreError::KeyInDamagedFile),
            KeyTrouble::InDamagedFile,
        ),
        (
            store(StoreError::NotOwned { path: path() }),
            KeyTrouble::Failed,
        ),
    ] {
        let words = format!("{why:?}");
        assert_eq!(KeyTrouble::from(why), told, "{words}");
    }
}

#[tokio::test]
async fn nothing_secret_is_in_what_a_log_could_show() {
    let world = World::new().await;
    let key = world.make().await;
    let (_, _, kept) = world.stored(key).await;
    let typed = || TypedPassword::new(WORDS.to_owned());
    let account = my_mail_model::AccountId::random();
    let commands = [
        KeysCommand::Make {
            account,
            passphrase: Some(typed()),
        },
        KeysCommand::BringIn {
            file: "/home/me/private.asc".into(),
            password: typed(),
            passphrase: Some(typed()),
        },
        KeysCommand::BackUp {
            key,
            password: typed(),
            to: "/home/me/private.asc".into(),
        },
        KeysCommand::Unlock {
            key,
            passphrase: typed(),
            until_closed: true,
        },
    ];
    let listed = world.keys.list().await.unwrap();
    let forged = Made::pgp(1).forged(WORDS, std::time::SystemTime::now());
    let shown = format!("{commands:?} {listed:?} {forged:?} {:?}", secret(WORDS));
    for hidden in [WORDS, &kept, "private.asc", "me@example.com", "Alex"] {
        assert!(!shown.contains(hidden), "{hidden}: {shown}");
    }
    assert!(today() > 0);
}

/// Every file of Rust below this one.
fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for file in std::fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|end| end == "rs") {
            found.push(path);
        }
    }
}

/// Whoever starts the helper has passphrases, so there is one place where that is done.
#[test]
fn only_the_locksmith_starts_the_helper() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&source, &mut files);
    // Not written as one word, or this file would name it too.
    let name = ["Se", "als"].concat();
    let names = |path: &&PathBuf| {
        let text = std::fs::read_to_string(path).unwrap();
        let code = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"));
        let words = code.flat_map(|line| line.split(|one: char| !one.is_alphanumeric()));
        let mut words = words.map(str::to_owned);
        words.any(|word| word == name)
    };
    let found: Vec<_> = files.iter().filter(names).collect();
    assert_eq!(found, [&source.join("keys/locksmith.rs")]);
}
