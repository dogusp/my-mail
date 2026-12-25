//! What is said of the calendars themselves (DESIGN §3.27): their rows, the question before one is deleted, and why something can't be
//! done with one. Plain Rust, tested without Qt.

use my_mail_core::calendar::{
    Deed, Goes, ListCannot, NextEvent, Removal, Stands, WaitingChange, WhyNot,
};
use my_mail_core::{OccurrenceTime, utf16_marks};

use super::actions_text::STORAGE;
use super::calendar_change_text::{not_saved, quoted, short_day, why_stopped};
use super::message_text::given_name;
use super::when::Calendar;

/// What a new calendar is called until it has a name.
pub(crate) const NEW: &str = "New calendar";

/// "Delete “Team events”?" and what goes with it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Question {
    pub(crate) title: String,
    /// What happens to its events.
    pub(crate) text: String,
    /// What else is so, each in a line.
    pub(crate) details: String,
    /// What is always so, last and `muted`.
    pub(crate) remark: &'static str,
}

/// `for_new` is where new events go afterwards, as "Work · Calendar"; empty when they went elsewhere before.
pub(crate) fn question(name: &str, goes: &Goes, for_new: &str, calendar: &Calendar) -> Question {
    let contents = &goes.contents;
    let mut lines = Vec::new();
    if let Some(next) = &contents.next {
        lines.push(format!("The next one is {}.", when(next, calendar)));
    }
    if let Some(first) = contents.invited.first() {
        let more = contents.invited_count.saturating_sub(1);
        let (more, cancel) = match more {
            0 => (String::new(), "Cancel it first"),
            more => (format!(" and {more} more"), "Cancel those first"),
        };
        lines.push(format!(
            "You invited people to {}{more}. They may not be told. {cancel} if they should know.",
            quoted(first.title.as_str())
        ));
    }
    match contents.changes {
        0 => {}
        1 => lines.push("1 change that isn't saved online yet is lost.".to_owned()),
        many => lines.push(format!(
            "{many} changes that aren't saved online yet are lost."
        )),
    }
    if !for_new.is_empty() {
        lines.push(format!("New events go to {for_new} from then on."));
    }
    Question {
        title: format!("Delete {}?", quoted(name)),
        text: format!(
            "{} This can't be undone.",
            events(contents.events, contents.is_all)
        ),
        details: lines.join("\n"),
        remark: "If you share it with others, they lose it too.",
    }
}

fn events(count: u32, is_all: bool) -> String {
    match (count, is_all) {
        (0, true) => "It has no events.".to_owned(),
        (1, true) => "Its only event is deleted too.".to_owned(),
        (count, true) => format!("Its {count} events are deleted too."),
        // "It has no events" could be wrong.
        (0, false) => "Its events are deleted too.".to_owned(),
        (count, false) => format!("Its events are deleted too, at least {count} of them."),
    }
}

/// "“Offsite”, Fri 18 December, 10:00"; a whole day has no time.
fn when(next: &NextEvent, calendar: &Calendar) -> String {
    let title = quoted(next.title.as_str());
    match next.time {
        OccurrenceTime::Timed(from, _) => match calendar.day_of(from) {
            Some(day) => format!(
                "{title}, {}, {}",
                short_day(day, calendar),
                calendar.time_of_day(from)
            ),
            None => title,
        },
        OccurrenceTime::AllDay(first, _) => format!("{title}, {}", short_day(first, calendar)),
    }
}

/// Why "Delete calendar…" is off, under its name; empty where it is not.
pub(crate) fn why_off(removal: Removal, provider: &str) -> String {
    match removal {
        Removal::Yes | Removal::FromList | Removal::Going => String::new(),
        Removal::Main => "Invitations arrive here, so it can't be deleted.".to_owned(),
        Removal::NotAllowed => not_allowed(provider),
        Removal::Offline => "You're offline.".to_owned(),
        Removal::StillMoving => "An event is still being moved.".to_owned(),
    }
}

/// "Google doesn't allow it."
pub(crate) fn not_allowed(provider: &str) -> String {
    format!("{provider} doesn't allow it.")
}

/// It was to be deleted and is the one that can't be, or whose server says no. One that is shown can be hidden, which the words offer.
pub(crate) fn not_deleted(
    is_main: bool,
    name: &str,
    account: &str,
    provider: &str,
    is_hidden: bool,
) -> String {
    let name = quoted(name);
    let words = if is_main {
        format!("Invitations to {account} arrive in {name}, so it can't be deleted.")
    } else {
        format!("{provider} doesn't allow {name} to be deleted.")
    };
    if is_hidden {
        words
    } else {
        format!("{words} You can hide it.")
    }
}

/// The toast after "Take out of my list".
pub(crate) fn taken_out(name: &str) -> String {
    let first = given_name(name).unwrap_or(name);
    format!(
        "Took {} out of your list. {first} still has it.",
        quoted(name)
    )
}

/// It can't be taken out of the list yet.
pub(crate) fn has_changes(changes: u32) -> String {
    match changes {
        1 => {
            "1 change in this calendar isn't saved online yet. Take it out of your list when it is."
                .to_owned()
        }
        many => format!(
            "{many} changes in this calendar aren't saved online yet. Take it out of your list when \
             they are."
        ),
    }
}

/// A colleague no longer shares it, or the account may no longer look at it.
pub(crate) const NO_ACCESS: &str = "No access to this calendar any more";

/// What is wrong with a name, at the field; `None` where it isn't the name.
pub(crate) fn name_problem(why: ListCannot, typed: &str, provider: &str) -> Option<String> {
    Some(match why {
        ListCannot::NoName => "A calendar needs a name.".to_owned(),
        ListCannot::NameTooLong => "That name is too long.".to_owned(),
        ListCannot::NameTaken => {
            let typed = typed.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("There is already a calendar called {typed} here.")
        }
        ListCannot::NotAllowed => not_allowed(provider),
        ListCannot::NotWritten => STORAGE.to_owned(),
        ListCannot::Offline | ListCannot::StillMoving | ListCannot::HasChanges(_) => {
            return why_not(why);
        }
        // There is nothing left to name, or no name is refused for it.
        ListCannot::Gone | ListCannot::Main => return None,
    })
}

/// It was removed, here or elsewhere, while something was asked of it.
pub(crate) const GONE: &str = "That calendar isn't there any more.";

/// Something in it is on its way to the server.
pub(crate) const NOT_ONLINE: &str =
    "Changes in this calendar aren't saved online yet. Try again when they are.";

/// Why something with a calendar was not done; `None` for what has another place to be said in.
pub(crate) fn why_not(why: ListCannot) -> Option<String> {
    match why {
        ListCannot::Gone => Some(GONE.to_owned()),
        ListCannot::NotAllowed => Some("That calendar can't do that.".to_owned()),
        ListCannot::Offline => Some(why_off(Removal::Offline, "")),
        ListCannot::StillMoving => Some(why_off(Removal::StillMoving, "")),
        ListCannot::HasChanges(_) => Some(NOT_ONLINE.to_owned()),
        ListCannot::Main
        | ListCannot::NoName
        | ListCannot::NameTooLong
        | ListCannot::NameTaken
        | ListCannot::NotWritten => None,
    }
}

/// The server didn't take a change of a calendar itself.
pub(crate) fn not_changed(change: &WaitingChange, provider: &str) -> String {
    let name = quoted(&change.title);
    match (change.deed, change.stands) {
        (Deed::DeleteCalendar, _) => {
            format!("Couldn't delete {name}. It is still there with its events.")
        }
        (_, Stands::Failed(WhyNot::NotAllowed)) => {
            format!("Couldn't save {name}. {}", not_allowed(provider))
        }
        (_, Stands::Failed(why)) => not_saved(&change.title, why, provider),
        (deed, Stands::Asks(asks)) => {
            format!("Couldn't save {name}.{}", why_stopped(asks, deed))
        }
        (_, Stands::OnItsWay { .. }) => format!("Couldn't save {name}."),
    }
}

/// "Move to Team events", and the marks for the name in it.
pub(crate) fn drop_text(name: &str) -> (String, String) {
    let text = format!("Move to {name}");
    let start = text.len() - name.len();
    let marks = utf16_marks(&text, std::slice::from_ref(&(start..text.len())));
    (text, marks)
}

#[cfg(test)]
#[path = "calendars_text_tests.rs"]
mod tests;
