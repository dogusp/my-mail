//! The words of an event's form (DESIGN §3.29, §6). Everything here is an approved sentence; where DESIGN has none for a case, less is said
//! and not something new (`words-calendar.md`). Plain Rust, tested without Qt.

use my_mail_core::calendar::{
    Elsewhere, EventField, EventTime, FormFields, FormProblem, FormValue, Key, MeetingService,
    Overlap, Privacy, RepeatDay, RepeatEnd, RepeatOn, RepeatRule, Repeats, ShowAs, ShownForm,
    WordsStand,
};
use my_mail_core::{CategoryName, Day, OccurrenceTime, Timestamp};

use super::agenda_text::{self, ordinal};
use super::calendar_change_text::{people, quoted, repeats_until};
use super::event_time as time;
use super::when::Calendar;

/// A line of a menu of the form.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Choice {
    pub(crate) id: &'static str,
    pub(crate) text: String,
    pub(crate) group: &'static str,
    pub(crate) chosen: bool,
}

/// The lines of one menu.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Choices(pub(crate) Vec<Choice>);

/// What stands under When, for the view.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Warnings(pub(crate) Vec<Warning>);

/// Something under When.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Warning {
    pub(crate) icon: &'static str,
    pub(crate) text: String,
    pub(crate) tone: &'static str,
}

/// What is said over the rows, and what can be done about it: ids and words.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Over {
    pub(crate) icon: &'static str,
    pub(crate) text: String,
    pub(crate) actions: Vec<(&'static str, &'static str)>,
}

/// What has to be put right before it can be sent: the field, by the view's name for it, and the words; both may be empty.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Wrong {
    pub(crate) field: &'static str,
    pub(crate) text: &'static str,
}

/// The same while the event is on its way to another calendar.
pub(crate) const STILL_MOVING: &str = "Still being moved.";
pub(crate) const NO_TIME: &str = "Type a time like 08:00.";
/// Under the calendar of an event that is saved already.
pub(crate) const SAVE_FIRST: &str = "Save your other changes first.";
pub(crate) const NO_ADDRESS: &str = "This isn't a valid address";
const GONE: &str = "This event is gone. Somebody deleted it meanwhile.";
const PUBLIC: &str =
    "Events in this calendar can't be private. Everybody who sees the calendar would see it.";
const NOT_READ: &str = "my-mail couldn't read all of this event yet, so nothing can be saved. It tries again by itself.";
const PICTURES: &str = "The pictures in this text would be lost when you change it.";

pub(crate) fn window_title(title: &str, is_change: bool) -> String {
    match (is_change, title.trim()) {
        (true, title) => format!("Edit {}", quoted(title)),
        (false, "") => "New event".to_owned(),
        (false, title) => title.to_owned(),
    }
}

/// "Send", "Send changes to 5 people", "Save". `hear` is everybody who gets mail: those who are in it now and those who are taken out.
pub(crate) fn act(form: &ShownForm, hear: usize) -> String {
    match (form.sends, form.is_change) {
        (false, _) => "Save".to_owned(),
        (true, true) if hear > 0 => format!("Send changes to {}", people(hear)),
        // Of a change that only a room is told, too.
        (true, _) => "Send".to_owned(),
    }
}

/// Why it can't be sent. A problem without a field is said in the notice over the rows, or in the toast.
pub(crate) const fn wrong(problem: FormProblem) -> Wrong {
    let (field, text) = match problem {
        FormProblem::NoCalendar => ("calendar", "Give the event a calendar."),
        FormProblem::EndBeforeStart => ("until", "The end is before the start."),
        FormProblem::NotPrivateThere => ("calendar", PUBLIC),
        // What is wrong with it stands on its card.
        FormProblem::File => ("files", ""),
        FormProblem::Repeats(_)
        | FormProblem::ChangedElsewhere
        | FormProblem::Gone
        | FormProblem::WordsTooLong
        | FormProblem::FilesComing => ("", ""),
    };
    Wrong { field, text }
}

/// "Overlaps with Supplier call, 13:30–14:00", "Overlaps with Supplier call and 2 more".
fn overlaps(all: &[Overlap], calendar: &Calendar) -> Option<Warning> {
    let first = all.first()?;
    let mut text = agenda_text::overlaps(Some(&first.title), all.len() - 1);
    if let ([_], OccurrenceTime::Timed(start, end)) = (all, first.time) {
        text = format!("{text}, {}", agenda_text::span(start, end, calendar));
    }
    Some(Warning {
        icon: "warning",
        text,
        tone: "warning",
    })
}

/// What stands under When: what stops it first, and then what is only to be known.
pub(crate) fn warnings(form: &ShownForm, wrong: &Wrong, calendar: &Calendar) -> Vec<Warning> {
    let mut found = Vec::new();
    if !matches!(wrong.field, "" | "people" | "files") {
        found.push(Warning {
            icon: "error",
            text: wrong.text.to_owned(),
            tone: "negative",
        });
    }
    found.extend(not_kept(&form.not_kept).map(|text| Warning {
        icon: "warning",
        text,
        tone: "warning",
    }));
    found.extend(overlaps(&form.overlaps, calendar));
    if form.is_outside_work {
        found.push(Warning {
            icon: "clock",
            text: "Outside your working hours".to_owned(),
            tone: "muted",
        });
    }
    found
}

/// "the category", "the category and the online meeting", "its time, place and text".
fn listed(all: &[&str]) -> String {
    match all {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What the chosen calendar has no place for, in one line.
fn not_kept(fields: &[EventField]) -> Option<String> {
    match fields {
        [EventField::ShowAs] => {
            return Some("This calendar can't keep how the event shows you to others.".to_owned());
        }
        [EventField::Online] => return Some("This calendar has no online meetings.".to_owned()),
        _ => {}
    }
    let all: Vec<&str> = [
        (EventField::Categories, "the category"),
        (EventField::ShowAs, "how it shows you to others"),
        (EventField::Online, "the online meeting"),
        (EventField::Files, "the attached files"),
    ]
    .into_iter()
    .filter_map(|(field, words)| fields.contains(&field).then_some(words))
    .collect();
    (!all.is_empty()).then(|| format!("This calendar can't keep {}.", listed(&all)))
}

/// "2 people in this meeting can't be shown here, so its people can't be changed."
pub(crate) fn people_note(form: &ShownForm) -> String {
    if form.unread_people == 0 {
        return String::new();
    }
    format!(
        "{} in this meeting can't be shown here, so its people can't be changed.",
        people(form.unread_people)
    )
}

fn is_today(at: Timestamp, calendar: &Calendar) -> bool {
    calendar.day_of(at) == calendar.today()
}

/// When it is now, by its own clocks: "at 14:00–15:00" on the day it has in the form too, else "on Thursday 17 December, 14:00–15:00", or
/// "on Thursday 17 December, all day". The hours alone would hide that it is on another day.
fn other_time(theirs: &EventTime, mine: &EventTime, calendar: &Calendar) -> String {
    let (first, last) = (time::first_day(theirs), time::last_day(theirs));
    let (first_name, last_name) = (calendar.date(first), calendar.date(last));
    let Some((from, until)) = time::hours(theirs) else {
        return if first == last {
            format!("on {first_name}, all day")
        } else {
            format!("on {first_name} – {last_name}")
        };
    };
    let clock = |(hour, minute)| calendar.hour(hour, minute);
    let (from, until) = (clock(from), clock(until));
    let had_hours = time::hours(mine).is_some();
    if had_hours && (time::first_day(mine), time::last_day(mine)) == (first, last) {
        format!("at {from}–{until}")
    } else if first == last {
        format!("on {first_name}, {from}–{until}")
    } else {
        format!("on {first_name}, {from} – {last_name}, {until}")
    }
}

/// What the event says now, where the approved words can say all of what is different.
fn says_now(theirs: &Elsewhere, mine: &FormFields, calendar: &Calendar) -> Option<String> {
    let (now, place) = (&theirs.now, theirs.now.place.trim());
    match theirs.fields.as_slice() {
        [EventField::Place] if !place.is_empty() => Some(format!("it is in {place} now")),
        [EventField::Time] => {
            let when = other_time(&now.time, &mine.time, calendar);
            Some(format!("it is {when} now"))
        }
        [EventField::Title] => Some(format!("it is called {} now", quoted(now.title.trim()))),
        [EventField::People] => Some("its people are others now".to_owned()),
        [] | [_] => None,
        fields => {
            let names = [
                (EventField::Title, "title"),
                (EventField::Time, "time"),
                (EventField::Place, "place"),
                (EventField::People, "people"),
                (EventField::Description, "text"),
            ];
            let all: Vec<&str> = names
                .into_iter()
                .filter_map(|(field, name)| fields.contains(&field).then_some(name))
                .collect();
            // Naming a part of it would say that the rest is as it was.
            (all.len() == fields.len()).then(|| format!("its {} are others now", listed(&all)))
        }
    }
}

/// "This meeting was also changed, at 09:41: it is in Room 2 now.", "…, on 14 December: …". Which program it was changed in is not known,
/// so it isn't said.
fn elsewhere(theirs: &Elsewhere, mine: &FormFields, calendar: &Calendar) -> String {
    let at = if is_today(theirs.at, calendar) {
        format!("at {}", calendar.time(theirs.at))
    } else {
        format!("on {}", calendar.since(theirs.at))
    };
    let now = says_now(theirs, mine, calendar).map_or_else(String::new, |now| format!(": {now}"));
    format!("This meeting was also changed, {at}{now}.")
}

/// What the notice over the rows is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Said {
    Gone,
    /// "Save as a new event" was pressed: what that does.
    AsNew,
    Elsewhere,
    NotRead,
    Before,
    Pictures,
}

/// The first of what has to be said. `is_known`: the user goes on with what was written before; `asks_new`: "Save as a new event" waits
/// for a yes.
pub(crate) fn said(form: &ShownForm, is_known: bool, asks_new: bool) -> Option<Said> {
    if form.problems.contains(&FormProblem::Gone) {
        Some(if asks_new { Said::AsNew } else { Said::Gone })
    } else if form.elsewhere.is_some() {
        Some(Said::Elsewhere)
    } else if form.words == WordsStand::CannotBeRead {
        Some(Said::NotRead)
    } else if form.written_at.is_some() && !is_known {
        Some(Said::Before)
    } else if form.loses_pictures {
        Some(Said::Pictures)
    } else {
        None
    }
}

/// Whether a new event in its place is more than that: people get mail, or one meeting leaves its series.
pub(crate) fn asks_before_new(form: &ShownForm) -> bool {
    let is_of_series = matches!(
        form.key,
        Some(Key::Stored {
            occurrence: Some(_),
            ..
        })
    );
    is_of_series || !form.says.people.is_empty()
}

/// The notice over the rows.
pub(crate) fn notice(form: &ShownForm, about: Option<Said>, calendar: &Calendar) -> Over {
    let over = |icon, text: String, actions| Over {
        icon,
        text,
        actions,
    };
    match about {
        None => Over::default(),
        Some(Said::Gone) => over(
            "warning",
            GONE.to_owned(),
            vec![("as-new", "Save as a new event"), ("discard", "Discard")],
        ),
        Some(Said::AsNew) => over(
            "warning",
            if form.says.people.is_empty() {
                "This makes a new event.".to_owned()
            } else {
                "This makes a new event. Everybody in it gets a new invitation.".to_owned()
            },
            vec![("go-on-new", "Go on"), ("go-back", "Go back")],
        ),
        Some(Said::Elsewhere) => over(
            "info",
            form.elsewhere.as_ref().map_or_else(String::new, |theirs| {
                elsewhere(theirs, &form.says, calendar)
            }),
            vec![("take-over", "Take that over"), ("keep-mine", "Keep mine")],
        ),
        Some(Said::NotRead) => over("warning", NOT_READ.to_owned(), Vec::new()),
        Some(Said::Before) => over(
            "info",
            form.written_at.map_or_else(String::new, |at| {
                let from = if is_today(at, calendar) {
                    calendar.time(at)
                } else {
                    calendar.since(at)
                };
                format!("Your changes from {from} aren't sent yet.")
            }),
            vec![("go-on", "Go on"), ("start-over", "Discard")],
        ),
        Some(Said::Pictures) => over("info", PICTURES.to_owned(), Vec::new()),
    }
}

// ----- Repeating -----

/// The rules the menu offers for an event that begins on `first`.
fn simple(first: Day, starts: RepeatDay) -> [(&'static str, RepeatOn); 5] {
    let (_, month, date) = first.date();
    let weekly = |days: &[RepeatDay]| RepeatOn::Weeks {
        days: days.iter().copied().collect(),
        starts,
    };
    [
        ("day", RepeatOn::Days),
        ("weekday", weekly(&RepeatDay::ALL[..5])),
        ("week", weekly(&[RepeatDay::of(first)])),
        ("month", RepeatOn::MonthDay(date)),
        ("year", RepeatOn::YearDay(month, date)),
    ]
}

/// The rule of a line of the menu.
pub(crate) fn rule_of(id: &str, first: Day, starts: RepeatDay) -> Option<RepeatRule> {
    let all = simple(first, starts);
    let (_, on) = all.into_iter().find(|(known, _)| *known == id)?;
    Some(RepeatRule {
        every: 1,
        on,
        ends: RepeatEnd::Never,
    })
}

/// The same days, however the week begins: with one week between them that makes no difference.
fn is_same(one: RepeatOn, other: RepeatOn) -> bool {
    match (one, other) {
        (RepeatOn::Weeks { days, .. }, RepeatOn::Weeks { days: others, .. }) => days == others,
        (one, other) => one == other,
    }
}

fn line_of(rule: &RepeatRule, first: Day) -> &'static str {
    let all = simple(first, RepeatDay::Monday);
    let known = all.into_iter().find(|(_, on)| is_same(*on, rule.on));
    match known {
        Some((id, _)) if rule.every == 1 && rule.ends == RepeatEnd::Never => id,
        _ => "else",
    }
}

/// "Every week on Wednesday", "Every month on the 16th".
fn simple_words(id: &str, first: Day, calendar: &Calendar) -> String {
    let (_, month, date) = first.date();
    match id {
        "none" => "Doesn't repeat".to_owned(),
        "day" => "Every day".to_owned(),
        "weekday" => "Every weekday".to_owned(),
        "week" => format!("Every week on {}", Calendar::weekday(first)),
        "month" => format!("Every month on the {}", ordinal(date)),
        "year" => format!("Every year on {}", calendar.day_of_the_year(month, date)),
        _ => "Something else…".to_owned(),
    }
}

/// How it repeats, on its button.
pub(crate) fn repeat_text(form: &ShownForm, calendar: &Calendar) -> String {
    let first = time::first_day(&form.says.time);
    match &form.says.repeats {
        None => simple_words("none", first, calendar),
        Some(Repeats::OwnWay(_)) => "Stays as it is".to_owned(),
        Some(repeats @ Repeats::By(rule)) => match line_of(rule, first) {
            "else" => repeats_until(repeats, calendar),
            id => simple_words(id, first, calendar),
        },
    }
}

/// The menu of it; empty where it stays as it is.
pub(crate) fn repeats(form: &ShownForm, calendar: &Calendar) -> Vec<Choice> {
    let first = time::first_day(&form.says.time);
    let chosen = match &form.says.repeats {
        None => "none",
        Some(Repeats::By(rule)) => line_of(rule, first),
        Some(Repeats::OwnWay(_)) => return Vec::new(),
    };
    [
        ("none", "1"),
        ("day", "2"),
        ("weekday", "2"),
        ("week", "2"),
        ("month", "2"),
        ("year", "2"),
        ("else", "3"),
    ]
    .into_iter()
    .map(|(id, group)| Choice {
        id,
        text: simple_words(id, first, calendar),
        group,
        chosen: id == chosen,
    })
    .collect()
}

// ----- The menus of the last row -----

pub(crate) const fn show_as(show_as: ShowAs) -> &'static str {
    match show_as {
        ShowAs::Free => "Free",
        ShowAs::Busy => "Busy",
        ShowAs::Tentative => "Maybe",
        ShowAs::Away => "Away",
        ShowAs::Elsewhere => "Working elsewhere",
    }
}

pub(crate) fn shows_as_text(form: &ShownForm) -> String {
    show_as(form.says.show_as).to_owned()
}

fn choice(text: String, chosen: bool) -> Choice {
    Choice {
        text,
        chosen,
        ..Choice::default()
    }
}

pub(crate) fn shows_as(form: &ShownForm) -> Vec<Choice> {
    let all = form.offers.show_as.iter();
    all.map(|one| choice(show_as(*one).to_owned(), *one == form.says.show_as))
        .collect()
}

/// Minutes before the start; for whole days before the day begins.
const HOURS: [u32; 8] = [0, 5, 10, 15, 30, 60, 120, 1_440];
const DAYS: [u32; 4] = [0, 1_440, 2 * 1_440, 7 * 1_440];

/// "15 minutes before", "1 day before".
pub(crate) fn before(minutes: u32) -> String {
    let (count, unit) = match minutes {
        minutes if minutes % 1_440 == 0 => (minutes / 1_440, "day"),
        minutes if minutes % 60 == 0 => (minutes / 60, "hour"),
        minutes => (minutes, "minute"),
    };
    let ending = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{ending} before")
}

pub(crate) fn reminder_text(reminder: Option<u32>) -> String {
    match reminder {
        None => "No reminder".to_owned(),
        Some(0) => "At the start".to_owned(),
        Some(minutes) => before(minutes),
    }
}

/// The reminders one can choose, the event's own among them.
pub(crate) fn reminder_values(form: &ShownForm) -> Vec<Option<u32>> {
    let usual: &[u32] = if time::hours(&form.says.time).is_none() {
        &DAYS
    } else {
        &HOURS
    };
    let mut all: Vec<u32> = usual.iter().copied().chain(form.says.reminder).collect();
    all.sort_unstable();
    all.dedup();
    [None]
        .into_iter()
        .chain(all.into_iter().map(Some))
        .collect()
}

pub(crate) fn reminders(form: &ShownForm) -> Vec<Choice> {
    reminder_values(form)
        .into_iter()
        .map(|one| choice(reminder_text(one), one == form.says.reminder))
        .collect()
}

/// The categories of the account and those the event has, each once.
pub(crate) fn category_names(form: &ShownForm, known: &[CategoryName]) -> Vec<CategoryName> {
    if !form.offers.categories {
        return Vec::new();
    }
    let mut all: Vec<CategoryName> = known.to_vec();
    for own in &form.says.categories {
        if all.iter().all(|one| one.key() != own.key()) {
            all.push(own.clone());
        }
    }
    all
}

fn has(form: &ShownForm, name: &CategoryName) -> bool {
    let own = form.says.categories.iter();
    own.map(CategoryName::key).any(|key| key == name.key())
}

pub(crate) fn category_text(form: &ShownForm) -> String {
    let names: Vec<&str> = form
        .says
        .categories
        .iter()
        .map(CategoryName::as_str)
        .collect();
    if names.is_empty() {
        "Category".to_owned()
    } else {
        names.join(", ")
    }
}

/// "None" and the categories; nothing where the calendar has none.
pub(crate) fn categories(form: &ShownForm, known: &[CategoryName]) -> Vec<Choice> {
    let names = category_names(form, known);
    if names.is_empty() {
        return Vec::new();
    }
    let none = Choice {
        group: "1",
        ..choice("None".to_owned(), form.says.categories.is_empty())
    };
    let rest = names.iter().map(|name| Choice {
        group: "2",
        ..choice(name.as_str().to_owned(), has(form, name))
    });
    [none].into_iter().chain(rest).collect()
}

/// What a press on a line of that menu makes: "None" takes all of them, and any other line puts one on or takes it off.
pub(crate) fn toggled(form: &ShownForm, known: &[CategoryName], line: usize) -> Option<FormValue> {
    let mut own = form.says.categories.clone();
    match line.checked_sub(1) {
        None => own.clear(),
        Some(at) => {
            let name = category_names(form, known).into_iter().nth(at)?;
            if has(form, &name) {
                own.retain(|one| one.key() != name.key());
            } else {
                own.push(name);
            }
        }
    }
    Some(FormValue::Categories(own))
}

/// "Teams meeting", or the service as people call it.
pub(crate) const fn online(service: Option<MeetingService>) -> &'static str {
    match service {
        None => "",
        Some(MeetingService::Teams) => "Teams meeting",
        Some(service) => service.name(),
    }
}

pub(crate) const fn is_private(privacy: Privacy) -> bool {
    !matches!(privacy, Privacy::Normal)
}

#[cfg(test)]
#[path = "event_form_text_tests.rs"]
pub(in crate::bridge) mod tests;
