//! The words of the reading pane (DESIGN §3.1, §6): who a message is from and to, its files, an
//! invitation, what went wrong. Everything of a message is untrusted: the lines composed here have no
//! control characters and nothing that turns text around.

use my_mail_core::{
    AnswerByMail, AnswerProgress, AttachedFile, Availability, BodyState, FileKind, FileProblem,
    FileState, Folded, Invitation, InvitationAnswer, InvitationNote, InvitationState,
    InvitationTime, Mailbox, ProblemReason, ReadMessage, TextBody, is_bidi_control,
};

use super::calendar_change_text;
use super::invitation_text;
use super::message_text::first_name;
use super::reading_view::{Cell, Row};
use super::when::{Calendar, Tile};

/// The most people Details lists.
const MAX_PEOPLE: usize = 100;

/// The most names in the line under the sender.
const MAX_NAMES: usize = 5;

/// What is said of the calendar where a mail is not believed.
const UNCHANGED: &str = "Your calendar was not changed.";
const LIST_UNCHANGED: &str = "Your guest list was not changed.";
const STILL: &str = "The meeting is still in your calendar.";

/// `text` on one line: without control characters, other ends of lines and paragraphs, and what turns text around.
pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .filter(|c| !is_bidi_control(*c))
        .map(|c| match c {
            '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Whether `who` is the user, by any of the account's addresses.
pub(crate) fn is_own(read: &ReadMessage, who: Option<&Mailbox>) -> bool {
    who.is_some_and(|who| !who.address.is_empty() && read.own.contains(&who.address.key()))
}

/// The sender's name; without one the address stands in its place.
pub(crate) fn sender(from: Option<&Mailbox>, own: bool) -> String {
    match from.map(Mailbox::label) {
        _ if own => "You".to_owned(),
        None | Some("") => "(Unknown sender)".to_owned(),
        Some(label) => label.to_owned(),
    }
}

/// The address shown beside the name: none when it is the name already.
pub(crate) fn address_beside(from: &Mailbox, own: bool) -> String {
    if !own && from.label() == from.address.as_str() {
        String::new()
    } else {
        from.address.as_str().to_owned()
    }
}

/// "to you, Mara Lindqvist · Today 09:42".
pub(crate) fn summary(read: &ReadMessage, calendar: &Calendar) -> String {
    let when = calendar.moment(read.message.received_at);
    let people = if read.to.is_empty() {
        &read.cc
    } else {
        &read.to
    };
    let mut names: Vec<&str> = Vec::new();
    if people.iter().any(|who| is_own(read, Some(who))) {
        names.push("you");
    }
    names.extend(
        people
            .iter()
            .filter(|who| !is_own(read, Some(who)))
            .map(Mailbox::label)
            .filter(|label| !label.is_empty()),
    );
    if names.is_empty() {
        return when;
    }
    let more = names.len().saturating_sub(MAX_NAMES);
    names.truncate(MAX_NAMES);
    let names = names.join(", ");
    match more {
        0 => format!("to {names} · {when}"),
        more => format!("to {names} and {more} more · {when}"),
    }
}

/// The folded line in one sentence for each thing it says.
pub(crate) fn folded(row: &Row) -> String {
    let unread = if row.unread { "Unread. " } else { "" };
    let mut text = format!("{unread}{}. ", row.sender);
    if !row.preview.is_empty() {
        text.push_str(&row.preview);
        text.push_str(if row.preview.ends_with(['.', '!', '?', '…']) {
            " "
        } else {
            ". "
        });
    }
    text + &row.time + "."
}

/// From how many messages on a conversation says who is in it (DESIGN §3.25).
pub(crate) const LONG: u32 = 10;

/// The button that turns a long conversation round, named for what it brings.
pub(crate) const fn order(reversed: bool) -> &'static str {
    if reversed {
        "Newest first"
    } else {
        "Oldest first"
    }
}

/// For screen readers, when it was turned round.
pub(crate) const fn turned(reversed: bool) -> &'static str {
    if reversed {
        "The oldest message is at the top."
    } else {
        "The newest message is at the top."
    }
}

/// Under the subject: "3 messages", a long one "34 messages · 2 unread · Jonas, Mara, Priya and 5
/// more".
pub(crate) fn conversation(total: u32, unread: u32, people: &(Vec<Mailbox>, u32)) -> String {
    let mut text = format!("{total} messages");
    if total < LONG {
        return text;
    }
    if unread > 0 {
        text = format!("{text} · {unread} unread");
    }
    let (known, more) = people;
    let names: Vec<&str> = known
        .iter()
        .map(first_name)
        .filter(|name| !name.is_empty())
        .collect();
    let list = match (names.as_slice(), more) {
        ([], _) => return text,
        (names, 1..) => format!("{} and {more} more", names.join(", ")),
        ([one], 0) => (*one).to_owned(),
        ([names @ .., last], 0) => format!("{} and {last}", names.join(", ")),
    };
    text + " · " + &list
}

/// In place of folded messages: "Show 29 more messages, 24 November to 13 December".
pub(crate) fn more(folded: &Folded, calendar: &Calendar) -> String {
    let messages = if folded.count == 1 {
        "message"
    } else {
        "messages"
    };
    let days = calendar.days(folded.from, folded.until);
    format!("Show {} more {messages}, {days}", folded.count)
}

/// Under a conversation without a connection.
pub(crate) fn missing(count: u32) -> String {
    let (are, load) = if count == 1 {
        ("isn't", "It loads")
    } else {
        ("aren't", "They load")
    };
    format!("{count} of them {are} on this computer yet. {load} when you're back online.")
}

/// The people of a message with the words they are listed under, in the order of Details.
fn everybody(read: &ReadMessage) -> impl Iterator<Item = (&'static str, &Mailbox)> {
    let from = read.message.from.iter().map(|who| ("From", who));
    let to = read.to.iter().map(|who| ("To", who));
    let cc = read.cc.iter().map(|who| ("Cc", who));
    from.chain(to).chain(cc)
}

/// The rows of Details: From, To, Cc and the date.
pub(crate) fn people(read: &ReadMessage, calendar: &Calendar) -> Vec<Vec<Cell>> {
    let mut rows = Vec::new();
    let mut above = "";
    for (label, who) in everybody(read).take(MAX_PEOPLE) {
        let shown = if label == above { "" } else { label };
        above = label;
        let address = who.address.as_str();
        let name = if is_own(read, Some(who)) {
            "You"
        } else {
            who.name.as_str()
        };
        let text = match (name, address) {
            ("", "") => "(Unknown)".to_owned(),
            ("", address) => address.to_owned(),
            (name, "") => name.to_owned(),
            (name, address) => format!("{name} <{address}>"),
        };
        rows.push(vec![shown.into(), text.into(), address.into()]);
    }
    let more = everybody(read).count().saturating_sub(MAX_PEOPLE);
    if more > 0 {
        rows.push(vec!["".into(), format!("… {more} more").into(), "".into()]);
    }
    let sent = read.message.sent_at.unwrap_or(read.message.received_at);
    rows.push(vec!["Date".into(), calendar.full(sent).into(), "".into()]);
    rows
}

/// The address of a row of [`people`] that has one.
pub(crate) fn address_of(read: &ReadMessage, person: usize) -> Option<String> {
    let (_, who) = everybody(read).take(MAX_PEOPLE).nth(person)?;
    Some(who.address.as_str().to_owned()).filter(|address| !address.is_empty())
}

/// That a mail has several different invitations, which have no card; empty for one or none.
pub(crate) fn several_invitations(count: usize) -> String {
    if count < 2 {
        return String::new();
    }
    format!("{count} invitations came in this mail. They are below, as files.")
}

// ----- The body -----

pub(crate) fn body_state(body: &BodyState) -> &'static str {
    match body {
        BodyState::Loading => "loading",
        BodyState::Html(_) => "html",
        BodyState::Text(_) => "text",
        BodyState::Offline => "offline",
        BodyState::Error(_) => "error",
        BodyState::Gone => "gone",
        BodyState::Closed => "closed",
    }
}

/// Why there is no body, and the technical text behind it. `whose` is as in [`reason`].
pub(crate) fn body_error(body: &BodyState, whose: &str) -> (String, String) {
    match body {
        BodyState::Error(problem) => (reason(problem.reason, whose), problem.details.clone()),
        _ => (String::new(), String::new()),
    }
}

/// What went wrong, in a sentence, and what helps. `whose` is the server that was asked, at the start of a sentence
/// ([`MailData::server_name`](super::mail_data::MailData::server_name)).
pub(crate) fn reason(reason: ProblemReason, whose: &str) -> String {
    let words = match reason {
        ProblemReason::Offline => "You're offline. Try again when you're back online.",
        ProblemReason::SignInAgain => "This account needs you to sign in again.",
        ProblemReason::KeyringLocked => "Unlock your system's keyring, then try again.",
        ProblemReason::Busy => {
            return format!("{whose} is slow to answer. Try again in a moment.");
        }
        ProblemReason::NoAnswer => {
            return format!("{whose} didn't answer as expected. Trying again usually helps.");
        }
        ProblemReason::NotFound => "It isn't in the mailbox any more.",
        ProblemReason::NotAllowed => {
            "This account doesn't let my-mail do that: your organisation decides it."
        }
        ProblemReason::PermissionMissing => {
            "my-mail needs one more permission for this. Sign in again and allow what is asked."
        }
        ProblemReason::ApiDisabled => {
            "The Gmail API is off. Press Enable on its page at Google, wait a minute, then try again."
        }
        ProblemReason::PrivateServer => {
            "Your mail server can't be reached safely from this network. my-mail tries again by itself; another network may help."
        }
        ProblemReason::NotSecure => {
            "There is no secure connection to your mail server, so nothing was sent. Try again later, or in another network."
        }
        ProblemReason::NoProposals => {
            "The organiser takes no other time for this meeting. You can still answer it."
        }
        ProblemReason::ProposalPassed => "The time you proposed is over by now.",
        ProblemReason::MailboxUnavailable => "This account has no mailbox my-mail can reach.",
        ProblemReason::Storage => "my-mail couldn't read its data on this computer.",
        ProblemReason::EncryptedElsewhere => {
            "This draft was encrypted by another program, so my-mail can't open it for writing."
        }
        _ => "Something unexpected went wrong. Trying again usually helps.",
    };
    words.to_owned()
}

fn position(value: usize) -> Cell {
    Cell::Number(i32::try_from(value).unwrap_or(i32::MAX))
}

pub(crate) fn quotes(text: &TextBody) -> Vec<Vec<Cell>> {
    text.quotes
        .iter()
        .map(|quote| {
            vec![
                position(quote.start),
                position(quote.length),
                Cell::Number(i32::from(quote.depth)),
            ]
        })
        .collect()
}

pub(crate) fn links(text: &TextBody) -> Vec<Vec<Cell>> {
    text.links
        .iter()
        .map(|link| {
            vec![
                position(link.start),
                position(link.length),
                link.link.target.as_str().into(),
            ]
        })
        .collect()
}

/// Where a link goes, for a sentence: the host, or the address of a `mailto:`. The core gives
/// addresses in ASCII.
pub(crate) fn place(url: &str) -> String {
    let (scheme, rest) = url.split_once(':').unwrap_or(("", url));
    let rest = rest.trim_start_matches('/');
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let place = &rest[..end];
    if scheme.eq_ignore_ascii_case("mailto") {
        return clean(place);
    }
    clean(place.rsplit_once('@').map_or(place, |(_, host)| host))
}

// ----- Files -----

/// "3 KB", "212 KB", "18.4 MB".
pub(crate) fn size(bytes: u64) -> String {
    let (unit, one) = unit(bytes);
    format!("{} {unit}", in_units(bytes, one))
}

const KB: u64 = 1 << 10;
const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;

fn unit(bytes: u64) -> (&'static str, u64) {
    // What would round to 1024 of a unit is one of the next.
    if bytes < 1_048_064 {
        ("KB", KB)
    } else if bytes < 1_073_689_396 {
        ("MB", MB)
    } else {
        ("GB", GB)
    }
}

/// `bytes` in a unit: whole kilobytes, and one decimal of the larger ones when it is not 0.
fn in_units(bytes: u64, one: u64) -> String {
    if one == KB {
        return bytes
            .saturating_add(KB / 2)
            .div_euclid(KB)
            .max(u64::from(bytes > 0))
            .to_string();
    }
    let tenths = (u128::from(bytes) * 10 + u128::from(one / 2)) / u128::from(one);
    match (tenths / 10, tenths % 10) {
        (whole, 0) => whole.to_string(),
        (whole, tenth) => format!("{whole}.{tenth}"),
    }
}

/// What stands under the name of a file, how it stands, and how much of it is here, from 0 to 1. `encrypted`: also by itself.
/// `host`: where a link leads.
pub(crate) fn file_line(
    kind: FileKind,
    host: Option<&str>,
    bytes: u64,
    encrypted: bool,
    state: Option<&FileState>,
) -> (String, &'static str, f64) {
    let still = match kind {
        FileKind::File if encrypted => format!("{} · encrypted too", size(bytes)),
        FileKind::File => size(bytes),
        FileKind::Program => format!("{} · my-mail doesn't open programs", size(bytes)),
        // Its name is what somebody else wrote.
        FileKind::CloudLink => host.map_or_else(
            || "Link to a file".to_owned(),
            |host| format!("Link to a file · opens {host}"),
        ),
    };
    let rest = match kind {
        FileKind::File => "ready",
        FileKind::Program => "program",
        FileKind::CloudLink => "link",
    };
    match state {
        Some(FileState::Downloading { received, total }) => {
            let total = (*total).max(*received);
            let (unit, one) = unit(total);
            let note = format!(
                "Downloading… {} of {} {unit}",
                in_units(*received, one),
                in_units(total, one)
            );
            (note, "downloading", part(*received, total))
        }
        Some(FileState::Failed(FileProblem::Program)) => {
            ("my-mail doesn't open programs".to_owned(), "program", 0.0)
        }
        Some(FileState::Failed(problem)) => (file_problem(problem).to_owned(), "failed", 0.0),
        _ => (still, rest, 0.0),
    }
}

/// A row of the attachments.
pub(crate) fn file(file: &AttachedFile, state: Option<&FileState>) -> Vec<Cell> {
    let host = file.link_host.as_deref();
    let (note, status, progress) = file_line(file.kind, host, file.size, file.is_encrypted, state);
    vec![
        file.name.as_str().into(),
        note.into(),
        status.into(),
        Cell::Real(progress),
    ]
}

#[allow(clippy::cast_precision_loss)] // a progress bar
fn part(received: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        received as f64 / total as f64
    }
}

/// The line in place of files that could not be listed.
pub(crate) fn unknown_files() -> Vec<Cell> {
    vec![
        "Attachments".into(),
        "Couldn't get the list of files.".into(),
        "failed".into(),
        Cell::Real(0.0),
    ]
}

fn file_problem(problem: &FileProblem) -> &'static str {
    match problem {
        FileProblem::Fetch(_) => "Couldn't download.",
        FileProblem::TooLarge => "Couldn't download: it is larger than it said.",
        FileProblem::DiskFull => "Couldn't save: the disk is full.",
        FileProblem::NotAllowed => "Couldn't save: not allowed there.",
        FileProblem::NoFolder => "Couldn't save: the folder is gone.",
        FileProblem::NoApplication => "No application opened it.",
        _ => "Couldn't save.",
    }
}

/// The same as a sentence after "Couldn't save the files." `whose` is as in [`reason`].
pub(crate) fn file_reason(problem: &FileProblem, whose: &str) -> String {
    let words = match problem {
        FileProblem::Fetch(problem) => return reason(problem.reason, whose),
        FileProblem::DiskFull => "The disk is full.",
        FileProblem::NotAllowed => "You may not write to that folder.",
        FileProblem::NoFolder => "The folder is gone.",
        _ => "Try again, or choose another folder.",
    };
    words.to_owned()
}

// ----- Invitations -----

pub(crate) fn answer(answer: InvitationAnswer) -> &'static str {
    match answer {
        InvitationAnswer::Accepted => "You accepted",
        InvitationAnswer::Tentative => "You said maybe",
        InvitationAnswer::Declined => "You declined",
    }
}

/// The answer's name in the interface.
pub(crate) fn answer_id(answer: InvitationAnswer) -> &'static str {
    match answer {
        InvitationAnswer::Accepted => "accepted",
        InvitationAnswer::Tentative => "tentative",
        InvitationAnswer::Declined => "declined",
    }
}

/// What stands above a message that is a file (DESIGN §3.43).
pub(crate) fn is_a_file(name: &str) -> String {
    format!("This message is a file: {name}. It is in none of your accounts.")
}

/// What the calendar has at the time of a meeting: `free` or `conflict`, and its words.
pub(crate) fn availability(availability: &Availability) -> (&'static str, String) {
    match availability {
        Availability::Unknown => ("", String::new()),
        Availability::Free => ("free", "You are free then".to_owned()),
        Availability::Conflicts(with) => {
            let title = with.first().map(|busy| clean(&busy.title));
            let title = title.filter(|title| !title.is_empty());
            let title = title.as_deref().unwrap_or("something in your calendar");
            let text = match with.len().saturating_sub(1) {
                0 => format!("Conflicts with {title}"),
                more => format!("Conflicts with {title} and {more} more"),
            };
            ("conflict", text)
        }
    }
}

/// When a meeting is: its words, and the first day for the tile.
fn meeting_time(time: InvitationTime, calendar: &Calendar) -> (String, Tile) {
    match time {
        InvitationTime::Timed { start, end } => calendar.meeting(start, end),
        InvitationTime::AllDay { first, last } => calendar.whole_days(first, last),
    }
}

/// What was answered, or what became of the meeting; empty while it waits for an answer.
fn outcome(invitation: &Invitation, is_offline: bool, calendar: &Calendar) -> String {
    match (invitation.state, invitation.answer) {
        (InvitationState::OutOfDate, _) => "A newer invitation replaced this one".to_owned(),
        (InvitationState::Proposal, given) => {
            let said = match given {
                Some(InvitationAnswer::Declined) => "Declined and proposes this time",
                _ => "Said maybe and proposes this time",
            };
            invitation.instead_of.map_or_else(
                || said.to_owned(),
                |time| format!("{said} instead of {}", meeting_time(time, calendar).0),
            )
        }
        // Lines of their own say these.
        (InvitationState::Guest, _) => String::new(),
        _ if stays(invitation) => String::new(),
        (_, Some(_)) if invitation_text::is_not_taken(invitation) => {
            let who = invitation.by_mail.as_ref().map(organiser_of);
            let who = who.unwrap_or_else(|| "the organiser".to_owned());
            format!(
                "{} gets your answer, but your calendar didn't take it.",
                upper(&who)
            )
        }
        (_, Some(given)) => {
            let said = match invitation.proposed {
                Some((start, end)) => {
                    let (when, _) = calendar.meeting(start, end);
                    format!("{} and proposed {when}", answer(given))
                }
                None => answer(given).to_owned(),
            };
            told(invitation, &said, is_offline)
        }
        (InvitationState::NotInCalendar, None) => "This meeting isn't in your calendar".to_owned(),
        _ => String::new(),
    }
}

/// The answer holds although the meeting changed otherwise.
fn stays(invitation: &Invitation) -> bool {
    let calendar = invitation.calendar.as_ref();
    calendar.is_some_and(|calendar| calendar.stays.is_some())
}

/// What was answered, and whether the mail with it reaches the organiser.
fn told(invitation: &Invitation, said: &str, is_offline: bool) -> String {
    let who = invitation.by_mail.as_ref().map(organiser_of);
    match (who, &invitation.progress) {
        (Some(who), _) if can_send_again(invitation) => {
            format!("{said}, but {who} wasn't told: the mail couldn't be sent.")
        }
        (Some(who), AnswerProgress::Waiting { delayed: true, .. }) if is_offline => {
            format!("{said}. {} is told when you're back online.", upper(&who))
        }
        _ => said.to_owned(),
    }
}

/// Who gets the answer, by first name: "Priya", or "the organiser".
fn organiser_of(by_mail: &AnswerByMail) -> String {
    let who = by_mail.to.as_ref().map(|who| named(who, false));
    who.filter(|who| !who.is_empty())
        .unwrap_or_else(|| "the organiser".to_owned())
}

/// Whether the mail with the answer was not sent, and the user can have it sent once more.
pub(crate) fn can_send_again(invitation: &Invitation) -> bool {
    let by_mail = invitation.by_mail.as_ref();
    let is_in_outbox = by_mail.is_some_and(|by_mail| by_mail.draft.is_some());
    is_in_outbox && matches!(invitation.progress, AnswerProgress::Failed(_))
}

/// Whether something speaks against what the mail says of itself, and is said aloud: the calendar has not followed it.
pub(crate) fn is_warned(invitation: &Invitation) -> bool {
    invitation.notes.iter().any(|note| {
        matches!(
            note,
            InvitationNote::SenderFailed { .. } | InvitationNote::FromSomebodyElse { .. }
        )
    })
}

/// What the calendar has where the mail says something else, a line each.
fn differences(invitation: &Invitation, calendar: &Calendar) -> String {
    let mut lines = Vec::new();
    // Beside a proposal its own words say it.
    let there = invitation
        .instead_of
        .filter(|_| invitation.state != InvitationState::Proposal);
    if let Some(there) = there {
        let there = meeting_time(there, calendar).0;
        let holds =
            is_warned(invitation) || matches!(invitation.state, InvitationState::Cancelled { .. });
        lines.push(if holds {
            format!("In your calendar: {there}")
        } else {
            format!("instead of {there}")
        });
    }
    let said = |of_mail: &str, there: &str| {
        let (of_mail, there) = (clean(of_mail), clean(there));
        let both = !of_mail.is_empty() && !there.is_empty();
        both.then(|| format!("{of_mail} instead of {there}"))
    };
    for note in &invitation.notes {
        if let InvitationNote::InCalendar {
            title,
            location,
            repeats_otherwise,
        } = note
        {
            let title = title.as_ref();
            lines.extend(title.and_then(|there| said(&invitation.title, there.as_str())));
            let location = location.as_ref();
            lines.extend(location.and_then(|there| said(&invitation.location, there)));
            let otherwise = "In your calendar it repeats in another way.";
            lines.extend(repeats_otherwise.then(|| otherwise.to_owned()));
        }
    }
    lines.join("\n")
}

/// The name somebody goes by in a sentence, first or whole; never a name that shows another address.
pub(crate) fn named(who: &Mailbox, whole: bool) -> String {
    let label = who.label();
    clean(if whole || label == who.address.as_str() {
        label
    } else {
        first_name(who)
    })
}

/// Whether the mail really speaks for whoever it names (DESIGN §3.1, "Invitations my-mail judges by itself"): `warning` or `info`,
/// and the words; both empty when there is nothing to say.
///
/// What speaks against the sender stands alone; what is only worth knowing stands together, in the order of the notes.
fn doubt(invitation: &Invitation) -> (&'static str, String) {
    // Of somebody to the user's own meeting.
    let is_answer = matches!(
        invitation.state,
        InvitationState::Proposal | InvitationState::Guest
    );
    let place_there = invitation.notes.iter().find_map(|note| match note {
        InvitationNote::InCalendar { location, .. } => location.as_deref(),
        _ => None,
    });
    let is_unlike = invitation.instead_of.is_some()
        || (invitation.notes.iter()).any(|note| matches!(note, InvitationNote::InCalendar { .. }));
    let mut hints = Vec::new();
    for note in &invitation.notes {
        let sentences = match note {
            InvitationNote::SenderUncertain {
                organiser,
                is_there,
            } => {
                let who = organiser.as_ref().map(|who| named(who, false));
                let who = who.as_deref().unwrap_or("the organiser");
                let place = place_there.map(clean).filter(|place| !place.is_empty());
                let rest = match (invitation.state, place) {
                    // Nothing is known of the calendar.
                    _ if !is_there => ".".to_owned(),
                    (InvitationState::Cancelled { .. }, _) => {
                        ", so it is still in your calendar.".to_owned()
                    }
                    _ if invitation.instead_of.is_some() && invitation.can_answer => {
                        ", so your calendar changes only when you answer.".to_owned()
                    }
                    (_, Some(place)) if invitation.instead_of.is_none() => {
                        format!(", so your calendar still has {place}.")
                    }
                    _ => format!(". {UNCHANGED}"),
                };
                let words = format!("my-mail can't tell whether this really came from {who}{rest}");
                hints.push(words);
                continue;
            }
            InvitationNote::OtherMeetingThere { title, organiser } => {
                let from = organiser.as_ref().map(address_or_name);
                let from = from.map_or_else(String::new, |from| format!(" from {from}"));
                hints.push(format!(
                    "Your calendar already has {}{from} under the same number, so this one can't be added beside it.",
                    calendar_change_text::quoted(&clean(title.as_str()))
                ));
                let goes_to = invitation.by_mail.as_ref().map(organiser_of);
                hints.extend(goes_to.map(|who| format!("Your answer goes to {who} by mail.")));
                continue;
            }
            InvitationNote::OrganiserUnreachable => {
                hints.push(
                    "The organiser left no mail address, so nobody can get an answer.".to_owned(),
                );
                continue;
            }
            InvitationNote::NotNamed => {
                hints.push("You aren't on the guest list.".to_owned());
                // Without somebody to answer nothing goes out.
                let from = invitation.by_mail.as_ref().and_then(|by_mail| {
                    by_mail.to.as_ref()?;
                    by_mail.from.as_ref()
                });
                hints.extend(
                    from.map(|from| format!("Your answer goes out as {}.", clean(from.as_str()))),
                );
                continue;
            }
            InvitationNote::FromSomebodyElse { .. } => from_somebody_else(note, is_answer),
            InvitationNote::SenderFailed { person, is_there } => {
                let calendar = match (is_answer, is_unlike) {
                    (true, _) => LIST_UNCHANGED,
                    (false, true) => UNCHANGED,
                    (false, false) => STILL,
                };
                sender_failed(person.as_ref(), is_there.then_some(calendar))
            }
            _ => continue,
        };
        return ("warning", sentences.join(" "));
    }
    hints.extend(calendar_hint(invitation));
    let kind = if hints.is_empty() { "" } else { "info" };
    (kind, hints.join(" "))
}

/// A mail that speaks for somebody else than who sent it; no words for any other note.
fn from_somebody_else(note: &InvitationNote, is_answer: bool) -> Vec<String> {
    let InvitationNote::FromSomebodyElse {
        person,
        from,
        is_cancellation,
        is_there,
    } = note
    else {
        return Vec::new();
    };
    let from = from.as_ref().map(address_or_name);
    let from = from.unwrap_or_else(|| sender(None, false));
    let mut sentences = vec![match person {
        Some(guest) if is_answer => format!(
            "This is an answer for {}, but it came from {from}.",
            named(guest, true)
        ),
        Some(who) => format!(
            "{} organises this meeting, but this mail came from {from}.",
            named(who, true)
        ),
        None => format!("This mail came from {from}."),
    }];
    let calendar = match (is_answer, *is_cancellation) {
        (true, _) => LIST_UNCHANGED,
        (false, true) => STILL,
        (false, false) => UNCHANGED,
    };
    sentences.extend(is_there.then(|| calendar.to_owned()));
    let who = person.as_ref().map(|who| named(who, false));
    sentences.extend(who.map(|who| format!("If in doubt, ask {who}.")));
    sentences
}

/// A mail whose sender didn't pass the check; `calendar` is what is said of the calendar.
fn sender_failed(person: Option<&Mailbox>, calendar: Option<&str>) -> Vec<String> {
    let who = person.map(|who| named(who, false));
    let mut sentences = vec![who.as_ref().map_or_else(
        || "The sender of this mail didn't pass the check.".to_owned(),
        |who| format!("This may not be from {who}: the sender of this mail didn't pass the check."),
    )];
    sentences.extend(calendar.map(str::to_owned));
    sentences
        .extend(who.map(|who| format!("If in doubt, ask {who}, by phone and not by answering.")));
    sentences
}

/// Why the user is asked for what the calendar could do by itself, or when it will be known what is there.
fn calendar_hint(invitation: &Invitation) -> Option<String> {
    let calendar = invitation.calendar.as_ref()?;
    if calendar.is_looking {
        let looking = "my-mail is still looking whether this is in your calendar. The buttons come right after.";
        return Some(looking.to_owned());
    }
    let guest = calendar.guest.as_ref().filter(|guest| !guest.is_on_list)?;
    let who = named(&guest.person, false);
    Some(format!(
        "my-mail can't tell for certain that this came from {who}, so you add it to the guest list yourself."
    ))
}

/// The address somebody is known by, or their name when they have none.
fn address_or_name(who: &Mailbox) -> String {
    match who.address.as_str() {
        "" => clean(who.label()),
        address => clean(address),
    }
}

/// `text` with a capital at its start: "The organiser".
fn upper(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// " “Q1 planning”" for a sentence, or nothing without a title.
pub(crate) fn quoted(title: &str) -> String {
    match clean(title) {
        title if title.is_empty() => String::new(),
        title => format!(" “{title}”"),
    }
}

/// The row of an invitation; `is_offline` when its account has no connection.
pub(crate) fn invitation(
    invitation: &Invitation,
    is_offline: bool,
    calendar: &Calendar,
) -> Vec<Cell> {
    let (mut when, date) = invitation
        .time
        .map(|time| meeting_time(time, calendar))
        .unwrap_or_default();
    let place = clean(&invitation.location);
    for part in [
        invitation.repeats.then_some("Repeats"),
        Some(place.as_str()).filter(|place| !place.is_empty()),
    ]
    .into_iter()
    .flatten()
    {
        if !when.is_empty() {
            when.push_str(" · ");
        }
        when.push_str(part);
    }
    let (availability, availability_text) = availability(&invitation.availability);
    // What somebody else answered is not the user's to change.
    let given = invitation.answer.filter(|_| {
        !matches!(
            invitation.state,
            InvitationState::Proposal | InvitationState::Guest
        )
    });
    let title = clean(&invitation.title);
    let cancelled = matches!(invitation.state, InvitationState::Cancelled { .. });
    let in_calendar = invitation.state == InvitationState::Cancelled { in_calendar: true };
    let (doubt, doubt_text) = doubt(invitation);
    let mut cells: Vec<Cell> = vec![
        if title.is_empty() {
            "(No title)".into()
        } else {
            title.into()
        },
        when.into(),
        date.month.into(),
        date.day.into(),
        date.weekday.into(),
        availability.into(),
        availability_text.into(),
        Cell::Flag(invitation.can_answer),
        given.map_or("", answer_id).into(),
        outcome(invitation, is_offline, calendar).into(),
        Cell::Flag(invitation.can_propose),
        Cell::Flag(cancelled),
        Cell::Flag(in_calendar),
        differences(invitation, calendar).into(),
        doubt.into(),
        doubt_text.into(),
        Cell::Flag(can_send_again(invitation)),
    ];
    cells.extend(invitation_text::cells(invitation));
    cells
}
