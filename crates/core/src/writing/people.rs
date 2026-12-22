//! Whom to write to: the people in the user's own mail whose name or address fits what was typed.
//!
//! Nothing is asked of a server and nothing is collected: the list is counted from the messages kept
//! here, read when a mail is opened and again after a while.
//!
//! **What fits.** Every word typed has to begin a word of the name or a part of the address
//! (`tom.becker@example.com`: `tom`, `becker`, `example`). A single word may also stand anywhere in the
//! address. **The order**: those the user wrote to before those who only wrote; among them the
//! more often, with old habits fading: a message counts half after 90 days.

use my_mail_compose::{Recipient, RecipientList};
use my_mail_model::Timestamp;
use my_mail_store::KnownPerson;

use super::view::Suggestion;

/// How many are offered (DESIGN §3.2).
const OFFERED: usize = 6;

/// After how long a correspondence counts half.
const HALF_LIFE_MILLIS: f64 = 90.0 * 24.0 * 3600.0 * 1000.0;

/// A person with everything compared in lower case.
struct Entry {
    person: Recipient,
    name: String,
    address: String,
    weight: f64,
}

/// The people, the likeliest first.
#[derive(Default)]
pub(super) struct People {
    entries: Vec<Entry>,
}

impl People {
    pub(super) fn new(known: Vec<KnownPerson>, now: Timestamp) -> Self {
        let mut entries: Vec<Entry> = known
            .into_iter()
            .filter_map(|known| {
                let address = known.address.parsed()?;
                // Machines nobody answers.
                if known.written == 0 && is_nobody(address.local_part()) {
                    return None;
                }
                let age = now
                    .unix_millis()
                    .saturating_sub(known.last.unix_millis())
                    .max(0);
                #[allow(clippy::cast_precision_loss, reason = "an age in days is exact enough")]
                let fading = 0.5_f64.powf(age as f64 / HALF_LIFE_MILLIS);
                let person = Recipient::new(known.name.as_str(), address);
                Some(Entry {
                    name: lower(person.name().as_str()),
                    address: lower(&person.address().to_string()),
                    // Writing to somebody says far more than hearing from them.
                    weight: (f64::from(known.written) * 20.0 + f64::from(known.received).sqrt())
                        * fading,
                    person,
                })
            })
            .collect();
        entries.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        Self { entries }
    }

    /// Those that fit `text`, without the ones in `there`.
    pub(super) fn find(&self, text: &str, there: &[&RecipientList]) -> Vec<Suggestion> {
        let text = lower(text);
        let typed: Vec<&str> = text.split_whitespace().collect();
        if typed.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<(u8, &Entry, Marks)> = self
            .entries
            .iter()
            .filter_map(|entry| {
                let marks = fits(entry, &typed)?;
                Some((marks.rank, entry, marks))
            })
            .filter(|(_, entry, _)| !there.iter().any(|list| list.contains(&entry.person.key())))
            .collect();
        // Stable: within a rank the likeliest stay first.
        found.sort_by_key(|(rank, _, _)| *rank);
        found
            .into_iter()
            .take(OFFERED)
            .map(|(_, entry, marks)| Suggestion {
                person: entry.person.clone(),
                name_marks: marks.name,
                address_marks: marks.address,
            })
            .collect()
    }
}

/// Lower case that keeps every byte's place, so that marks in it are marks in the original: a letter
/// whose lower case is longer or shorter stays as it is.
fn lower(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut lower = c.to_lowercase();
            match (lower.next(), lower.next()) {
                (Some(one), None) if one.len_utf8() == c.len_utf8() => one,
                _ => c,
            }
        })
        .collect()
}

fn is_nobody(local_part: &str) -> bool {
    let plain: String = local_part
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    [
        "noreply",
        "donotreply",
        "mailerdaemon",
        "bounce",
        "notification",
    ]
    .iter()
    .any(|word| plain.starts_with(word))
}

/// What fits, and how well: the lower the better.
struct Marks {
    rank: u8,
    name: Vec<(usize, usize)>,
    address: Vec<(usize, usize)>,
}

/// Where a word of `text` begins with `typed`.
fn at_word(text: &str, typed: &str) -> Option<(usize, usize)> {
    text.match_indices(typed)
        .find(|(start, _)| {
            text[..*start]
                .chars()
                .next_back()
                .is_none_or(|before| !before.is_alphanumeric())
        })
        .map(|(start, found)| (start, found.len()))
}

fn fits(entry: &Entry, typed: &[&str]) -> Option<Marks> {
    let mut marks = Marks {
        rank: 0,
        name: Vec::new(),
        address: Vec::new(),
    };
    for word in typed {
        let word = word.trim_matches(|c| matches!(c, '<' | '>' | '"' | ','));
        if word.is_empty() {
            continue;
        }
        let name = at_word(&entry.name, word);
        let address = at_word(&entry.address, word);
        match (name, address) {
            (None, None) => {
                // The middle of an address: people remember parts of them.
                let start = entry.address.find(word).filter(|_| typed.len() == 1)?;
                marks.rank = 2;
                marks.address.push((start, word.len()));
            }
            (None, Some((start, _))) if start > entry.address.find('@').unwrap_or(usize::MAX) => {
                // A whole company fits by its domain.
                marks.rank = marks.rank.max(1);
                marks.address.extend(address);
            }
            _ => {
                marks.name.extend(name);
                marks.address.extend(address);
            }
        }
    }
    (!marks.name.is_empty() || !marks.address.is_empty()).then_some(marks)
}

#[cfg(test)]
mod tests {
    use my_mail_model::{ClaimedAddress, DisplayName};
    use proptest::prelude::*;

    use super::*;

    const DAY: i64 = 24 * 3600 * 1000;

    fn known(name: &str, address: &str, written: u32, received: u32, days_ago: i64) -> KnownPerson {
        KnownPerson {
            name: DisplayName::new(name),
            address: ClaimedAddress::new(address),
            written,
            received,
            last: Timestamp::from_unix_millis((1000 - days_ago) * DAY),
        }
    }

    fn people(known: Vec<KnownPerson>) -> People {
        People::new(known, Timestamp::from_unix_millis(1000 * DAY))
    }

    fn names(found: &[Suggestion]) -> Vec<&str> {
        found.iter().map(|one| one.person.label()).collect()
    }

    #[test]
    fn those_written_to_come_first_and_old_habits_fade() {
        let people = people(vec![
            known("Tom Often", "often@example.com", 0, 900, 0),
            known("Tom Old", "old@example.com", 30, 0, 720),
            known("Tom Now", "now@example.com", 3, 0, 1),
        ]);
        let found = people.find("tom", &[]);
        assert_eq!(names(&found), ["Tom Now", "Tom Often", "Tom Old"]);
    }

    #[test]
    fn every_word_begins_one_of_the_name_or_the_address() {
        let people = people(vec![
            known("Tom Becker", "tb@example.com", 1, 0, 0),
            known("", "tom.becker@example.org", 1, 0, 0),
            known("Atom Beckerman", "x@example.net", 1, 0, 0),
        ]);
        let found = people.find("beck tom", &[]);
        assert_eq!(names(&found), ["Tom Becker", "tom.becker@example.org"]);
        assert_eq!(found[0].name_marks, [(4, 4), (0, 3)]);
        assert_eq!(found[1].address_marks, [(4, 4), (0, 3)]);
        // One word may stand anywhere in an address, but comes last.
        assert_eq!(
            names(&people.find("ecker", &[])),
            ["tom.becker@example.org"]
        );
        assert!(people.find("nobody", &[]).is_empty() && people.find("  ", &[]).is_empty());
        // A domain fits after the people of that name.
        assert_eq!(people.find("example", &[]).len(), 3);
    }

    #[test]
    fn at_most_six_and_nobody_twice_or_who_is_there_already() {
        let many = (0..9)
            .map(|n| known("Sam", &format!("s{n}@example.com"), 9 - n, 0, 0))
            .collect();
        let people = people(many);
        assert_eq!(people.find("sam", &[]).len(), 6);
        let mut there = RecipientList::new();
        there.add_text("S0@example.com");
        assert_eq!(
            people.find("sam", &[&there])[0]
                .person
                .address()
                .to_string(),
            "s1@example.com"
        );
    }

    #[test]
    fn machines_and_broken_addresses_are_not_offered() {
        let people = people(vec![
            known("Shop", "no-reply@example.com", 0, 50, 0),
            known("Shop", "donotreply+7@example.com", 0, 50, 0),
            known("Shop", "/o=Example/cn=shop", 4, 0, 0),
            known("Shop", "noreply@example.org", 1, 0, 0),
        ]);
        assert_eq!(people.find("shop", &[]).len(), 1, "written to once");
    }

    proptest! {
        #[test]
        fn marks_are_in_the_text(name in "\\PC{0,20}", typed in "\\PC{1,8}") {
            let people = people(vec![known(&name, "tom.becker@example.com", 1, 0, 0)]);
            for found in people.find(&typed, &[]) {
                let (name, address) = (found.person.name().as_str(), found.person.address().to_string());
                for (start, len) in found.name_marks {
                    prop_assert!(name.get(start..start + len).is_some());
                }
                for (start, len) in found.address_marks {
                    prop_assert!(address.get(start..start + len).is_some());
                }
            }
        }
    }
}
