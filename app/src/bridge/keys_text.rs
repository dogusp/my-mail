//! The words about keys (DESIGN §3.40, §3.41), apart from what is shown when. Plain Rust, tested without Qt.

use my_mail_core::Timestamp;
use my_mail_core::keys::{
    Easy, KeyKind, KeyOver, KeyPlace, KeyTrouble, LeftOut, Looked, PlaceTrouble, key_kind_name,
};

use super::when::Calendar;

/// The day of a second since 1970, with its year: "3 December 2026".
pub(crate) fn day(calendar: &Calendar, seconds: i64) -> String {
    let time = Timestamp::from_unix_millis(seconds.saturating_mul(1000));
    let Some(day) = calendar.day_of(time) else {
        return String::new();
    };
    let (year, month, date) = day.date();
    let text = calendar.day_of_the_year(month, date);
    if text.starts_with(|first: char| first.is_ascii_digit()) {
        format!("{text} {year}")
    } else {
        format!("{text}, {year}")
    }
}

/// The same, without the year when it is this one: "3 December".
pub(crate) fn near_day(calendar: &Calendar, seconds: i64) -> String {
    let time = Timestamp::from_unix_millis(seconds.saturating_mul(1000));
    let Some(day) = calendar.day_of(time) else {
        return String::new();
    };
    let (year, month, date) = day.date();
    if calendar.today().is_some_and(|today| today.date().0 == year) {
        calendar.day_of_the_year(month, date)
    } else {
        self::day(calendar, seconds)
    }
}

/// What a kind is called in brackets, with a space before; nothing for one without a name.
fn kinds(kinds: &[u8]) -> String {
    let mut names: Vec<&str> = kinds
        .iter()
        .filter_map(|kind| key_kind_name(*kind))
        .collect();
    names.dedup();
    if names.is_empty() {
        String::new()
    } else {
        format!(" ({})", names.join(", "))
    }
}

/// What is asked for a password when it is wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    File,
    Key,
}

/// Why something wasn't done, for the line in `negative`.
pub(crate) fn trouble(why: &KeyTrouble, asked: Asked) -> String {
    let words = match why {
        KeyTrouble::WrongPassphrase => match asked {
            Asked::File => "That isn't the password of this file.",
            Asked::Key => "That isn't the passphrase of this key.",
        },
        KeyTrouble::Easy(easy) => return format!("{} {ADVICE}", easy_to_guess(*easy)),
        KeyTrouble::TooShort => "At least 12 characters.",
        KeyTrouble::Ask | KeyTrouble::NoPassphrase => "To encrypt, unlock your key.",
        KeyTrouble::KeyringLocked => {
            "Your system's keyring keeps the passphrase of your key, and it is locked."
        }
        KeyTrouble::KeyringMissing => {
            "The passphrase of your key is in your system's keyring, and none is running. Start GNOME Keyring, KWallet or \
             KeePassXC."
        }
        KeyTrouble::PassphraseGone => PASSPHRASE_GONE,
        KeyTrouble::BadFile => {
            "This file is damaged, or was changed after it was saved. Save it again in the program it comes from."
        }
        KeyTrouble::OnlyPublic | KeyTrouble::NobodysKey => "This file has no key in it.",
        KeyTrouble::KeptElsewhere => {
            "The private key isn't in this file. It is kept somewhere else, perhaps on a smart card."
        }
        KeyTrouble::TooLarge => {
            "This file asks for far more than a key needs, so my-mail stopped. Nothing was taken from it."
        }
        KeyTrouble::Unusable(all) => {
            return format!("my-mail can't use this kind of key{}.", kinds(all));
        }
        KeyTrouble::NoAuthority => {
            "This certificate can't vouch for others. Ask your company for the one that does."
        }
        KeyTrouble::File(_) => "This file couldn't be opened.",
        KeyTrouble::DiskFull => "The disk is full.",
        KeyTrouble::NotHere(_) => NOT_HERE,
        KeyTrouble::Damaged => NO_DATA,
        // Once nobody looks at the question any more; there it is asked with their number.
        KeyTrouble::NeededByDrafts(_) => return format!("{BLOCKED}."),
        KeyTrouble::InDamagedFile => return format!("{BLOCKED}. {}", blocked(1)),
        KeyTrouble::List(PlaceTrouble::NoAnswer) => "keys.openpgp.org didn't answer.",
        KeyTrouble::List(PlaceTrouble::Busy) => {
            "keys.openpgp.org was asked too often. Look again in a few minutes."
        }
        KeyTrouble::List(PlaceTrouble::Unexpected) => {
            "keys.openpgp.org sent an answer my-mail can't use."
        }
        // Changed meanwhile, or something the log says more about; the core's list can grow, too.
        _ => "Try again in a moment.",
    };
    words.to_owned()
}

/// Why a backup couldn't be saved.
pub(crate) fn not_backed_up(why: &KeyTrouble) -> String {
    match why {
        KeyTrouble::DiskFull => "The backup couldn't be saved: the disk is full.".to_owned(),
        KeyTrouble::File(_) => "The backup couldn't be saved.".to_owned(),
        why => trouble(why, Asked::Key),
    }
}

pub(crate) const BLOCKED: &str = "The key can't be removed yet";

/// Why a key can't be removed while damaged files are kept, this many.
pub(crate) fn blocked(files: usize) -> String {
    let words = if files > 1 {
        "It may also be in one of the damaged files that my-mail keeps. Delete those files first, then remove the key."
    } else {
        "It may also be in a damaged file that my-mail keeps. Delete that file first, then remove the key."
    };
    words.to_owned()
}

/// What goes with a key that so many drafts and messages need, and nothing else opens.
pub(crate) fn lost_with_key(count: usize) -> String {
    if count == 1 {
        "A draft or message waiting to be sent is encrypted for this key alone. Without it nobody can open it again, not even you."
            .to_owned()
    } else {
        format!(
            "{count} drafts and messages waiting to be sent are encrypted for this key alone. Without it nobody can open them again, not \
             even you."
        )
    }
}

/// How many messages need a key that is to be removed, as many as were opened with it here. A message that was never opened on this
/// computer doesn't say which key it needs, so it is never the whole number.
pub(crate) fn needed_by_messages(count: u32) -> String {
    match count {
        0 => "my-mail found no message that needs this key, but there may be some that you haven't opened here."
            .to_owned(),
        1 => "At least 1 encrypted message can be read only with this key. There may be more that you haven't opened here. Without it, it \
              stays closed, on this computer and everywhere else."
            .to_owned(),
        _ => format!(
            "At least {count} encrypted messages can be read only with this key. There may be more that you haven't opened here. Without \
             it they stay closed, on this computer and everywhere else."
        ),
    }
}

/// Why damaged files are still there.
pub(crate) fn not_deleted(why: &KeyTrouble, files: usize) -> String {
    match why {
        // Another one was found meanwhile, and the question now says so.
        KeyTrouble::Changed => trouble(why, Asked::Key),
        _ if files > 1 => {
            "The damaged files couldn't be deleted. Another program may have one open. Try again."
                .to_owned()
        }
        _ => "The damaged file couldn't be deleted. Another program may have it open. Try again."
            .to_owned(),
    }
}

pub(crate) const NOT_HERE: &str = "Encryption doesn't work on this computer";
pub(crate) const NO_DATA: &str = "my-mail couldn't read its data on this computer.";
pub(crate) const PASSPHRASE_GONE: &str =
    "Your key can't be unlocked: its passphrase is no longer in your system's keyring.";
const ADVICE: &str = "Use four or five words that don't belong together.";

const fn easy_to_guess(why: Easy) -> &'static str {
    match why {
        Easy::Repeated => "Repeating the same characters is easy to guess.",
        Easy::Run => "A plain run is easy to guess.",
        Easy::Common => "A common word is easy to guess.",
        Easy::Own => "Your own address or name is easy to guess.",
        Easy::Number => "A number alone is easy to guess.",
    }
}

/// What was left out of a file, each with its title and its reason.
pub(crate) fn left_out(all: &[LeftOut], took_any: bool) -> Vec<(String, String)> {
    let parts: Vec<u8> = all
        .iter()
        .filter_map(|one| match one {
            LeftOut::Part(kind) => Some(*kind),
            _ => None,
        })
        .collect();
    let mut said = Vec::new();
    if !parts.is_empty() {
        let title = match parts.len() {
            1 => "Your key is here, without one of its parts".to_owned(),
            count => format!("Your key is here, without {count} of its parts"),
        };
        let them = if parts.len() == 1 {
            "that part"
        } else {
            "these parts"
        };
        let has_them = if parts.len() == 1 { "it" } else { "them" };
        said.push((
            title,
            format!(
                "my-mail can't use {them}{}. A backup made here doesn't have {has_them}, so keep the old file.",
                kinds(&parts)
            ),
        ));
    }
    let keys: Vec<String> = all
        .iter()
        .filter_map(|one| match one {
            LeftOut::Part(_) => None,
            LeftOut::NoCertificate => Some("Its certificate isn't in the file.".to_owned()),
            LeftOut::Kind(kind) => Some(format!("Its kind isn't for mail ({kind}).")),
            // Also what a later core names: nothing more is known of it.
            _ => Some("It is damaged, or its length isn't right for a key.".to_owned()),
        })
        .collect();
    if !keys.is_empty() {
        let title = match (took_any, keys.len()) {
            (false, _) => "No key could be taken from this file".to_owned(),
            (true, 1) => "1 key was left out".to_owned(),
            (true, count) => format!("{count} keys were left out"),
        };
        let mut reasons = keys;
        reasons.dedup();
        if took_any {
            reasons.push("Keep the old file.".to_owned());
        }
        said.push((title, reasons.join(" ")));
    }
    said
}

/// A fingerprint in groups of four, in lines as they are read to each other: two of five, or four of four for a longer one.
pub(crate) fn groups(fingerprint: &str) -> Vec<Vec<String>> {
    let letters: Vec<char> = fingerprint
        .chars()
        .filter(|one| !one.is_whitespace())
        .collect();
    let groups: Vec<String> = letters
        .chunks(4)
        .map(|four| four.iter().collect())
        .collect();
    let line = if groups.len() > 10 { 4 } else { 5 };
    groups.chunks(line).map(<[String]>::to_vec).collect()
}

/// What a screen reader says of each line: "Line 1 of 2: 7, C, 4, 1. 0, 9, A, E."
pub(crate) fn spoken_groups(lines: &[Vec<String>]) -> Vec<String> {
    let letters = |group: &String| {
        let letters: Vec<String> = group.chars().map(String::from).collect();
        letters.join(", ")
    };
    let all = lines.len();
    let line = |(at, groups): (usize, &Vec<String>)| {
        let groups: Vec<String> = groups.iter().map(letters).collect();
        format!("Line {} of {all}: {}.", at + 1, groups.join(". "))
    };
    lines.iter().enumerate().map(line).collect()
}

/// The first row of one's key in the list of accounts.
pub(crate) fn whose_made(
    kind: KeyKind,
    issuer: Option<&str>,
    made: i64,
    until: Option<i64>,
    is_backed_up: bool,
    calendar: &Calendar,
) -> String {
    let now = calendar_seconds(calendar);
    if let Some(end) = until.filter(|end| *end <= now) {
        return format!("Ended on {}", near_day(calendar, end));
    }
    if kind == KeyKind::Smime {
        let from = format!("Certificate from {}", issuer.unwrap_or_default());
        return match until {
            Some(until) => format!("{from}, until {}", day(calendar, until)),
            None => from,
        };
    }
    let backup = if is_backed_up { " · backup saved" } else { "" };
    format!("Your own key, made on {}{backup}", day(calendar, made))
}

/// The beginning of today, in seconds since 1970: near enough for a key that ends on a day.
pub(crate) fn calendar_seconds(calendar: &Calendar) -> i64 {
    calendar
        .today()
        .map_or(0, |today| i64::from(today.epoch_days()) * 24 * 60 * 60)
}

/// Whose key was looked for, as the words name it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Whose {
    /// "Paul Novak".
    pub(crate) name: String,
    /// "Paul".
    pub(crate) first: String,
    /// "example.com".
    pub(crate) domain: String,
}

impl Whose {
    fn place(&self, place: KeyPlace) -> &str {
        match place {
            KeyPlace::Domain => &self.domain,
            KeyPlace::PublicList => LIST,
            KeyPlace::File => "this file",
        }
    }
}

/// The key in a file that is somebody's is over: the table of §3.40, without a place.
pub(crate) fn over_in_file(why: &KeyOver, whose: &Whose, calendar: &Calendar) -> String {
    let first = &whose.first;
    match why {
        KeyOver::Withdrawn {
            is_unchecked: true, ..
        } => format!("{first}'s key may have been withdrawn. Ask {first} for the new one."),
        KeyOver::Withdrawn { when, .. } => {
            let when = when.map_or(String::new(), |when| {
                format!(" on {}", near_day(calendar, when))
            });
            format!("{first}'s key was withdrawn{when}. Ask {first} for the new one.")
        }
        KeyOver::Ended(when) => format!(
            "{first}'s key ended on {}. Ask {first} for a newer one.",
            near_day(calendar, *when)
        ),
        KeyOver::NotForMail => {
            format!("{first}'s key can't be used for encrypted mail. Ask {first} for another one.")
        }
    }
}

/// The key in a file was compared before, and it isn't this person's.
pub(crate) fn not_theirs(whose: &Whose) -> String {
    format!(
        "You compared the key in this file, and it wasn't the one {} has.",
        whose.first
    )
}

pub(crate) const LIST: &str = "keys.openpgp.org";

/// What came of looking (DESIGN §3.40): the sentence, and what stands under an offer.
pub(crate) fn looked(looked: &Looked, whose: &Whose, calendar: &Calendar) -> (String, String) {
    let place = |place| whose.place(place);
    let silent = |except: Option<KeyPlace>| {
        let all = looked.silent.iter().filter(|(at, _)| Some(*at) != except);
        let all = all.map(|(at, _)| format!("{} didn't answer.", place(*at)));
        all.collect::<Vec<_>>().join(" ")
    };
    if let Some(offer) = &looked.offer {
        let found = format!("Found a key for {} at {}", whose.name, place(offer.place));
        let mut under = Vec::new();
        if let (Some((at, ended)), Some(until)) = (offer.older, offer.until) {
            under.push(format!(
                "Renewed until {}. The copy at {} is older and ended on {}.",
                day(calendar, until),
                place(at),
                near_day(calendar, ended)
            ));
        }
        if offer.is_another {
            under.push("New key, not compared.".to_owned());
        }
        under.push(silent(None));
        under.retain(|one| !one.is_empty());
        return (found, under.join(" "));
    }
    let first = &whose.first;
    let Some(mut said) = over(looked, whose, calendar) else {
        return (nothing(looked, whose), String::new());
    };
    // A place that is silent may still have another one.
    let rest = silent(None);
    if !rest.is_empty() {
        said = format!("{said} {rest}");
    }
    debug_assert!(said.contains(first.as_str()));
    (said, String::new())
}

/// A key was found, but it is over.
fn over(looked: &Looked, whose: &Whose, calendar: &Calendar) -> Option<String> {
    let first = &whose.first;
    let place = |place| whose.place(place);
    let withdrawn = looked.over.iter().find_map(|(at, why)| match why {
        KeyOver::Withdrawn {
            when, is_unchecked, ..
        } => Some((*at, *when, *is_unchecked)),
        _ => None,
    });
    match withdrawn {
        Some((_, _, true)) => {
            return Some(format!(
                "{first}'s key may have been withdrawn. Ask {first} for the new one."
            ));
        }
        Some((at, when, false)) => {
            let when = when.map_or(String::new(), |when| {
                format!(" on {}", near_day(calendar, when))
            });
            return Some(format!(
                "{first}'s key was withdrawn{when}, says {}. Ask {first} for the new one.",
                place(at)
            ));
        }
        None => {}
    }
    let ended = looked.over.iter().find_map(|(at, why)| match why {
        KeyOver::Ended(when) => Some((*at, near_day(calendar, *when))),
        _ => None,
    });
    if let Some((at, when)) = ended {
        let ended = format!("{first}'s key at {} ended on {when}.", place(at));
        return Some(match looked.unclear {
            Some(other) => format!(
                "{ended} {} has a copy that hasn't ended, and my-mail can't tell which is newer. Ask {first}.",
                place(other)
            ),
            None => format!("{ended} Ask {first} for a newer one."),
        });
    }
    let at = looked.over.first().map(|(at, _)| *at).or(looked.unclear)?;
    Some(format!(
        "{first}'s key at {} can't be used for encrypted mail. Ask {first} for another one.",
        place(at)
    ))
}

/// Nothing was found: "no key" only if every place answered.
fn nothing(looked: &Looked, whose: &Whose) -> String {
    let first = &whose.first;
    let place = |place| whose.place(place);
    let of = |wanted: PlaceTrouble| {
        let mut all = looked.silent.iter().filter(move |(_, why)| *why == wanted);
        all.next().map(|(at, _)| *at)
    };
    if let Some(at) = of(PlaceTrouble::Busy) {
        return format!(
            "{} was asked too often. Look again in a few minutes.",
            place(at)
        );
    }
    if let Some(at) = of(PlaceTrouble::Unexpected) {
        return format!(
            "{} sent an answer my-mail can't use. There may still be a key for {first}.",
            place(at)
        );
    }
    match &looked.silent[..] {
        [] => format!("No key found. Ask {first} for it."),
        [(at, _)] => {
            let other = match at {
                KeyPlace::Domain => LIST,
                _ => &whose.domain,
            };
            format!(
                "{other} has no key for {first}. {} didn't answer, so there may still be one.",
                place(*at)
            )
        }
        _ => format!(
            "Neither {} nor {LIST} answered. There may still be a key for {first}.",
            whose.domain
        ),
    }
}

#[cfg(test)]
#[path = "keys_text_tests.rs"]
mod tests;
