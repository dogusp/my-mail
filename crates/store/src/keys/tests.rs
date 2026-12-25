//! Our own keys with a made-up credential store that fails, is locked, or forgets what it said it saved; a stop after every
//! step of everything that is done; and random histories of all of that together.
//!
//! A made-up private key has the form of a sealed one and says in plain text whose it is, which version, and which passphrase
//! "opens" it. So a test can tell whether what is left still opens, and whether anything of it is left in a file.

mod apart;
mod choices;
mod companies;
mod computers;
mod damage;
mod histories;
mod joined;
mod model;
mod orders;
mod others;
mod restored;
mod reviewed;
mod room;
mod rows;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;

use my_mail_model::Timestamp;

use super::sealed::tests::{certificate as certified, pgp, pkcs8, public};
use super::*;

/// What is in place of what a private key would have in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[allow(clippy::struct_field_names)] // A version has one as its number.
struct Version {
    /// Whose key: 0, 1, …
    key: u8,
    /// Another for every change.
    version: u32,
    /// The passphrase it is under.
    passphrase: u32,
}

impl Version {
    fn text(self) -> String {
        format!(
            "<private key {} v{} p{}>",
            self.key, self.version, self.passphrase
        )
    }

    /// Long enough to need pages of its own, as real ones do.
    fn form(self, kind: KeyKind) -> KeyForm {
        let inside = self.text().repeat(300);
        match kind {
            KeyKind::OpenPgp => KeyForm {
                sealed: pgp(inside.as_bytes()),
                public: public(format!("public {} v{}", self.key, self.version).as_bytes()),
                above: Vec::new(),
                parts: vec![KeyPart {
                    name: name(self.key),
                    algorithm: 27,
                    is_missing: false,
                }],
            },
            KeyKind::Smime => KeyForm {
                sealed: pkcs8(inside.as_bytes()),
                public: certificate(self.key),
                above: vec![certified(b"above"), certified(b"root")],
                parts: Vec::new(),
            },
        }
    }

    fn read(form: &KeyForm) -> Self {
        let text = String::from_utf8_lossy(&form.sealed);
        let text = text.split_once("<private key ").unwrap().1;
        let text = text.split_once('>').unwrap().0;
        let numbers: Vec<u32> = text
            .split(' ')
            .map(|word| word.trim_start_matches(['v', 'p']).parse().unwrap())
            .collect();
        Self {
            key: u8::try_from(numbers[0]).unwrap(),
            version: numbers[1],
            passphrase: numbers[2],
        }
    }
}

fn name(key: u8) -> KeyName {
    KeyName::new(&[key; 32]).unwrap()
}

/// As it is for the key's own kind.
fn name_of(key: u8) -> KeyName {
    reference(key).name().clone()
}

fn certificate(key: u8) -> Vec<u8> {
    certified(&[9, key])
}

/// Every second key is of the other kind.
fn reference(key: u8) -> KeyRef {
    if key.is_multiple_of(2) {
        KeyRef::openpgp(name(key))
    } else {
        KeyRef::smime(&[key; 300], &certificate(key))
    }
}

fn address(text: &str) -> KeyAddress {
    text.parse().unwrap()
}

fn at(second: i64) -> Timestamp {
    Timestamp::from_unix_millis(second * 1000)
}

fn new_key(version: Version, passphrase: NewPassphrase) -> NewOwnKey {
    let key = reference(version.key);
    NewOwnKey {
        form: version.form(key.kind()),
        key,
        addresses: vec![address("me@example.com"), address("also@example.com")],
        passphrase,
        is_made_here: true,
        at: at(i64::from(version.key)),
    }
}

/// How the credential store is today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mood {
    Good,
    /// Nothing can be read, written or deleted.
    Locked,
    /// Nothing can be written.
    Full,
    /// What it says it saved is gone at the next start.
    Forgetful,
}

#[derive(Debug, PartialEq, Eq)]
struct Refused;

/// The system's credential store, made up.
#[derive(Debug, Clone)]
struct Keyring {
    mood: Mood,
    kept: BTreeMap<String, u32>,
    /// What only it says it has.
    fleeting: BTreeMap<String, u32>,
}

impl Keyring {
    fn new() -> Self {
        Self {
            mood: Mood::Good,
            kept: BTreeMap::new(),
            fleeting: BTreeMap::new(),
        }
    }

    fn save(&mut self, entry: KeyEntryId, passphrase: u32) -> Result<(), Refused> {
        match self.mood {
            Mood::Good => self.kept.insert(entry.to_string(), passphrase),
            Mood::Forgetful => self.fleeting.insert(entry.to_string(), passphrase),
            Mood::Locked | Mood::Full => return Err(Refused),
        };
        Ok(())
    }

    fn read(&self, entry: KeyEntryId) -> Result<Option<u32>, Refused> {
        if self.mood == Mood::Locked {
            return Err(Refused);
        }
        let entry = entry.to_string();
        let found = self.fleeting.get(&entry).or_else(|| self.kept.get(&entry));
        Ok(found.copied())
    }

    fn delete(&mut self, entry: KeyEntryId) -> Result<(), Refused> {
        if self.mood == Mood::Locked {
            return Err(Refused);
        }
        self.kept.remove(&entry.to_string());
        self.fleeting.remove(&entry.to_string());
        Ok(())
    }
}

/// Why something came to no end.
#[derive(Debug)]
enum Halt {
    /// my-mail ended here.
    Stopped,
    Store(StoreError),
}

impl From<StoreError> for Halt {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

/// How the user's wish ended, as the user is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    Saved,
    NotSaved,
}

/// A my-mail with its database and its credential store, which can end after any step.
struct World {
    directory: tempfile::TempDir,
    opened: u32,
    store: KeyStore,
    keyring: Keyring,
    /// How many steps are left before it ends, if it is to end.
    left: Cell<Option<usize>>,
}

impl World {
    async fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = KeyStore::open_in(directory.path().join("0")).await.unwrap();
        Self {
            directory,
            opened: 0,
            store,
            keyring: Keyring::new(),
            left: Cell::new(None),
        }
    }

    /// Before every step, and so after the one before it.
    fn step(&self) -> Result<(), Halt> {
        match self.left.get() {
            Some(0) => Err(Halt::Stopped),
            Some(left) => {
                self.left.set(Some(left - 1));
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Whether the copy has what the database has.
    async fn is_copy_right(&self) -> bool {
        let data = self.store.data.clone();
        let right = self
            .store
            .call(move |connection, path| file::is_copy_right(Db::new(connection, path), &data));
        right.await.unwrap()
    }

    fn folder(&self) -> std::path::PathBuf {
        self.directory.path().join(self.opened.to_string())
    }

    /// my-mail ends as it is, and another begins with the files as they were at that moment.
    async fn die(&mut self) {
        let from = self.folder();
        self.opened += 1;
        let to = self.folder();
        std::fs::create_dir(&to).unwrap();
        for file in ["keys.db", "keys.db-wal", "keys.copy.db"] {
            if from.join(file).exists() {
                std::fs::copy(from.join(file), to.join(file)).unwrap();
            }
        }
        self.store.clone().close().await.unwrap();
        std::fs::remove_dir_all(&from).unwrap();
        self.store = KeyStore::open_in(&to).await.unwrap();
        self.keyring.fleeting.clear();
        self.left.set(None);
    }

    /// Saves the passphrase of what is coming, and makes it the key.
    async fn finish(&mut self, added: AddedKey, passphrase: u32) -> Result<Told, Halt> {
        let (form, entry) = match added {
            AddedKey::Ready { .. } => return Ok(Told::Saved),
            AddedKey::HereAlready { .. } => return Ok(Told::NotSaved),
            AddedKey::Coming { form, entry, .. } => (form, entry),
        };
        self.step()?;
        let saved = self.keyring.save(entry, passphrase);
        self.step()?;
        let is_saved = saved.is_ok() && self.keyring.read(entry) == Ok(Some(passphrase));
        let result = match self.store.own_key_form(form).await {
            Ok(stored) if is_saved && Version::read(&stored.form).passphrase == passphrase => {
                self.step()?;
                self.store.own_key_proved(form).await
            }
            Ok(_) => {
                self.step()?;
                self.store.own_key_failed(form).await?;
                self.sweep().await?;
                return Ok(Told::NotSaved);
            }
            Err(error) => Err(error),
        };
        match result {
            Ok(()) => Ok(Told::Saved),
            // Another my-mail took it for unfinished.
            Err(StoreError::KeyNotFound) => {
                self.step()?;
                let _ = self.keyring.delete(entry);
                Ok(Told::NotSaved)
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn add(&mut self, version: Version, passphrase: NewPassphrase) -> Result<Told, Halt> {
        self.step()?;
        let added = self.store.add_own_key(new_key(version, passphrase)).await?;
        self.finish(added, version.passphrase).await
    }

    /// `None` leaves the passphrase as it is; `version` says which that is.
    async fn change(
        &mut self,
        key: OwnKeyId,
        version: Version,
        passphrase: Option<NewPassphrase>,
    ) -> Result<Told, Halt> {
        self.step()?;
        let from = self.store.own_key(key).await?.id;
        let form = version.form(reference(version.key).kind());
        let added = self
            .store
            .change_own_key(key, from, form, passphrase, None)
            .await?;
        self.finish(added, version.passphrase).await
    }

    async fn remove(&mut self, key: OwnKeyId) -> Result<(), Halt> {
        self.step()?;
        self.store.remove_own_key(key).await?;
        self.sweep().await
    }

    /// Deletes the entries nothing needs.
    async fn sweep(&mut self) -> Result<(), Halt> {
        for entry in self.store.own_key_work().await?.unneeded {
            self.step()?;
            if self.keyring.delete(entry).is_ok() {
                self.step()?;
                self.store.key_entry_is_gone(entry).await?;
            }
        }
        Ok(())
    }

    /// Whether the form opens: with its entry, or with what the user knows. `None` if nobody can say now.
    fn opens(&self, stored: &StoredForm) -> Option<bool> {
        let Some(entry) = stored.entry else {
            return Some(true);
        };
        let passphrase = self.keyring.read(entry).ok()?;
        Some(passphrase == Some(Version::read(&stored.form).passphrase))
    }

    /// What my-mail does at every start.
    async fn start(&mut self) -> Result<(), Halt> {
        for unfinished in self.store.own_key_work().await?.unfinished {
            let opens = self.opens(&self.store.own_key_form(unfinished.form).await?);
            self.step()?;
            match opens {
                Some(true) => self.store.own_key_proved(unfinished.form).await?,
                Some(false) => self.store.own_key_failed(unfinished.form).await?,
                None => {}
            }
        }
        // What a key goes back to may have something to let go in its turn.
        for turn in 0.. {
            assert!(turn < 100, "a key goes back and forth");
            if !self.settle_forms().await? {
                break;
            }
        }
        self.sweep().await
    }

    /// Opens every key that has more than one form, and does what follows. True if one went back to another form.
    async fn settle_forms(&mut self) -> Result<bool, Halt> {
        let work = self.store.own_key_work().await?;
        for unproven in &work.unproven {
            let opens = self.opens(&self.store.own_key_form(unproven.form).await?);
            self.step()?;
            match opens {
                Some(true) => drop(self.store.own_key_lasted(unproven.form).await?),
                Some(false) if self.go_back(unproven.form, &unproven.others).await? => {
                    return Ok(true);
                }
                Some(false) | None => {}
            }
        }
        for beside in &work.beside {
            let now = self.store.own_key(beside.key).await?;
            if self.opens(&now) == Some(false) && self.go_back(now.id, &[beside.form]).await? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The first of the others that opens is the key, if one does.
    async fn go_back(&mut self, form: FormId, others: &[FormId]) -> Result<bool, Halt> {
        for other in others {
            let opens = self.opens(&self.store.own_key_form(*other).await?);
            self.step()?;
            if opens == Some(true) {
                self.store.own_key_went_back(form, *other).await?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The key of this number, as it is now, and whether it opens.
    async fn look(&self, key: u8) -> Option<(OwnKeyId, Version, bool)> {
        let keys = self.store.own_keys().await.unwrap();
        let found = keys.iter().find(|own| own.key == reference(key))?;
        let stored = self.store.own_key(found.id).await.unwrap();
        assert_eq!(stored.entry, found.entry);
        let version = Version::read(&stored.form);
        assert_eq!(version.key, key);
        assert_eq!(stored.form, version.form(found.key.kind()), "it is whole");
        Some((found.id, version, self.opens(&stored)?))
    }

    /// Every entry in the credential store is one a key needs, and the store knows of no other.
    async fn assert_no_loose_ends(&self) {
        let work = self.store.own_key_work().await.unwrap();
        assert_eq!(work, OwnKeyWork::default());
        // No row of a key that isn't one.
        let rows = self.store.call(|connection, path| {
            Db::new(connection, path).count("SELECT count(DISTINCT id) FROM own_keys", [])
        });
        let keys = self.store.own_keys().await.unwrap().len();
        assert_eq!(rows.await.unwrap() as usize, keys);
        let needed: Vec<Option<String>> = self
            .store
            .own_keys()
            .await
            .unwrap()
            .iter()
            .map(|key| key.entry.map(|entry| entry.to_string()))
            .collect();
        for entry in self.keyring.kept.keys() {
            assert!(needed.contains(&Some(entry.clone())), "{entry} is left");
        }
    }

    /// Whether these words are in a file of the database.
    fn is_in_a_file(&self, words: &str) -> bool {
        contain(&self.folder(), words)
    }
}

/// Whether any file of the folder has these words in it.
fn contain(folder: &Path, words: &str) -> bool {
    std::fs::read_dir(folder).unwrap().any(|file| {
        let path = file.unwrap().path();
        path.is_file()
            && std::fs::read(path)
                .unwrap()
                .windows(words.len())
                .any(|part| part == words.as_bytes())
    })
}
