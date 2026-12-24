//! Every secret of my-mail in one entry.
//!
//! macOS knows a program without Apple's certificate by the hash of its code alone, so after an update it asks the user
//! once for each entry whether my-mail may still read it. With one entry that is one question, however many accounts
//! there are.
//!
//! The entry is JSON: `{"my_mail": 1, "entries": {"<name>": {"secret": "…", "account": "…"}}}`. What a newer my-mail
//! added to it stays when this one writes it, and so does an account that can't be read: it says so when it is asked for, and
//! the others are not touched. An entry that can't be read as a whole is never written over; only when the user is there and
//! an account is to be deleted (which is how a new sign-in replaces what is broken) does it go, with every sign-in in it. It helps
//! nobody, and nothing else would ever bring the accounts back. **The passphrases of private keys are looked for in it
//! first** and stay: a sign-in can be done again, and a key without its passphrase never opens again.

use std::collections::BTreeMap;

use secrecy::zeroize::Zeroizing;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{is_key, start_of_keys};

const VERSION: u64 = 1;

/// Why the entry cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(super) enum Unreadable {
    /// It, or the account asked for, is not what my-mail writes.
    #[error("the entry is not one my-mail wrote")]
    Broken,
    /// It must not be written over.
    #[error("a newer my-mail wrote the entry")]
    TooNew,
}

/// The system's one entry.
pub(super) trait Entry {
    /// Why it failed.
    type Error;
    fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>, Self::Error>;
    fn write(&self, content: &[u8]) -> Result<(), Self::Error>;
    /// None there is fine.
    fn delete(&self) -> Result<(), Self::Error>;
}

/// Why a secret could not be read or changed.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Trouble<E> {
    System(E),
    Unreadable(Unreadable),
    /// It could not be put into the form of the entry.
    Form,
}

impl<E> From<Unreadable> for Trouble<E> {
    fn from(error: Unreadable) -> Self {
        Self::Unreadable(error)
    }
}

/// A secret, and the account written beside it.
pub(super) type Found = (Zeroizing<String>, Option<String>);

/// The secret filed as `name`.
pub(super) fn load<E: Entry>(entry: &E, name: &str) -> Result<Option<Found>, Trouble<E::Error>> {
    let all = read(entry)?;
    let found = all.get(name)?;
    Ok(found.map(|(secret, account)| {
        let secret = Zeroizing::new(secret.to_owned());
        (secret, account.map(str::to_owned))
    }))
}

/// Files `secret` as `name`, in place of what was there, and leaves the others as they are.
pub(super) fn save<E: Entry>(
    entry: &E,
    name: &str,
    secret: &str,
    account: Option<&str>,
) -> Result<(), Trouble<E::Error>> {
    let mut all = read(entry)?;
    all.set(name.to_owned(), secret, account);
    write(entry, &all)
}

/// Removes the secret filed as `name`, also one that can't be read. When this succeeds, it is gone. When the whole entry can't
/// be read, twice, and `may_replace` says so, every sign-in goes: the other accounts then ask to be signed in to again. What can
/// still be read of the passphrases of keys stays.
pub(super) fn delete<E: Entry>(
    entry: &E,
    name: &str,
    may_replace: bool,
) -> Result<(), Trouble<E::Error>> {
    let broken = |all: &Result<All, _>| matches!(all, Err(Trouble::Unreadable(Unreadable::Broken)));
    let mut all = read(entry);
    if may_replace && broken(&all) {
        // Once more: an answer that was cut short is no reason to delete anything.
        let content = entry.read().map_err(Trouble::System)?;
        all = parsed(content.as_deref());
        if broken(&all) {
            let left = content.map(|content| All::keys_in(&content));
            let left = left.unwrap_or_default();
            tracing::warn!(
                keys = left.entries.len(),
                "the broken entry with every sign-in is removed; passphrases of keys were found in it"
            );
            return write(entry, &left);
        }
    }
    let mut all = all?;
    if all.remove(name) {
        write(entry, &all)
    } else {
        Ok(())
    }
}

fn read<E: Entry>(entry: &E) -> Result<All, Trouble<E::Error>> {
    parsed(entry.read().map_err(Trouble::System)?.as_deref())
}

fn parsed<E>(content: Option<&Vec<u8>>) -> Result<All, Trouble<E>> {
    match content {
        Some(content) => Ok(All::read(content)?),
        None => Ok(All::default()),
    }
}

fn write<E: Entry>(entry: &E, all: &All) -> Result<(), Trouble<E::Error>> {
    if all.is_empty() {
        return entry.delete().map_err(Trouble::System);
    }
    let content = all.write().map_err(|_| Trouble::Form)?;
    entry.write(&content).map_err(Trouble::System)
}

/// What the entry holds.
#[derive(Default)]
struct All {
    entries: BTreeMap<String, Kept>,
    others: Map<String, Value>,
}

/// One account in it.
enum Kept {
    One(One),
    /// It has no form this version knows, and stays exactly as it is.
    Unread(Value),
}

struct One {
    secret: Zeroizing<String>,
    account: Option<String>,
    others: Map<String, Value>,
}

#[derive(Serialize, Deserialize)]
struct Written<T: Ord, One> {
    my_mail: u64,
    entries: BTreeMap<T, One>,
    #[serde(flatten)]
    others: Map<String, Value>,
}

#[derive(Deserialize)]
struct WrittenOne {
    secret: String,
    account: Option<String>,
    #[serde(flatten)]
    others: Map<String, Value>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Writing<'a> {
    One(WritingOne<'a>),
    Unread(&'a Value),
}

#[derive(Serialize)]
struct WritingOne<'a> {
    secret: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<&'a str>,
    #[serde(flatten)]
    others: &'a Map<String, Value>,
}

impl All {
    fn read(entry: &[u8]) -> Result<Self, Unreadable> {
        #[derive(Deserialize)]
        struct Version {
            my_mail: u64,
        }
        // The version first: a newer form may have changed everything else.
        let version: Version = serde_json::from_slice(entry).map_err(|_| Unreadable::Broken)?;
        if version.my_mail > VERSION {
            return Err(Unreadable::TooNew);
        }
        let written: Written<String, Value> =
            serde_json::from_slice(entry).map_err(|_| Unreadable::Broken)?;
        let entries = written.entries.into_iter().map(|(name, value)| {
            let kept = match WrittenOne::deserialize(&value) {
                Ok(one) => Kept::One(One {
                    secret: Zeroizing::new(one.secret),
                    account: one.account,
                    others: one.others,
                }),
                Err(_) => Kept::Unread(value),
            };
            (name, kept)
        });
        Ok(Self {
            entries: entries.collect(),
            others: written.others,
        })
    }

    /// The passphrases of keys that stand whole in an entry that is broken: each with its name, whose last part proves that
    /// nothing of it is missing.
    fn keys_in(entry: &[u8]) -> Self {
        let start = serde_json::to_vec(&start_of_keys()).unwrap_or_default();
        // Without its closing quote.
        let start = start.strip_suffix(b"\"").unwrap_or_default();
        let mut found = Self::default();
        if start.is_empty() {
            return found;
        }
        for at in 0..entry.len() {
            if !entry[at..].starts_with(start) {
                continue;
            }
            let mut names =
                serde_json::Deserializer::from_slice(&entry[at..]).into_iter::<String>();
            let Some(Ok(name)) = names.next() else {
                continue;
            };
            let after = entry[at + names.byte_offset()..].trim_ascii_start();
            let Some(after) = after.strip_prefix(b":") else {
                continue;
            };
            let mut values = serde_json::Deserializer::from_slice(after).into_iter::<WrittenOne>();
            if let Some(Ok(one)) = values.next()
                && is_key(&name)
            {
                found.set(name, &Zeroizing::new(one.secret), None);
            }
        }
        found
    }

    fn write(&self) -> Result<Zeroizing<Vec<u8>>, serde_json::Error> {
        let entries: BTreeMap<_, _> = self
            .entries
            .iter()
            .map(|(name, kept)| {
                let writing = match kept {
                    Kept::One(one) => Writing::One(WritingOne {
                        secret: &one.secret,
                        account: one.account.as_deref(),
                        others: &one.others,
                    }),
                    Kept::Unread(value) => Writing::Unread(value),
                };
                (name.as_str(), writing)
            })
            .collect();
        // Made large enough for tokens and passwords at once: growing would leave copies of them behind.
        let room: usize = entries
            .iter()
            .map(|(name, writing)| {
                let secret = match writing {
                    Writing::One(one) => one.secret.len(),
                    Writing::Unread(value) => value.to_string().len(),
                };
                name.len() + 2 * secret + 512
            })
            .sum();
        let mut entry = Zeroizing::new(Vec::with_capacity(room + 512));
        let written = Written {
            my_mail: VERSION,
            entries,
            others: self.others.clone(),
        };
        serde_json::to_writer(&mut *entry, &written)?;
        Ok(entry)
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.others.is_empty()
    }

    /// The secret filed as `name`, and the account written beside it.
    fn get(&self, name: &str) -> Result<Option<(&str, Option<&str>)>, Unreadable> {
        match self.entries.get(name) {
            Some(Kept::One(one)) => Ok(Some((&one.secret, one.account.as_deref()))),
            Some(Kept::Unread(_)) => Err(Unreadable::Broken),
            None => Ok(None),
        }
    }

    fn set(&mut self, name: String, secret: &str, account: Option<&str>) {
        let one = One {
            secret: Zeroizing::new(secret.to_owned()),
            account: account.map(str::to_owned),
            others: Map::new(),
        };
        self.entries.insert(name, Kept::One(one));
    }

    /// Whether there was one.
    fn remove(&mut self, name: &str) -> bool {
        self.entries.remove(name).is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    #[test]
    fn secrets_come_back_and_one_leaves_the_others_alone() {
        let mut all = All::default();
        assert!(all.is_empty());
        all.set("a".to_owned(), "first \"quoted\"", None);
        all.set("b".to_owned(), "second", Some("b@example.com"));
        all.set("a".to_owned(), "third", None);
        let mut all = All::read(&all.write().unwrap()).unwrap();
        assert_eq!(all.get("a"), Ok(Some(("third", None))));
        assert_eq!(all.get("b"), Ok(Some(("second", Some("b@example.com")))));
        assert_eq!(all.get("c"), Ok(None));
        assert!(all.remove("a") && !all.remove("a"));
        assert!(!all.is_empty());
        let all = All::read(&all.write().unwrap()).unwrap();
        assert_eq!(all.get("a"), Ok(None));
        assert_eq!(all.get("b"), Ok(Some(("second", Some("b@example.com")))));
    }

    #[test]
    fn what_a_newer_version_added_stays() {
        let entry = br#"{"my_mail":1,"new":[1],"entries":{"a":{"secret":"s","more":true}}}"#;
        let mut all = All::read(entry).unwrap();
        all.set("b".to_owned(), "t", None);
        let written: Value = serde_json::from_slice(&all.write().unwrap()).unwrap();
        assert_eq!(written["new"][0], 1);
        assert_eq!(written["entries"]["a"]["more"], true);
        assert_eq!(written["entries"]["b"]["secret"], "t");
        all.remove("a");
        all.remove("b");
        assert!(!all.is_empty(), "the newer version's part is still there");
    }

    #[test]
    fn another_form_is_told_from_no_form() {
        for (entry, expected) in [
            (r#"{"my_mail":2,"secrets":"elsewhere"}"#, Unreadable::TooNew),
            ("", Unreadable::Broken),
            ("a token", Unreadable::Broken),
            (r#"{"entries":{}}"#, Unreadable::Broken),
            (r#"{"my_mail":1,"entries":[]}"#, Unreadable::Broken),
        ] {
            assert_eq!(All::read(entry.as_bytes()).err(), Some(expected), "{entry}");
            // Nothing is written over it, and nothing is called deleted that is still there.
            let store = Fake::holding(entry);
            let trouble = || Err(Trouble::Unreadable(expected));
            assert_eq!(load(&store, "a"), trouble().map(|()| None), "{entry}");
            assert_eq!(save(&store, "a", "s", None), trouble(), "{entry}");
            assert_eq!(delete(&store, "a", false), trouble(), "{entry}");
            assert_eq!(store.text().as_deref(), Some(entry));
        }
    }

    /// The system's entry in memory.
    struct Fake {
        content: RefCell<Option<Vec<u8>>>,
        fails: Cell<bool>,
        /// What it answers first, before what it holds.
        garbled: RefCell<Vec<&'static str>>,
        reads: Cell<u32>,
    }

    impl Fake {
        fn holding(content: &str) -> Self {
            Self {
                content: RefCell::new(Some(content.as_bytes().to_vec())),
                fails: Cell::new(false),
                garbled: RefCell::new(Vec::new()),
                reads: Cell::new(0),
            }
        }

        fn text(&self) -> Option<String> {
            let content = self.content.borrow().clone();
            content.map(|content| String::from_utf8(content).unwrap())
        }

        fn json(&self) -> Value {
            serde_json::from_str(&self.text().unwrap()).unwrap()
        }
    }

    impl Entry for Fake {
        type Error = &'static str;

        fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>, Self::Error> {
            self.reads.set(self.reads.get() + 1);
            if let Some(garbled) = self.garbled.borrow_mut().pop() {
                return Ok(Some(Zeroizing::new(garbled.as_bytes().to_vec())));
            }
            Ok(self.content.borrow().clone().map(Zeroizing::new))
        }

        fn write(&self, content: &[u8]) -> Result<(), Self::Error> {
            if self.fails.get() {
                return Err("refused");
            }
            *self.content.borrow_mut() = Some(content.to_vec());
            Ok(())
        }

        fn delete(&self) -> Result<(), Self::Error> {
            if self.fails.get() {
                return Err("refused");
            }
            *self.content.borrow_mut() = None;
            Ok(())
        }
    }

    #[test]
    fn an_account_that_cannot_be_read_harms_no_other_and_stays_as_it_is() {
        for odd in [
            r#"{"secret":7}"#,
            "{}",
            "null",
            r#""text""#,
            r#"{"secret":"s","account":[1]}"#,
        ] {
            let odd_value: Value = serde_json::from_str(odd).unwrap();
            let store = Fake::holding(&format!(
                r#"{{"my_mail":1,"entries":{{"a":{{"secret":"first"}},"odd":{odd}}}}}"#
            ));
            assert_eq!(
                load(&store, "odd"),
                Err(Trouble::Unreadable(Unreadable::Broken))
            );
            save(&store, "b", "second", Some("b@example.com")).unwrap();
            assert_eq!(store.json()["entries"]["odd"], odd_value);
            delete(&store, "b", true).unwrap();
            assert_eq!(store.json()["entries"]["odd"], odd_value);
            assert_eq!(*load(&store, "a").unwrap().unwrap().0, "first");
            assert!(load(&store, "b").unwrap().is_none());
            // It can be removed like any other, and only then it is gone.
            delete(&store, "odd", true).unwrap();
            assert!(load(&store, "odd").unwrap().is_none());
            assert_eq!(*load(&store, "a").unwrap().unwrap().0, "first");
            delete(&store, "a", true).unwrap();
            assert_eq!(store.text(), None, "the last one takes the entry with it");
            delete(&store, "a", true).unwrap();
        }
    }

    #[test]
    fn a_new_sign_in_replaces_an_entry_that_is_broken_as_a_whole() {
        for entry in [
            "",
            "a token",
            r#"{"entries":{}}"#,
            r#"{"my_mail":1,"entries":[]}"#,
        ] {
            let store = Fake::holding(entry);
            let broken = Err(Trouble::Unreadable(Unreadable::Broken));
            assert_eq!(save(&store, "a", "new", None), broken, "{entry}");
            delete(&store, "a", true).unwrap();
            assert_eq!(store.text(), None);
            save(&store, "a", "new", None).unwrap();
            assert_eq!(*load(&store, "a").unwrap().unwrap().0, "new");
            // The others are not there any more, so they ask to be signed in to.
            assert!(load(&store, "b").unwrap().is_none());
        }
        // What a newer my-mail wrote is not broken.
        let newer = r#"{"my_mail":2}"#;
        let store = Fake::holding(newer);
        let trouble = Err(Trouble::Unreadable(Unreadable::TooNew));
        assert_eq!(delete(&store, "a", true), trouble);
        assert_eq!(store.text().as_deref(), Some(newer));
        // And the system may refuse this too.
        let store = Fake::holding("a token");
        store.fails.set(true);
        assert_eq!(delete(&store, "a", true), Err(Trouble::System("refused")));
    }

    #[test]
    fn a_broken_entry_goes_without_the_passphrases_of_keys() {
        use crate::keyring::KeyEntry;
        use crate::keyring::system::Place;
        let key = |number| Place::Key(KeyEntry::from_bytes([number; 16])).name();
        let (first, second, third) = (key(1), key(2), key(3));
        let store = Fake::holding(r#"{"my_mail":1,"entries":{}}"#);
        save(&store, "a", "token", None).unwrap();
        for (name, secret) in [(&first, "one \"1\""), (&second, "two"), (&third, "three")] {
            save(&store, name, secret, None).unwrap();
        }
        let whole = store.text().unwrap();
        let broken = Err(Trouble::Unreadable(Unreadable::Broken));
        for (text, left) in [
            // Cut off in the last one, damaged at the start, and in the name of the second.
            (whole[..whole.len() - 8].to_owned(), [true, true, false]),
            (
                whole.replacen("{\"my_mail\":1", "\u{0}", 1),
                [true, true, true],
            ),
            (
                whole[1..].replacen("020202", "020203", 1),
                [true, false, true],
            ),
            (whole[1..].replacen("\"two\"", "7", 1), [true, false, true]),
            (
                whole[1..].replacen("\"two\"", "\"two", 1),
                [true, false, true],
            ),
        ] {
            let store = Fake::holding(&text);
            // Removing a key replaces nothing: it stays as it is.
            assert_eq!(delete(&store, &first, false), broken);
            assert_eq!(store.text().as_deref(), Some(&*text));
            delete(&store, "a", true).unwrap();
            assert!(load(&store, "a").unwrap().is_none());
            // What stands under a damaged name is nobody's.
            assert!(!store.text().unwrap_or_default().contains("020203"));
            for ((name, secret), is_left) in
                [(&first, "one \"1\""), (&second, "two"), (&third, "three")]
                    .into_iter()
                    .zip(left)
            {
                let found = load(&store, name).unwrap();
                let expected = is_left.then_some(secret);
                assert_eq!(
                    found.as_ref().map(|(secret, _)| secret.as_str()),
                    expected,
                    "{text}"
                );
            }
            save(&store, "a", "new", None).unwrap();
            assert!(load(&store, &first).unwrap().is_some());
        }
    }

    #[test]
    fn an_answer_that_was_garbled_once_deletes_no_other_account() {
        for garbled in ["", "{\"my_mail\":1,\"entr"] {
            let store =
                Fake::holding(r#"{"my_mail":1,"entries":{"a":{"secret":"s"},"b":{"secret":"t"}}}"#);
            store.garbled.borrow_mut().push(garbled);
            delete(&store, "a", true).unwrap();
            assert_eq!(store.reads.get(), 2);
            assert!(load(&store, "a").unwrap().is_none());
            assert_eq!(*load(&store, "b").unwrap().unwrap().0, "t");
        }
    }

    #[test]
    fn a_change_the_system_refuses_is_no_success() {
        let entry = r#"{"my_mail":1,"entries":{"a":{"secret":"s"},"b":{"secret":"t"}}}"#;
        let store = Fake::holding(entry);
        store.fails.set(true);
        let refused = || Err(Trouble::System("refused"));
        assert_eq!(delete(&store, "a", true), refused());
        assert_eq!(save(&store, "a", "u", None), refused());
        assert_eq!(store.text().as_deref(), Some(entry));
        let store = Fake::holding(r#"{"my_mail":1,"entries":{"a":{"secret":"s"}}}"#);
        store.fails.set(true);
        assert_eq!(
            delete(&store, "a", true),
            refused(),
            "the whole entry stays too"
        );
    }
}
