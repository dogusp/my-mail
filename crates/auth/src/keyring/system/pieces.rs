//! A secret of any length in a store whose entries are short.
//!
//! Windows takes at most 2,560 bytes for one entry (`CRED_MAX_CREDENTIAL_BLOB_SIZE`), and one of Microsoft's refresh
//! tokens can be longer. The entry of an account therefore begins with a byte that says how to read it:
//!
//! - `0`: the secret follows;
//! - `1`: it is in pieces of their own, `<name>#<id>.<number>`; how many, the id and the SHA-256 of the whole follow.
//!
//! The pieces are written first, under a new id, then the entry that names them, and the old pieces go last. So the entry
//! always names a whole secret, wherever my-mail ends on the way.

use secrecy::zeroize::Zeroizing;
use sha2::{Digest as _, Sha256};

/// The most one entry holds.
pub(super) const MAX_ENTRY: usize = 2560;
/// More than any secret needs: 160 KB.
const MAX_PIECES: usize = 64;

const WHOLE: u8 = 0;
const IN_PIECES: u8 = 1;
const ID_LEN: usize = 8;
const HASH_LEN: usize = 32;

/// The system's entries, by name.
pub(super) trait Entries {
    /// Why it failed.
    type Error: std::error::Error + Send + Sync + 'static;
    fn read(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Self::Error>;
    fn write(&self, name: &str, label: &str, content: &[u8]) -> Result<(), Self::Error>;
    /// None there is fine.
    fn delete(&self, name: &str) -> Result<(), Self::Error>;
    /// The names that begin with `start`.
    fn starting_with(&self, start: &str) -> Result<Vec<String>, Self::Error>;
}

/// Why a secret could not be read or written.
#[derive(Debug, thiserror::Error)]
pub(super) enum Trouble<E> {
    #[error(transparent)]
    System(#[from] E),
    /// A piece is missing or another's.
    #[error("a part of the entry is missing")]
    Broken,
    /// It begins with a byte this version does not know.
    #[error("a newer my-mail wrote the entry")]
    TooNew,
    #[error("the secret is too long for this system")]
    TooLong,
}

/// The secret kept as `name`.
pub(super) fn load<E: Entries>(
    entries: &E,
    name: &str,
) -> Result<Option<Zeroizing<Vec<u8>>>, Trouble<E::Error>> {
    let Some(entry) = entries.read(name)? else {
        return Ok(None);
    };
    let (how, rest) = entry.split_first().ok_or(Trouble::Broken)?;
    match *how {
        WHOLE => return Ok(Some(Zeroizing::new(rest.to_vec()))),
        IN_PIECES => {}
        _ => return Err(Trouble::TooNew),
    }
    if rest.len() != 1 + ID_LEN + HASH_LEN {
        return Err(Trouble::Broken);
    }
    let count = usize::from(rest[0]);
    let (id, hash) = rest[1..].split_at(ID_LEN);
    // Made large enough at once: growing would leave copies of the secret behind.
    let mut secret = Zeroizing::new(Vec::with_capacity(count * MAX_ENTRY));
    for number in 0..count {
        let piece = entries.read(&piece_name(name, id, number))?;
        secret.extend_from_slice(&piece.ok_or(Trouble::Broken)?);
    }
    if Sha256::digest(&*secret).as_slice() != hash {
        return Err(Trouble::Broken);
    }
    Ok(Some(secret))
}

/// Keeps `secret` as `name`, in place of what was there. `id` is random, new for every call.
pub(super) fn save<E: Entries>(
    entries: &E,
    name: &str,
    label: &str,
    secret: &[u8],
    id: [u8; ID_LEN],
) -> Result<(), Trouble<E::Error>> {
    let mut entry = Zeroizing::new(Vec::with_capacity(MAX_ENTRY));
    if secret.len() < MAX_ENTRY {
        entry.push(WHOLE);
        entry.extend_from_slice(secret);
    } else {
        let count = secret.len().div_ceil(MAX_ENTRY);
        let written = u8::try_from(count).ok().filter(|_| count <= MAX_PIECES);
        entry.push(IN_PIECES);
        entry.push(written.ok_or(Trouble::TooLong)?);
        entry.extend_from_slice(&id);
        entry.extend_from_slice(&Sha256::digest(secret));
        for (number, piece) in secret.chunks(MAX_ENTRY).enumerate() {
            if let Err(error) = entries.write(&piece_name(name, &id, number), label, piece) {
                forget_pieces(entries, name, |piece| belongs_to(piece, name, &id));
                return Err(error.into());
            }
        }
    }
    if let Err(error) = entries.write(name, label, &entry) {
        forget_pieces(entries, name, |piece| belongs_to(piece, name, &id));
        return Err(error.into());
    }
    forget_pieces(entries, name, |piece| !belongs_to(piece, name, &id));
    Ok(())
}

/// Removes the secret kept as `name`, with every piece ever written for it.
pub(super) fn delete<E: Entries>(entries: &E, name: &str) -> Result<(), Trouble<E::Error>> {
    entries.delete(name)?;
    for piece in entries.starting_with(&format!("{name}#"))? {
        entries.delete(&piece)?;
    }
    Ok(())
}

/// Removes every secret whose name begins with `start`, with their pieces, but for those whose name begins with `stays`.
pub(super) fn delete_all<E: Entries>(
    entries: &E,
    start: &str,
    stays: Option<&str>,
) -> Result<(), Trouble<E::Error>> {
    for name in entries.starting_with(start)? {
        if !stays.is_some_and(|stays| name.starts_with(stays)) {
            entries.delete(&name)?;
        }
    }
    Ok(())
}

fn hex(id: &[u8]) -> String {
    let number = id.iter().fold(0, |id, byte| id << 8 | u64::from(*byte));
    format!("{number:016x}")
}

fn piece_name(name: &str, id: &[u8], number: usize) -> String {
    format!("{name}#{}.{number}", hex(id))
}

fn belongs_to(piece: &str, name: &str, id: &[u8]) -> bool {
    piece.starts_with(&format!("{name}#{}.", hex(id)))
}

/// Removes pieces nothing names any more. One that stays does no harm to the secret that counts, and the next change
/// tries again.
fn forget_pieces<E: Entries>(entries: &E, name: &str, which: impl Fn(&str) -> bool) {
    let forgotten = entries.starting_with(&format!("{name}#")).and_then(|all| {
        all.iter()
            .filter(|piece| which(piece))
            .try_for_each(|piece| entries.delete(piece))
    });
    if let Err(error) = forgotten {
        tracing::warn!(%error, "old parts of an entry are left for the next change");
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;

    use proptest::prelude::*;

    use super::*;

    /// A credential manager that fails, or that my-mail does not live to see, after so many changes.
    #[derive(Default)]
    struct Manager {
        entries: RefCell<BTreeMap<String, Vec<u8>>>,
        left: Cell<Option<usize>>,
    }

    impl Manager {
        fn change(&self) -> std::io::Result<()> {
            match self.left.get() {
                Some(0) => Err(std::io::Error::other("no more")),
                Some(left) => {
                    self.left.set(Some(left - 1));
                    Ok(())
                }
                None => Ok(()),
            }
        }

        fn names(&self) -> Vec<String> {
            self.entries.borrow().keys().cloned().collect()
        }
    }

    impl Entries for Manager {
        type Error = std::io::Error;

        fn read(&self, name: &str) -> std::io::Result<Option<Zeroizing<Vec<u8>>>> {
            Ok(self.entries.borrow().get(name).cloned().map(Zeroizing::new))
        }

        fn write(&self, name: &str, _: &str, content: &[u8]) -> std::io::Result<()> {
            assert!(content.len() <= MAX_ENTRY, "Windows would refuse it");
            self.change()?;
            let mut entries = self.entries.borrow_mut();
            entries.insert(name.to_owned(), content.to_vec());
            Ok(())
        }

        fn delete(&self, name: &str) -> std::io::Result<()> {
            self.change()?;
            self.entries.borrow_mut().remove(name);
            Ok(())
        }

        fn starting_with(&self, start: &str) -> std::io::Result<Vec<String>> {
            let names = self.names();
            Ok(names
                .into_iter()
                .filter(|name| name.starts_with(start))
                .collect())
        }
    }

    fn loaded(manager: &Manager) -> Option<Vec<u8>> {
        load(manager, "a").unwrap().map(|secret| secret.to_vec())
    }

    #[test]
    fn a_secret_of_any_length_comes_back_and_nothing_else_stays() {
        let manager = Manager::default();
        assert_eq!(loaded(&manager), None);
        for (round, len) in [0, 1, 2559, 2560, 2561, 5120, 5121, 163_840, 7]
            .into_iter()
            .enumerate()
        {
            let secret = vec![b'x'; len];
            save(
                &manager,
                "a",
                "A",
                &secret,
                [u8::try_from(round).unwrap(); 8],
            )
            .unwrap();
            assert_eq!(loaded(&manager), Some(secret), "{len}");
            let pieces = if len < MAX_ENTRY {
                0
            } else {
                len.div_ceil(MAX_ENTRY)
            };
            assert_eq!(manager.names().len(), 1 + pieces, "{len}");
        }
        let too_long = vec![b'x'; 163_841];
        assert!(matches!(
            save(&manager, "a", "A", &too_long, [9; 8]),
            Err(Trouble::TooLong)
        ));
        assert_eq!(loaded(&manager).unwrap().len(), 7);
    }

    #[test]
    fn all_go_at_once_and_nobody_elses() {
        let manager = Manager::default();
        for (name, len) in [
            ("app/a", 7),
            ("app/b", 6000),
            ("app/key/1", 6000),
            ("another/a", 7),
        ] {
            save(&manager, name, "A", &vec![b'x'; len], [1; 8]).unwrap();
        }
        // The passphrase of a key that stays, with all its pieces.
        delete_all(&manager, "app/", Some("app/key/")).unwrap();
        assert!(manager.names().len() > 2);
        let stays = |name: &String| name.starts_with("app/key/1") || name == "another/a";
        assert!(manager.names().iter().all(stays));
        assert_eq!(load(&manager, "app/key/1").unwrap().unwrap().len(), 6000);

        delete_all(&manager, "app/", None).unwrap();
        assert_eq!(manager.names(), ["another/a"]);
        delete_all(&manager, "app/", None).unwrap();

        manager.left.set(Some(0));
        assert!(matches!(
            delete_all(&manager, "another/", None),
            Err(Trouble::System(_))
        ));
    }

    #[test]
    fn wherever_it_ends_the_old_or_the_new_secret_is_whole() {
        for (old_len, new_len) in [(10, 6000), (6000, 7000), (6000, 10), (10, 20)] {
            let (old, new) = (vec![b'o'; old_len], vec![b'n'; new_len]);
            for left in 0..12 {
                let manager = Manager::default();
                save(&manager, "a", "A", &old, [1; 8]).unwrap();
                manager.left.set(Some(left));
                let result = save(&manager, "a", "A", &new, [2; 8]);
                let expected = if result.is_ok() { &new } else { &old };
                assert_eq!(loaded(&manager).as_ref(), Some(expected), "{left}");
                // The next change leaves nothing of either behind.
                manager.left.set(None);
                save(&manager, "a", "A", b"short", [3; 8]).unwrap();
                assert_eq!(manager.names(), ["a"]);
            }
        }
    }

    #[test]
    fn deleting_takes_every_piece_and_says_when_it_could_not() {
        let manager = Manager::default();
        save(&manager, "a", "A", &[b'x'; 6000], [1; 8]).unwrap();
        save(&manager, "ab", "B", &[b'y'; 6000], [1; 8]).unwrap();
        manager.left.set(Some(2));
        assert!(matches!(delete(&manager, "a"), Err(Trouble::System(_))));
        assert_eq!(loaded(&manager), None);
        manager.left.set(None);
        delete(&manager, "a").unwrap();
        delete(&manager, "a").unwrap();
        assert!(manager.names().iter().all(|name| name.starts_with("ab")));
        assert_eq!(load(&manager, "ab").unwrap().unwrap().len(), 6000);
    }

    #[test]
    fn a_broken_or_unknown_entry_is_no_secret() {
        let manager = Manager::default();
        save(&manager, "a", "A", &[b'x'; 6000], [1; 8]).unwrap();
        let piece = piece_name("a", &[1; 8], 1);
        let whole = manager
            .entries
            .borrow_mut()
            .insert(piece.clone(), vec![b'y'; 2560]);
        assert!(matches!(load(&manager, "a"), Err(Trouble::Broken)));
        manager.entries.borrow_mut().remove(&piece);
        assert!(matches!(load(&manager, "a"), Err(Trouble::Broken)));
        manager.entries.borrow_mut().insert(piece, whole.unwrap());
        assert_eq!(loaded(&manager).unwrap().len(), 6000);
        for (entry, is_new) in [(vec![], false), (vec![1, 2], false), (vec![2, 0], true)] {
            manager.entries.borrow_mut().insert("a".to_owned(), entry);
            let error = load(&manager, "a").unwrap_err();
            assert_eq!(matches!(error, Trouble::TooNew), is_new, "{error}");
        }
    }

    proptest! {
        #[test]
        fn no_entry_makes_it_fail_in_another_way(entry in prop::collection::vec(any::<u8>(), 0..60)) {
            let manager = Manager::default();
            manager.entries.borrow_mut().insert("a".to_owned(), entry);
            let _ = load(&manager, "a");
        }
    }
}
