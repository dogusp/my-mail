//! The words of writing and sending (DESIGN §3.2, §3.8): how a draft is kept, what stops it, what the
//! toasts and the outbox say. Names, addresses, subjects and file names are untrusted: a line composed
//! here has no control characters and nothing that turns text around. Plain Rust, tested without Qt.

use my_mail_core::calendar::Answer;
use my_mail_core::writing::{
    AboutMeeting, FailureReason, Field, FileFault, FileProgress, FileRow, HiddenFate, HiddenIn,
    MailTask, MeetingMailKind, Notice, OutboxMessage, OutboxState, OutboxTask, Question,
    RecipientEntry, SaveState, SendBlocker,
};
use my_mail_core::{
    EmailAddress, InvitationAnswer, Mailbox, Problem, ProblemReason, Recipient, SafeFileName,
};

use super::calendar_change_text::{self, Doing};
use super::draft_protection_view::{first_names, some};
use super::mail_data::inside;
use super::message_text::{first_name, letters};
use super::reading_text::{clean, quoted, reason, size};
use super::when::Calendar;

/// How much of a subject a sentence holds: "Re: Deploy window moved to…".
const SHORT: usize = 30;

/// How a mail is kept, in the bar of its window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Saved {
    pub(crate) state: &'static str,
    pub(crate) text: String,
    pub(crate) short: String,
}

impl Saved {
    fn new(state: &'static str, text: &str, short: &str) -> Self {
        Self {
            state,
            text: text.to_owned(),
            short: short.to_owned(),
        }
    }
}

pub(crate) fn saved(save: &SaveState, calendar: &Calendar) -> Saved {
    match save {
        SaveState::Nothing => Saved::default(),
        SaveState::Saving => Saved::new("saving", "Saving…", "Saving…"),
        SaveState::Saved {
            at,
            uploading,
            held,
        } => {
            let time = calendar.time(*at);
            let more = match uploading {
                0 => waiting_for_answer(*held)
                    .unwrap_or_else(|| "also in Outlook on your phone".to_owned()),
                1 => "1 file still uploading".to_owned(),
                files => format!("{files} files still uploading"),
            };
            Saved::new(
                "saved",
                &format!("Draft saved {time} · {more}"),
                &format!("Saved {time}"),
            )
        }
        SaveState::SavedThere { at, held } => {
            let time = calendar.time(*at);
            let more = waiting_for_answer(*held);
            let more = more.map_or_else(String::new, |more| format!(" · {more}"));
            Saved::new(
                "saved",
                &format!("Draft saved {time}{more}"),
                &format!("Saved {time}"),
            )
        }
        SaveState::Here { .. } => {
            Saved::new("local", "Saved on this computer", "Saved on this computer")
        }
        SaveState::Local { .. } => Saved::new(
            "local",
            "Saved on this computer · syncs when you're back online",
            "Saved on this computer",
        ),
        SaveState::Warning(_) => Saved::new(
            "warning",
            "Couldn't save the draft online · kept on this computer",
            "Kept on this computer",
        ),
        SaveState::Error(_) => Saved::new("error", "Couldn't save", "Couldn't save"),
        SaveState::TooLong => Saved::new(
            "error",
            "Couldn't save · the text is too long for a message",
            "The text is too long",
        ),
    }
}

/// The files that aren't in the saved draft yet, as the bar about their Bcc isn't answered. `None` for none.
fn waiting_for_answer(files: usize) -> Option<String> {
    match files {
        0 => None,
        1 => Some("1 file waits for your answer".to_owned()),
        files => Some(format!("{files} files wait for your answer")),
    }
}

/// What is said in the place of the save state while the mail waits for files that are being copied, to be
/// sent or closed.
pub(crate) fn waits(copying: &[SafeFileName], sends: bool) -> Saved {
    let are = if copying.len() == 1 { "is" } else { "are" };
    let (does, short) = if sends {
        ("Will send", "Waiting to send")
    } else {
        ("Will close", "Waiting to close")
    };
    let text = format!("{does} when {} {are} attached", files(copying));
    Saved::new("waiting", &text, short)
}

/// The name a field goes by in QML.
pub(crate) fn field_name(field: Field) -> &'static str {
    match field {
        Field::To => "to",
        Field::Cc => "cc",
        Field::Bcc => "bcc",
    }
}

pub(crate) fn field(name: &str) -> Option<Field> {
    match name {
        "to" => Some(Field::To),
        "cc" => Some(Field::Cc),
        "bcc" => Some(Field::Bcc),
        _ => None,
    }
}

/// What stops the sending: at a field, or for the bar above the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stop {
    Field(Field, String),
    /// A file that has to go first; its number.
    File(i64, String),
    Said(String),
}

/// What stops the sending. `whose` is as in [`reason`].
pub(crate) fn stop(
    blocker: &SendBlocker,
    entry: impl Fn(Field, usize) -> Option<String>,
    files: &[FileRow],
    whose: &str,
) -> Stop {
    match blocker {
        SendBlocker::NoRecipient => {
            Stop::Field(Field::To, "Add at least one recipient.".to_owned())
        }
        SendBlocker::InvalidRecipient { field, index } => {
            let text = entry(*field, *index).map_or_else(
                || "Fix or remove what isn't a full address.".to_owned(),
                |text| format!("Fix or remove “{}”. It isn't a full address.", clean(&text)),
            );
            Stop::Field(*field, text)
        }
        SendBlocker::TooManyRecipients { count } => Stop::Field(
            Field::To,
            format!("{count} people are too many for one message. Send it in parts."),
        ),
        SendBlocker::File { file } => {
            let name = files
                .iter()
                .find(|row| row.id == *file)
                .map_or("A file", |row| row.name.as_str());
            Stop::File(
                *file,
                format!(
                    "{} isn't in the message. Try it again, or send without it.",
                    clean(name)
                ),
            )
        }
        SendBlocker::TooLong => Stop::Said(
            "The text is too long for a message. Shorten it, or attach it as a file.".to_owned(),
        ),
        SendBlocker::NotKept(problem) => Stop::Said(format!(
            "my-mail couldn't put this message in the Outbox. {}",
            reason(problem.reason, whose)
        )),
        _ => Stop::Said("This message can't be sent as it is.".to_owned()),
    }
}

/// A question before the sending: its kind, its words and its button.
pub(crate) fn question(question: Question) -> (&'static str, &'static str, &'static str) {
    match question {
        Question::Files => ("files", "Did you mean to attach a file?", "Attach…"),
        Question::Subject => ("subject", "This message has no subject.", "Add a subject"),
        Question::Both => (
            "both",
            "Did you mean to attach a file? The message has no subject either.",
            "Attach…",
        ),
    }
}

/// "Reply only to Priya".
pub(crate) fn only_to(sender: Option<&Recipient>) -> String {
    match sender {
        Some(sender) => format!("Reply only to {}", clean(first_name(&mailbox(sender)))),
        None => "Reply only to the sender".to_owned(),
    }
}

/// What is lost when a mail that can be kept nowhere is closed. `whose` is as in [`reason`].
pub(crate) fn lost(problem: &Problem, whose: &str) -> String {
    match problem.reason {
        ProblemReason::Storage | ProblemReason::Offline => format!(
            "This computer can't store it and {} can't be reached, so closing now loses the text.",
            inside(whose)
        ),
        _ => "It can be kept neither on this computer nor online, so closing now loses the text."
            .to_owned(),
    }
}

/// "On Tuesday 15 December 2026, 09:42, Tom Becker wrote:".
pub(crate) fn quote_intro(
    from: &str,
    at: Option<my_mail_core::Timestamp>,
    calendar: &Calendar,
) -> String {
    let from = clean(from);
    match (at, from.is_empty()) {
        (Some(at), false) => format!("On {}, {from} wrote:", calendar.full(at)),
        (Some(at), true) => format!("On {}:", calendar.full(at)),
        (None, false) => format!("{from} wrote:"),
        (None, true) => String::new(),
    }
}

// ----- People in the Bcc of an attached message -----

/// The bar that asks what becomes of them (DESIGN §3.2). Nobody to ask about: all of it is empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HiddenBar {
    /// "Not sent yet.", once Send was stopped.
    pub(crate) lead: &'static str,
    /// "offer.eml names", what leads to who they are, and "in Bcc.".
    pub(crate) before: String,
    pub(crate) who: String,
    pub(crate) after: &'static str,
    /// What that means.
    pub(crate) text: &'static str,
    /// The buttons that there are.
    pub(crate) take: &'static str,
    pub(crate) leave: &'static str,
    pub(crate) remove: &'static str,
}

/// The files the bar is about: those that aren't signed, and when there are none, those that are.
pub(crate) fn asked_about(files: &[FileRow]) -> (Vec<&FileRow>, bool) {
    let that = |wanted: HiddenFate| -> Vec<&FileRow> {
        let is_it = |file: &&FileRow| file.hidden.is_some_and(|hidden| hidden.fate == wanted);
        files.iter().filter(is_it).collect()
    };
    let asked = that(HiddenFate::Asks);
    if asked.is_empty() {
        (that(HiddenFate::AsksSigned), true)
    } else {
        (asked, false)
    }
}

pub(crate) fn hidden_bar(files: &[FileRow], is_stopped: bool) -> HiddenBar {
    let (asked, is_signed) = asked_about(files);
    let still = if is_stopped { " still" } else { "" };
    let (before, who, is_one_person) = match &asked[..] {
        [] => return HiddenBar::default(),
        [file] => {
            let count = file.hidden.map_or(1, |hidden| hidden.count as usize);
            let name = clean(file.name.as_str());
            (format!("{name}{still} names"), so_many(count), count == 1)
        }
        several => {
            let files = format!("{} files{still} name", several.len());
            (files, "people".to_owned(), false)
        }
    };
    let text = match (is_signed, is_stopped) {
        (true, _) if asked.len() > 1 => {
            "They are signed, so nobody can be taken out without breaking the signatures."
        }
        (true, _) if is_one_person => {
            "It is signed, so the address can't be taken out without breaking the signature."
        }
        (true, _) => "It is signed, so they can't be taken out without breaking the signature.",
        (false, true) => "",
        (false, false) if is_one_person => "Whoever gets this mail could read the address.",
        (false, false) => "Whoever gets this mail could read their addresses.",
    };
    HiddenBar {
        lead: if is_stopped { "Not sent yet." } else { "" },
        before,
        who,
        after: "in Bcc.",
        text,
        take: match (is_signed, is_stopped) {
            (true, _) => "",
            (false, true) => "Take them out and send",
            (false, false) => "Take them out",
        },
        leave: match (is_stopped, asked.len()) {
            (true, 1) => "Send as it is",
            (true, _) => "Send as they are",
            (false, _) => "Leave them in",
        },
        remove: match (is_signed, asked.len()) {
            (false, _) => "",
            (true, 1) => "Remove the file",
            (true, _) => "Remove the files",
        },
    }
}

/// "In the Bcc of offer.eml", and who that is: a name with an address, or the one there is.
pub(crate) fn hidden_people(file: &HiddenIn) -> (String, Vec<(String, String)>) {
    let who = |person: &Mailbox| {
        let label = clean(person.label());
        let address = clean(person.address.as_str());
        if label == address {
            (label, String::new())
        } else {
            (label, address)
        }
    };
    (
        format!("In the Bcc of {}", clean(file.name.as_str())),
        file.people.iter().map(who).collect(),
    )
}

pub(crate) const fn taken_out(files: usize) -> &'static str {
    if files == 1 {
        "Took Bcc out of the copy you send. The file on your computer is unchanged."
    } else {
        "Took Bcc out of the copies you send. The files on your computer are unchanged."
    }
}

fn so_many(count: usize) -> String {
    if count == 1 {
        "1 person".to_owned()
    } else {
        format!("{count} people")
    }
}

// ----- Files -----

/// A card of the tray.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Card {
    pub(crate) name: String,
    pub(crate) note: String,
    pub(crate) short_note: String,
    pub(crate) status: &'static str,
    pub(crate) progress: f64,
}

/// How much of `total` is `done`, 0 to 1.
#[allow(clippy::cast_precision_loss)] // a bar is a few hundred pixels long
pub(crate) fn part(done: u64, total: u64) -> f64 {
    if total == 0 {
        return 0.0;
    }
    (done as f64 / total as f64).clamp(0.0, 1.0)
}

/// Whole percent, never 100 before it is done.
pub(crate) fn percent(done: u64, total: u64) -> u64 {
    if total == 0 {
        return 0;
    }
    u64::try_from(u128::from(done) * 100 / u128::from(total))
        .unwrap_or(99)
        .min(99)
}

pub(crate) fn card(file: &FileRow) -> Card {
    let whole = size(file.size);
    let card = |status, progress, note: String, short_note: String| Card {
        name: clean(file.name.as_str()),
        note,
        short_note,
        status,
        progress,
    };
    match &file.progress {
        // That it waits for the answer is said where the draft is said to be saved.
        FileProgress::Ready | FileProgress::Held => match file.hidden {
            None => card("ready", 1.0, whole.clone(), whole),
            Some(hidden) => {
                let bcc = match hidden.fate {
                    HiddenFate::TakenOut => "without Bcc".to_owned(),
                    _ => format!("names {} in Bcc", so_many(hidden.count as usize)),
                };
                let short = format!("{whole} · {bcc}");
                card("ready", 1.0, format!("A message · {short}"), short)
            }
        },
        FileProgress::Waiting => card(
            "uploading",
            0.0,
            format!("{whole} · waiting to upload"),
            "waiting to upload".to_owned(),
        ),
        FileProgress::Uploading { sent } => {
            let done = format!("uploading, {}%", percent(*sent, file.size));
            card(
                "uploading",
                part(*sent, file.size),
                format!("{whole} · {done}"),
                done,
            )
        }
        FileProgress::Refused { limit } => {
            let note = format!("{whole} · the limit is {}", size(*limit));
            card("refused", 0.0, note.clone(), note)
        }
        FileProgress::Failed(fault) => {
            let note = match fault {
                FileFault::Unreadable | FileFault::Damaged => "Couldn't read this file.",
                FileFault::DiskFull => "This computer has no room for it.",
                FileFault::TooLarge => "Too large for this account.",
                FileFault::Gone => "It isn't in the mailbox any more.",
                FileFault::CutOff => "This wasn't copied completely. Attach it again.",
                FileFault::Refused => "Couldn't upload.",
                _ => {
                    tracing::warn!("a file failed for a reason that has no words");
                    "Couldn't attach this file."
                }
            };
            // Trying the same again changes nothing about its size.
            let status = match fault {
                FileFault::TooLarge => "refused",
                _ => "failed",
            };
            card(status, 0.0, note.to_owned(), note.to_owned())
        }
    }
}

/// What screen readers hear when the files of a mail change from `before` to `now`, empty for nothing: the
/// files that came, and what is wrong with one. How far an upload is they find at its card.
pub(crate) fn spoken_files(before: &[(i64, Card)], now: &[(i64, Card)]) -> String {
    let is_wrong = |card: &Card| matches!(card.status, "failed" | "refused");
    // A file gets another number when its copy is made: then it is the one of that name that has gone.
    let mut gone: Vec<&(i64, Card)> = before
        .iter()
        .filter(|(id, _)| !now.iter().any(|(other, _)| other == id))
        .collect();
    let mut came = Vec::new();
    let mut said = Vec::new();
    for (id, card) in now {
        let same = before.iter().find(|(other, _)| other == id).or_else(|| {
            let place = gone.iter().position(|(_, old)| old.name == card.name)?;
            Some(gone.remove(place))
        });
        if is_wrong(card) {
            if same.is_none_or(|(_, old)| old.note != card.note) {
                said.push(format!("{}: {}", card.name, card.note));
            }
        } else if same.is_none() {
            came.push(&card.name);
        }
    }
    match &came[..] {
        [] => {}
        [one] => said.insert(0, format!("{one} attached")),
        several => said.insert(0, format!("{} files attached", several.len())),
    }
    said.join(". ")
}

/// "photos.zip", or "3 files".
fn files(names: &[SafeFileName]) -> String {
    match names {
        [] => "its files".to_owned(),
        [one] => clean(one.as_str()),
        several => format!("{} files", several.len()),
    }
}

// ----- People -----

/// A recipient as the list's own values, for initials and first names.
pub(crate) fn mailbox(person: &Recipient) -> Mailbox {
    Mailbox {
        name: person.name().clone(),
        address: person.address().into(),
    }
}

/// "Sam Lee, 2 more" and the letters of the first.
pub(crate) fn people(people: &[RecipientEntry]) -> (String, String) {
    let Some(first) = people.first() else {
        return ("(No recipients)".to_owned(), String::new());
    };
    let initials = first
        .recipient()
        .map_or_else(String::new, |person| letters(&mailbox(person)));
    let label = clean(first.label());
    match people.len() - 1 {
        0 => (label, initials),
        more => (format!("{label}, {more} more"), initials),
    }
}

/// "to Sam Lee, Aiko Kimura, Mara Lindqvist · Today 09:51".
pub(crate) fn sent_to(message: &OutboxMessage, calendar: &Calendar) -> String {
    const NAMES: usize = 5;
    let mut names: Vec<String> = message
        .people
        .iter()
        .take(NAMES)
        .map(|entry| clean(entry.label()))
        .collect();
    let more = message.people.len().saturating_sub(NAMES);
    if more > 0 {
        names.push(format!("{more} more"));
    }
    format!(
        "to {} · {}",
        names.join(", "),
        calendar.moment(message.queued_at)
    )
}

/// A person of a field as the entry's chip says it aloud.
pub(crate) fn spoken_entry(entry: &RecipientEntry) -> String {
    match entry {
        RecipientEntry::Valid(person) if person.name().is_empty() => {
            clean(person.address().as_str())
        }
        RecipientEntry::Valid(person) => {
            format!(
                "{}, {}",
                clean(person.label()),
                clean(person.address().as_str())
            )
        }
        RecipientEntry::Group(group) => format!(
            "{}, group of {}",
            clean(group.name().as_str()),
            group.people().len()
        ),
        RecipientEntry::Invalid(invalid) => {
            format!("{}. This isn't a valid address", clean(invalid.text()))
        }
    }
}

/// What stands on its chip: "Platform team · 11" for a group.
pub(crate) fn entry_label(entry: &RecipientEntry) -> String {
    match entry {
        RecipientEntry::Group(group) => format!(
            "{} · {}",
            clean(group.name().as_str()),
            group.people().len()
        ),
        entry => clean(entry.label()),
    }
}

/// An entry as text again, to be edited.
pub(crate) fn entry_text(entry: &RecipientEntry) -> String {
    match entry {
        RecipientEntry::Valid(_) | RecipientEntry::Group(_) => entry.to_string(),
        RecipientEntry::Invalid(invalid) => invalid.text().to_owned(),
    }
}

/// What matched, as `start` and length, in the order of the text and apart.
pub(crate) fn in_order(marks: &[(usize, usize)]) -> Vec<std::ops::Range<usize>> {
    let mut sorted = marks.to_vec();
    sorted.sort_unstable();
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::with_capacity(sorted.len());
    for (start, length) in sorted {
        let end = start + length;
        match ranges.last_mut() {
            Some(last) if start <= last.end => last.end = last.end.max(end),
            _ => ranges.push(start..end),
        }
    }
    ranges
}

// ----- Toasts -----

/// "“Re: Deploy window moved to…”", or "your message" without a subject.
pub(crate) fn named(subject: &str) -> String {
    let subject = clean(subject);
    if subject.is_empty() {
        return "your message".to_owned();
    }
    if subject.chars().count() <= SHORT {
        return format!("“{subject}”");
    }
    let cut: String = subject.chars().take(SHORT).collect();
    let whole_words = cut
        .rsplit_once(char::is_whitespace)
        .map_or(&*cut, |(words, _)| words);
    // One very long word is cut where it has to be.
    let kept = if whole_words.chars().count() * 2 < SHORT {
        &*cut
    } else {
        whole_words
    };
    format!("“{}…”", kept.trim_end())
}

/// What takes the mail of an account at Microsoft, which has no [`AtServer`].
pub(crate) const MICROSOFT: &str = "Microsoft";

/// Whether the words for it name who refused.
const fn is_refusal(reason: FailureReason) -> bool {
    matches!(
        reason,
        FailureReason::Refused | FailureReason::TriedTooOften | FailureReason::InternationalAddress
    )
}

/// Why a message was not sent, after "Couldn't send …: ".
fn why(reason: FailureReason, account: &str, place: &str) -> String {
    match reason {
        FailureReason::RecipientRefused => "one of its addresses was refused".to_owned(),
        FailureReason::TooLarge => format!("it is too large for {account}"),
        FailureReason::SendingNotAllowed => format!("{account} may not send mail now"),
        FailureReason::FromRefused => format!("{account} may not send from this address"),
        FailureReason::InternationalAddress => format!("{place} doesn't take one of its addresses"),
        FailureReason::AttachmentFailed => "a file couldn't be uploaded".to_owned(),
        FailureReason::FileDamaged => damaged(&[]),
        FailureReason::Refused => format!("{place} refused it"),
        FailureReason::TriedTooOften => format!("{place} didn't take it after many tries"),
        FailureReason::SentElsewhere => "it was already sent from another device".to_owned(),
        FailureReason::DeletedElsewhere => "it was deleted on another device".to_owned(),
        FailureReason::GoneFromServer => "its draft is no longer on the server".to_owned(),
        FailureReason::KeyringLocked => "your system's keyring is locked".to_owned(),
        FailureReason::NoKeyring => "no keyring is running".to_owned(),
        FailureReason::KeyLocked => "your key is locked".to_owned(),
        FailureReason::KeyUnusable => "your key can't be unlocked".to_owned(),
        FailureReason::KeyOver => "your key or certificate has ended".to_owned(),
        FailureReason::RecipientKey => {
            "someone this goes to can't get encrypted mail at the moment".to_owned()
        }
        FailureReason::NoEncryption => "encryption doesn't work on this computer".to_owned(),
        FailureReason::NotAsAgreed => "something unexpected went wrong".to_owned(),
        _ => {
            tracing::warn!("a message failed for a reason that has no words");
            "something unexpected went wrong".to_owned()
        }
    }
}

/// What is wrong with my-mail's copies of the files `names`; without one, of a file nobody knows.
fn damaged(names: &[SafeFileName]) -> String {
    match names {
        [] => "my-mail's copy of a file is damaged or gone".to_owned(),
        [one] => format!(
            "my-mail's copy of {} is damaged or gone",
            clean(one.as_str())
        ),
        several => format!(
            "my-mail's copies of {} files are damaged or gone",
            several.len()
        ),
    }
}

/// Why drafts were not thrown away from the list; `others` were. `whose` is as in [`reason`].
pub(crate) fn not_discarded(why: ProblemReason, others: bool, whose: &str) -> String {
    if others {
        return "Couldn't discard all of them.".to_owned();
    }
    let why = match why {
        // It waits in the outbox, or was sent or thrown away meanwhile.
        ProblemReason::NotFound => "It isn't a draft any more.".to_owned(),
        why => reason(why, whose),
    };
    format!("Couldn't discard the draft. {why}")
}

/// The cause, where the user can do something about it.
fn cause(why: ProblemReason) -> &'static str {
    match why {
        ProblemReason::Storage => ": the disk may be full",
        _ => "",
    }
}

/// What was not done with a message of the outbox, or with a draft that is in no window (`is_draft`), and
/// where it is now. `whose` is as in [`reason`].
pub(crate) fn not_answered(
    to: OutboxTask,
    why: ProblemReason,
    is_draft: bool,
    whose: &str,
) -> String {
    let (what, after) = match to {
        OutboxTask::UndoDiscard if is_draft => ("bring back the draft", "It stays discarded."),
        OutboxTask::UndoDiscard => ("bring back the message", "It stays deleted."),
        OutboxTask::DropOtherVersion => ("delete the other version", "Both are in Drafts."),
        OutboxTask::Text => {
            return format!(
                "Couldn't show the text of the message. {}",
                reason(why, whose)
            );
        }
        OutboxTask::DeleteUnsent => ("delete the message", STILL_THERE),
        OutboxTask::WasSent => ("remove the message", STILL_THERE),
        OutboxTask::CopyAgain => ("try the copy again", STILL_THERE),
        OutboxTask::SendAgain => ("send the message", STILL_THERE),
        OutboxTask::SendWithoutFiles => ("send the message without its files", STILL_THERE),
        OutboxTask::Look => ("look in Sent Items again", STILL_THERE),
        _ => return reason(why, whose),
    };
    let after = match why {
        // It is not what it was when the button was pressed, and may be gone.
        ProblemReason::NotFound if after == STILL_THERE => "The message has changed meanwhile.",
        _ => after,
    };
    format!("Couldn't {what}{}. {after}", cause(why))
}

/// A message that was deleted from the outbox while nobody knew whether it had been sent.
pub(crate) const SENT_THOUGH_DELETED: &str =
    "The message you deleted had been sent already. It is in Sent Items.";

const STILL_THERE: &str = "It is still in the Outbox.";

/// What was not done in a mail that is open. `whose` is as in [`reason`].
pub(crate) fn not_done(task: MailTask, why: ProblemReason, whose: &str) -> String {
    let (what, after) = match task {
        MailTask::SetAccount => ("change the account", " The message keeps the one it had."),
        MailTask::AttachPicture => ("add the picture", ""),
        MailTask::PictureAsFile => ("attach the picture as a file", ""),
        MailTask::RemoveFile => ("remove the file", " It is still attached."),
        MailTask::TryFileAgain => ("upload the file again", ""),
        MailTask::AlwaysEncrypt => ("change who you always encrypt to", ""),
        MailTask::TakeHiddenOut => ("take Bcc out", " The people are still in it."),
        MailTask::LeaveHiddenIn => ("keep your answer", " Please choose again."),
        MailTask::ShowHidden => ("show who is in Bcc", ""),
        _ => return reason(why, whose),
    };
    format!("Couldn't {what}{}.{after}", cause(why))
}

/// What a toast says about a message on its way. `place` is what takes its mail: [`MICROSOFT`], or [`AtServer::place`].
#[allow(clippy::too_many_lines, reason = "a table of sentences")]
pub(crate) fn notice(notice: &Notice, account: &str, place: &str) -> String {
    match notice {
        Notice::Sending {
            subject, left: 0, ..
        } => format!("Sending {}", named(subject)),
        Notice::Sending { subject, left, .. } => format!("Sending {} in {left} s", named(subject)),
        Notice::WaitsForFiles { files: names, .. } => {
            let are = if names.len() == 1 { "is" } else { "are" };
            format!("Will send when {} {are} uploaded", files(names))
        }
        Notice::WaitsForConnection { .. } | Notice::MeetingWaits { .. } => {
            "Will send when you're back online".to_owned()
        }
        Notice::Sent { .. } => "Sent".to_owned(),
        Notice::SentChanged { subject, .. } => format!(
            "{} was sent with a change made on another device. Sent Items has what was sent.",
            upper(&named(subject))
        ),
        Notice::Failed {
            subject,
            reason,
            files,
            missed,
            ..
        } => {
            let why = match reason {
                FailureReason::FileDamaged => damaged(files),
                reason => why(*reason, account, place),
            };
            if !missed.is_empty() {
                let why = match reason {
                    FailureReason::RecipientRefused => format!("{place} refused the address"),
                    _ => why,
                };
                return format!("{} didn't get {}: {why}.", short_of(missed), named(subject));
            }
            format!("Couldn't send {}: {why}.", named(subject))
        }
        Notice::Unsure { subject, .. } => {
            format!("my-mail isn't sure {} was sent.", named(subject))
        }
        Notice::MeetingSending { about, left, .. } => {
            let seconds = (*left > 0).then_some(*left);
            calendar_change_text::done(&doing(about), &about.title, about.to.len(), false, seconds)
        }
        Notice::MeetingFailed { about, reason, .. } => {
            let what = match about.kind {
                MeetingMailKind::Answer(_) => format!("your answer{}", quoted(&about.title)),
                _ => named(&about.title),
            };
            format!("Couldn't send {what}: {}.", why(*reason, account, place))
        }
        Notice::MeetingUnsure { about, .. } => {
            let title = quoted(&about.title);
            let what = match about.kind {
                MeetingMailKind::Answer(_) if title.is_empty() => "your answer".to_owned(),
                MeetingMailKind::Answer(_) => format!("your answer to{title}"),
                MeetingMailKind::Invitation => format!("the invitation{title}"),
                MeetingMailKind::Change if !title.is_empty() => format!("the change to{title}"),
                _ => named(&about.title),
            };
            format!("my-mail isn't sure {what} was sent.")
        }
        Notice::AlreadySent { subject, .. } => {
            format!(
                "{} was already sent from another device.",
                upper(&named(subject))
            )
        }
        Notice::DeletedElsewhere { subject, .. } => format!(
            "{} was deleted on another device, so it wasn't sent.",
            upper(&named(subject))
        ),
        // It was to be taken back, deleted or sent without its files.
        Notice::TooLate { .. } => "Too late: the message is on its way.".to_owned(),
        Notice::OtherNotDeleted { problem, .. } => format!(
            "Couldn't delete the other version. {} Both are in Drafts.",
            reason(problem.reason, &upper(place))
        ),
        Notice::ChangedElsewhere {
            subject,
            still_draft: false,
            ..
        } => format!(
            "{} was sent or changed on another device. What is written here is a draft of its own now.",
            upper(&named(subject))
        ),
        Notice::OtherKept {
            subject,
            was_sent: true,
            ..
        }
        | Notice::CopyKept {
            subject,
            was_sent: true,
            ..
        } => format!(
            "{} was sent from another device. It is in Sent Items.",
            upper(&named(subject))
        ),
        Notice::OtherKept { subject, .. } | Notice::CopyKept { subject, .. } => format!(
            "{} was changed on another device too. That version is still in Drafts.",
            upper(&named(subject))
        ),
        Notice::EarlierGone { subject, .. } => format!(
            "An earlier version of {} was sent or changed on another device. It may still be in Drafts.",
            named(subject)
        ),
        Notice::ChangedElsewhere { subject, .. } => format!(
            "{} was changed on another device too. Both versions are in Drafts.",
            upper(&named(subject))
        ),
        Notice::HeldBack { subject, .. } => {
            let what = if clean(subject).is_empty() {
                "A message".to_owned()
            } else {
                named(subject)
            };
            format!(
                "{what} wasn't sent: my-mail was closed before it knew whether to encrypt it. It is in Drafts."
            )
        }
        _ => String::new(),
    }
}

/// What a mail about a meeting does, for the words of the calendar's toasts (DESIGN §3.29).
fn doing(about: &AboutMeeting) -> Doing {
    match about.kind {
        MeetingMailKind::Answer(answer) => {
            let answer = match answer {
                InvitationAnswer::Accepted => Answer::Accepted,
                InvitationAnswer::Tentative => Answer::Tentative,
                InvitationAnswer::Declined => Answer::Declined,
            };
            let organiser = about.to.first().map(|who| clean(who.label()));
            Doing::Answer(answer, organiser.unwrap_or_default())
        }
        MeetingMailKind::Invitation => Doing::Make(String::new()),
        MeetingMailKind::Cancellation => Doing::Delete,
        _ => Doing::Change,
    }
}

pub(crate) fn upper(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

// ----- The outbox -----

/// What another device did is a state of its own, however it is told: it never offers what a message that
/// failed does.
fn told_apart(state: &OutboxState) -> &OutboxState {
    match state {
        OutboxState::Failed {
            reason: FailureReason::SentElsewhere,
            ..
        } => &OutboxState::AlreadySent,
        OutboxState::Failed {
            reason: FailureReason::DeletedElsewhere,
            ..
        } => &OutboxState::DeletedElsewhere,
        OutboxState::Failed {
            reason: FailureReason::GoneFromServer,
            ..
        } => &OutboxState::GoneFromServer,
        state => state,
    }
}

/// The icon and the words of a row's state.
pub(crate) fn outbox_state(
    state: &OutboxState,
    account: &str,
    calendar: &Calendar,
) -> (&'static str, String) {
    match told_apart(state) {
        OutboxState::PartlySent { missed, .. } => {
            ("failed", format!("{} didn't get it", short_of(missed)))
        }
        OutboxState::Unsure => ("unsure", "Not sure whether it was sent".to_owned()),
        OutboxState::NotSentAgain { .. } => ("unsure", "Couldn't send it again".to_owned()),
        OutboxState::AlreadySent => ("unsure", "Already sent from another device".to_owned()),
        OutboxState::CopyMissing => ("unsure", "Sent. The copy is missing.".to_owned()),
        OutboxState::DeletedElsewhere => {
            ("unsure", "Deleted on another device, not sent".to_owned())
        }
        OutboxState::GoneFromServer => {
            ("unsure", "This draft is no longer on the server".to_owned())
        }
        OutboxState::Failed { reason, files } => {
            if let Some(waits) = waits_for_key(*reason) {
                return ("sign-in", waits.0.to_owned());
            }
            let why = match reason {
                FailureReason::FileDamaged => damaged(files),
                FailureReason::TooLarge => format!("too large for {account}"),
                reason => why(*reason, account, MICROSOFT),
            };
            ("failed", format!("Couldn't send: {why}"))
        }
        OutboxState::SignIn => ("sign-in", format!("{account} needs you to sign in again")),
        OutboxState::Offline => ("offline", "Waiting for the connection".to_owned()),
        OutboxState::Files { sent, total } => (
            "files",
            format!("Waiting for its files, {}%", percent(*sent, *total)),
        ),
        OutboxState::Held => ("waiting", "Goes in a moment".to_owned()),
        OutboxState::Later { at } => ("waiting", format!("Tries again at {}", calendar.time(*at))),
        OutboxState::Sending => ("waiting", "Sending…".to_owned()),
        OutboxState::Checking => ("waiting", "Looking in Sent Items…".to_owned()),
        OutboxState::Waiting => ("waiting", "Waiting to be sent".to_owned()),
        _ => {
            tracing::warn!("a state of the outbox that has no words");
            ("waiting", "Not sent yet".to_owned())
        }
    }
}

/// Whose account a message of the outbox leaves from, where that changes the words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AtServer {
    /// What answers: "iCloud", or "the mail server".
    pub(crate) place: String,
    /// "iCloud needs a new password", or "Work needs you to sign in again".
    pub(crate) needs: String,
    /// It signs in with a password that my-mail keeps, not in the browser.
    pub(crate) has_password: bool,
    /// It is known to put a copy of everything it sends into Sent, so a mail that is not there was probably not sent.
    pub(crate) keeps_copy: bool,
}

/// [`outbox_state`] for an account at a mail server (DESIGN §3.35).
pub(crate) fn outbox_state_at(
    server: Option<&AtServer>,
    state: &OutboxState,
    account: &str,
    calendar: &Calendar,
) -> (&'static str, String) {
    let (kind, words) = outbox_state(state, account, calendar);
    let Some(server) = server else {
        return (kind, words);
    };
    let words = match told_apart(state) {
        OutboxState::Unsure => "We don't know if this was sent".to_owned(),
        OutboxState::Checking => "Finding out if this was sent…".to_owned(),
        OutboxState::SignIn => server.needs.clone(),
        OutboxState::Failed { reason, .. } if is_refusal(*reason) => {
            format!("Couldn't send: {}", why(*reason, account, &server.place))
        }
        _ => words,
    };
    (kind, words)
}

/// [`explained`] for an account at a mail server: looking in Sent may prove nothing there (DESIGN §3.35).
pub(crate) fn explained_at(
    server: Option<&AtServer>,
    state: &OutboxState,
    account: &str,
    calendar: &Calendar,
) -> Explained {
    let mut card = explained(state, account, calendar);
    let Some(AtServer {
        place,
        needs,
        has_password,
        keeps_copy,
    }) = server
    else {
        return card;
    };
    let broke = format!("The connection to {place} broke at the last moment. my-mail");
    match told_apart(state) {
        OutboxState::Unsure => {
            "We don't know if this was sent".clone_into(&mut card.title);
            card.text = if *keeps_copy {
                format!(
                    "{broke} did not find it in Sent, where {place} keeps a copy, so it was probably not sent. Sending \
                     again could still deliver it twice."
                )
            } else {
                format!(
                    "{broke} did not find it in Sent, but this server may not keep a copy. Sending again could deliver \
                     it twice."
                )
            };
            // Looking may prove nothing: no way stands out.
            card.has_primary = *keeps_copy;
            for (action, words) in &mut card.actions {
                if *action == "look" {
                    *words = "Look in Sent again";
                }
            }
        }
        OutboxState::NotSentAgain { .. } if *keeps_copy => {
            card.text = format!(
                "The first one may have been sent. my-mail did not find it in Sent, where {place} keeps a copy, so it \
                 was probably not sent. Sending again could still deliver it twice."
            );
        }
        OutboxState::Checking => {
            "Finding out if this was sent…".clone_into(&mut card.title);
            card.text = format!(
                "{broke} is looking in Sent; it does so for five minutes before it asks you."
            );
        }
        OutboxState::CopyMissing => {
            card.text = format!(
                "It was sent, but {place} didn't take the copy for Sent. This one is on this computer only."
            );
        }
        OutboxState::SignIn => {
            card.title.clone_from(needs);
            if *has_password {
                card.actions = vec![("sign-in", "Enter password")];
            }
        }
        OutboxState::Failed { reason, files } if is_refusal(*reason) => {
            card.text = not_sent(*reason, files, account, place);
        }
        OutboxState::PartlySent { .. } => card.text = partly_sent(state, account, place),
        OutboxState::Later { at } => {
            card.text = format!(
                "{} didn't take it yet. my-mail tries again at {}.",
                upper(place),
                calendar.time(*at)
            );
        }
        _ => {}
    }
    card
}

/// What the card above the chosen message says, how far its files are, and what can be done: each with
/// the words of its button.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Explained {
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) progress: f64,
    pub(crate) actions: Vec<(&'static str, &'static str)>,
    /// The words of "again" when it goes only to some: "Send to Paul again".
    pub(crate) again: Option<String>,
    /// The first of them is what my-mail advises.
    pub(crate) has_primary: bool,
}

impl Explained {
    /// What stands on its buttons.
    pub(crate) fn action_texts(&self) -> Vec<String> {
        let words = |(action, words): &(&'static str, &'static str)| match &self.again {
            Some(again) if *action == "again" => again.clone(),
            _ => (*words).to_owned(),
        };
        self.actions.iter().map(words).collect()
    }
}

/// Words with nothing on its way; the first button, if there is one, is what my-mail advises.
fn say(title: &str, text: &str, actions: &[(&'static str, &'static str)]) -> Explained {
    Explained {
        title: title.to_owned(),
        text: text.to_owned(),
        progress: -1.0,
        actions: actions.to_vec(),
        again: None,
        has_primary: !actions.is_empty(),
    }
}

#[allow(clippy::too_many_lines, reason = "one reason after the other")]
pub(crate) fn explained(state: &OutboxState, account: &str, calendar: &Calendar) -> Explained {
    if let OutboxState::Failed { reason, .. } = state
        && let Some(card) = protection_failed(*reason)
    {
        return card;
    }
    match told_apart(state) {
        OutboxState::Unsure => say(
            "my-mail isn't sure this was sent",
            "The connection broke while Microsoft was taking it, and it isn't in Sent Items. If it did go \
             out, sending it again delivers it twice.",
            &[
                ("look", "Look in Sent Items again"),
                ("again", "Send again"),
                ("sent", "It was sent, remove it"),
            ],
        ),
        OutboxState::NotSentAgain { reason } => refused_again(*reason),
        OutboxState::CopyMissing => say(
            "Sent. The copy is missing.",
            "It was sent, but the mail server didn't take the copy for Sent. This one is on this computer only.",
            &[("copy", "Try the copy again")],
        ),
        OutboxState::AlreadySent => say(
            "Already sent from another device",
            "It is in Sent Items, perhaps with another text. What is written here was not sent, so that \
             nobody gets it twice.",
            &[
                ("sent", "It was sent, remove it"),
                ("edit", "Edit as a new draft"),
            ],
        ),
        OutboxState::DeletedElsewhere => say(
            "Deleted on another device, not sent",
            "It was deleted there while it waited here. Nobody has received it.",
            &[("again", "Send anyway"), ("edit", "Edit and send")],
        ),
        OutboxState::GoneFromServer => say(
            "This draft is no longer on the server",
            "It may have been sent or deleted on another device. If it was sent, sending it here delivers it twice.",
            &[("again", "Send anyway"), ("edit", "Open as a draft")],
        ),
        // It can't be taken back, as somebody has it.
        OutboxState::PartlySent { missed, .. } => Explained {
            again: Some(match first_names(missed).as_slice() {
                [one] => format!("Send to {one} again"),
                _ => "Send to them again".to_owned(),
            }),
            ..say(
                &format!("{} didn't get it", short_of(missed)),
                &partly_sent(state, account, MICROSOFT),
                &[("again", "Try again")],
            )
        },
        OutboxState::Failed { reason, files } => say(
            "Couldn't send this message",
            &not_sent(*reason, files, account, MICROSOFT),
            &[("edit", "Edit and send"), ("again", "Try again")],
        ),
        OutboxState::SignIn => say(
            &format!("{account} needs you to sign in again"),
            "This message goes by itself after that.",
            &[("sign-in", "Sign in again")],
        ),
        OutboxState::Offline => say(
            "Waiting for the connection",
            "It goes by itself when you're back online, also after a restart.",
            &[],
        ),
        OutboxState::Files { sent, total } => Explained {
            progress: part(*sent, *total),
            // There is only a wait to cut short.
            has_primary: false,
            ..say(
                "Waiting for its files",
                &format!(
                    "{} of {} are up. The message goes when that is done.",
                    size(*sent),
                    size(*total)
                ),
                &[("without-file", "Send without the files")],
            )
        },
        OutboxState::Later { at } => say(
            "Waiting to be sent",
            &format!(
                "Microsoft didn't take it yet. my-mail tries again at {}.",
                calendar.time(*at)
            ),
            &[],
        ),
        OutboxState::Sending => say("Sending…", "It is on its way.", &[]),
        OutboxState::Checking => say(
            "Looking in Sent Items…",
            "The connection broke while Microsoft was taking it. my-mail looks whether it went out.",
            &[],
        ),
        OutboxState::Held => say(
            "Goes in a moment",
            "Until then it can be taken back: Edit makes it a draft again.",
            &[],
        ),
        OutboxState::Waiting => say("Waiting to be sent", "It goes by itself.", &[]),
        // `outbox_state` logs it.
        _ => say("Not sent yet", "It is still in the Outbox.", &[]),
    }
}

/// A message that goes by itself once our key can be used: what the user does for that, and why.
fn waits_for_key(reason: FailureReason) -> Option<(&'static str, &'static str)> {
    match reason {
        FailureReason::KeyringLocked => Some((
            "Unlock your system's keyring to send this",
            "It was to go out encrypted, and the keyring with the passphrase of your key is locked. Once it is open, the message goes \
             by itself.",
        )),
        FailureReason::NoKeyring => Some((
            "No keyring is running, so this can't be sent",
            "It was to go out encrypted, and your key needs the keyring. Start GNOME Keyring, KWallet or KeePassXC, and the message \
             goes by itself.",
        )),
        FailureReason::KeyLocked => Some((
            "Unlock your key to send this",
            "It was to go out encrypted. Once your key is open, the message goes by itself.",
        )),
        _ => None,
    }
}

/// What stands over a message that could not be signed or encrypted as it was to be. It is never sent readable instead.
fn protection_failed(reason: FailureReason) -> Option<Explained> {
    const EDIT: (&str, &str) = ("edit", "Edit");
    const AGAIN: (&str, &str) = ("again", "Try again");
    if let Some((title, text)) = waits_for_key(reason) {
        let actions: &[_] = match reason {
            FailureReason::KeyringLocked => &[("unlock", "Unlock…")],
            FailureReason::NoKeyring => &[AGAIN],
            // The passphrase is asked for in the card.
            _ => &[],
        };
        return Some(say(title, text, actions));
    }
    Some(match reason {
        FailureReason::NoEncryption => say(
            "Encryption doesn't work on this computer, so this can't be sent",
            "The message is kept as it is.",
            &[AGAIN, EDIT],
        ),
        FailureReason::KeyUnusable => say(
            "Your key can't be unlocked, so this can't be sent",
            "Its passphrase is no longer in your system's keyring. Bring the key in again, from its backup or from another program that \
             has it.",
            &[("bring-in", "Bring in a key…"), EDIT],
        ),
        FailureReason::KeyOver => say(
            "Not sent: your key or certificate has ended",
            "It was to go out signed or encrypted. Get a new one, or send this without it.",
            &[EDIT, ("settings", "Encryption settings…")],
        ),
        FailureReason::RecipientKey => say(
            "Someone this goes to can't get encrypted mail at the moment",
            "A key changed or ended after you pressed Send. Edit shows whose it is.",
            &[EDIT, AGAIN],
        ),
        _ => return None,
    })
}

/// "Paul", or "2 people".
fn short_of(missed: &[Recipient]) -> String {
    match first_names(missed).as_slice() {
        [one] => one.clone(),
        several => format!("{} people", several.len()),
    }
}

/// Who has a message, who doesn't, and why. Nothing for another state.
fn partly_sent(state: &OutboxState, account: &str, place: &str) -> String {
    let OutboxState::PartlySent {
        reason,
        got,
        missed,
        is_bcc,
    } = state
    else {
        return String::new();
    };
    // Only the first was refused; the others were not tried after that.
    let refused = missed.first().map(Recipient::address);
    let why = match (reason, refused) {
        (FailureReason::RecipientRefused, Some(address)) => {
            format!("{place} refused {}", clean(address.as_str()))
        }
        (FailureReason::InternationalAddress, Some(address)) => {
            doesnt_take(address, place).unwrap_or_else(|| why(*reason, account, place))
        }
        _ => why(*reason, account, place),
    };
    format!(
        "Sent to {}. {}{} did not get it: {why}.",
        some(&first_names(got)),
        some(&first_names(missed)),
        if *is_bcc { " (Bcc)" } else { "" },
    )
}

/// "iCloud can't send to jörg@example.net: it doesn't take the letter “ö” in an address"; `None` for an address that every server takes.
pub(crate) fn doesnt_take(address: &EmailAddress, place: &str) -> Option<String> {
    let letter = address.letter_outside_ascii()?;
    Some(format!(
        "{place} can't send to {}: it doesn't take the letter “{letter}” in an address",
        clean(address.as_str())
    ))
}

/// The same for a message of the outbox to `people` that was not sent for it.
pub(crate) fn not_taken(people: &[RecipientEntry], place: &str) -> Option<String> {
    let mut people = people.iter().flat_map(RecipientEntry::people);
    let text = people.find_map(|one| doesnt_take(one.address(), place))?;
    Some(format!("{}. Nobody received the message.", upper(&text)))
}

/// Why nobody has it, and what helps.
fn not_sent(reason: FailureReason, names: &[SafeFileName], account: &str, place: &str) -> String {
    if reason == FailureReason::FileDamaged {
        return format!(
            "{}, so the message wasn't sent. Attach the {} again.",
            damaged(names),
            if names.len() > 1 { "files" } else { "file" }
        );
    }
    format!(
        "{} Nobody has received it yet.{}",
        failed(reason, names, account, place),
        advice(reason, names)
    )
}

/// It was refused when it was sent again, and the first one may have arrived.
fn refused_again(reason: FailureReason) -> Explained {
    let again = if reason == FailureReason::NotAsAgreed {
        // What was sealed is damaged. Only what was written can go, as another message.
        ("edit", "Open as a draft")
    } else {
        ("again", "Send again")
    };
    Explained {
        title: "Couldn't send it again".to_owned(),
        text: "The first one may have been sent. my-mail did not find it in Sent, but this server may not keep a copy."
            .to_owned(),
        progress: -1.0,
        actions: vec![
            ("look", "Look in Sent again"),
            again,
            ("sent", "It was sent, remove it"),
        ],
        again: None,
        // Sending again could deliver it twice: no way stands out.
        has_primary: false,
    }
}

fn failed(reason: FailureReason, names: &[SafeFileName], account: &str, place: &str) -> String {
    match (reason, names) {
        (FailureReason::AttachmentFailed, [_, ..]) => {
            format!("{} couldn't be uploaded.", files(names))
        }
        _ => format!("{}.", upper(&why(reason, account, place))),
    }
}

fn advice(reason: FailureReason, names: &[SafeFileName]) -> &'static str {
    match reason {
        FailureReason::RecipientRefused | FailureReason::InternationalAddress => {
            " Check the addresses."
        }
        FailureReason::TooLarge => " Remove a file, or send it in two parts.",
        FailureReason::AttachmentFailed if names.len() > 1 => " Try again, or remove the files.",
        FailureReason::AttachmentFailed => " Try again, or remove the file.",
        FailureReason::FromRefused => " Choose another account.",
        FailureReason::SendingNotAllowed => " Try again later, or from another account.",
        _ => "",
    }
}

/// "4 messages".
pub(crate) fn count(messages: usize) -> String {
    match messages {
        1 => "1 message".to_owned(),
        messages => format!("{messages} messages"),
    }
}

/// "2 need you".
pub(crate) fn need_you(needing: usize) -> String {
    match needing {
        1 => "1 needs you".to_owned(),
        several => format!("{several} need you"),
    }
}

/// "2 messages waiting to send · 2 need you", for the status bar.
pub(crate) fn waiting(all: usize, needing: usize) -> String {
    let by_itself = all.saturating_sub(needing);
    let waits = (by_itself > 0).then(|| format!("{} waiting to send", count(by_itself)));
    let needs = (needing > 0).then(|| need_you(needing));
    waits
        .into_iter()
        .chain(needs)
        .collect::<Vec<_>>()
        .join(" · ")
}

#[cfg(test)]
#[path = "writing_text_tests.rs"]
mod tests;
