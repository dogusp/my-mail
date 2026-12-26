//! The words of bringing in mail from files (DESIGN §3.43). Plain Rust, tested without Qt. Names of files, folders and labels are a
//! stranger's text: they go through [`shown`] and are drawn as plain text only.

use std::path::{Path, PathBuf};

use my_mail_core::{
    FileText, ImportKind, ImportLeftOut, ImportLossKind, ImportNotNow, ImportRefusal, ImportResult,
    ImportStays, ImportTrouble, ImportUnsure, LabelMeans, Permission, Timestamp,
};

use super::reading_text::{clean, size};
use super::saving_text;
use super::when::Calendar;

/// Where Microsoft's page about IMAP is (DESIGN §3.43, "Sources").
pub(crate) const IMAP_PAGE: &str = "https://go.microsoft.com/fwlink/?linkid=875424";

/// The permissions an import can wait for, by the names QML hands on.
const PERMISSIONS: [(Permission, &str); 3] = [
    (Permission::OldMail, "old-mail"),
    (Permission::Calendars, "calendars"),
    (Permission::Contacts, "contacts"),
];

pub(crate) fn permission_name(permission: Permission) -> &'static str {
    let mut known = PERMISSIONS.into_iter();
    known
        .find(|(own, _)| *own == permission)
        .map_or("", |(_, name)| name)
}

pub(crate) fn permission(name: &str) -> Option<Permission> {
    let mut known = PERMISSIONS.into_iter();
    known
        .find(|(_, own)| *own == name)
        .map(|(permission, _)| permission)
}

/// The longest name that is shown in a sentence.
const LONGEST_NAME: usize = 80;

/// A stranger's name on one line, without what turns text around, and shortened in the middle: a file is told by its beginning and end.
pub(crate) fn shown(name: &str) -> String {
    let name = clean(name);
    let length = name.chars().count();
    if length <= LONGEST_NAME {
        return name;
    }
    let half = LONGEST_NAME / 2;
    let first: String = name.chars().take(half).collect();
    let last: String = name.chars().skip(length - half + 1).collect();
    format!("{first}…{last}")
}

pub(crate) fn file(name: &FileText) -> String {
    shown(name.as_str())
}

/// "48,210".
pub(crate) fn number(number: u64) -> String {
    let digits = number.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// "1 message", "48,210 messages".
pub(crate) fn messages(count: u64) -> String {
    match count {
        1 => "1 message".to_owned(),
        count => format!("{} messages", number(count)),
    }
}

/// So many of a kind: "48,210 messages", "1 event", "312 contacts".
pub(crate) type Count = (ImportKind, u64);

pub(crate) fn counted((kind, count): Count) -> String {
    let (one, several) = match kind {
        ImportKind::Mail => return messages(count),
        ImportKind::Calendar => ("1 event", "{n} events"),
        ImportKind::Contacts => ("1 contact", "{n} contacts"),
    };
    by_count(count, one, several)
}

/// "48,210 messages, 1,204 events and 312 contacts", with `last` before the last one. What there is none of is left out, unless there is
/// nothing at all.
pub(crate) fn all_counted(counts: &[Count], last: &str) -> String {
    let some: Vec<Count> = (counts.iter().copied())
        .filter(|count| count.1 > 0)
        .collect();
    let shown = match &some[..] {
        [] => counts.get(..1).unwrap_or_default(),
        some => some,
    };
    let words: Vec<String> = shown.iter().map(|count| counted(*count)).collect();
    match words.split_last() {
        Some((end, before)) if !before.is_empty() => format!("{}{last}{end}", before.join(", ")),
        _ => words.concat(),
    }
}

/// One form for one, another for all others, with the number in place of `{n}`.
fn by_count(count: u64, one: &str, several: &str) -> String {
    if count == 1 {
        one.to_owned()
    } else {
        several.replace("{n}", &number(count))
    }
}

/// "in", or nothing, as "from 2011 to 2024".
pub(crate) fn years(
    calendar: &Calendar,
    first: Option<Timestamp>,
    last: Option<Timestamp>,
) -> String {
    let year = |time: Option<Timestamp>| Some(calendar.day_of(time?)?.date().0);
    match (year(first), year(last)) {
        (Some(first), Some(last)) if first == last => format!(" from {first}"),
        (Some(first), Some(last)) => format!(" from {first} to {last}"),
        _ => String::new(),
    }
}

/// "48,536 messages from 2011 to 2024, 6.2 GB".
pub(crate) fn what(
    calendar: &Calendar,
    count: u64,
    bytes: u64,
    first: Option<Timestamp>,
    last: Option<Timestamp>,
) -> String {
    format!(
        "{}{}, {}",
        messages(count),
        years(calendar, first, last),
        size(bytes)
    )
}

/// The sentence about what my-mail has no place for. It is said when the file has any of it.
pub(crate) fn left_out(kinds: &[ImportLeftOut]) -> &'static str {
    let has_any = kinds.iter().any(|left| {
        matches!(
            left.kind,
            ImportLossKind::Tasks | ImportLossKind::Notes | ImportLossKind::Journal
        )
    });
    if has_any {
        "Tasks, notes and the journal in this file are not brought in."
    } else {
        ""
    }
}

pub(crate) const COMPARE: &str = "Compare the numbers with your old program.";
pub(crate) const MORE_LABELS: &str = "There are more labels than can be shown. For the others my-mail goes by its guess; those it doesn't know become ordinary folders.";
pub(crate) const LABELS_LEAD: &str = "This file is from Gmail, in a language my-mail doesn't know for certain. Its guesses are filled in. Please check them.";
pub(crate) const LABELS_NOTE: &str = "Mail that was deleted or junk is left out, whatever other labels it has, unless you tick it in the next step. A wrong answer here can leave out mail you want.";
pub(crate) const AS_READ: &str =
    "Everything comes in as read, with its old date. Rules and notifications leave it alone.";
pub(crate) const AGAIN: &str =
    "Messages that are in other folders of this account already come in again.";
pub(crate) const PASSWORD_LEAD: &str =
    "Your company, or the program that made the file, gave you the password.";
pub(crate) const PASSWORD_NOTE: &str =
    "my-mail doesn't keep it. After a restart it asks for it again.";
pub(crate) const OUTLOOK_NOTE: &str =
    "It would go on changing this file. If you need it open, copy the file and choose the copy.";
pub(crate) const NEW_FOLDER: &str = "A new folder. The folders of the file come below it.";

/// A calendar or an address book that has no name in the file.
pub(crate) const fn unnamed(kind: ImportKind) -> &'static str {
    match kind {
        ImportKind::Mail => "",
        ImportKind::Calendar => "Calendar",
        ImportKind::Contacts => "Contacts",
    }
}

/// The sign of a kind.
pub(crate) const fn sign(kind: ImportKind) -> &'static str {
    match kind {
        ImportKind::Mail => "folder",
        ImportKind::Calendar => "calendar",
        ImportKind::Contacts => "people",
    }
}

// ----- Labels -----

/// What a label can mean, in the order of the menu.
pub(crate) const MEANINGS: [LabelMeans; 8] = [
    LabelMeans::Folder,
    LabelMeans::Deleted,
    LabelMeans::Junk,
    LabelMeans::Sent,
    LabelMeans::Drafts,
    LabelMeans::Starred,
    LabelMeans::Unread,
    LabelMeans::Nothing,
];

pub(crate) const fn means(means: LabelMeans) -> &'static str {
    match means {
        LabelMeans::Folder => "Ordinary folder",
        LabelMeans::Deleted => "Deleted mail",
        LabelMeans::Junk => "Junk",
        LabelMeans::Sent => "Sent mail",
        LabelMeans::Drafts => "Drafts",
        LabelMeans::Starred => "Starred",
        LabelMeans::Unread => "Not read",
        LabelMeans::Nothing => "Only a sign",
    }
}

/// What the choice does, for a screen reader.
pub(crate) const fn means_does(means: LabelMeans) -> &'static str {
    match means {
        LabelMeans::Folder => "A folder of this name.",
        LabelMeans::Deleted | LabelMeans::Junk => "Left out unless you tick it in the next step.",
        LabelMeans::Sent | LabelMeans::Drafts => "A folder, known as what it is.",
        LabelMeans::Starred | LabelMeans::Unread | LabelMeans::Nothing => {
            "No folder; it only says how the message was."
        }
    }
}

/// "1,204 messages", "12 messages · my-mail doesn't know this one".
pub(crate) fn label_note(count: u64, is_known: bool) -> String {
    let count = messages(count);
    if is_known {
        count
    } else {
        format!("{count} · my-mail doesn't know this one")
    }
}

// ----- Where to -----

/// From here on it takes hours: about as much as a server takes in a few of them. Below that the approved sentence would not be true.
const TAKES_HOURS: u64 = 1 << 30;

/// "6.2 GB go to Microsoft. That takes hours, and room in your account: 31 GB are free." What isn't known, or isn't so, is left out.
pub(crate) fn going(bytes: u64, server: &str, room: Option<u64>) -> String {
    let goes = format!("{} go to {server}.", size(bytes));
    let room = room.map(|free| format!("room in your account: {} are free.", size(free)));
    match (bytes >= TAKES_HOURS, room) {
        (true, Some(room)) => format!("{goes} That takes hours, and {room}"),
        (true, None) => format!("{goes} That takes hours."),
        (false, Some(room)) => format!("{goes} That takes {room}"),
        (false, None) => goes,
    }
}

/// "This takes about 100 days", and what is said under it.
pub(crate) fn days(days: u64, bytes: u64, server: &str, a_day: u64) -> [String; 2] {
    [
        format!("This takes about {} days", number(days)),
        format!(
            "{} go to {server}, and my-mail can bring in about {} a day there. Mail works as usual meanwhile. my-mail goes on by itself \
             whenever it runs.",
            size(bytes),
            a_day_words(a_day)
        ),
    ]
}

/// The provider counts a day in decimal units: "450 MB".
fn a_day_words(bytes: u64) -> String {
    const MB: u64 = 1_000_000;
    if bytes >= MB {
        format!("{} MB", number(bytes / MB))
    } else {
        size(bytes)
    }
}

/// For an account whose server never says which message it was given.
pub(crate) fn no_way_back(account: &str, is_new: bool) -> String {
    let how = if is_new {
        "To undo it, delete the new folder."
    } else {
        "A new folder is easier to undo."
    };
    format!(
        "my-mail can't take this out again by itself: {account} doesn't say which messages it was given. {how}"
    )
}

/// Where each kind goes: a sign, and "Mail into the folder “Imported from old-mail”".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Goes {
    pub(crate) sign: &'static str,
    pub(crate) text: String,
}

/// `folder` is that of the mail, if any comes in, and `things` the name of the calendar and of the group. "Of that name" is only said when
/// the line above it has that name.
pub(crate) fn goes_into(kind: ImportKind, folder: Option<&str>, things: &str) -> Goes {
    let is_said = folder == Some(things);
    let name = shown(things);
    let text = match kind {
        ImportKind::Mail => {
            format!(
                "Mail into the folder “{}”",
                shown(folder.unwrap_or_default())
            )
        }
        ImportKind::Calendar if is_said => "Events into a new calendar of that name".to_owned(),
        ImportKind::Calendar => format!("Events into the calendar “{name}”"),
        ImportKind::Contacts if is_said => "Contacts into a new group of that name".to_owned(),
        ImportKind::Contacts => format!("Contacts into the group “{name}”"),
    };
    Goes {
        sign: sign(kind),
        text,
    }
}

/// An account without groups takes them as they are.
pub(crate) fn into_address_book() -> Goes {
    Goes {
        sign: sign(ImportKind::Contacts),
        text: "Contacts into your address book".to_owned(),
    }
}

pub(crate) const NOBODY: &str = "Nobody gets an invitation.";
pub(crate) const NOBODY_AT_MICROSOFT: &str = "Nobody gets an invitation. Microsoft would write to the guests, so meetings come in without them; their names stand in the description.";

/// What stands in the way before it begins. Empty where the button being off says it.
pub(crate) fn trouble(trouble: ImportTrouble, folder: &str) -> String {
    match trouble {
        ImportTrouble::DiskFull { needed, free } => format!(
            "Not enough room: {} are needed on this computer, {} are free.",
            size(needed),
            size(free)
        ),
        ImportTrouble::FolderGone => format!("The folder “{}” is gone", shown(folder)),
        _ => String::new(),
    }
}

// ----- What can't be opened -----

/// Its sign, its words, and whether a folder can be chosen instead.
pub(crate) fn refused(why: ImportRefusal, name: &str) -> (&'static str, String, bool) {
    match why {
        ImportRefusal::Packed => (
            "info",
            "This file is packed. Unpack it, then choose the folder.".to_owned(),
            true,
        ),
        ImportRefusal::WorkingCopy => (
            "info",
            "This is Outlook's working copy of an account (.ost). Export it in Outlook as a .pst file first.".to_owned(),
            false,
        ),
        ImportRefusal::NotHere => (
            "error",
            "Outlook files can't be read on this computer. .mbox and .eml files can.".to_owned(),
            false,
        ),
        ImportRefusal::Empty => ("info", format!("{name} has no mail, events or contacts in it."), false),
        ImportRefusal::Unknown => (
            "info",
            "This file isn't one my-mail knows: .pst, .mbox, .eml, .ics or .vcf.".to_owned(),
            false,
        ),
        ImportRefusal::OnlyAlone => ("info", "Bring in this Outlook file by itself.".to_owned(), false),
        // No sentence of its own is approved for the others yet: the one for a file that can't be opened, and Details.
        _ => ("error", "This file couldn't be opened.".to_owned(), false),
    }
}

// ----- Dropping files on a folder -----

/// "Bring 3 messages into Travel", with the folder's name marked. Only `.eml` files are counted: how many are in an `.mbox`, nobody knows
/// before it is read.
pub(crate) fn drop_text(files: &[PathBuf], folder: &str) -> String {
    if files.iter().all(|file| has_ending(file, "eml")) {
        let count = u64::try_from(files.len()).unwrap_or(u64::MAX);
        format!("Bring {} into {}", messages(count), shown(folder))
    } else {
        String::new()
    }
}

/// Whether these are files that a folder takes: messages, or folders of them in one file.
pub(crate) fn can_drop(files: &[PathBuf]) -> bool {
    !files.is_empty()
        && (files.iter()).all(|file| has_ending(file, "eml") || has_ending(file, "mbox"))
}

fn has_ending(file: &Path, ending: &str) -> bool {
    file.extension()
        .is_some_and(|own| own.eq_ignore_ascii_case(ending))
}

// ----- The result -----

/// One line of the result.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Line {
    /// "check", "info", "tag", or "warning" for what the user should look at.
    pub(crate) sign: &'static str,
    pub(crate) text: String,
    pub(crate) more: String,
}

fn line(sign: &'static str, text: String) -> Line {
    Line {
        sign,
        text,
        ..Line::default()
    }
}

/// How many of each kind the list of what is missing has, as far as it was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Tally {
    pub(crate) damaged: u64,
    pub(crate) slow: u64,
    pub(crate) labels: u64,
    pub(crate) twice: u64,
}

/// What became of the mail, the events or the contacts of an import, and the name of what they are in, if it has one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Part<'a> {
    pub(crate) kind: ImportKind,
    /// How many were chosen.
    pub(crate) chosen: u64,
    pub(crate) result: &'a ImportResult,
    pub(crate) place: Option<&'a str>,
    /// Why some of them are not certain, as far as the core says it.
    pub(crate) unsure: ImportUnsure,
    /// Why the calendar or the group in `place` is still there after everything was taken out.
    pub(crate) stays: Option<ImportStays>,
}

// What became of a message is one of three things, and each is said as what it is: it is in, it is not, or nobody can say. Together
// they are all that has an outcome.

/// Of those that have an outcome, how many are in: brought in now, or there before.
pub(crate) const fn is_in(result: &ImportResult) -> u64 {
    result.there + result.already
}

/// How many have an outcome, whichever.
pub(crate) const fn dealt(result: &ImportResult) -> u64 {
    is_in(result) + result.failed + result.unsure
}

/// "my-mail isn't sure whether 5 messages arrived", when there are any.
pub(crate) fn not_certain(parts: &[Part<'_>]) -> Option<String> {
    let unsure: Vec<Count> = (parts.iter())
        .map(|part| (part.kind, part.result.unsure))
        .collect();
    let is_any = unsure.iter().any(|count| count.1 > 0);
    is_any.then(|| {
        format!(
            "my-mail isn't sure whether {} arrived",
            all_counted(&unsure, " and ")
        )
    })
}

/// The sentences after "… are in": what isn't, and what isn't certain. Nothing when there is neither.
pub(crate) fn not_in(parts: &[Part<'_>]) -> String {
    let failed: u64 = parts.iter().map(|part| part.result.failed).sum();
    let failed = (failed > 0).then(|| format!("{} didn't come in", number(failed)));
    let sentences: Vec<String> = [failed, not_certain(parts)]
        .into_iter()
        .flatten()
        .map(|sentence| format!(" {sentence}."))
        .collect();
    sentences.concat()
}

/// How many have no outcome yet: "26,910 wait", "1 waits".
fn waits(parts: &[Part<'_>]) -> String {
    let open = (parts.iter()).map(|part| part.chosen.saturating_sub(dealt(part.result)));
    by_count(open.sum(), "1 waits", "{n} wait")
}

/// "Work is full. 21,300 messages are in, 26,910 wait."
pub(crate) fn full(account: &str, parts: &[Part<'_>]) -> String {
    let counts: Vec<Count> = (parts.iter())
        .map(|part| (part.kind, is_in(part.result)))
        .collect();
    let are = if counts.iter().map(|count| count.1).sum::<u64>() == 1 {
        "is"
    } else {
        "are"
    };
    format!(
        "{account} is full. {} {are} in, {}.{}",
        all_counted(&counts, " and "),
        waits(parts),
        not_in(parts)
    )
}

/// "Microsoft isn't taking the messages just now · 18,320 of 48,210 are in": it refuses one after the other, or never answers.
/// Events and contacts come before the mail.
pub(crate) fn not_taken(server: &str, parts: &[Part<'_>]) -> String {
    let unfinished = |part: &&Part<'_>| dealt(part.result) < part.chosen;
    let is_mail = |part: &&Part<'_>| part.kind == ImportKind::Mail;
    let mut before_mail = parts.iter().filter(|part| !is_mail(part));
    let part = before_mail
        .find(unfinished)
        .or_else(|| parts.iter().find(is_mail))
        .or(parts.last());
    let Some(part) = part else {
        return String::new();
    };
    let what = match part.kind {
        ImportKind::Mail => "messages",
        ImportKind::Calendar => "events",
        ImportKind::Contacts => "contacts",
    };
    let there = is_in(part.result);
    let are = if there == 1 { "is" } else { "are" };
    let mut words = format!(
        "{server} isn't taking the {what} just now · {} of {} {are} in",
        number(there),
        number(part.chosen)
    );
    if part.result.failed > 0 {
        words = format!("{words}, {} didn't come in", number(part.result.failed));
    }
    if let Some(unsure) = not_certain(&[*part]) {
        words = format!("{words} · {unsure}");
    }
    words
}

/// Why nobody can say whether old mail can come into this account.
pub(crate) fn not_now(why: ImportNotNow, account: &str) -> String {
    match why {
        ImportNotNow::Offline => {
            format!("You're offline, so my-mail can't ask {account} whether old mail can come in.")
        }
        // It can be the sign-in, or the keyring that is locked.
        ImportNotNow::SignIn => format!(
            "my-mail can't sign in to {account} just now, so it can't ask whether old mail can come in."
        ),
        ImportNotNow::NoAnswer => {
            format!("{account} didn't answer just now. Try again later, or choose another account.")
        }
    }
}

/// What an account does with the events and contacts, where it isn't simply taking them.
pub(crate) fn no_place(kinds: &[ImportKind], account: &str, is_known: bool) -> Option<String> {
    let what: Vec<&str> = (kinds.iter())
        .map(|kind| match kind {
            ImportKind::Mail => "mail",
            ImportKind::Calendar => "events",
            ImportKind::Contacts => "contacts",
        })
        .collect();
    let what = |and: &str| what.join(and);
    if kinds.is_empty() {
        None
    } else if is_known {
        let what = what(" or ");
        Some(format!(
            "{account} has no place for {what}. They stay in your file."
        ))
    } else {
        let what = what(" and ");
        Some(format!(
            "my-mail couldn't ask {account} whether it takes {what} just now."
        ))
    }
}

pub(crate) const NO_ACCOUNT: &str = "None of your accounts can take this.";
pub(crate) const NOT_ASKED: &str =
    "my-mail can't ask your accounts just now whether they can take this.";

/// "It was deleted or renamed in another program. 18,204 messages were in it, 30,332 wait."
pub(crate) fn folder_gone(mail: &Part<'_>) -> String {
    let there = is_in(mail.result);
    let were = if there == 1 { "was" } else { "were" };
    format!(
        "It was deleted or renamed in another program. {} {were} in it, {}.{}",
        messages(there),
        waits(&[*mail]),
        not_in(&[*mail])
    )
}

/// "48,210 messages are in Work, under “Imported from old-mail”."
fn are_in(part: &Part<'_>, account: &str) -> String {
    let there = part.result.there;
    let verb = if there == 1 { "is" } else { "are" };
    let place = part.place.filter(|place| !place.is_empty());
    let place = place.map_or_else(String::new, |place| format!(", under “{}”", shown(place)));
    format!(
        "{} {verb} in {account}{place}.",
        counted((part.kind, there))
    )
}

/// The lines under the title, from the numbers of the import and its list. What to look at comes last.
pub(crate) fn result(parts: &[Part<'_>], account: &str, tally: Tally, server: &str) -> Vec<Line> {
    let sum = |of: fn(&ImportResult) -> u64| parts.iter().map(|part| of(part.result)).sum::<u64>();
    let is_none_in = sum(|result| result.there) == 0;
    let mut lines: Vec<Line> = (parts.iter().enumerate())
        .filter(|(at, part)| part.result.there > 0 || is_none_in && *at == 0)
        .map(|(_, part)| {
            let sign = if part.result.there > 0 {
                "check"
            } else {
                "info"
            };
            line(sign, are_in(part, account))
        })
        .collect();
    let mut say = |sign, count, one: &str, several: &str| {
        if count > 0 {
            lines.push(line(sign, by_count(count, one, several)));
        }
    };
    say(
        "info",
        sum(|result| result.already),
        "1 was there already and was left out.",
        "{n} were there already and were left out.",
    );
    say(
        "tag",
        tally.labels,
        "1 had more than one label. It is in the folder of the first one.",
        "{n} had more than one label. They are in the folder of the first one.",
    );
    say(
        "info",
        tally.twice,
        &format!("1 is in twice, because {server} showed the first one too late."),
        &format!("{{n}} are in twice, because {server} showed the first ones too late."),
    );
    // The list tells why some of them are missing; how many there are, the import itself says.
    let failed = sum(|result| result.failed);
    let damaged = tally.damaged.min(failed);
    let slow = tally.slow.min(failed - damaged);
    say(
        "warning",
        damaged,
        "1 couldn't be read. The file is damaged at this place.",
        "{n} couldn't be read. The file is damaged at these places.",
    );
    let other = failed - damaged - slow;
    say("warning", other, "1 didn't come in.", "{n} didn't come in.");
    if slow > 0 {
        lines.push(Line {
            sign: "info",
            text: by_count(
                slow,
                "1 didn't come in. The connection was too slow for it.",
                "{n} didn't come in. The connection was too slow for them.",
            ),
            more: "Bring the file in again on a faster connection. What is in already is left out."
                .to_owned(),
        });
    }
    lines.extend(parts.iter().flat_map(|part| unsure_lines(part, account)));
    lines
}

/// A line for each reason why it isn't certain that they arrived, with its number.
fn unsure_lines(part: &Part<'_>, account: &str) -> Vec<Line> {
    let why = part.unsure;
    // Each with the words for one and for more. They go before "Keep your file".
    let reasons = [
        (
            why.alike,
            [
                format!("{account} has a message like it, but not exactly the same. "),
                format!("{account} has messages like them, but not exactly the same. "),
            ],
        ),
        (
            why.not_looked,
            ["It was", "They were"].map(|they| {
                let them = if they == "It was" { "it" } else { "them" };
                format!(
                    "{they} sent, but {account} didn't answer, and my-mail couldn't look for {them} afterwards. "
                )
            }),
        ),
        (
            why.not_shown,
            ["It was", "They were"].map(|they| {
                let them = if they == "It was" { "it" } else { "them" };
                format!("{they} sent, but {account} didn't answer and doesn't show {them}. ")
            }),
        ),
    ];
    let mut left = part.result.unsure;
    let mut lines = Vec::new();
    for (count, [one, several]) in reasons {
        let count = count.min(left);
        left -= count;
        let more = match count {
            0 => continue,
            1 => format!("{one}It wasn't sent again, so that nothing is in twice. "),
            _ => format!("{several}They weren't sent again, so that nothing is in twice. "),
        };
        lines.push((count, more));
    }
    if left > 0 {
        // Of events and contacts, and of what a later version found out, there is no reason.
        lines.push((left, String::new()));
    }
    (lines.into_iter())
        .map(|(count, more)| Line {
            sign: "warning",
            text: format!(
                "my-mail isn't sure whether {} arrived.",
                counted((part.kind, count))
            ),
            more: format!("{more}Keep your file until you have looked."),
        })
        .collect()
}

/// "Until 23 January you can take out what came in."
pub(crate) fn until(day: &str) -> String {
    format!("Until {day} you can take out what came in.")
}

// ----- Taking out -----

/// The question before what came in is deleted: its text. `bin` is where a server puts mail that it can't delete at once.
pub(crate) fn removal(parts: &[Part<'_>], file: &str, account: &str, bin: Option<&str>) -> String {
    let goes = |part: &Part<'_>| {
        let own = part.result;
        let count = own.there.saturating_sub(own.removed + own.unnamed);
        (part.kind, count)
    };
    let (binned, deleted): (Vec<Count>, Vec<Count>) =
        (parts.iter().map(goes)).partition(|(kind, _)| bin.is_some() && *kind == ImportKind::Mail);
    let mut sentences = Vec::new();
    for (counts, bin) in [(binned, bin), (deleted, None)] {
        let total: u64 = counts.iter().map(|count| count.1).sum();
        // Of a kind that has none left nothing is said, unless it is the only one.
        if counts.is_empty() || total == 0 && parts.len() > 1 {
            continue;
        }
        let what = all_counted(&counts, " and ");
        sentences.push(match (bin, total) {
            (Some(bin), 1) => format!("{what} from {file} goes to {bin} in {account}."),
            (Some(bin), _) => format!("{what} from {file} go to {bin} in {account}."),
            (None, 1) => format!("{what} from {file} is deleted in {account} for good."),
            (None, _) => format!("{what} from {file} are deleted in {account} for good."),
        });
    }
    sentences.push("Your file isn't changed.".to_owned());
    if parts.iter().any(|part| part.kind == ImportKind::Mail) {
        sentences.push(
            "What you moved, flagged, answered, forwarded or put into a category stays.".to_owned(),
        );
    }
    let has = |kind| parts.iter().any(|part| part.kind == kind);
    let changed = match (has(ImportKind::Calendar), has(ImportKind::Contacts)) {
        (true, true) => Some("Events and contacts you changed stay."),
        (true, false) => Some("Events you changed stay."),
        (false, true) => Some("Contacts you changed stay."),
        (false, false) => None,
    };
    sentences.extend(changed.map(str::to_owned));
    for part in parts.iter().filter(|part| part.result.unnamed > 0) {
        let count = counted((part.kind, part.result.unnamed));
        sentences.push(if part.result.unnamed == 1 {
            format!("{count} stays, as my-mail isn't sure that it came from this file.")
        } else {
            format!("{count} stay, as my-mail isn't sure that they came from this file.")
        });
    }
    sentences.join(" ")
}

/// "Removed on 24 December · 12 messages stay: you moved 7, and my-mail isn't sure that 5 came from this file".
pub(crate) fn removed(day: &str, parts: &[Part<'_>]) -> String {
    let mut words = vec![format!("Removed on {day}")];
    for part in parts {
        words.extend(left_in(part));
        words.extend(left_over(part));
    }
    words.join(" · ")
}

/// "12 messages stay: you moved 7, and my-mail isn't sure that 5 came from this file"; nothing when none does.
fn left_in(part: &Part<'_>) -> Option<String> {
    let result = part.result;
    let stay = result.there.saturating_sub(result.removed);
    if stay == 0 {
        return None;
    }
    let stays = if stay == 1 { "stays" } else { "stay" };
    let words = format!("{} {stays}", counted((part.kind, stay)));
    let unsure = result.unnamed.min(stay);
    let changed = result.changed.min(stay - unsure);
    let moved = stay - unsure - changed;
    // An event is not moved: why this one stays, nobody can say.
    if moved > 0 && part.kind != ImportKind::Mail {
        return Some(words);
    }
    let did = match part.kind {
        ImportKind::Mail => "changed or answered",
        ImportKind::Calendar | ImportKind::Contacts => "changed",
    };
    let changed = match changed {
        0 => None,
        1 if stay == 1 => Some(format!("you {did} it")),
        all if all == stay => Some(format!("you {did} them")),
        some => Some(format!("you {did} {}", number(some))),
    };
    let reasons: Vec<String> = [
        (moved > 0).then(|| format!("you moved {}", number(moved))),
        changed,
        (unsure > 0).then(|| {
            format!(
                "my-mail isn't sure that {} came from this file",
                number(unsure)
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    let Some((last, before)) = reasons.split_last() else {
        return Some(words);
    };
    let before = before.iter().map(|reason| format!("{reason}, "));
    let before: String = before.collect();
    let and = if before.is_empty() { "" } else { "and " };
    Some(format!("{words}: {before}{and}{last}"))
}

/// "the calendar “Imported from old-mail” stays: something of yours is in it"; nothing when it is gone, as it should be.
fn left_over(part: &Part<'_>) -> Option<String> {
    let (what, yours) = match part.kind {
        ImportKind::Mail => return None,
        ImportKind::Calendar => ("calendar", "something"),
        ImportKind::Contacts => ("group", "somebody"),
    };
    let name = shown(part.place.unwrap_or_default());
    let stay = part.result.there.saturating_sub(part.result.removed);
    Some(match (part.stays?, stay) {
        (ImportStays::InUse, 0) => {
            format!("the {what} “{name}” stays: {yours} of yours is in it")
        }
        // What is in it was named just before.
        (ImportStays::InUse, 1) => format!("the {what} “{name}” stays with it"),
        (ImportStays::InUse, _) => format!("the {what} “{name}” stays with them"),
        (ImportStays::NotDeleted, _) => {
            format!("the {what} “{name}” may still be there: my-mail couldn't delete it")
        }
    })
}

// ----- An account goes -----

/// The end of the toast for a removed account whose import stopped.
pub(crate) fn stopped_with_account(names: &[String], saved: &[ImportKind]) -> String {
    let sentences: Vec<String> = (names.iter())
        .map(|name| format!(" Bringing in {name} has stopped."))
        .collect();
    sentences.concat() + &saving_text::has_stopped(saved)
}

/// The line of the question before an account goes.
pub(crate) fn stops_with_account(names: &[String], saved: &[ImportKind]) -> String {
    let sentences: Vec<String> = (names.iter())
        .map(|name| {
            format!(" Bringing in {name} stops. What is in stays, and the file isn't changed.")
        })
        .collect();
    sentences.concat() + &saving_text::stops(saved)
}

// ----- IMAP is off -----

pub(crate) const NOT_LET_IN: &str = "Microsoft doesn't let my-mail bring in old mail yet";
pub(crate) const USUALLY: &str = "This is usually because IMAP is switched off.";
pub(crate) const NOTHING_YET: &str = "Nothing has been brought in yet.";
pub(crate) const OUTLOOK_COM: &str = "Outlook.com takes old mail only by IMAP, and that is off until you switch it on. You do this once, on Outlook.com's own page.";
pub(crate) const COMPANY: &str = "Microsoft takes old mail only by IMAP, and your mailbox doesn't let my-mail in that way. Only an administrator can change this. Your mail in my-mail works as before.";
pub(crate) const STILL_NOT: &str = "Outlook.com still doesn't let my-mail in";
pub(crate) const STILL_NOT_MORE: &str = "Look whether the switch is on and saved. If it is, try again later. If you can't find the switch, choose another account for the old mail.";
pub(crate) const SWITCH_OFF: &str = "my-mail needs IMAP at Outlook.com only for bringing old mail in and taking it out again. If you want neither any more and no other program uses it, you can switch it off.";

/// "9,204 of 48,210 messages are in. The rest waits."
pub(crate) fn rest_waits(mail: &Part<'_>) -> String {
    let there = is_in(mail.result);
    format!(
        "{} of {} {} in.{} The rest waits.",
        number(there),
        messages(mail.chosen),
        if there == 1 { "is" } else { "are" },
        not_in(&[*mail])
    )
}

/// What the user sends to whoever runs the company's mail.
pub(crate) fn to_it(address: &str) -> String {
    format!(
        "Hello, I would like to bring old mail into my mailbox {address} with my-mail, a free and open-source mail client. It needs IMAP for \
         that. Could you switch it on for my mailbox? In the Exchange admin center: Recipients, Mailboxes, my mailbox, General, Manage email \
         apps settings, IMAP. If it is on there already, security defaults may be blocking it. my-mail signs in with Microsoft's own sign-in \
         and doesn't see my password. Thank you."
    )
}

/// A step of the way at Outlook.com: its words with what is pressed there, and the line under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) words: Vec<(&'static str, bool)>,
    pub(crate) more: String,
    pub(crate) opens: bool,
}

pub(crate) fn steps(address: &str) -> Vec<Step> {
    vec![
        Step {
            words: vec![
                ("Open Outlook.com's page", false),
                ("“Forwarding and IMAP”", true),
            ],
            more: format!(
                "Sign in as {address} if it asks. You also find the page under Settings, Mail, Forwarding and IMAP."
            ),
            opens: true,
        },
        Step {
            words: vec![
                ("Under", false),
                ("“POP and IMAP”,", true),
                ("switch on", false),
                ("“Let devices and apps use IMAP”", true),
            ],
            more: "POP can stay off.".to_owned(),
            opens: false,
        },
        Step {
            words: vec![
                ("Press", false),
                ("Save", true),
                ("there, then come back and press", false),
                ("Try again", true),
            ],
            more: String::new(),
            opens: false,
        },
    ]
}

/// "about 2 hours left", "about 97 days left"; nothing when nobody can say.
pub(crate) fn left(left: std::time::Duration) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    let seconds = left.as_secs();
    let (count, one) = if seconds >= 2 * DAY {
        (seconds.div_ceil(DAY), "day")
    } else if seconds >= HOUR + HOUR / 2 {
        ((seconds + HOUR / 2) / HOUR, "hour")
    } else {
        (seconds.div_ceil(MINUTE).max(1), "minute")
    };
    let end = if count == 1 { "" } else { "s" };
    format!("about {} {one}{end} left", number(count))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn numbers_are_grouped() {
        for (count, words) in [
            (0, "0"),
            (999, "999"),
            (1_310, "1,310"),
            (48_210, "48,210"),
            (1_234_567, "1,234,567"),
        ] {
            assert_eq!(number(count), words);
        }
        assert_eq!(
            (messages(1), messages(0)),
            ("1 message".to_owned(), "0 messages".to_owned())
        );
    }

    #[test]
    fn a_strangers_name_is_plain_and_short() {
        assert_eq!(shown("old\nmail\u{202e}.pst"), "old mail.pst");
        for end in ['\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'] {
            assert_eq!(
                shown(&format!("old{end}mail.pst")),
                "old mail.pst",
                "{end:?}"
            );
        }
        let long = shown(&format!("{}.mbox", "a".repeat(300)));
        assert_eq!(long.chars().count(), LONGEST_NAME);
        assert!(long.contains('…') && long.ends_with("a.mbox"));
    }

    #[test]
    fn only_what_is_true_is_said_of_the_way() {
        const GB: u64 = 1 << 30;
        assert_eq!(
            going(6 * GB, "Microsoft", Some(31 * GB)),
            "6 GB go to Microsoft. That takes hours, and room in your account: 31 GB are free."
        );
        assert_eq!(
            going(6 * GB, "Microsoft", None),
            "6 GB go to Microsoft. That takes hours."
        );
        assert_eq!(going(1 << 20, "Google", None), "1 MB go to Google.");
        assert_eq!(
            going(1 << 20, "Google", Some(GB)),
            "1 MB go to Google. That takes room in your account: 1 GB are free."
        );
        let [title, more] = days(100, 46 * GB, "Google", 450_000_000);
        assert_eq!(title, "This takes about 100 days");
        assert!(
            more.starts_with(
                "46 GB go to Google, and my-mail can bring in about 450 MB a day there."
            )
        );
    }

    fn part<'a>(kind: ImportKind, result: &'a ImportResult, place: &'a str) -> Part<'a> {
        Part {
            kind,
            chosen: result.there + result.failed,
            result,
            place: Some(place),
            unsure: ImportUnsure::default(),
            stays: None,
        }
    }

    fn there(there: u64) -> ImportResult {
        ImportResult {
            there,
            ..ImportResult::default()
        }
    }

    #[test]
    fn kinds_are_counted_together() {
        let all = [
            (ImportKind::Mail, 48_210),
            (ImportKind::Calendar, 1),
            (ImportKind::Contacts, 312),
        ];
        assert_eq!(
            all_counted(&all, " and "),
            "48,210 messages, 1 event and 312 contacts"
        );
        assert_eq!(all_counted(&all[1..], ", "), "1 event, 312 contacts");
        let none = [(ImportKind::Calendar, 0), (ImportKind::Contacts, 0)];
        assert_eq!(all_counted(&none, ", "), "0 events");
        assert_eq!(all_counted(&[], ", "), "");
    }

    #[test]
    fn a_name_is_only_pointed_at_where_it_stands() {
        let into = |kind, folder| goes_into(kind, folder, "Imported from old-mail").text;
        let own = Some("Imported from old-mail");
        assert_eq!(
            into(ImportKind::Mail, own),
            "Mail into the folder “Imported from old-mail”"
        );
        assert_eq!(
            [
                into(ImportKind::Calendar, own),
                into(ImportKind::Contacts, own)
            ],
            [
                "Events into a new calendar of that name",
                "Contacts into a new group of that name"
            ]
        );
        for folder in [None, Some("Inbox")] {
            assert_eq!(
                [
                    into(ImportKind::Calendar, folder),
                    into(ImportKind::Contacts, folder)
                ],
                [
                    "Events into the calendar “Imported from old-mail”",
                    "Contacts into the group “Imported from old-mail”"
                ]
            );
        }
    }

    #[test]
    fn what_stays_is_counted_by_its_reason() {
        let of = |removed, unnamed, changed| ImportResult {
            there: 20,
            removed,
            unnamed,
            changed,
            ..ImportResult::default()
        };
        let words = |result: ImportResult| {
            super::removed("24 December", &[part(ImportKind::Mail, &result, "")])
        };
        assert_eq!(words(of(20, 0, 0)), "Removed on 24 December");
        assert_eq!(
            words(of(8, 5, 0)),
            "Removed on 24 December · 12 messages stay: you moved 7, and my-mail isn't sure that 5 came from this file"
        );
        assert_eq!(
            words(of(13, 0, 0)),
            "Removed on 24 December · 7 messages stay: you moved 7"
        );
        assert_eq!(
            words(of(19, 1, 0)),
            "Removed on 24 December · 1 message stays: my-mail isn't sure that 1 came from this file"
        );
        assert_eq!(
            words(of(5, 5, 3)),
            "Removed on 24 December · 15 messages stay: you moved 7, you changed or answered 3, and my-mail isn't sure that 5 came from this file"
        );
        assert_eq!(
            words(of(10, 0, 3)),
            "Removed on 24 December · 10 messages stay: you moved 7, and you changed or answered 3"
        );
        assert_eq!(
            words(of(19, 0, 1)),
            "Removed on 24 December · 1 message stays: you changed or answered it"
        );
        assert_eq!(
            super::removed(
                "24 December",
                &[part(ImportKind::Calendar, &of(18, 0, 2), "")]
            ),
            "Removed on 24 December · 2 events stay: you changed them"
        );
        assert_eq!(
            super::removed(
                "24 December",
                &[
                    part(ImportKind::Mail, &of(20, 0, 0), ""),
                    part(ImportKind::Calendar, &of(18, 0, 0), ""),
                    part(ImportKind::Contacts, &of(19, 1, 0), "")
                ]
            ),
            "Removed on 24 December · 2 events stay · 1 contact stays: my-mail isn't sure that 1 came from this file"
        );
    }

    #[test]
    fn a_calendar_or_a_group_that_stays_is_named_with_its_reason() {
        let of = |left: u64, changed| ImportResult {
            there: 20,
            removed: 20 - left,
            changed,
            ..ImportResult::default()
        };
        let words = |kind, result: &ImportResult, stays| {
            let part = Part {
                stays,
                ..part(kind, result, "Imported from club")
            };
            super::removed("24 December", &[part])
        };
        let (events, people) = (ImportKind::Calendar, ImportKind::Contacts);
        let (in_use, not_deleted) = (Some(ImportStays::InUse), Some(ImportStays::NotDeleted));
        assert_eq!(words(events, &of(0, 0), None), "Removed on 24 December");
        assert_eq!(
            words(events, &of(0, 0), in_use),
            "Removed on 24 December · the calendar “Imported from club” stays: something of yours is in it"
        );
        assert_eq!(
            words(people, &of(0, 0), in_use),
            "Removed on 24 December · the group “Imported from club” stays: somebody of yours is in it"
        );
        // What came in and stays is reason enough.
        assert_eq!(
            words(events, &of(2, 2), in_use),
            "Removed on 24 December · 2 events stay: you changed them · the calendar “Imported from club” stays with them"
        );
        assert_eq!(
            words(people, &of(1, 1), in_use),
            "Removed on 24 December · 1 contact stays: you changed it · the group “Imported from club” stays with it"
        );
        for left in [0, 2] {
            assert!(words(events, &of(left, left), not_deleted).ends_with(
                " · the calendar “Imported from club” may still be there: my-mail couldn't delete it"
            ));
        }
        // The name is made of the file's, which can be a stranger's.
        let result = of(0, 0);
        let part = Part {
            stays: in_use,
            ..part(events, &result, "Im\u{202e}ported\nhere")
        };
        let said = super::removed("24 December", &[part]);
        assert!(!said.contains(['\u{202e}', '\n']), "{said:?}");
        // Mail has a folder of its own to open.
        assert_eq!(
            words(ImportKind::Mail, &of(0, 0), in_use),
            "Removed on 24 December"
        );
    }

    #[test]
    fn the_question_counts_what_goes_and_what_stays() {
        let mail = |count, unnamed| ImportResult {
            there: count + unnamed,
            unnamed,
            ..ImportResult::default()
        };
        let removal = |count, file: &str, account, bin, unnamed| {
            let result = mail(count, unnamed);
            super::removal(&[part(ImportKind::Mail, &result, "")], file, account, bin)
        };
        assert_eq!(
            removal(48_210, "old-mail.mbox", "Personal", None, 5),
            "48,210 messages from old-mail.mbox are deleted in Personal for good. Your file isn't changed. What you moved, flagged, \
             answered, forwarded or put into a category stays. 5 messages stay, as my-mail isn't sure that they came from this file."
        );
        assert!(
            removal(1, "a.eml", "Work", None, 1)
                .contains("1 message from a.eml is deleted in Work")
        );
        assert!(!removal(2, "a.mbox", "Work", None, 0).contains("isn't sure"));
        assert!(
            removal(2, "a.mbox", "Home", Some("Bin"), 0)
                .starts_with("2 messages from a.mbox go to Bin in Home.")
        );
        let (two, three) = (mail(2, 0), mail(3, 1));
        let parts = [
            part(ImportKind::Mail, &two, ""),
            part(ImportKind::Calendar, &three, ""),
        ];
        assert_eq!(
            super::removal(&parts, "a.pst", "Work", None),
            "2 messages and 3 events from a.pst are deleted in Work for good. Your file isn't changed. What you moved, flagged, \
             answered, forwarded or put into a category stays. Events you changed stay. 1 event stays, as my-mail isn't sure that it came from this file."
        );
        assert!(
            super::removal(&parts, "a.pst", "Home", Some("Bin")).starts_with(
                "2 messages from a.pst go to Bin in Home. 3 events from a.pst are deleted in Home for good."
            )
        );
        assert!(!super::removal(&parts[1..], "a.ics", "Home", Some("Bin")).contains("you moved"));
        let things = [
            part(ImportKind::Calendar, &two, ""),
            part(ImportKind::Contacts, &two, ""),
        ];
        assert_eq!(
            super::removal(&things, "a.zip", "Home", Some("Bin")),
            "2 events and 2 contacts from a.zip are deleted in Home for good. Your file isn't changed. Events and contacts you changed \
             stay."
        );
        assert!(
            super::removal(&things[1..], "a.vcf", "Home", None)
                .ends_with("Contacts you changed stay.")
        );
    }

    #[test]
    fn the_result_has_a_line_for_each_thing() {
        let numbers = ImportResult {
            there: 48_210,
            already: 312,
            failed: 20,
            unsure: 5,
            ..ImportResult::default()
        };
        let tally = Tally {
            damaged: 14,
            slow: 3,
            labels: 3_120,
            twice: 2,
        };
        let parts = [part(ImportKind::Mail, &numbers, "Imported from old-mail")];
        let lines = result(&parts, "Work", tally, "Google");
        let said: Vec<_> = lines
            .iter()
            .map(|line| (line.sign, line.text.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                (
                    "check",
                    "48,210 messages are in Work, under “Imported from old-mail”."
                ),
                ("info", "312 were there already and were left out."),
                (
                    "tag",
                    "3,120 had more than one label. They are in the folder of the first one."
                ),
                (
                    "info",
                    "2 are in twice, because Google showed the first ones too late."
                ),
                (
                    "warning",
                    "14 couldn't be read. The file is damaged at these places."
                ),
                ("warning", "3 didn't come in."),
                (
                    "info",
                    "3 didn't come in. The connection was too slow for them."
                ),
                ("warning", "my-mail isn't sure whether 5 messages arrived."),
            ]
        );
        let one = there(1);
        let one = result(
            &[part(ImportKind::Mail, &one, "")],
            "Work",
            Tally::default(),
            "Google",
        );
        assert_eq!(one[0].text, "1 message is in Work.");
    }

    #[test]
    fn events_and_contacts_have_their_own_lines() {
        let (none, events, contacts) = (there(0), there(1_204), there(312));
        let own = |parts: &[Part<'_>]| {
            let lines = result(parts, "Work", Tally::default(), "Microsoft");
            (lines.into_iter().map(|line| (line.sign, line.text))).collect::<Vec<_>>()
        };
        assert_eq!(
            own(&[
                part(ImportKind::Mail, &none, "Imported from old-mail"),
                part(ImportKind::Calendar, &events, "Imported from old-mail"),
                part(ImportKind::Contacts, &contacts, "")
            ]),
            [
                (
                    "check",
                    "1,204 events are in Work, under “Imported from old-mail”.".to_owned()
                ),
                ("check", "312 contacts are in Work.".to_owned())
            ]
        );
        assert_eq!(
            own(&[
                part(ImportKind::Calendar, &none, ""),
                part(ImportKind::Contacts, &none, "")
            ]),
            [("info", "0 events are in Work.".to_owned())]
        );
    }

    #[test]
    fn only_mail_is_dropped_on_a_folder() {
        let files = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert!(can_drop(&files(&["/a/x.eml", "/a/y.MBOX"])));
        assert!(!can_drop(&files(&["/a/x.eml", "/a/y.png"])) && !can_drop(&[]));
        assert_eq!(
            drop_text(&files(&["a.eml", "b.EML", "c.eml"]), "Travel"),
            "Bring 3 messages into Travel"
        );
        assert_eq!(drop_text(&files(&["a.mbox"]), "Travel"), "");
    }

    #[test]
    fn time_left_is_said_roughly() {
        for (seconds, words) in [
            (20, "about 1 minute left"),
            (600, "about 10 minutes left"),
            (7_300, "about 2 hours left"),
            (97 * 86_400, "about 97 days left"),
        ] {
            assert_eq!(left(Duration::from_secs(seconds)), words);
        }
    }

    #[test]
    fn every_meaning_has_its_words() {
        let mut words: Vec<_> = MEANINGS.iter().map(|one| means(*one)).collect();
        words.sort_unstable();
        words.dedup();
        assert_eq!(words.len(), MEANINGS.len());
        assert!(MEANINGS.iter().all(|one| means_does(*one).ends_with('.')));
    }

    #[test]
    fn what_can_not_be_opened_says_why() {
        assert_eq!(
            refused(ImportRefusal::Empty, "old-calendar.pst").1,
            "old-calendar.pst has no mail, events or contacts in it."
        );
        assert!(
            refused(ImportRefusal::Packed, "x").2,
            "a folder can be chosen instead"
        );
        assert_eq!(refused(ImportRefusal::Damaged, "x").0, "error");
    }

    #[test]
    fn each_reason_for_doubt_has_its_line_and_number() {
        let numbers = ImportResult {
            unsure: 11,
            ..ImportResult::default()
        };
        let mut mail = part(ImportKind::Mail, &numbers, "");
        mail.unsure = ImportUnsure {
            alike: 5,
            not_shown: 1,
            not_looked: 3,
        };
        let said = |part: &Part<'_>| -> Vec<(String, String)> {
            let lines = unsure_lines(part, "Work").into_iter();
            lines.map(|line| (line.text, line.more)).collect()
        };
        let own = |text: &str, more: &str| (text.to_owned(), more.to_owned());
        assert_eq!(
            said(&mail),
            [
                own(
                    "my-mail isn't sure whether 5 messages arrived.",
                    "Work has messages like them, but not exactly the same. They weren't sent again, so that nothing is in twice. Keep your file until you have looked."
                ),
                own(
                    "my-mail isn't sure whether 3 messages arrived.",
                    "They were sent, but Work didn't answer, and my-mail couldn't look for them afterwards. They weren't sent again, so that nothing is in twice. Keep your file until you have looked."
                ),
                own(
                    "my-mail isn't sure whether 1 message arrived.",
                    "It was sent, but Work didn't answer and doesn't show it. It wasn't sent again, so that nothing is in twice. Keep your file until you have looked."
                ),
                own(
                    "my-mail isn't sure whether 2 messages arrived.",
                    "Keep your file until you have looked."
                ),
            ]
        );
        mail.unsure.alike = 40;
        assert_eq!(said(&mail).len(), 1, "never more than there are");
    }
}
