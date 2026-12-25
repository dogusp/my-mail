//! The words for calendars and contacts that are saved as files (DESIGN §3.43). Plain Rust, tested without Qt. The names of calendars, events,
//! groups and files are a stranger's text: they go through [`words::shown`] and are drawn as plain text only.

use my_mail_core::{
    ExportLoss, ExportRow, ExportShelfRow, ExportShelfState, ExportShelfTick, ExportState,
    ExportThingLoss, ExportThingLossRow, ImportKind,
};

use super::import_text::{self as words, Count, Line};

/// In the first step, when there are calendars or contacts to choose.
pub(crate) const FILES: &str = "Each calendar becomes one .ics file, the contacts one .vcf file. How mail is saved comes next.";
/// When a day is chosen, which only mail goes by.
pub(crate) const DAYS: &str = "The days are for mail only. Calendars and contacts are saved whole.";
/// What nobody can choose.
pub(crate) const DRAFTS: &str = "Drafts that are only on this computer aren't saved.";

const READABLE: &str = "These files are readable for everybody who gets them.";

/// What everybody should know who gives such files away.
pub(crate) fn readable(has_mail: bool) -> String {
    if has_mail {
        format!("{READABLE} Encrypted messages stay encrypted.")
    } else {
        READABLE.to_owned()
    }
}

const fn kind(is_contacts: bool) -> ImportKind {
    if is_contacts {
        ImportKind::Contacts
    } else {
        ImportKind::Calendar
    }
}

fn named(name: &str, kind: ImportKind) -> String {
    let name = words::shown(name);
    if name.trim().is_empty() || kind == ImportKind::Contacts {
        words::unnamed(kind).to_owned()
    } else {
        name
    }
}

pub(crate) const fn kind_of_tick(tick: &ExportShelfTick) -> ImportKind {
    kind(tick.calendar.is_none())
}

pub(crate) const fn kind_of(shelf: &ExportShelfRow) -> ImportKind {
    kind(shelf.is_contacts)
}

/// "Rowing", "Contacts".
pub(crate) fn name_of_tick(tick: &ExportShelfTick) -> String {
    named(&tick.name, kind_of_tick(tick))
}

/// The same, once it is an export's.
pub(crate) fn name_of(shelf: &ExportShelfRow) -> String {
    named(&shelf.name, kind_of(shelf))
}

/// Whether nothing has become of it yet.
pub(crate) const fn is_open(shelf: &ExportShelfRow) -> bool {
    matches!(
        shelf.state,
        ExportShelfState::Waiting | ExportShelfState::Ready
    )
}

fn is_whole(shelf: &ExportShelfRow) -> bool {
    shelf.state == ExportShelfState::Whole
}

/// Whether a file of it is there.
pub(crate) fn is_any_saved(shelves: &[&ExportShelfRow]) -> bool {
    shelves.iter().any(|own| is_whole(own))
}

/// Whether something of it is not in the files, in an export that is over.
fn is_lacking(shelf: &ExportShelfRow) -> bool {
    !is_whole(shelf) || shelf.unreadable > 0 || shelf.losses > 0
}

pub(crate) fn is_any_lacking(shelves: &[&ExportShelfRow]) -> bool {
    shelves.iter().any(|own| is_lacking(own))
}

/// "calendars".
const fn several(kind: ImportKind) -> &'static str {
    match kind {
        ImportKind::Mail => "mail",
        ImportKind::Calendar => "calendars",
        ImportKind::Contacts => "contacts",
    }
}

/// "mail, calendars and contacts".
fn all_of(kinds: &[ImportKind]) -> String {
    let words: Vec<&str> = kinds.iter().map(|kind| several(*kind)).collect();
    match words.split_last() {
        Some((last, before)) if !before.is_empty() => format!("{} and {last}", before.join(", ")),
        _ => words.concat(),
    }
}

/// What an export is of, in the order it is saved in.
pub(crate) fn kinds_of(row: &ExportRow, shelves: &[&ExportShelfRow]) -> Vec<ImportKind> {
    let is_any = |kind| shelves.iter().any(|own| kind_of(own) == kind);
    [ImportKind::Mail, ImportKind::Calendar, ImportKind::Contacts]
        .into_iter()
        .filter(|kind| match kind {
            ImportKind::Mail => has_mail(row, shelves),
            kind => is_any(*kind),
        })
        .collect()
}

/// An export without calendars and contacts is one of mail, whatever it says.
fn has_mail(row: &ExportRow, shelves: &[&ExportShelfRow]) -> bool {
    row.chosen > 0 || shelves.is_empty()
}

/// The end of the toast when an account goes whose things are being saved; nothing when there are none.
pub(crate) fn has_stopped(kinds: &[ImportKind]) -> String {
    if kinds.is_empty() {
        return String::new();
    }
    format!(" Saving its {} as files has stopped.", all_of(kinds))
}

/// The same in the question before.
pub(crate) fn stops(kinds: &[ImportKind]) -> String {
    if kinds.is_empty() {
        return String::new();
    }
    let kinds = all_of(kinds);
    format!(" Saving its {kinds} as files stops. The files that are there stay.")
}

// ----- A row of "Now and before" -----

/// "Saving mail · 38%". Nobody knows how much a calendar is before all of it is read: "Saving calendars".
pub(crate) fn status(row: &ExportRow, shelves: &[&ExportShelfRow]) -> String {
    let done = (row.written + row.failed).min(row.chosen);
    let next = shelves.iter().find(|own| is_open(own));
    match next {
        Some(next) if done == row.chosen => format!("Saving {}", several(kind_of(next))),
        _ => (done * 100)
            .checked_div(row.chosen)
            .map(|part| format!("Saving mail · {part}%"))
            .unwrap_or_default(),
    }
}

/// "18,204 of 48,536 messages".
fn mail_so_far(row: &ExportRow) -> String {
    let done = words::number(row.written + row.failed);
    format!("{done} of {}", words::messages(row.chosen))
}

/// "1 of 2 calendars, contacts wait".
fn things_so_far(row: &ExportRow, shelves: &[&ExportShelfRow]) -> Vec<String> {
    let calendars: Vec<_> = shelves.iter().filter(|own| !own.is_contacts).collect();
    let mut parts = Vec::new();
    if !calendars.is_empty() {
        let saved = calendars.iter().filter(|own| is_whole(own)).count() as u64;
        let of = calendars.len() as u64;
        let word = if of == 1 { "calendar" } else { "calendars" };
        parts.push(format!(
            "{} of {} {word}",
            words::number(saved),
            words::number(of)
        ));
    }
    if let Some(contacts) = shelves.iter().find(|own| own.is_contacts) {
        parts.push(if is_whole(contacts) {
            words::counted((ImportKind::Contacts, contacts.items))
        } else if is_open(contacts) && row.state != ExportState::Stopped {
            "contacts wait".to_owned()
        } else {
            "contacts aren't saved".to_owned()
        });
    }
    parts
}

/// "18,204 of 48,536 messages, 0 of 2 calendars, contacts wait".
pub(crate) fn so_far(row: &ExportRow, shelves: &[&ExportShelfRow]) -> String {
    let mail = has_mail(row, shelves).then(|| mail_so_far(row));
    let parts: Vec<String> = mail
        .into_iter()
        .chain(things_so_far(row, shelves))
        .collect();
    parts.join(", ")
}

/// What an export that runs is at. Calendars and contacts come after the last message.
pub(crate) fn now(row: &ExportRow, shelves: &[&ExportShelfRow]) -> String {
    if shelves.is_empty() || row.written + row.failed < row.chosen {
        mail_so_far(row)
    } else {
        things_so_far(row, shelves).join(", ")
    }
}

/// "9,871 messages, 3 couldn't be saved".
fn mail_written(row: &ExportRow) -> String {
    let messages = words::messages(row.written);
    if row.failed == 0 {
        return messages;
    }
    let failed = words::number(row.failed);
    format!("{messages}, {failed} couldn't be saved")
}

/// "1,310 messages, 1,204 events, 312 contacts", and that there is more to know.
pub(crate) fn written(row: &ExportRow, shelves: &[&ExportShelfRow]) -> String {
    let sum = |kind| {
        let mut own = shelves
            .iter()
            .filter(|shelf| kind_of(shelf) == kind)
            .peekable();
        own.peek()?;
        let whole = own.filter(|shelf| is_whole(shelf));
        Some((kind, whole.map(|shelf| shelf.items).sum::<u64>()))
    };
    let mut counts: Vec<Count> = [ImportKind::Calendar, ImportKind::Contacts]
        .into_iter()
        .filter_map(sum)
        .collect();
    let mut parts = Vec::new();
    if has_mail(row, shelves) {
        if row.failed > 0 {
            parts.push(mail_written(row));
        } else {
            counts.insert(0, (ImportKind::Mail, row.written));
        }
    }
    if !counts.is_empty() {
        parts.push(words::all_counted(&counts, ", "));
    }
    if is_any_lacking(shelves) {
        parts.push("something is missing".to_owned());
    }
    parts.join(" · ")
}

// ----- How it ended -----

/// The lines of the end: the mail, and each calendar and the contacts by themselves.
pub(crate) fn lines(row: &ExportRow, shelves: &[&ExportShelfRow]) -> Vec<Line> {
    let sign = |is_lacking| if is_lacking { "warning" } else { "check" };
    let mail = has_mail(row, shelves).then(|| Line {
        sign: sign(row.failed > 0),
        text: mail_written(row),
        more: String::new(),
    });
    let things = shelves.iter().map(|shelf| Line {
        sign: sign(is_lacking(shelf)),
        text: line_of(shelf),
        more: more_of(shelf),
    });
    mail.into_iter().chain(things).collect()
}

/// "Rowing: 1,204 events", "312 contacts", "Rowing isn't saved".
fn line_of(shelf: &ExportShelfRow) -> String {
    let count = || words::counted((kind_of(shelf), shelf.items));
    match (is_whole(shelf), shelf.is_contacts) {
        (true, false) => format!("{}: {}", name_of(shelf), count()),
        (true, true) => count(),
        (false, false) => format!("{} isn't saved", name_of(shelf)),
        (false, true) => "The contacts aren't saved".to_owned(),
    }
}

fn more_of(shelf: &ExportShelfRow) -> String {
    if !is_whole(shelf) {
        return why_not(shelf).to_owned();
    }
    let mut sentences = Vec::new();
    if shelf.unreadable > 0 {
        let count = words::counted((kind_of(shelf), shelf.unreadable));
        sentences.push(format!("{count} couldn't be read."));
    }
    match shelf.losses {
        0 => {}
        1 => sentences.push("1 thing is missing.".to_owned()),
        count => sentences.push(format!("{} things are missing.", words::number(count))),
    }
    sentences.join(" ")
}

/// Why there is no file of it.
fn why_not(shelf: &ExportShelfRow) -> &'static str {
    if is_open(shelf) {
        return "Saving was stopped before that.";
    }
    match (shelf.why, shelf.is_contacts) {
        (Some(ExportLoss::Gone), false) => "It isn't in the account any more.",
        (Some(ExportLoss::Gone), true) => "They aren't in the account any more.",
        (Some(ExportLoss::TooSlow), false) => "The connection was too slow for it.",
        (Some(ExportLoss::TooSlow), true) => "The connection was too slow for them.",
        (Some(ExportLoss::TooLarge), false) => "It is too large to be saved.",
        (Some(ExportLoss::TooLarge), true) => "They are too large to be saved.",
        (Some(ExportLoss::Refused), false) => "The server didn't give it out.",
        (Some(ExportLoss::Refused), true) => "The server didn't give them out.",
        (Some(ExportLoss::NotSent), false) => {
            "It is only on this computer: the server doesn't have it yet."
        }
        // Something this version has no word for.
        _ => "",
    }
}

/// What is missing: "Team lunch · Plan.pdf · this attached file is missing". With nothing before it the sentence begins with a capital.
pub(crate) fn loss(own: &ExportThingLossRow) -> String {
    let shown = |name: Option<&str>| {
        let name = words::shown(name.unwrap_or_default());
        Some(name).filter(|name| !name.trim().is_empty())
    };
    let (title, name) = (shown(own.title.as_deref()), shown(own.name.as_deref()));
    let is_file = own.what == ExportThingLoss::File;
    let what = what(own.what, name.as_deref(), own.count);
    let before: Vec<String> = title.into_iter().chain(name.filter(|_| is_file)).collect();
    if before.is_empty() {
        let mut letters = what.chars();
        let first = letters.next().map(|first| first.to_uppercase());
        return first.into_iter().flatten().chain(letters).collect();
    }
    format!("{} · {what}", before.join(" · "))
}

fn what(loss: ExportThingLoss, name: Option<&str>, count: Option<u64>) -> String {
    let own = match (loss, name) {
        (ExportThingLoss::File, Some(_)) => "this attached file is missing",
        (ExportThingLoss::File, None) => "an attached file is missing",
        (ExportThingLoss::MailReminder, _) => "a reminder by mail was left out",
        (ExportThingLoss::People, _) => {
            return match count {
                Some(count) if count > 1 => format!(
                    "{} people are missing, my-mail couldn't read who they are",
                    words::number(count)
                ),
                _ => "1 person is missing, my-mail couldn't read who it is".to_owned(),
            };
        }
        (ExportThingLoss::Answer, _) => "your answer to the invitation is missing",
        (ExportThingLoss::Zone, _) => "its time zone couldn't be read, check the time",
        (ExportThingLoss::Repeats, _) => {
            "only its first time is saved, as a file can't say how it repeats"
        }
        // Google never says it, so every file with its contacts has this line.
        (ExportThingLoss::Detail, Some("fileAses")) => {
            "the name each contact is filed under is missing"
        }
        (ExportThingLoss::Detail, Some(name)) => {
            return format!("what the server calls “{name}” is missing");
        }
        (ExportThingLoss::Pictures, _) => {
            "the pictures of the contacts are missing, as the server doesn't give them out with the contacts"
        }
        (ExportThingLoss::EmptyGroup, Some(name)) => {
            return format!("the group “{name}” is missing, as nobody is in it");
        }
        (ExportThingLoss::EmptyGroup, None) => "a group is missing, as nobody is in it",
        (ExportThingLoss::OwnField, Some(name)) => {
            return format!("the field “{name}” is missing");
        }
        (ExportThingLoss::Books, _) => {
            let books = match count {
                Some(count) => format!("{} address books", words::number(count)),
                None => "several address books".to_owned(),
            };
            return format!("{books} are in one file, which doesn't say who was in which");
        }
        (ExportThingLoss::BookGone, _) => {
            "an address book was deleted meanwhile, contacts of it may be missing"
        }
        (ExportThingLoss::Unsent, _) => {
            return match count {
                Some(count) if count > 1 => format!(
                    "{} changes you made are missing, as the server doesn't have them yet",
                    words::number(count)
                ),
                _ => "1 change you made is missing, as the server doesn't have it yet".to_owned(),
            };
        }
        (ExportThingLoss::CalledOff, _) => {
            return match count {
                Some(count) if count > 1 => format!(
                    "{} meetings that were called off are in the file as if they took place",
                    words::number(count)
                ),
                _ => "1 meeting that was called off is in the file as if it took place".to_owned(),
            };
        }
        _ => "something is missing",
    };
    own.to_owned()
}

/// The last row under a file that lacks more than can be named.
pub(crate) fn more_missing(count: u64) -> String {
    match count {
        1 => "1 more is missing and isn't in this list".to_owned(),
        count => format!(
            "{} more are missing and aren't in this list",
            words::number(count)
        ),
    }
}

#[cfg(test)]
#[path = "saving_text_tests.rs"]
mod tests;
