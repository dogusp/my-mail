//! What is said about a change in the calendar (DESIGN §3.28, §3.29, §6): the toasts, the lines of what would be lost, and how a series
//! repeats. Every sentence here stands in DESIGN, and every reason the core can give has one of its own.
//!
//! Titles and names are what others wrote. They stand in quotes and in plain text.

use std::fmt::Write as _;

use my_mail_core::calendar::{
    After, Answer, Asks, Cannot, CutLosses, CutPart, Deed, EventField, EventWork, FormProblem,
    ItemCall, LinkLoss, LostAnswer, LostChange, Marked, MeetingService, MoveLosses, MoveMails,
    MovePlace, Moving, NotNow, OccurrenceKey, RepeatDay, RepeatEnd, RepeatOn, RepeatRule, Repeats,
    Stands, WaitingChange, WhichWeek, WholeLosses, WhyNot,
};
use my_mail_core::{AccountKind, Day, MonthDay, RepeatPattern};

use super::actions_text::STORAGE;
use super::agenda_text;
use super::draft_protection_view::some;
use super::mail_data::MailData;
use super::message_text::letters;
use super::reading_text::clean;
use super::when::Calendar;

/// A title as it is named in a sentence. An event without one is what the grid calls it.
pub(crate) fn quoted(title: &str) -> String {
    let title = title.trim();
    format!(
        "“{}”",
        if title.is_empty() {
            "(No title)"
        } else {
            title
        }
    )
}

/// "1 person", "5 people".
pub(crate) fn people(count: usize) -> String {
    match count {
        1 => "1 person".to_owned(),
        count => format!("{count} people"),
    }
}

/// Who keeps the calendar, as a sentence begins with it.
pub(crate) const fn provider(kind: AccountKind) -> &'static str {
    match kind {
        AccountKind::Personal | AccountKind::WorkOrSchool => "Microsoft",
        AccountKind::Gmail | AccountKind::GoogleWorkspace => "Google",
        AccountKind::MailServer => "This server",
    }
}

/// What was done, for its toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Doing {
    /// A new event, and when it is.
    Make(String),
    /// Another time, and when it is now.
    Time(String),
    /// Anything else in it.
    Change,
    Delete,
    /// The answer, and who invited.
    Answer(Answer, String),
    /// Another time for somebody else's meeting, and who invited.
    Propose(String),
    /// To which calendar: "Personal · Calendar".
    Move {
        to: String,
        series: bool,
    },
    /// A copy, and the calendar it is in.
    Copy(String),
}

/// The button that makes a copy of an event that can only be read.
pub(crate) const COPY: &str = "Copy to my calendar";

/// The button that writes to those who are told of another time.
pub(crate) const ADD_MESSAGE: &str = "Add a message";

/// The words of the toast. `tells` people hear of it, in so many `seconds`; `None` when it went at once. `silent`: the user chose that nobody
/// is told.
pub(crate) fn done(
    doing: &Doing,
    title: &str,
    tells: usize,
    silent: bool,
    seconds: Option<u64>,
) -> String {
    let title = quoted(title);
    let soon = seconds.map_or_else(String::new, |seconds| format!(" in {seconds} s"));
    let (who, are) = (people(tells), if tells == 1 { "is" } else { "are" });
    if silent && matches!(doing, Doing::Make(_) | Doing::Time(_) | Doing::Change) {
        return format!("Saved {title}. my-mail told nobody.");
    }
    match doing {
        Doing::Make(when) if tells == 0 => format!("Saved {title} for {when}"),
        Doing::Make(_) => format!("Sending {title} to {who}{soon}"),
        Doing::Time(when) if tells == 0 => format!("Moved {title} to {when}"),
        Doing::Time(_) => format!("Telling {who} about the new time{soon}"),
        Doing::Change if tells == 0 => format!("Saved {title}"),
        Doing::Change => format!("Telling {who} about the change{soon}"),
        Doing::Delete if tells == 0 => format!("Deleted {title}"),
        Doing::Delete => format!("Cancelling {title}: {who} {are} told{soon}"),
        Doing::Answer(answer, organiser) => {
            let said = match answer {
                Answer::Accepted => "Accepted",
                Answer::Tentative => "Maybe",
                Answer::Declined | Answer::None => "Declined",
            };
            match (tells, organiser.is_empty()) {
                (0, _) => format!("{said} {title}"),
                (_, false) => format!("{said} {title}. {organiser} is told{soon}"),
                (_, true) => format!("{said} {title}. {who} {are} told{soon}"),
            }
        }
        Doing::Propose(organiser) => {
            let said = format!("Proposed a new time for {title}");
            match (tells, organiser.is_empty()) {
                (0, _) => said,
                (_, false) => format!("{said}. {organiser} is told{soon}"),
                (_, true) => format!("{said}. {who} {are} told{soon}"),
            }
        }
        Doing::Move { to, series } if tells == 0 => {
            let series = if *series { "the series " } else { "" };
            format!("Moved {series}{title} to {to}")
        }
        Doing::Move { .. } => format!("Moving {title}: {who} {are} told{soon}"),
        // Nobody is in a copy, so nobody hears of it.
        Doing::Copy(to) => format!("Copied {title} to {to}"),
    }
}

/// A change is made, and certainly somebody was not told: the mails could not be written, or there is no address for one. `None` when
/// there is nothing of that to say.
pub(crate) fn not_told(after: &After) -> Option<String> {
    let title = quoted(&after.title);
    if after.told_nobody() {
        let done = match Told::of(after) {
            Told::Cancellation => "Cancelled",
            Told::Invitation | Told::Change | Told::Answer => "Saved",
        };
        return Some(format!("{done} {title}. my-mail told nobody."));
    }
    missed(after)
}

/// The server keeps less of it, or something else, than was wished.
pub(crate) fn not_as_wished(after: &After) -> String {
    match &after.call {
        ItemCall::Calendar(_) => {
            "Your calendar is saved, but the server keeps something about it in another way."
                .to_owned()
        }
        ItemCall::Contact(_) => {
            "Your contact is saved, but the server keeps something about it in another way."
                .to_owned()
        }
        ItemCall::Move(_) => format!(
            "{} was moved, but something is different there. Look it over.",
            quoted(&after.title)
        ),
        ItemCall::Event(_) => format!(
            "{} is saved, but the server keeps something about it in another way.",
            quoted(&after.title)
        ),
    }
}

/// What goes too when a change is let go: the title of the question, its words, and its button. `others` need this one.
pub(crate) fn goes_with(change: &WaitingChange) -> (String, String, &'static str) {
    let title = quoted(&change.title);
    let is_elsewhere = change.stands == Stands::Asks(Asks::ChangedElsewhere);
    let head = if is_elsewhere {
        "Take over what somebody else saved?".to_owned()
    } else {
        format!("Discard {title}?")
    };
    let others = change.needed_by.len();
    let where_to = if matches!(change.deed, Deed::MakeCalendar | Deed::ChangeCalendar) {
        "in it"
    } else {
        "to it"
    };
    let said = match others {
        0 => String::new(),
        1 => format!("1 later change {where_to} goes too, as it needs this one."),
        count => format!("{count} later changes {where_to} go too, as they need this one."),
    };
    let act = match (is_elsewhere, others) {
        (true, _) => "Take that over",
        (false, 0) => "Discard",
        (false, 1) => "Discard both",
        (false, _) => "Discard them all",
    };
    (head, said, act)
}

/// A change of this one and all later ones is one of the whole series by now: what was changed of the later ones alone goes.
pub(crate) fn cannot_come_along(others: usize) -> String {
    if others == 1 {
        "1 later change can't come along, as it was made to this one and all later ones.".to_owned()
    } else {
        format!(
            "{others} later changes can't come along, as they were made to this one and all later ones."
        )
    }
}

/// The change is in the event, and its files are perhaps not what the user wanted: one stayed, or nobody could be told of them, or a new
/// event stayed without them, as somebody works with it already. `None` when there is nothing of that to say.
pub(crate) fn files_left(after: &After) -> Option<String> {
    let ItemCall::Event(call) = &after.call else {
        return None;
    };
    let is_untold = after.told == my_mail_core::calendar::Told::Nobody;
    let (files, is_doubtful) = match &call.work {
        EventWork::Change { wish, .. } => (&wish.files, is_untold && after.guests > 0),
        EventWork::Create { draft, .. } => (&draft.says.files, is_untold || after.is_doubtful()),
        _ => return None,
    };
    let files = files.as_ref().filter(|_| !after.is_as_wished)?;
    (!files.remove.is_empty() || !files.is_empty() && is_doubtful).then(|| {
        let title = quoted(&after.title);
        format!("Saved {title}, but its files may not be as you wanted.")
    })
}

/// Those who certainly were not told, where the others were.
pub(crate) fn missed(after: &After) -> Option<String> {
    let title = quoted(&after.title);
    let missed = (after.not_reached > 0)
        .then(|| format!("{} couldn't be told of {title}.", people(after.not_reached)));
    let silent = match after.no_address {
        0 => None,
        1 => Some("1 person has no mail address and wasn't told.".to_owned()),
        count => Some(format!(
            "{} have no mail address and weren't told.",
            people(count)
        )),
    };
    // They are one toast: a second one would take the first away.
    let said: Vec<String> = missed.into_iter().chain(silent).collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// The mails could not be made or stored. Whether somebody was told is not said: the server may have done it.
pub(crate) fn not_written(title: &str) -> String {
    format!("Couldn't write the mail about {}.", quoted(title))
}

/// "Mateo Silva", "Mateo Silva and Lena Fischer", "Mateo Silva, Lena Fischer and 2 more".
fn named(marked: &Marked) -> String {
    let people = marked.people.iter();
    let names: Vec<String> = people.map(|one| clean(one.label())).collect();
    some(&names)
}

/// The title of the question whether a mail about a meeting may go to people the user always encrypts to.
pub(crate) const WITHOUT_ENCRYPTION: &str = "Send this without encryption?";
pub(crate) const SEND_ANYWAY: &str = "Send anyway";
pub(crate) const DONT_SEND: &str = "Don't send";

/// Why that is asked.
pub(crate) fn would_be_readable(marked: &Marked) -> String {
    let names = named(marked);
    if marked.is_certain {
        format!("You always encrypt to {names}, but mails about meetings can't be encrypted.")
    } else {
        format!(
            "my-mail can't find out whether you always encrypt to {names}, and mails about meetings can't be encrypted."
        )
    }
}

/// A mail was held back from them for the same reason.
pub(crate) fn held_back(after: &After) -> Option<String> {
    let marked = after.held.as_ref()?;
    let title = quoted(&after.title);
    let of = match Told::of(after) {
        Told::Invitation | Told::Change => format!("of {title}"),
        Told::Cancellation => format!("that {title} is cancelled"),
        Told::Answer => format!("of your answer to {title}"),
    };
    let were = if marked.people.len() == 1 {
        "wasn't"
    } else {
        "weren't"
    };
    let why = if marked.is_certain {
        "You always encrypt to them"
    } else {
        "my-mail can't find out whether you always encrypt to them"
    };
    Some(format!(
        "{} {were} told {of}. {why}, and mails about meetings can't be encrypted.",
        named(marked)
    ))
}

/// What the user decided about a change came too late: it is on its way, over, or something else was decided meanwhile.
pub(crate) fn not_waiting(title: Option<&str>, was_let_go: bool) -> String {
    match (title.map(quoted), was_let_go) {
        (Some(title), true) => {
            format!("Too late to take that back: {title} isn't waiting for you any more.")
        }
        (None, true) => "Too late to take that back.".to_owned(),
        (Some(title), false) => {
            format!("{title} isn't waiting for you any more, so nothing was done.")
        }
        (None, false) => {
            "That change isn't waiting for you any more, so nothing was done.".to_owned()
        }
    }
}

/// What the user decided about a change could not be written on this computer.
pub(crate) fn not_stored(title: Option<&str>) -> String {
    title.map_or_else(
        || "Couldn't save that change.".to_owned(),
        |title| format!("Couldn't save {}.", quoted(title)),
    )
}

/// What it was that people may not have been told: "the invitation “Offsite”".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Told {
    Invitation,
    Change,
    Cancellation,
    Answer,
}

impl Told {
    pub(crate) const fn of(after: &After) -> Self {
        match &after.call {
            ItemCall::Event(call) => match call.work {
                // Those after it are called off.
                EventWork::Delete { .. } | EventWork::End { .. } => Self::Cancellation,
                EventWork::Create { .. } => Self::Invitation,
                EventWork::Answer { .. }
                | EventWork::Take {
                    answer: Some(_), ..
                } => Self::Answer,
                EventWork::Change { .. }
                | EventWork::Cut { .. }
                | EventWork::Take { answer: None, .. } => Self::Change,
            },
            ItemCall::Move(_) | ItemCall::Calendar(_) | ItemCall::Contact(_) => Self::Change,
        }
    }
}

/// Nobody can say whether the server told people.
pub(crate) fn not_sure(told: Told, title: &str) -> String {
    let title = quoted(title);
    let what = match told {
        Told::Invitation => format!("the invitation {title}"),
        Told::Change => format!("the change to {title}"),
        Told::Cancellation => format!("the cancellation of {title}"),
        Told::Answer => format!("your answer to {title}"),
    };
    format!("my-mail isn't sure {what} was sent.")
}

/// The same over the event: the title of the notice, and its words. `organiser` is who holds the meeting, for one's own answer.
pub(crate) fn were_they_told(
    told: Told,
    title: &str,
    guests: usize,
    organiser: &str,
) -> (&'static str, String) {
    let title = quoted(title);
    let words = match told {
        Told::Answer if organiser.is_empty() => {
            "Your answer is saved, but the server's answer was lost.".to_owned()
        }
        Told::Answer => format!(
            "Your answer is saved, but the server's answer was lost. {organiser} may have it already, or not."
        ),
        Told::Invitation | Told::Change | Told::Cancellation => {
            let who = match guests {
                // Nobody is in it any more: who was uninvited may have been told.
                0 => "them".to_owned(),
                count => format!("the {}", people(count)),
            };
            // An answer to an earlier invitation proves nothing.
            let proof = if told == Told::Invitation {
                " If one of them has answered, it has."
            } else {
                ""
            };
            format!(
                "{title} is saved, but the server's answer was lost. It may have told {who} already, or not.{proof}"
            )
        }
    };
    ("Were the others told?", words)
}

/// Undo came when what was done had already left.
pub(crate) fn too_late(doing: &Doing, title: &str) -> String {
    let title = quoted(title);
    let is_so = match doing {
        Doing::Delete => format!("{title} is cancelled"),
        Doing::Answer(..) | Doing::Propose(_) => format!("your answer to {title} is sent"),
        Doing::Make(_) | Doing::Time(_) | Doing::Change | Doing::Move { .. } | Doing::Copy(_) => {
            format!("{title} is saved")
        }
    };
    format!("Too late to take that back: {is_so}.")
}

/// What could not be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum What {
    /// Something with one meeting.
    Single,
    /// Something with several of a series.
    Series,
    /// It was to go to another calendar.
    Move,
    /// It was to be opened, to be written on.
    Open,
}

/// Somebody else was at it while something was asked about it.
pub(crate) const SERIES_CHANGED: &str =
    "This series was changed meanwhile, so nothing was done yet. This is how it is now.";
pub(crate) const MEETING_CHANGED: &str =
    "This meeting was changed meanwhile, so nothing was done yet. This is how it is now.";

/// Why somebody else's meeting stays where it is. `who` holds it.
pub(crate) fn only_theirs(who: &str) -> String {
    format!("This is {who}'s meeting. Only they can change its time.")
}

/// Why nothing was done. `calendar` is the event's; empty when nobody knows it.
pub(crate) fn cannot(why: Cannot, title: &str, calendar: &str, what: What) -> String {
    let is_move = what == What::Move;
    let is_named = !title.trim().is_empty();
    let named = quoted(title);
    let calendar = if calendar.is_empty() {
        "its calendar"
    } else {
        calendar
    };
    let couldnt = match what {
        What::Move => format!("Couldn't move {named}. It is still in {calendar}."),
        What::Open if is_named => format!("Couldn't open {named}."),
        What::Open => "Couldn't open this event.".to_owned(),
        What::Single | What::Series => format!("Couldn't save {named}."),
    };
    let because = |why: &str| format!("{couldnt} {why}");
    match why {
        Cannot::Gone | Cannot::Unfinished(FormProblem::Gone) => {
            "This meeting isn't in your calendar any more.".to_owned()
        }
        Cannot::NotNow(NotNow::ReadOnly) => {
            let calendar = calendar.strip_prefix("its ").map_or_else(
                || calendar.to_owned(),
                |calendar| format!("Its {calendar}"),
            );
            format!("{calendar} can only be read.")
        }
        Cannot::StillMoving | Cannot::NotNow(NotNow::StillMoving) => {
            "Still being moved. Other devices may show it in both calendars. my-mail goes on by itself."
                .to_owned()
        }
        Cannot::NotNow(NotNow::KeptAsItIs) | Cannot::NotRead if is_move => {
            format!("{named} can't be moved: my-mail couldn't read all of it.")
        }
        Cannot::NotNow(NotNow::KeptAsItIs) => because("my-mail can't change this one."),
        // "Couldn't open" says it already.
        Cannot::NotRead if what == What::Open => couldnt,
        Cannot::NotRead => because("my-mail hasn't read all of it yet. Try again in a moment."),
        Cannot::Offline if is_move => {
            "You're offline. An event can be moved to another calendar when you're back.".to_owned()
        }
        Cannot::Offline => "my-mail can't see yet which meetings differ, so nothing was changed. \
             Try again when you're online."
            .to_owned(),
        Cannot::Changed if is_move => {
            format!("{named} was changed by somebody else, so it wasn't moved.")
        }
        Cannot::Changed if what == What::Series => SERIES_CHANGED.to_owned(),
        Cannot::Changed | Cannot::Unfinished(FormProblem::ChangedElsewhere) => {
            MEETING_CHANGED.to_owned()
        }
        Cannot::TooLate => not_waiting(is_named.then_some(title), false),
        Cannot::Propose => {
            "This is somebody else's meeting. Only they can change its time.".to_owned()
        }
        Cannot::Decline => because("It is an invitation: decline it instead."),
        Cannot::NotOffered => because("This calendar can't do that."),
        Cannot::Refused(why) => format!("{couldnt}{}", why_not(why, "The server")),
        Cannot::NotWritten => because(STORAGE),
        Cannot::Unfinished(FormProblem::WordsTooLong) => {
            "The text is too long for an event. Make it shorter, or attach it as a file.".to_owned()
        }
        Cannot::Unfinished(FormProblem::NoCalendar) => because("Give the event a calendar."),
        Cannot::Unfinished(FormProblem::EndBeforeStart) => {
            because("The end is before the start.")
        }
        Cannot::Unfinished(FormProblem::Repeats(_)) => {
            because("It can't repeat like that. Choose again how it repeats.")
        }
        Cannot::Unfinished(FormProblem::NotPrivateThere) => {
            because("That calendar has no private events.")
        }
        Cannot::Unfinished(FormProblem::File) => because("One of its files isn't there."),
        Cannot::Unfinished(FormProblem::FilesComing) => {
            because("One of its files is still being copied.")
        }
        _ => couldnt,
    }
}

/// Why a server didn't take a change, after "Couldn't save “Site visit”.".
pub(crate) fn why_not(why: WhyNot, provider: &str) -> String {
    match why {
        WhyNot::NoAnswer => return format!(" {provider} didn't answer."),
        WhyNot::SignInAgain => " Sign in again in Settings.",
        WhyNot::NoRoom => " There is no room left for it.",
        WhyNot::TooLarge => " It is too large for that calendar.",
        WhyNot::NotAllowed => " You may not add events there.",
        WhyNot::NotSupported => " This calendar can't keep that.",
        WhyNot::Unsettled => " Others keep changing it.",
        WhyNot::NotSeen => " my-mail couldn't check it, so it may be there all the same.",
        WhyNot::BothStay => " It is in both calendars.",
        WhyNot::NotInvited => " You aren't invited by name.",
        WhyNot::Refused => " The server refused it.",
        WhyNot::ProposalPassed => " The time you proposed is over by now.",
        WhyNot::FileGone => {
            " my-mail's copy of an attached file is damaged or gone. Attach the file again."
        }
        WhyNot::Gone => " It isn't there any more.",
        WhyNot::CalendarGone => " Its calendar isn't there any more.",
        WhyNot::NotYours => " It is somebody else's meeting.",
        WhyNot::MainCalendar => " It is the account's main calendar.",
        WhyNot::LostHere => " my-mail's copy of it is damaged or gone. Try again to read it anew.",
    }
    .to_owned()
}

/// It stays where it was.
pub(crate) fn not_cancelled(title: &str) -> String {
    format!(
        "Couldn't cancel {}. It is still in the calendar.",
        quoted(title)
    )
}

/// The server gave no answer to a deletion, or none about what came of it.
pub(crate) fn unsure_cancelled(title: &str) -> String {
    format!("Nobody can say whether {} was cancelled.", quoted(title))
}

/// There is no way to do it "from here on".
pub(crate) const NOT_FROM_HERE: &str =
    "This series can't be changed from one meeting on. Change only this one, or the whole series.";

/// A server didn't take it.
pub(crate) fn not_saved(title: &str, why: WhyNot, provider: &str) -> String {
    format!("Couldn't save {}.{}", quoted(title), why_not(why, provider))
}

/// Why a change stopped and waits for the user, in the quick look; empty where another question says it.
pub(crate) const fn why_stopped(asks: Asks, deed: Deed) -> &'static str {
    match asks {
        Asks::ChangedElsewhere => " Somebody else changed it meanwhile.",
        Asks::WouldTell => " The server may tell the others.",
        Asks::LosesSomething => " Something of it would be lost.",
        // [`unsure_cancelled`] is the whole sentence then: nothing is saved where something is deleted.
        Asks::WasItDone if matches!(deed, Deed::Delete | Deed::DeleteLater) => "",
        Asks::WasItDone => " Nobody can say whether it was saved.",
        Asks::WholeSeries => " It would be a change of the whole series.",
        Asks::WouldComeBack => " Meetings that were called off would come back.",
        Asks::WhichMeeting => " The series was moved, and it isn't clear which meeting was meant.",
        Asks::MailedInstead => " Your answer goes out by mail.",
        Asks::Unknown => " A newer my-mail stopped it and knows why.",
        // The question says it.
        Asks::WhoTells { .. } => "",
    }
}

/// The button that goes on although the server may tell the others.
pub(crate) const fn and_tell_them(deed: Deed) -> &'static str {
    match deed {
        Deed::Delete | Deed::DeleteLater => "Cancel and tell them",
        Deed::Answer => "Send my answer",
        Deed::Move => "Move and tell them",
        _ => "Save and tell them",
    }
}

// ----- A move that isn't done -----

/// What the sentences about a move name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Route {
    /// "Work · Calendar"; empty when it is not there any more, as the two after it.
    pub(crate) from: String,
    pub(crate) to: String,
    /// "Personal", the account it goes to.
    pub(crate) there: String,
    /// Who refused it, as far as that can only be one.
    pub(crate) server: &'static str,
}

impl Route {
    pub(crate) fn of(moved: &Moving, data: &MailData) -> Self {
        let name = |place: &MovePlace| format!("{} · {}", data.name(place.account), place.name);
        let keeper = |place: &MovePlace| Some(provider(data.account(place.account)?.kind));
        let (from, to) = (moved.from.as_ref(), moved.to.as_ref());
        let servers = (from.and_then(keeper), to.and_then(keeper));
        Self {
            from: from.map_or_else(String::new, name),
            to: to.map_or_else(String::new, name),
            there: to.map_or_else(String::new, |to| data.name(to.account).to_owned()),
            server: match servers {
                (Some(one), Some(other)) if one == other => one,
                _ => "The server",
            },
        }
    }

    /// "It is still in Work · Calendar", without its end.
    fn still(&self) -> String {
        if self.from.is_empty() {
            "It is still where it was".to_owned()
        } else {
            format!("It is still in {}", self.from)
        }
    }
}

/// Whether a move that stopped left the event where it was, for certain.
pub(crate) const fn stayed(moved: &Moving) -> bool {
    moved.begins_anew || !moved.has_begun
}

/// The toast of a move that goes on for a day.
pub(crate) fn late(title: &str) -> String {
    format!(
        "{} may be in both calendars. my-mail couldn't finish moving it yet.",
        quoted(title)
    )
}

/// The toast of a move that stopped.
pub(crate) fn not_moved(title: &str, stands: Stands, moved: &Moving, route: &Route) -> String {
    let title = quoted(title);
    match stands {
        Stands::Asks(Asks::WouldComeBack) => match moved.come_back.len() {
            0 => format!("{title} wasn't moved: called-off meetings would come back."),
            1 => format!("{title} wasn't moved: 1 called-off meeting would come back."),
            count => format!("{title} wasn't moved: {count} called-off meetings would come back."),
        },
        Stands::Asks(Asks::ChangedElsewhere) => {
            format!("{title} was changed by somebody else, so it wasn't moved.")
        }
        Stands::Failed(WhyNot::BothStay) => format!(
            "{title} is in both calendars: somebody changed the new one while it was being moved."
        ),
        _ if stayed(moved) => format!("Couldn't move {title}. {}.", route.still()),
        _ => format!(
            "{title} may be in both calendars. my-mail couldn't find out how far the move came."
        ),
    }
}

/// It is gone: nothing is left of the move either.
pub(crate) fn nothing_to_move(title: &str) -> String {
    format!(
        "{} was deleted by somebody else. There was nothing to move.",
        quoted(title)
    )
}

/// While it is on its way, in the quick look and over the event.
pub(crate) fn on_its_way(moved: &Moving) -> (&'static str, String) {
    if moved.is_late {
        return (
            NOT_COMPLETELY,
            "my-mail keeps trying. To end it yourself, delete the one you don't want in the provider's own app."
                .to_owned(),
        );
    }
    let both = if moved.has_begun {
        " Other devices may show it in both calendars."
    } else {
        ""
    };
    (
        "",
        format!("Still being moved.{both} my-mail goes on by itself."),
    )
}

const NOT_COMPLETELY: &str = "Not moved completely";

/// The notice over an event whose move stopped: its title and its words.
pub(crate) fn why_not_moved(
    change: &WaitingChange,
    moved: &Moving,
    route: &Route,
    calendar: &Calendar,
) -> (&'static str, String) {
    if change.stands == Stands::Failed(WhyNot::BothStay) {
        return (
            NOT_COMPLETELY,
            "Somebody changed the new one while it was being moved, so my-mail deleted neither, and it is in both calendars. Delete the one you \
             don't want, then try again, and my-mail goes on from there."
                .to_owned(),
        );
    }
    if !stayed(moved) {
        return (
            NOT_COMPLETELY,
            "my-mail couldn't find out how far the move came, so it may be in both calendars. Try again, and my-mail goes on from there. To end \
             it yourself, delete the one you don't want in the provider's own app."
                .to_owned(),
        );
    }
    let (title, it) = if moved.is_series {
        ("This series wasn't moved", "The series is")
    } else {
        ("This event wasn't moved", "It is")
    };
    let is_changed = change.stands == Stands::Asks(Asks::ChangedElsewhere);
    let from = match (route.from.is_empty(), is_changed) {
        (true, _) => "still where it was".to_owned(),
        (false, true) => format!("still in {}", route.from),
        (false, false) => format!("still in {}, as it was", route.from),
    };
    let mut said = match change.stands {
        Stands::Asks(Asks::WouldComeBack) => would_come_back(&moved.come_back, route, calendar),
        Stands::Asks(Asks::ChangedElsewhere) => {
            "Somebody else changed it while it was being moved.".to_owned()
        }
        Stands::Asks(asks) => why_stopped(asks, change.deed).trim().to_owned(),
        Stands::Failed(why) => refused(why, route),
        Stands::OnItsWay { .. } => String::new(),
    };
    said = format!("{said} {it} {from}.");
    let is_ended = is_changed || matches!(change.stands, Stands::Failed(_));
    // Within one account the account says nothing: it is still in it.
    let is_within =
        matches!((&moved.from, &moved.to), (Some(from), Some(to)) if from.account == to.account);
    let there = if is_within { &route.to } else { &route.there };
    if is_ended && moved.has_begun && !there.is_empty() {
        let _ = write!(said, " Nothing of it is left in {there}.");
    }
    if change.guests > 0 && (change.told.invited || change.told.called_off) {
        said.push(' ');
        said.push_str(&may_have_mail(change.guests));
    }
    (title, said.trim().to_owned())
}

/// The guests may have been told of a move that came to nothing.
pub(crate) fn may_have_mail(guests: usize) -> String {
    let who = if guests == 1 {
        "The other person".to_owned()
    } else {
        format!("The {}", people(guests))
    };
    format!(
        "{who} may have got an invitation and its cancellation. This meeting still takes place."
    )
}

/// "Tue 12 January and Tue 26 January were called off, and Personal · Calendar would bring them back."
fn would_come_back(keys: &[OccurrenceKey], route: &Route, calendar: &Calendar) -> String {
    let to = if route.to.is_empty() {
        "the other calendar"
    } else {
        &route.to
    };
    let rest = keys.len().saturating_sub(FEW);
    let mut days: Vec<String> = keys
        .iter()
        .take(FEW)
        .map(|key| short_day(day_of(*key), calendar))
        .collect();
    if rest > 0 {
        days.push(format!("{rest} more"));
    }
    match days.len() {
        0 => format!("Some of its meetings were called off, and {to} would bring them back."),
        1 => format!("{} was called off, and {to} would bring it back.", days[0]),
        _ => format!(
            "{} were called off, and {to} would bring them back.",
            names(&days)
        ),
    }
}

fn refused(why: WhyNot, route: &Route) -> String {
    match why {
        WhyNot::Refused => format!("{} refused it.", route.server),
        WhyNot::NoRoom if !route.there.is_empty() => {
            format!("There is no room left in {}.", route.there)
        }
        WhyNot::CalendarGone => "That calendar isn't there any more.".to_owned(),
        why => why_not(why, route.server).trim().to_owned(),
    }
}

// ----- What would be lost -----

/// One line of the dialog, as `CalendarLoss` draws it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Line {
    pub(crate) icon: &'static str,
    pub(crate) warning: bool,
    pub(crate) title: String,
    pub(crate) words: String,
    /// "Tue 29 December", "other time, other place", and which meeting it is.
    pub(crate) days: Vec<(String, String)>,
    /// Initials, name, answer, words.
    pub(crate) people: Vec<(String, String, String, String)>,
    /// What the server calls it.
    pub(crate) code: String,
    /// A press on a day leads to its meeting.
    pub(crate) opens: bool,
    /// The button of this line alone.
    pub(crate) act: &'static str,
    /// What is said before this line and all after it.
    pub(crate) above: String,
}

/// So many rows stand there before "Show all 14".
pub(crate) const FEW: usize = 3;

/// The day of one meeting of a series.
pub(crate) fn day_of(key: OccurrenceKey) -> Day {
    match key {
        OccurrenceKey::Day(day) => day,
        OccurrenceKey::Floating(time) | OccurrenceKey::Utc(time) => time.day(),
    }
}

/// "Tue 29 December".
pub(crate) fn short_day(day: Day, calendar: &Calendar) -> String {
    format!("{} {}", Calendar::weekday_short(day), date(day, calendar))
}

/// "29 December"; with its year when that is not this one.
pub(crate) fn date(day: Day, calendar: &Calendar) -> String {
    let (year, month, number) = day.date();
    if calendar.today().is_none_or(|today| today.date().0 == year) {
        calendar.day_of_the_year(month, number)
    } else {
        calendar.plain(day)
    }
}

/// "Tue 12 January and Tue 26 January".
fn days_in_a_row(keys: &[OccurrenceKey], calendar: &Calendar) -> String {
    let days: Vec<String> = keys
        .iter()
        .map(|key| short_day(day_of(*key), calendar))
        .collect();
    match days.split_last() {
        None => String::new(),
        Some((only, [])) => only.clone(),
        Some((end, before)) => format!("{} and {end}", before.join(", ")),
    }
}

/// "Lena Fischer, Sam Lee and Paul Novak".
pub(crate) fn names(list: &[String]) -> String {
    match list.split_last() {
        None => String::new(),
        Some((only, [])) => only.clone(),
        Some((end, before)) => format!("{} and {end}", before.join(", ")),
    }
}

/// "other time, other place"; "its own description, Paul Novak invited, 2 answers to this day only".
pub(crate) fn parts(change: &LostChange) -> String {
    let mut said: Vec<String> = Vec::new();
    for part in &change.parts {
        said.push(match part {
            CutPart::Title => "its own title".to_owned(),
            CutPart::Description => "its own description".to_owned(),
            CutPart::Place => "other place".to_owned(),
            CutPart::Time => "other time".to_owned(),
            CutPart::Repeats | CutPart::Other => continue,
            CutPart::People if change.invited.is_empty() => continue,
            CutPart::People => {
                let who: Vec<String> = change
                    .invited
                    .iter()
                    .map(|who| who.label().to_owned())
                    .collect();
                format!("{} invited", names(&who))
            }
            CutPart::Answers if change.answers == 1 => "1 answer to this day only".to_owned(),
            CutPart::Answers => format!("{} answers to this day only", change.answers),
            CutPart::Online => "another way to join".to_owned(),
        });
    }
    let more = change
        .parts
        .iter()
        .any(|part| matches!(part, CutPart::Repeats | CutPart::Other));
    let said = said.join(", ");
    match (said.is_empty(), more) {
        (false, true) => format!("{said}, and something else"),
        (true, true) => "something else".to_owned(),
        (_, false) => said,
    }
}

/// "3 later meetings lose what is different in them".
fn changed(changed: &[LostChange], later: bool, calendar: &Calendar) -> Option<Line> {
    let kind = if later { "later " } else { "" };
    let title = match changed.len() {
        0 => return None,
        1 => format!("1 {kind}meeting loses what is different in it"),
        count => format!("{count} {kind}meetings lose what is different in them"),
    };
    let days = changed
        .iter()
        .map(|change| (short_day(day_of(change.key), calendar), parts(change)))
        .collect();
    Some(Line {
        icon: "pencil",
        title,
        days,
        ..Line::default()
    })
}

const fn said(answer: Answer) -> &'static str {
    match answer {
        Answer::Accepted => "Accepted",
        Answer::Tentative => "Maybe",
        Answer::Declined => "Declined",
        Answer::None => "No answer yet",
    }
}

/// "3 had said yes, 1 maybe".
fn counted(answers: &[LostAnswer]) -> String {
    let count = |wanted| answers.iter().filter(|one| one.answer == wanted).count();
    let mut parts: Vec<String> = Vec::new();
    for (count, word) in [
        (count(Answer::Accepted), "yes"),
        (count(Answer::Tentative), "maybe"),
        (count(Answer::Declined), "no"),
    ] {
        match (count, parts.is_empty()) {
            (0, _) => {}
            (count, true) => parts.push(format!("{count} had said {word}")),
            (count, false) => parts.push(format!("{count} {word}")),
        }
    }
    parts.join(", ")
}

/// Whether somebody wrote words or brings guests: they stand there one by one then.
pub(crate) fn has_words(answers: &[LostAnswer]) -> bool {
    answers
        .iter()
        .any(|one| !one.note.trim().is_empty() || one.guests > 0)
}

/// Initials, name, answer and words of each.
pub(crate) fn rows(answers: &[LostAnswer]) -> Vec<(String, String, String, String)> {
    answers
        .iter()
        .map(|one| {
            let mut words: Vec<String> = Vec::new();
            let note = one.note.trim();
            if !note.is_empty() {
                words.push(format!("“{note}”"));
            }
            if one.guests > 0 {
                words.push(format!("brings {} more", one.guests));
            }
            (
                letters(&one.who),
                one.who.label().to_owned(),
                said(one.answer).to_owned(),
                words.join(", "),
            )
        })
        .collect()
}

/// "Teams", "Meet": the service's name without its maker's.
fn short_name(service: MeetingService) -> &'static str {
    let name = service.name();
    let without = |maker| name.strip_prefix(maker);
    without("Microsoft ")
        .or_else(|| without("Google "))
        .unwrap_or(name)
}

/// Where the lines are said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    /// "This one and all later ones".
    Cut,
    Move,
}

/// What both kinds of loss have in common, after the meetings that differ and the people.
fn common(losses: &CutLosses, at: At, microsoft: bool) -> Vec<Line> {
    let mut lines = Vec::new();
    let (whose, where_to) = match at {
        At::Cut => ("later meetings", "The later meetings have no way to join"),
        At::Move => ("new meeting", "The new meeting has no way to join"),
    };
    match &losses.online {
        None => {}
        Some(LinkLoss::Another(service)) => {
            let chat = if microsoft {
                " Its chat and notes stay with the old one."
            } else {
                ""
            };
            lines.push(Line {
                icon: "video",
                title: format!("There is a new {} link", short_name(*service)),
                words: format!("The old link and phone numbers don't lead to the {whose}.{chat}"),
                ..Line::default()
            });
        }
        Some(LinkLoss::None(service)) => {
            let from = service.map_or_else(
                || "The link can't be made anew there.".to_owned(),
                |service| match at {
                    At::Cut => format!(
                        "The link and the phone number are from {}, and my-mail can't make new ones there.",
                        service.name()
                    ),
                    At::Move => format!(
                        "The link is from {}, and my-mail can't make a new one there.",
                        service.name()
                    ),
                },
            );
            let back = match at {
                At::Cut => "Go back to type a link under Where.",
                At::Move => "Go back to type a link under Where: it comes along.",
            };
            lines.push(Line {
                icon: "warning",
                warning: true,
                title: where_to.to_owned(),
                words: format!("{from} {back}"),
                ..Line::default()
            });
        }
    }
    if !losses.files.is_empty() {
        let (count, all) = (losses.files.len(), names(&losses.files));
        let files = if count == 1 { "file" } else { "files" };
        lines.push(match at {
            At::Cut => Line {
                icon: "attachment",
                title: format!(
                    "{count} {files} {} come along",
                    if count == 1 { "doesn't" } else { "don't" }
                ),
                words: if count == 1 {
                    format!("{all} stays with the old series. Attach it to the new one if it is needed.")
                } else {
                    format!("{all} stay with the old series. Attach them to the new one if they are needed.")
                },
                ..Line::default()
            },
            At::Move => Line {
                icon: "attachment",
                title: format!(
                    "{count} {files} {} deleted with the old event",
                    if count == 1 { "is" } else { "are" }
                ),
                words: format!(
                    "{all}. Go back to save {} first if {} needed.",
                    if count == 1 { "it" } else { "them" },
                    if count == 1 { "it is" } else { "they are" }
                ),
                ..Line::default()
            },
        });
    }
    if !losses.other.is_empty() {
        let count = losses.other.len();
        lines.push(Line {
            icon: "info",
            title: "Something my-mail doesn't know goes too".to_owned(),
            words: format!(
                "{count} unknown {}",
                if count == 1 { "field" } else { "fields" }
            ),
            code: losses.other.join(", "),
            ..Line::default()
        });
    }
    lines
}

/// What is private is to go where nothing can be.
pub(crate) fn not_private() -> Line {
    Line {
        icon: "warning",
        warning: true,
        title: "It isn't private there".to_owned(),
        words: "That calendar has no private events. Whoever can see it sees what this is."
            .to_owned(),
        ..Line::default()
    }
}

/// The lines of "Change this one and all later ones?".
pub(crate) fn cut_lines(losses: &CutLosses, kind: AccountKind, calendar: &Calendar) -> Vec<Line> {
    let mut lines: Vec<Line> = changed(&losses.changed, true, calendar)
        .into_iter()
        .collect();
    if !losses.answers.is_empty() {
        let count = losses.answers.len();
        let by_person = has_words(&losses.answers);
        lines.push(Line {
            icon: "people",
            title: format!(
                "{} {} asked again",
                people(count),
                if count == 1 { "is" } else { "are" }
            ),
            words: if by_person {
                String::new()
            } else {
                format!("Their answers go: {}.", counted(&losses.answers))
            },
            people: if by_person {
                rows(&losses.answers)
            } else {
                Vec::new()
            },
            ..Line::default()
        });
    }
    lines.extend(common(losses, At::Cut, provider(kind) == "Microsoft"));
    lines
}

/// The lines of "Change the whole series?" at Microsoft.
pub(crate) fn whole_lines(losses: &WholeLosses, calendar: &Calendar) -> Vec<Line> {
    let mut lines: Vec<Line> = changed(&losses.changed, false, calendar)
        .into_iter()
        .collect();
    if !losses.called_off.is_empty() {
        let count = losses.called_off.len();
        lines.push(Line {
            icon: "warning",
            warning: true,
            title: format!(
                "{count} called-off {} may come back",
                if count == 1 { "meeting" } else { "meetings" }
            ),
            words: format!(
                "{}. The people in {} could be invited again.",
                days_in_a_row(&losses.called_off, calendar),
                if count == 1 { "it" } else { "them" }
            ),
            ..Line::default()
        });
    }
    lines
}

/// The lines of a move that makes the event anew, with who gets which `mails`, or would get them if it weren't `is_silent`.
pub(crate) fn move_lines(
    mails: MoveMails,
    is_silent: bool,
    losses: &MoveLosses,
    kind: AccountKind,
    calendar: &Calendar,
) -> Vec<Line> {
    let mut lines = Vec::new();
    let (mut two, mut only) = (mails.two, mails.only_cancelled);
    if is_silent && two + only > 0 {
        let count = two + only;
        let (are, whose, they) = if count == 1 {
            ("isn't", "that person's calendar", "that person doesn't")
        } else {
            ("aren't", "their calendars", "they don't")
        };
        lines.push(Line {
            icon: "people",
            title: format!("{} {are} told", people(count)),
            words: format!("The old meeting stays in {whose}, and {they} know of the new one."),
            ..Line::default()
        });
        (two, only) = (0, 0);
    }
    if two > 0 {
        let answers = &losses.event.answers;
        let by_person = has_words(answers);
        let said = counted(answers);
        let again = if said.is_empty() || by_person {
            String::new()
        } else {
            format!(" They are asked again: {said}.")
        };
        lines.push(Line {
            icon: "people",
            title: format!(
                "{} {} two mails",
                people(two),
                if two == 1 { "gets" } else { "get" }
            ),
            words: format!(
                "An invitation to the new meeting, and the cancellation of this one.{again}"
            ),
            people: if by_person { rows(answers) } else { Vec::new() },
            ..Line::default()
        });
    }
    if only > 0 {
        lines.push(Line {
            icon: "people",
            title: format!(
                "{} only {} a cancellation",
                people(only),
                if only == 1 { "gets" } else { "get" }
            ),
            words: "They were invited to single meetings, which don't come along.".to_owned(),
            ..Line::default()
        });
    }
    lines.extend(changed(&losses.event.changed, false, calendar));
    lines.extend(common(
        &losses.event,
        At::Move,
        provider(kind) == "Microsoft",
    ));
    if losses.fields.contains(&EventField::Privacy) {
        lines.push(not_private());
    }
    let rows: Vec<(String, String)> = losses
        .fields
        .iter()
        .filter_map(|field| {
            let (name, words) = match field {
                EventField::Description => ("Text", "without formatting"),
                EventField::Categories => ("Categories", "none"),
                // One can come along: which, nobody says here.
                EventField::Reminder => ("Reminders", "not all of them"),
                EventField::ShowAs => ("Shows as", "the calendar decides"),
                EventField::Title => ("Title", "cut short"),
                EventField::Place => ("Place", "cut short"),
                EventField::Time => ("Time", "in one fixed time zone"),
                EventField::Repeats => ("Short months", "left out, or on their last day"),
                // They have lines of their own, or are no part of an event that is moved.
                EventField::Privacy
                | EventField::People
                | EventField::Online
                | EventField::Files
                | EventField::Note
                | EventField::Proposal => return None,
            };
            Some((name.to_owned(), words.to_owned()))
        })
        .collect();
    if !rows.is_empty() {
        lines.push(Line {
            icon: "info",
            title: "Some things are different there".to_owned(),
            days: rows,
            ..Line::default()
        });
    }
    lines
}

// ----- How it repeats -----

const fn day_number(day: RepeatDay) -> u8 {
    match day {
        RepeatDay::Monday => 0,
        RepeatDay::Tuesday => 1,
        RepeatDay::Wednesday => 2,
        RepeatDay::Thursday => 3,
        RepeatDay::Friday => 4,
        RepeatDay::Saturday => 5,
        RepeatDay::Sunday => 6,
    }
}

const fn week_number(week: WhichWeek) -> u8 {
    match week {
        WhichWeek::First => 1,
        WhichWeek::Second => 2,
        WhichWeek::Third => 3,
        WhichWeek::Fourth => 4,
        WhichWeek::Last => 5,
    }
}

/// "Every second Tuesday", "Every weekday", without its end. "Repeats" where the server says it in a way of its own.
pub(crate) fn repeats(repeats: &Repeats, calendar: &Calendar) -> String {
    let Repeats::By(rule) = repeats else {
        return "Repeats".to_owned();
    };
    let every = rule.every;
    let on_day = |week: WhichWeek, day: RepeatDay| MonthDay::Weekday {
        week: week_number(week),
        days: vec![day_number(day)],
    };
    let pattern = match rule.on {
        RepeatOn::Days => RepeatPattern::Daily { every },
        RepeatOn::Weeks { days, .. } => {
            let mut days: Vec<u8> = days.iter().map(day_number).collect();
            days.sort_unstable();
            if let ([day], 2) = (days.as_slice(), every) {
                return format!("Every second {}", Calendar::day_of_the_week(*day));
            }
            RepeatPattern::Weekly { every, days }
        }
        RepeatOn::MonthDay(day) => RepeatPattern::Monthly {
            every,
            on: MonthDay::Number(day),
        },
        RepeatOn::MonthWeekday(week, day) => RepeatPattern::Monthly {
            every,
            on: on_day(week, day),
        },
        RepeatOn::YearDay(month, day) => RepeatPattern::Yearly {
            every,
            month,
            on: MonthDay::Number(day),
        },
        RepeatOn::YearWeekday(month, week, day) => RepeatPattern::Yearly {
            every,
            month,
            on: on_day(week, day),
        },
    };
    agenda_text::repeats(&my_mail_core::Repeats::Pattern(pattern), calendar)
}

/// "Every second Tuesday until 30 March 2027", "Every Wednesday, 8 times".
pub(crate) fn repeats_until(rule: &Repeats, calendar: &Calendar) -> String {
    let words = repeats(rule, calendar);
    match rule {
        Repeats::By(RepeatRule {
            ends: RepeatEnd::On(day),
            ..
        }) => format!("{words} until {}", calendar.plain(*day)),
        Repeats::By(RepeatRule {
            ends: RepeatEnd::After(1),
            ..
        }) => format!("{words}, 1 time"),
        Repeats::By(RepeatRule {
            ends: RepeatEnd::After(times),
            ..
        }) => format!("{words}, {times} times"),
        _ => words,
    }
}

#[cfg(test)]
#[path = "calendar_change_text_tests.rs"]
mod tests;
