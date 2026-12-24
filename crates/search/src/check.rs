//! Whether a message the server found is really one that was asked for.
//!
//! The server's search cannot be asked everything ([`crate::Reason::FilterResults`]): whether a message
//! is read or flagged, its categories, its exact time. The messages it returns say all of that
//! themselves, and are checked here by the rules the local index searches by.

use my_mail_model::{FolderId, Mailbox, Timestamp};

use crate::dates::Calendar;
use crate::highlight::Needle;
use crate::index::fold_people;
use crate::local::{Places, time_of};
use crate::query::{Filter, Query, State, Term, Text};

/// What a message says of itself.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    /// When it was received.
    pub received_at: Timestamp,
    /// It was read.
    pub read: bool,
    /// It is flagged for follow-up and not complete.
    pub flagged: bool,
    /// The names of its categories.
    pub categories: &'a [&'a str],
    /// Its size in bytes, when it is known.
    pub size: Option<u64>,
    /// The folder it is in, when that is one of the [`Places`].
    pub folder: Option<FolderId>,
}

impl std::fmt::Debug for Facts<'_> {
    /// Without the names.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Facts")
            .field("received_at", &self.received_at)
            .field("read", &self.read)
            .field("flagged", &self.flagged)
            .field("categories", &self.categories.len())
            .field("size", &self.size)
            .field("folder", &self.folder)
            .finish()
    }
}

/// Whether what the server could not be asked is true of a message it found. What it was asked (the
/// words, the people, attachments) is taken as true.
#[must_use]
pub fn admits(query: &Query, facts: &Facts<'_>, places: &Places<'_>, calendar: &Calendar) -> bool {
    // Of `on:` and `in:` any may be true; of the rest all have to be.
    let mut on_a_day: Option<bool> = None;
    let mut in_a_folder: Option<bool> = None;
    for item in query.items() {
        let Term::Filter(filter) = item.term() else {
            continue;
        };
        let Some(holds) = holds(filter, facts, places, calendar) else {
            continue;
        };
        let any = match filter {
            Filter::On(_) => &mut on_a_day,
            Filter::In(_) => &mut in_a_folder,
            _ => {
                if holds == item.is_excluded() {
                    return false;
                }
                continue;
            }
        };
        if item.is_excluded() {
            if holds {
                return false;
            }
        } else {
            *any = Some(any.unwrap_or(false) || holds);
        }
    }
    on_a_day != Some(false) && in_a_folder != Some(false)
}

/// Whether a filter is true of a message; `None` when it is not checked here, or limits nothing.
fn holds(
    filter: &Filter,
    facts: &Facts<'_>,
    places: &Places<'_>,
    calendar: &Calendar,
) -> Option<bool> {
    Some(match filter {
        Filter::Is(State::Read) => facts.read,
        Filter::Is(State::Unread) => !facts.read,
        Filter::Is(State::Flagged) => facts.flagged,
        Filter::Category(name) => {
            let needle = Needle::new(name)?;
            facts
                .categories
                .iter()
                .any(|category| needle.is_in(category))
        }
        Filter::Before(_) | Filter::After(_) | Filter::On(_) => {
            let (from, until) = time_of(filter, calendar)?;
            from.is_none_or(|from| facts.received_at >= from)
                && until.is_none_or(|until| facts.received_at < until)
        }
        Filter::In(name) => {
            Needle::new(name)?;
            let folder = facts.folder?;
            places.folders_named(name).contains(&folder)
        }
        Filter::Larger(bytes) => facts.size? > *bytes,
        Filter::Smaller(bytes) => facts.size? < *bytes,
        _ => return None,
    })
}

/// What stands over a message: whom it is from and to, and what it is about. `Debug` shows nothing of it.
#[derive(Clone, Copy)]
pub struct Headers<'a> {
    /// Its subject.
    pub subject: &'a str,
    /// Who it is from; its sender too when that is someone else.
    pub from: &'a [Mailbox],
    /// Who is on the To line.
    pub to: &'a [Mailbox],
    /// Who is on the Cc line.
    pub cc: &'a [Mailbox],
}

impl std::fmt::Debug for Headers<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Headers").finish_non_exhaustive()
    }
}

/// Whether the people and the subject of a message are as asked for, by the rules the local index searches by. For servers that look
/// for letters wherever they are, and find `joanna` for `from:ann`; nothing else of the query is looked at.
#[must_use]
pub fn names(query: &Query, headers: &Headers<'_>, places: &Places<'_>) -> bool {
    // A message is from one, so of several any may be true.
    let mut from: Option<bool> = None;
    for item in query.items() {
        let Term::Filter(filter) = item.term() else {
            continue;
        };
        let holds = match filter {
            Filter::From(text) => is_one_of(text, headers.from, places),
            Filter::To(text) => is_one_of(text, headers.to, places),
            Filter::Cc(text) => is_one_of(text, headers.cc, places),
            Filter::Subject(text) => Needle::new(text).map(|needle| needle.is_in(headers.subject)),
            _ => None,
        };
        let Some(holds) = holds else { continue };
        if matches!(filter, Filter::From(_)) && !item.is_excluded() {
            from = Some(from.unwrap_or(false) || holds);
        } else if holds == item.is_excluded() {
            return false;
        }
    }
    from != Some(false)
}

/// Whether a word or phrase nobody wants to see is in a message: over it, in its text, or in the name of a file. By the rules
/// the local index searches by, for servers that look for letters wherever they are and would leave out a party for `-art`.
#[must_use]
pub fn has_unwanted(query: &Query, headers: &Headers<'_>, files: &[String], text: &str) -> bool {
    let people = [headers.from, headers.to, headers.cc].map(fold_people);
    query
        .items()
        .iter()
        .filter(|item| item.is_excluded())
        .filter_map(|item| match item.term() {
            Term::Word(text) | Term::Phrase(text) => Needle::new(text),
            _ => None,
        })
        .any(|needle| {
            needle.is_in(headers.subject)
                || people.iter().any(|people| needle.is_in(people))
                || files.iter().any(|name| needle.is_in(name))
                || needle.is_in(text)
        })
}

/// Whether one of these people is meant; `None` when nobody is.
fn is_one_of(text: &Text, people: &[Mailbox], places: &Places<'_>) -> Option<bool> {
    let me = places.me(text);
    let needles: Vec<Needle> = if me.is_empty() {
        Needle::new(text).into_iter().collect()
    } else {
        me.into_iter()
            .filter_map(|address| Needle::from_str(address, false))
            .collect()
    };
    let people = fold_people(people);
    (!needles.is_empty()).then(|| needles.iter().any(|needle| needle.is_in(&people)))
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;
    use my_mail_model::{Folder, FolderName, FolderRole};

    use super::*;
    use crate::Weekday;

    fn facts() -> Facts<'static> {
        Facts {
            // 15 December 2026, 10:00 UTC.
            received_at: Timestamp::from_unix_millis(1_797_328_800_000),
            read: false,
            flagged: true,
            categories: &["Büro Trips"],
            size: Some(5_000),
            folder: FolderId::from_raw(1),
        }
    }

    fn folder(id: i64, name: &str) -> Folder {
        Folder {
            id: FolderId::from_raw(id).unwrap(),
            account: "00000000-0000-4000-8000-000000000001".parse().unwrap(),
            server_id: name.parse().unwrap(),
            parent: None,
            name: FolderName::new(name),
            role: FolderRole::Regular,
            unread: 0,
            total: 0,
            hidden: false,
        }
    }

    fn admitted(query: &str, facts: &Facts<'_>) -> bool {
        let folders = [folder(1, "Projects"), folder(2, "Old")];
        let places = Places {
            accounts: &[],
            folders: &folders,
        };
        let now = date(2026, 12, 22).at(9, 0, 0, 0).in_tz("UTC").unwrap();
        let calendar = Calendar::at(&now, Weekday::Monday);
        admits(&Query::parse(query), facts, &places, &calendar)
    }

    #[test]
    fn people_and_subjects_are_those_the_index_would_find() {
        let person = |name: &str, address: &str| Mailbox {
            name: my_mail_model::DisplayName::new(name),
            address: my_mail_model::ClaimedAddress::new(address),
        };
        let from = [
            person("Ann Lee", "lee@example.org"),
            person("", "assistant@example.org"),
        ];
        let headers = Headers {
            subject: "Büro budget",
            from: &from,
            to: &[person("Joanna", "jo@example.com")],
            cc: &[],
        };
        let places = Places {
            accounts: &[],
            folders: &[],
        };
        for (query, expected) in [
            ("", true),
            ("anything category:red larger:5mb", true),
            ("from:ann", true),
            ("from:an", true),
            ("from:\"an\"", false),
            ("from:assist", true),
            ("from:joanna", false),
            ("from:joanna from:lee", true),
            ("from:ee", false),
            ("-from:ann", false),
            ("-from:nn", true),
            ("to:ann", false),
            ("-to:ann", true),
            ("to:joanna cc:joanna", false),
            ("-cc:joanna", true),
            ("subject:buro", true),
            ("subject:\"buro budget\"", true),
            ("subject:udget", false),
            ("-subject:budget", false),
            // Nobody is meant.
            ("from:! -to:!", true),
        ] {
            let found = names(&Query::parse(query), &headers, &places);
            assert_eq!(found, expected, "{query}");
        }
        assert_eq!(format!("{headers:?}"), "Headers { .. }");
    }

    #[test]
    fn unwanted_words_are_those_the_index_would_find() {
        let ann = [Mailbox {
            name: my_mail_model::DisplayName::new("Ann Lee"),
            address: my_mail_model::ClaimedAddress::new("lee@example.org"),
        }];
        let headers = Headers {
            subject: "Büro budget",
            from: &ann,
            to: &[],
            cc: &[],
        };
        let files = ["Offer final.pdf".to_owned()];
        let text = "The party plans of March";
        for (query, expected) in [
            ("", false),
            // Only what is not to be there counts.
            ("party budget", false),
            ("-art", false),
            ("-part", true),
            ("-\"part\"", false),
            ("-PARTY", true),
            ("-\"party plans\"", true),
            ("-\"plans party\"", false),
            ("-buro", true),
            ("-lee", true),
            ("-offer", true),
            ("-zebra -march", true),
            // Filters are asked of the server.
            ("-from:ann -subject:budget", false),
            ("-!", false),
        ] {
            let found = has_unwanted(&Query::parse(query), &headers, &files, text);
            assert_eq!(found, expected, "{query}");
        }
        // Whoever it was written to counts too.
        for (to, cc) in [(ann.as_slice(), [].as_slice()), (&[], &ann)] {
            let headers = Headers {
                subject: "",
                from: &[],
                to,
                cc,
            };
            assert!(has_unwanted(&Query::parse("-ann"), &headers, &[], ""));
        }
    }

    #[test]
    fn what_a_message_says_of_itself_is_checked() {
        for (query, expected) in [
            ("", true),
            ("budget from:nadia has:attachment", true),
            ("is:unread", true),
            ("is:read", false),
            ("-is:read", true),
            ("-is:unread", false),
            ("is:flagged", true),
            ("-is:flagged", false),
            ("category:buro", true),
            ("category:trips", true),
            ("category:red", false),
            ("-category:trips", false),
            ("category:!", true),
            ("on:2026-12-15", true),
            ("on:2026-12-14", false),
            ("on:2026-12-14 on:2026-12-15", true),
            ("on:2026-12-13 on:2026-12-14", false),
            ("-on:2026-12-15", false),
            ("-on:2026-12-14", true),
            ("after:2026-12-15 before:2026-12-16", true),
            ("before:2026-12-15", false),
            ("after:2026-12-16", false),
            ("in:projects", true),
            ("in:old", false),
            ("in:old in:projects", true),
            ("-in:projects", false),
            ("-in:old", true),
            ("in:nowhere", false),
            ("larger:4kb", true),
            ("larger:1mb", false),
            ("smaller:1mb", true),
            ("smaller:1kb", false),
            ("is:banana", true),
        ] {
            assert_eq!(admitted(query, &facts()), expected, "{query}");
        }
    }

    #[test]
    fn what_is_not_known_is_not_held_against_a_message() {
        let unknown = Facts {
            size: None,
            folder: None,
            ..facts()
        };
        for query in [
            "larger:1mb",
            "smaller:1kb",
            "-larger:1kb",
            "in:old",
            "-in:old",
        ] {
            assert!(admitted(query, &unknown), "{query}");
        }
    }

    #[test]
    fn debug_names_nothing() {
        let text = format!("{:?}", facts());
        assert!(!text.contains("Trips"), "{text}");
    }
}
