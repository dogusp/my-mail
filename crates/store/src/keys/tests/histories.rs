//! Two or three computers by chance: keys are added, changed, brought in and removed, files are carried from one to the other, cut short or
//! with something wrong in them, my-mail ends after any step, and damaged files are let go. Nothing that came to be is lost, nothing that
//! was removed comes back or stays in a file, and nobody else may read any. From the review of 2026-12-24.

use super::super::records::{self, All};
use super::damage::{delete_all_damaged, stopped_after};
use super::joined::{id, now};
use super::restored::{files, lay};
use super::*;

/// The same throws for the same seed.
struct Dice(u64);
impl Dice {
    fn throw(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 >> 11).unwrap() % sides
    }
}
fn parts(form: &records::Form) -> std::collections::BTreeSet<KeyName> {
    form.stored
        .form
        .parts
        .iter()
        .filter(|part| !part.is_missing)
        .map(|part| part.name.clone())
        .collect()
}
/// Every form of `one` that came to be is there, or another with all of its parts, unless all it belongs to is removed.
fn has_all(after: &All, one: &All, when: &str) {
    assert!(
        one.removed.is_subset(&after.removed),
        "a removal is forgotten: {when}"
    );
    for form in one
        .forms
        .values()
        .filter(|form| form.number > 0 && !after.are_removed(&form.births))
    {
        assert!(
            after.forms.values().any(|other| other.key == form.key
                && other.number > 0
                && parts(other).is_superset(&parts(form))),
            "{} is lost: {when}",
            Version::read(&form.stored.form).text()
        );
    }
}
fn seen(texts: &std::collections::BTreeSet<String>, folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for file in std::fs::read_dir(folder).unwrap() {
        let file = file.unwrap().path();
        let name = file.file_name().unwrap().to_str().unwrap().to_owned();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
            if mode & 0o077 != 0 && file.is_file() {
                found.push(format!("{name} has {mode:o}"));
            }
        }
        if name.starts_with("keys.damaged-") {
            continue;
        }
        let bytes = std::fs::read(&file).unwrap();
        let mark = b"<private key ";
        let mut at = 0;
        while let Some(next) = bytes[at..]
            .windows(mark.len())
            .position(|part| part == mark)
        {
            at += next;
            let end = bytes[at..].iter().take(60).position(|byte| *byte == b'>');
            if let Some(end) = end {
                let text = String::from_utf8_lossy(&bytes[at..=at + end]).into_owned();
                // One that goes over the end of a page is cut in two there.
                let is_clean = text[mark.len()..]
                    .chars()
                    .all(|one| one.is_ascii_digit() || " vp>".contains(one));
                if is_clean && !texts.contains(&text) {
                    found.push(format!("{text} in {name}"));
                    break;
                }
            }
            at += mark.len();
        }
    }
    found
}
/// What happens on one computer at one moment.
struct Turn {
    what: usize,
    this: Version,
    /// After which step my-mail ends, if it does.
    end: Option<usize>,
    /// For what goes wrong.
    when: String,
}

/// The user changes something, and my-mail starts again.
async fn change(world: &mut World, dice: &mut Dice, turn: &Turn) {
    let &Turn {
        what,
        this,
        end,
        ref when,
    } = turn;
    let Version { key, version, .. } = this;
    if end.is_some() {
        world
            .store
            .call(move |_, _| {
                file::STOP.set(end);
                Ok(())
            })
            .await
            .unwrap();
    }
    let store = world.store.clone();
    let place = [NewPassphrase::Saved, NewPassphrase::Asked][dice.throw(2)];
    let mut form = this.form(KeyKind::OpenPgp);
    let is_there = store.own_key(id(key)).await;
    if what == 5 {
        let done = store.remove_own_key(id(key)).await;
        if done.is_ok() {
            assert!(
                store
                    .own_keys()
                    .await
                    .unwrap()
                    .iter()
                    .all(|own| own.id != id(key)),
                "{when}"
            );
        }
    } else {
        form.parts.push(KeyPart {
            name: name(70 + u8::try_from(dice.throw(4)).unwrap()),
            algorithm: 25,
            is_missing: false,
        });
        let added = if let Ok(there) = is_there {
            for part in there.form.parts {
                if !form.parts.iter().any(|one| one.name == part.name) {
                    form.parts.push(part);
                }
            }
            if what < 2 {
                store
                    .bring_into_own_key(id(key), there.id, form, Some(place), None)
                    .await
            } else {
                store
                    .change_own_key(id(key), there.id, form, Some(place), None)
                    .await
            }
        } else {
            store
                .add_own_key(NewOwnKey {
                    form,
                    ..new_key(this, place)
                })
                .await
        };
        if let Ok(AddedKey::Coming { form, entry, .. }) = added {
            world.keyring.save(entry, version).unwrap();
            if dice.throw(4) > 0 {
                let _ = store.own_key_proved(form).await;
            }
        }
    }
    drop(store);
    // Ended in the middle, or not: another start.
    let _ = world.store.clone().close().await;
    world.store = KeyStore::open_in(world.folder()).await.unwrap();
}

/// A file comes from another day or another computer, perhaps damaged, and my-mail starts with it, perhaps not to the end.
async fn bring(world: &mut World, dice: &mut Dice, turn: &Turn, past: &[(Vec<u8>, All)]) {
    let &Turn { end, ref when, .. } = turn;
    let before = now(world).await;
    let (bytes, theirs) = past[dice.throw(past.len())].clone();
    let own = files(world).await;
    // Only the file that is brought is damaged: the other has all that was here.
    let foreign = dice.throw(2);
    let mut both = if foreign == 0 {
        [bytes, own.copy]
    } else {
        [own.main, bytes]
    };
    let is_damaged = dice.throw(3) == 0;
    if is_damaged {
        let bytes = &mut both[foreign];
        let at = dice.throw(bytes.len());
        match dice.throw(3) {
            0 => bytes.truncate(at),
            1 => bytes[at] ^= 1 << dice.throw(8),
            _ => {
                let page = at / 4096 * 4096;
                bytes[page..page + 4096].fill(0);
            }
        }
    }
    let folder = lay(world, &both[0], &both[1]).await;
    if let Some(end) = end {
        let again = folder.clone();
        stopped_after(end * 2, move || file::open(&again).map(drop));
    }
    world.store = KeyStore::open_in(&folder)
        .await
        .unwrap_or_else(|error| panic!("{when}: {error:?}"));
    let after = now(world).await;
    if !is_damaged {
        has_all(&after, &theirs, &format!("{when}, theirs"));
    }
    assert!(
        after
            .removed
            .iter()
            .all(|one| before.removed.contains(one) || theirs.removed.contains(one)),
        "{when}: removed by nobody"
    );
}

async fn history(seed: u64) {
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut worlds = Vec::new();
    let count = 2 + dice.throw(2);
    for _ in 0..count {
        worlds.push(World::new().await);
    }
    let mut past: Vec<(Vec<u8>, All)> = Vec::new();
    for version in 1..=14 {
        let world = &mut worlds[dice.throw(count)];
        let before = now(world).await;
        let key = u8::try_from(dice.throw(3)).unwrap() * 2;
        let this = Version {
            key,
            version,
            passphrase: version,
        };
        let end = (dice.throw(3) == 0).then(|| dice.throw(14));
        let what = dice.throw(10);
        let when = format!("seed {seed}, turn {version}, what {what}, key {key}, end {end:?}");
        let turn = Turn {
            what,
            this,
            end,
            when,
        };
        if what < 6 {
            change(world, &mut dice, &turn).await;
        } else if what < 9 && !past.is_empty() {
            bring(world, &mut dice, &turn, &past).await;
        }
        let when = &turn.when;
        let after = now(world).await;
        if what == 5 {
            assert!(after.removed.is_superset(&before.removed));
        }
        if what != 5 || after.removed == before.removed {
            has_all(&after, &before, when);
        }
        world.start().await.unwrap();
        world.store.clone().close().await.unwrap();
        world.store = KeyStore::open_in(world.folder()).await.unwrap();
        world.start().await.unwrap();
        let last = now(world).await;
        has_all(&last, &after, &format!("{when}, after a start"));
        if dice.throw(2) == 0 {
            delete_all_damaged(&world.store).await;
        }
        let texts = last
            .forms
            .values()
            .map(|form| Version::read(&form.stored.form).text())
            .collect();
        let more = seen(&texts, &world.folder());
        assert!(more.is_empty(), "{when}: {more:?} (of {texts:?})");
        let file = files(world).await;
        past.push((file.main, last.clone()));
        past.push((file.copy, last));
    }
}

/// Each seed is a history of its own, and says itself which it was.
#[test]
fn nothing_goes_wrong_in_any_history() {
    for seed in 1..=40 {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(history(seed));
    }
}
