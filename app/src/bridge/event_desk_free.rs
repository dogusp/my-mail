//! "When everybody can" of a form (DESIGN §3.29, §3.44), the rooms and places used before, and whom to invite: what `FreeTimes` and
//! `EventSuggestions` show, and what a press there does. Plain Rust, tested without Qt. Who is free is the core's (`FreeTimes`); here it gets
//! its words, and whoever isn't known is never called free.
//!
//! Beside the form a time that is chosen counts at once. On the page of a narrow window it counts once it is used ([`Panel::found`]).

use my_mail_core::calendar::{
    AttendeeKind, EventTime, FormAct, FormValue, FreeTimes, NotFree, NotFreeThen, PersonsTimes,
    Taken, UsedPlace, Verdict, Wall, matching_places, moments, on_own_clock, on_the_wall,
};
use my_mail_core::writing::{RecipientList, Whom};
use my_mail_core::{Day, EmailAddress, Event, OccurrenceTime, Recipient, Timestamp, initials};

use super::super::agenda_text::span;
use super::super::calendar_change_text::short_day;
use super::super::calendar_view::editing::moment;
use super::super::event_form_text::Warning;
use super::super::when::Calendar;
use super::super::whom_view::{Act as SearchAct, Line, Picked, Search};
use super::{Around, Effect, EventDesk, FormId, Row, Sheet};

const MINUTE: i64 = 60_000;
const DAY: i64 = 1_440;
/// Times go by quarters of an hour here.
const QUARTER: i64 = 15;
/// How long an event is that has no hours yet.
const HOUR: i64 = 60;

/// What the panel of a form has beside the event's own time.
#[derive(Default)]
pub(super) struct Panel {
    times: Option<Box<FreeTimes>>,
    places: Vec<UsedPlace>,
    /// Another day than the event's is looked at.
    pub(super) day: Option<Day>,
    /// Another time is being looked for, and counts once it is used.
    found: Option<EventTime>,
    /// The pointer is down.
    pulled: Option<Pulled>,
}

/// A time that is being drawn, in minutes of the day that is shown.
#[derive(Clone, Copy)]
struct Pulled {
    anchor: i64,
    from: i64,
    until: i64,
    /// The pointer left the quarter it came down in: from there on it says how long the event is.
    is_out: bool,
}

/// Whom to invite, for what is typed in a row.
#[derive(Default)]
pub(super) struct Inviting {
    /// The row in which one types, and the number of the question to the core.
    asked: Option<(Row, u64)>,
    search: Search,
}

/// A suggested time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Suggested {
    pub(crate) title: String,
    pub(crate) note: String,
    pub(crate) chosen: bool,
}

/// The suggested times.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct SuggestedTimes(pub(crate) Vec<Suggested>);

/// A time somebody isn't free, in minutes of the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) from: i32,
    pub(crate) until: i32,
    pub(crate) kind: &'static str,
}

/// The day of one person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Column {
    pub(crate) initials: String,
    pub(crate) name: String,
    pub(crate) known: bool,
    pub(crate) blocks: Vec<Block>,
    pub(crate) spoken: String,
}

/// The day of everybody, the user first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Columns(pub(crate) Vec<Column>);

/// What `FreeTimes` shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct FreeFace {
    pub(crate) suggestions: SuggestedTimes,
    pub(crate) note: String,
    pub(crate) day_text: String,
    pub(crate) widest_time: String,
    pub(crate) hours: Vec<String>,
    pub(crate) work_from: i32,
    pub(crate) columns: Columns,
    /// The event's own time in minutes; -1 when it is on another day.
    pub(crate) from: i32,
    pub(crate) until: i32,
    pub(crate) time_text: String,
    pub(crate) spoken: String,
    pub(crate) chosen_text: String,
    pub(crate) short_text: String,
    pub(crate) short_good: bool,
    pub(crate) open_text: &'static str,
}

/// What is said of the place.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct PlaceFace {
    /// The names that fit what is typed.
    pub(crate) names: Vec<String>,
    /// "Free then", "Taken until 14:30"; empty where nothing is known of it.
    pub(crate) note: String,
    pub(crate) is_good: bool,
}

// ----- The words -----

/// Whoever it is, in a sentence.
fn called(who: &PersonsTimes) -> &str {
    if who.name.trim().is_empty() {
        who.who.as_str()
    } else {
        who.name.trim()
    }
}

/// "14:30", or with its day where that is another one than the event's: "Friday, 09:00", a week on and later "Fri 25 December, 09:00".
fn until_when(until: Timestamp, day: Option<Day>, calendar: &Calendar) -> String {
    let time = calendar.time_of_day(until);
    match calendar.day_of(until) {
        Some(on) if Some(on) != day => {
            let is_near = day.is_some_and(|day| on < day.plus(7));
            let named = if is_near {
                Calendar::weekday(on).to_owned()
            } else {
                short_day(on, calendar)
            };
            format!("{named}, {time}")
        }
        _ => time,
    }
}

/// "Jonas Weber is busy until 14:30", "Lena Fischer is away", "Mara Lindqvist may be busy until 16:00".
fn cannot_come(
    times: &FreeTimes,
    one: &NotFreeThen,
    day: Option<Day>,
    calendar: &Calendar,
) -> Option<String> {
    let who = called(times.people.get(one.person)?);
    let until = until_when(one.until, day, calendar);
    Some(match one.how {
        NotFree::Away => format!("{who} is away"),
        NotFree::Busy => format!("{who} is busy until {until}"),
        NotFree::Maybe => format!("{who} may be busy until {until}"),
    })
}

/// Whether nobody of whom something is known has anything then. Not said while somebody is still being asked about.
fn all_are_free(times: &FreeTimes, verdict: &Verdict) -> bool {
    let is_waiting = times.is_asking && !verdict.not_known.is_empty();
    verdict.not_free.is_empty() && verdict.free > 0 && !is_waiting
}

/// So many are named; the others are counted.
const NAMED: usize = 2;

/// So many as are named, and how many `more` there are.
fn counted(mut said: Vec<String>, more_do: &str) -> Vec<String> {
    let more = said.len().saturating_sub(NAMED);
    if more == 0 {
        return said;
    }
    said.truncate(NAMED);
    vec![format!("{} and {more} more {more_do}", said.join(", "))]
}

/// "All free · Sam Lee isn't known", "Lena Fischer is away", "Jonas Weber is busy until 14:30, Lena Fischer is away and 2 more can't". Those who
/// only may be busy are none of the ones who can't, and are counted by themselves.
fn note(times: &FreeTimes, verdict: &Verdict, day: Option<Day>, calendar: &Calendar) -> String {
    let said = |are_sure: bool| -> Vec<String> {
        let those = verdict.not_free.iter();
        those
            .filter(|one| (one.how != NotFree::Maybe) == are_sure)
            .filter_map(|one| cannot_come(times, one, day, calendar))
            .collect()
    };
    let mut parts = counted(said(true), "can't");
    parts.extend(counted(said(false), "may be busy"));
    if all_are_free(times, verdict) {
        parts.push("All free".to_owned());
    }
    // Whoever is just being asked about may be known in a moment.
    if !times.is_asking {
        let unknown = verdict.not_known.iter();
        let unknown: Vec<&PersonsTimes> = unknown
            .filter_map(|person| times.people.get(*person))
            .collect();
        if unknown.len() > NAMED {
            parts.push(format!("{} aren't known", unknown.len()));
        } else {
            let one = |who: &&PersonsTimes| format!("{} isn't known", called(who));
            parts.extend(unknown.iter().map(one));
        }
    }
    parts.join(" · ")
}

/// "three", "12".
fn number(count: usize) -> String {
    const WORDS: [&str; 10] = [
        "none", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine",
    ];
    WORDS
        .get(count)
        .map_or_else(|| count.to_string(), |word| (*word).to_owned())
}

/// "three free, one not known", for whoever hears it.
fn counts(times: &FreeTimes, verdict: &Verdict) -> String {
    let how = |how| verdict.not_free.iter().filter(|one| one.how == how).count();
    let not_known = if times.is_asking {
        0
    } else {
        verdict.not_known.len()
    };
    let all = [
        (verdict.free, "free"),
        (how(NotFree::Busy), "busy"),
        (how(NotFree::Away), "away"),
        (how(NotFree::Maybe), "maybe"),
        (not_known, "not known"),
    ];
    let said = all.into_iter().filter(|(count, _)| *count > 0);
    let said: Vec<String> = said
        .map(|(count, what)| format!("{} {what}", number(count)))
        .collect();
    said.join(", ")
}

const fn kind(how: NotFree) -> &'static str {
    match how {
        NotFree::Busy => "busy",
        NotFree::Maybe => "maybe",
        NotFree::Away => "away",
    }
}

// ----- Times -----

/// The minute of a day that is not over.
fn whole(minute: i64) -> i32 {
    i32::try_from(minute.clamp(0, DAY)).unwrap_or(0)
}

/// The moment a minute of a day is; one after its last hour is of the next day.
fn at_minute(day: Day, minute: i64, wall: &Wall) -> Timestamp {
    let on = day.plus(i32::try_from(minute.div_euclid(DAY)).unwrap_or(0));
    let minute = u16::try_from(minute.rem_euclid(DAY)).unwrap_or(0);
    moment(on, minute, wall)
}

fn after(at: Timestamp, minutes: i64) -> Timestamp {
    Timestamp::from_unix_millis(at.unix_millis().saturating_add(minutes * MINUTE))
}

/// Its beginning and its end; `None` for whole days.
fn hours_of(time: &EventTime, wall: &Wall) -> Option<(Timestamp, Timestamp)> {
    match moments(time, wall) {
        OccurrenceTime::Timed(start, end) => Some((start, end.max(start))),
        OccurrenceTime::AllDay(..) => None,
    }
}

/// The day it begins on, on the clock of the wall.
fn day_of(time: &EventTime, wall: &Wall) -> Day {
    match moments(time, wall) {
        OccurrenceTime::Timed(start, _) => wall.day_of(start),
        OccurrenceTime::AllDay(first, _) => first,
    }
}

/// Where a time is on that day, in minutes; `None` when it begins on another one.
fn place(time: &EventTime, day: Day, wall: &Wall) -> Option<(i64, i64)> {
    let (start, end) = hours_of(time, wall)?;
    let (from, until) = (wall.at(start), wall.at(end));
    let until = if until.day > day {
        DAY
    } else {
        i64::from(until.minute)
    };
    (from.day == day).then_some((i64::from(from.minute), until))
}

/// What of somebody's time is on that day.
fn blocks(taken: &[Taken], day: Day, wall: &Wall) -> Vec<Block> {
    let (begins, ends) = (wall.start_of(day), wall.start_of(day.plus(1)));
    let on_it = taken
        .iter()
        .filter(|one| one.from < ends && one.until > begins);
    on_it
        .map(|one| {
            let from = if one.from <= begins {
                0
            } else {
                i32::from(wall.at(one.from).minute)
            };
            let until = if one.until >= ends {
                whole(DAY)
            } else {
                i32::from(wall.at(one.until).minute)
            };
            Block {
                from,
                until: until.max(from),
                kind: kind(one.how),
            }
        })
        .collect()
}

/// "Jonas Weber: busy 13:00 to 14:30."
fn spoken_day(name: &str, known: bool, blocks: &[Block], calendar: &Calendar) -> String {
    let hour = |minute: i32| {
        let minute = minute.rem_euclid(1_440);
        let of = |part: i32| u8::try_from(part).unwrap_or(0);
        calendar.hour(of(minute / 60), of(minute % 60))
    };
    let said: Vec<String> = blocks
        .iter()
        .map(|one| match (one.from, one.until) {
            (0, 1_440) => format!("{} all day", one.kind),
            (from, until) => format!("{} {} to {}", one.kind, hour(from), hour(until)),
        })
        .collect();
    match (known, said.is_empty()) {
        (false, _) => format!("{name}: not known."),
        (true, true) => format!("{name}: free."),
        (true, false) => format!("{name}: {}.", said.join(", ")),
    }
}

fn column(
    (name, initials): (&str, String),
    taken: Option<&[Taken]>,
    day: Day,
    around: &Around<'_>,
) -> Column {
    let blocks = taken.map_or_else(Vec::new, |taken| blocks(taken, day, around.wall));
    Column {
        initials,
        name: name.to_owned(),
        known: taken.is_some(),
        spoken: spoken_day(name, taken.is_some(), &blocks, around.calendar),
        blocks,
    }
}

impl Panel {
    /// What is known stays, and what the user did with it goes.
    pub(super) fn begun_anew(self) -> Self {
        Self {
            times: self.times,
            places: self.places,
            ..Self::default()
        }
    }

    pub(super) fn hear_times(&mut self, times: Box<FreeTimes>) {
        self.times = Some(times);
    }

    pub(super) fn hear_places(&mut self, places: Vec<UsedPlace>) {
        self.places = places;
    }
}

impl Sheet {
    /// The time the panel is about: the event's own, or the one that is being looked for.
    fn looked_at(&self) -> Option<&EventTime> {
        let own = self.own.as_ref().map(|own| &own.time.shown);
        self.panel.found.as_ref().or(own)
    }

    fn day_shown(&self, wall: &Wall) -> Option<Day> {
        let day = self.panel.day;
        day.or_else(|| self.looked_at().map(|time| day_of(time, wall)))
    }

    /// What is known of everybody at that time; `None` where nothing was asked for that day, or it has no hours.
    fn verdict(&self, time: &EventTime, wall: &Wall) -> Option<(&FreeTimes, Verdict)> {
        let times = self.panel.times.as_deref()?;
        let (start, end) = hours_of(time, wall)?;
        times
            .covers(wall.day_of(start))
            .then(|| (times, times.verdict(start, end)))
    }

    /// What stands under When about the people: who can't at the time it has.
    pub(super) fn who_cannot_come(&self, around: &Around<'_>) -> Vec<Warning> {
        let Some(own) = &self.own else {
            return Vec::new();
        };
        let time = &own.time.shown;
        let Some((times, verdict)) = self.verdict(time, around.wall) else {
            return Vec::new();
        };
        let day = Some(day_of(time, around.wall));
        // That the room is taken stands at the room.
        let room = self.room_there(times);
        let told_there = |one: &&NotFreeThen| Some(one.person) == room && one.how != NotFree::Maybe;
        verdict
            .not_free
            .iter()
            .filter(|one| !told_there(one))
            .filter_map(|one| cannot_come(times, one, day, around.calendar))
            .map(|text| Warning {
                icon: "warning",
                text,
                tone: "warning",
            })
            .collect()
    }

    /// The room that stands in Where, as its place among the people.
    fn room_there(&self, times: &FreeTimes) -> Option<usize> {
        let typed = self.own.as_ref()?.place.shown.trim();
        let mut people = times.people.iter();
        people.position(|one| one.kind == AttendeeKind::Resource && one.name.trim() == typed)
    }

    /// The places that fit what stands in Where, and whether the room there is free then or until when it is taken.
    pub(super) fn place_face(&self, around: &Around<'_>) -> PlaceFace {
        let Some(own) = &self.own else {
            return PlaceFace::default();
        };
        let places = &self.panel.places;
        let names = matching_places(places, own.place.shown.trim())
            .into_iter()
            .filter_map(|at| places.get(at))
            .map(|place| place.name.as_str().to_owned())
            .collect();
        let time = &own.time.shown;
        let said = self
            .verdict(time, around.wall)
            .and_then(|(times, verdict)| {
                let room = self.room_there(times)?;
                if verdict.not_known.contains(&room) {
                    return None;
                }
                match verdict.not_free.iter().find(|one| one.person == room) {
                    None => Some(("Free then".to_owned(), true)),
                    // Whether it is taken at all isn't known: that is said as of a person.
                    Some(one) if one.how == NotFree::Maybe => None,
                    Some(one) => {
                        let day = Some(day_of(time, around.wall));
                        let until = until_when(one.until, day, around.calendar);
                        Some((format!("Taken until {until}"), false))
                    }
                }
            });
        let (note, is_good) = said.unwrap_or_default();
        PlaceFace {
            names,
            note,
            is_good,
        }
    }

    fn columns(&self, times: &FreeTimes, day: Day, around: &Around<'_>) -> Columns {
        let is_known = times.covers(day);
        let own = times.mine.as_deref().filter(|_| is_known);
        let mut columns = vec![column(("You", "YO".to_owned()), own, day, around)];
        columns.extend(times.people.iter().map(|one| {
            let name = called(one);
            let taken = one.taken.as_deref().filter(|_| is_known);
            let letters = initials(name, one.who.as_str());
            column((name, letters), taken, day, around)
        }));
        Columns(columns)
    }

    fn suggested(&self, times: &FreeTimes, around: &Around<'_>) -> SuggestedTimes {
        let now = self
            .looked_at()
            .and_then(|time| hours_of(time, around.wall));
        let all = times.suggestions.iter().map(|(from, until)| {
            let day = around.wall.day_of(*from);
            let verdict = times.verdict(*from, *until);
            Suggested {
                title: format!(
                    "{}, {}",
                    short_day(day, around.calendar),
                    span(*from, *until, around.calendar)
                ),
                note: note(times, &verdict, Some(day), around.calendar),
                chosen: now == Some((*from, *until)),
            }
        });
        SuggestedTimes(all.collect())
    }

    /// The time that is chosen, in words and as minutes of the day that is shown.
    fn show_time(&self, day: Day, around: &Around<'_>, face: &mut FreeFace) {
        let (calendar, wall) = (around.calendar, around.wall);
        let Some(time) = self.looked_at() else {
            return;
        };
        let drawn = self.panel.pulled.map(|at| (at.from, at.until));
        let on_day = drawn.or_else(|| place(time, day, wall));
        (face.from, face.until) =
            on_day.map_or((-1, -1), |(from, until)| (whole(from), whole(until)));
        let hours = match drawn {
            Some((from, until)) => Some((at_minute(day, from, wall), at_minute(day, until, wall))),
            None => hours_of(time, wall),
        };
        let Some((start, end)) = hours else {
            // Whole days are at no hour of theirs.
            face.chosen_text = format!("{}, all day", short_day(day_of(time, wall), calendar));
            return;
        };
        let on = wall.day_of(start);
        face.time_text = span(start, end, calendar);
        face.chosen_text = format!("{}, {}", short_day(on, calendar), face.time_text);
        let (start_text, end_text) = (calendar.time_of_day(start), calendar.time_of_day(end));
        let known = self.panel.times.as_deref().filter(|times| times.covers(on));
        let known = known.map(|times| (times, times.verdict(start, end)));
        let said = known
            .as_ref()
            .map_or_else(String::new, |(times, verdict)| counts(times, verdict));
        face.spoken = if said.is_empty() {
            format!("{start_text} to {end_text}.")
        } else {
            format!("{start_text} to {end_text}: {said}.")
        };
        if let Some((times, verdict)) = known {
            face.short_text = note(times, &verdict, Some(on), calendar);
            face.short_good = all_are_free(times, &verdict);
        }
    }
}

impl EventDesk {
    // ----- When everybody can -----

    /// What `FreeTimes` shows; `None` for a form that is gone or not there yet.
    pub(crate) fn free_face(&self, form: FormId, around: &Around<'_>) -> Option<FreeFace> {
        let sheet = self.sheets.get(&form)?;
        let own = sheet.own.as_ref()?;
        let day = sheet.day_shown(around.wall)?;
        let hours: Vec<String> = (0..24)
            .map(|hour| around.calendar.hour_name(hour))
            .collect();
        let widest = hours.iter().max_by_key(|hour| hour.chars().count());
        let mut face = FreeFace {
            day_text: around.calendar.date(day),
            widest_time: widest.cloned().unwrap_or_default(),
            hours,
            open_text: "Your day…",
            ..FreeFace::default()
        };
        sheet.show_time(day, around, &mut face);
        if let Some(times) = sheet.panel.times.as_deref() {
            face.work_from = i32::from(times.work.from);
            face.suggestions = sheet.suggested(times, around);
            face.columns = sheet.columns(times, day, around);
            if !times.people.is_empty() {
                face.open_text = "Find a time…";
            }
            if times.can_ask == Some(false) && !own.people.shown.is_empty() {
                let account = sheet
                    .shown
                    .as_deref()
                    .and_then(|form| self.account_of(form));
                let account = account.map_or("", |id| self.data.name(id));
                face.note =
                    format!("{account} can't show when others are free. This is your own day.");
            }
        }
        Some(face)
    }

    /// The panel of a form that can be changed.
    fn panel(&mut self, form: FormId) -> Option<&mut Sheet> {
        self.sheets.get_mut(&form).filter(|sheet| sheet.is_open())
    }

    /// Asks for the days around the one that is shown when nothing was said of it yet.
    fn ask_for_day(&mut self, form: FormId, wall: &Wall) {
        let sheet = self.sheets.get(&form);
        let day = sheet.and_then(|sheet| {
            let day = sheet.day_shown(wall)?;
            let times = sheet.panel.times.as_deref()?;
            (!times.covers(day)).then_some(day)
        });
        if let Some(day) = day {
            self.act(form, FormAct::LookAtDay(day));
        }
    }

    /// The event is at this time, or would be.
    fn put_at(&mut self, form: FormId, start: Timestamp, end: Timestamp, wall: &Wall) {
        let Some(sheet) = self.panel(form) else {
            return;
        };
        let Some(now) = sheet.looked_at() else {
            return;
        };
        let hours = OccurrenceTime::Timed(start, end);
        // Whole days have no clock of their own.
        let time = match now {
            EventTime::AllDay { .. } => on_the_wall(hours, wall),
            EventTime::Timed { .. } => on_own_clock(now, hours, wall),
        };
        let Some(time) = time else {
            return;
        };
        sheet.panel.day = None;
        if sheet.panel.found.is_some() {
            sheet.panel.found = Some(time);
        } else {
            self.set_time(form, |sheet, _| {
                sheet.unread = None;
                Some(time)
            });
        }
        self.ask_for_day(form, wall);
    }

    pub(crate) fn choose_suggestion(&mut self, form: FormId, index: usize, wall: &Wall) {
        let times = self
            .sheets
            .get(&form)
            .and_then(|one| one.panel.times.as_deref());
        if let Some((from, until)) = times.and_then(|times| times.suggestions.get(index).copied()) {
            self.put_at(form, from, until, wall);
        }
    }

    /// The day before the one that is shown, or after it.
    pub(crate) fn go_day(&mut self, form: FormId, step: i32, wall: &Wall) {
        if let Some(sheet) = self.sheets.get_mut(&form)
            && let Some(day) = sheet.day_shown(wall)
        {
            sheet.panel.pulled = None;
            sheet.panel.day = Some(day.plus(step.signum()));
            self.ask_for_day(form, wall);
        }
    }

    /// The pointer came down at this minute of the day that is shown: the event begins there, as long as it is.
    pub(crate) fn press_at(&mut self, form: FormId, minute: i64, wall: &Wall) {
        let Some(sheet) = self.panel(form) else {
            return;
        };
        let length = sheet
            .looked_at()
            .and_then(|time| hours_of(time, wall))
            .map_or(HOUR, |(start, end)| {
                ((end.unix_millis() - start.unix_millis()) / MINUTE).max(QUARTER)
            });
        let anchor = minute.clamp(0, DAY - 1) / QUARTER * QUARTER;
        sheet.panel.pulled = Some(Pulled {
            anchor,
            from: anchor,
            until: anchor + length,
            is_out: false,
        });
    }

    /// It went to this minute with the button down.
    pub(crate) fn pull_to(&mut self, form: FormId, minute: i64) {
        let Some(pulled) = self
            .sheets
            .get_mut(&form)
            .and_then(|one| one.panel.pulled.as_mut())
        else {
            return;
        };
        let minute = minute.clamp(0, DAY);
        // A hand that shakes while it presses makes no event of a quarter.
        pulled.is_out |= minute.min(DAY - 1) / QUARTER * QUARTER != pulled.anchor;
        if pulled.is_out {
            if minute < pulled.anchor {
                pulled.from = minute / QUARTER * QUARTER;
                pulled.until = pulled.anchor + QUARTER;
            } else {
                pulled.from = pulled.anchor;
                pulled.until =
                    ((minute + QUARTER - 1) / QUARTER * QUARTER).max(pulled.anchor + QUARTER);
            }
        }
    }

    /// The button is up: that is its time.
    pub(crate) fn let_go(&mut self, form: FormId, wall: &Wall) {
        let Some(sheet) = self.sheets.get_mut(&form) else {
            return;
        };
        if let (Some(pulled), Some(day)) = (sheet.panel.pulled.take(), sheet.day_shown(wall)) {
            let start = at_minute(day, pulled.from, wall);
            let end = at_minute(day, pulled.until, wall);
            self.put_at(form, start, end.max(start), wall);
        }
    }

    /// The keys move the event by quarters of an hour, or its end (`is_end`). One that is on another day comes to the one that is shown.
    pub(crate) fn nudge(&mut self, form: FormId, step: i32, is_end: bool, wall: &Wall) {
        let Some(sheet) = self.panel(form) else {
            return;
        };
        let (Some(time), Some(day)) = (sheet.looked_at(), sheet.day_shown(wall)) else {
            return;
        };
        let by = i64::from(step) * QUARTER;
        let hours = hours_of(time, wall);
        let (start, end) = match hours {
            Some((start, end)) if wall.day_of(start) == day && is_end => {
                (start, after(end, by).max(after(start, QUARTER)))
            }
            Some((start, end)) if wall.day_of(start) == day => (after(start, by), after(end, by)),
            Some((start, end)) => {
                let begins = at_minute(day, i64::from(wall.at(start).minute), wall);
                let length = (end.unix_millis() - start.unix_millis()) / MINUTE;
                (begins, after(begins, length))
            }
            None => {
                let times = sheet.panel.times.as_deref();
                let from = times.map_or(9 * HOUR, |times| i64::from(times.work.from));
                let begins = at_minute(day, from, wall);
                (begins, after(begins, HOUR))
            }
        };
        self.put_at(form, start, end, wall);
    }

    /// Another time is looked for, on a page of its own.
    pub(crate) fn begin_finding(&mut self, form: FormId) {
        if let Some(sheet) = self.panel(form) {
            sheet.panel.found = sheet.own.as_ref().map(|own| own.time.shown.clone());
            (sheet.panel.day, sheet.panel.pulled) = (None, None);
        }
    }

    /// The time that was found is the event's.
    pub(crate) fn use_found(&mut self, form: FormId) {
        let found = self
            .sheets
            .get_mut(&form)
            .and_then(|sheet| sheet.panel.found.take());
        if let Some(found) = found {
            self.set_time(form, |sheet, _| {
                sheet.unread = None;
                Some(found)
            });
        }
    }

    /// It stays when it was.
    pub(crate) fn drop_found(&mut self, form: FormId, wall: &Wall) {
        if let Some(sheet) = self.sheets.get_mut(&form) {
            (sheet.panel.found, sheet.panel.day, sheet.panel.pulled) = (None, None, None);
            self.ask_for_day(form, wall);
        }
    }

    // ----- Where -----

    /// One of the places that fit was chosen. A room that can be booked is invited with it.
    pub(crate) fn choose_place(&mut self, form: FormId, index: usize) {
        self.write(form, |sheet, own| {
            let places = &sheet.panel.places;
            let at = matching_places(places, own.place.shown.trim());
            let place = at.get(index).and_then(|at| places.get(*at))?;
            let name = place.name.as_str().to_owned();
            own.place.change(name.clone());
            let is_fixed = sheet
                .shown
                .as_ref()
                .is_some_and(|form| form.unread_people > 0);
            // Whoever can't be read would be uninvited with a change of the people.
            Some(match place.room.clone().filter(|_| !is_fixed) {
                Some(address) => FormValue::Room { name, address },
                None => FormValue::Place(name),
            })
        });
    }

    // ----- Whom to invite -----

    /// Looks for people for what is typed in a row.
    pub(crate) fn find_people(&mut self, form: FormId, row: Row, text: &str) {
        if text.trim().is_empty() {
            return self.no_people(form);
        }
        self.asked += 1;
        let request = self.asked;
        let Some(sheet) = self.panel(form) else {
            return;
        };
        let people = sheet.own.iter().flat_map(|own| own.people.shown.iter());
        let there: Vec<_> = people.map(|one| one.address.clone()).collect();
        let inviting = &mut sheet.inviting;
        if inviting.asked.is_some_and(|(of, _)| of != row) {
            // The other row: nobody was asked for there.
            inviting.search.clear();
        }
        inviting.asked = Some((row, request));
        let addresses = there.iter().map(EmailAddress::as_str);
        inviting.search.look_for(text, addresses);
        self.effects.push(Effect::Find {
            request,
            text: text.to_owned(),
            there,
        });
        self.search_acts(form);
    }

    /// What follows from what was done with a form's search.
    pub(super) fn search_acts(&mut self, form: FormId) {
        let Some(sheet) = self.sheets.get_mut(&form) else {
            return;
        };
        let acts = sheet.inviting.search.take_acts();
        self.effects.extend(acts.into_iter().map(|act| match act {
            SearchAct::Send(command) => Effect::Core(command),
            SearchAct::Allow(attempt, account) => Effect::Allow(attempt, account),
        }));
    }

    pub(super) fn found_people(&mut self, request: u64, whom: &Whom) {
        let mut sheets = self.sheets.iter_mut();
        let asked = sheets.find_map(|(form, sheet)| {
            let is_it = sheet.inviting.asked.is_some_and(|(_, of)| of == request);
            is_it.then_some((*form, sheet))
        });
        if let Some((form, sheet)) = asked {
            sheet.inviting.search.found(whom);
            self.search_acts(form);
        }
    }

    /// News of a directory or of the permission for it: each form knows its own questions.
    pub(super) fn directory_told(&mut self, event: &Event) -> bool {
        let mut is_known = false;
        let forms: Vec<FormId> = self.sheets.keys().copied().collect();
        for form in forms {
            if let Some(sheet) = self.sheets.get_mut(&form) {
                is_known |= sheet.inviting.search.apply(event);
            }
            self.search_acts(form);
        }
        is_known
    }

    /// Whether whom to invite is being looked for.
    pub(crate) fn is_inviting(&self, form: FormId) -> bool {
        let sheet = self.sheets.get(&form);
        sheet.is_some_and(|sheet| sheet.inviting.asked.is_some())
    }

    pub(crate) fn no_people(&mut self, form: FormId) {
        if let Some(sheet) = self.sheets.get_mut(&form) {
            sheet.inviting.asked = None;
            sheet.inviting.search.clear();
            self.search_acts(form);
        }
    }

    /// The rows under the field in which one types.
    pub(crate) fn people_found(&self, form: FormId) -> Vec<Line> {
        let name = |account| self.data.name(account).to_owned();
        self.sheets
            .get(&form)
            .map_or_else(Vec::new, |sheet| sheet.inviting.search.lines(&name))
    }

    /// One of them is invited, in the row that asked: of a group everybody in it who isn't invited yet, each on their own.
    pub(crate) fn invite(&mut self, form: FormId, index: usize) {
        let Some(sheet) = self.sheets.get_mut(&form) else {
            return;
        };
        let Some((row, _)) = sheet.inviting.asked else {
            return;
        };
        let picked = sheet.inviting.search.choose(index);
        self.search_acts(form);
        let people = match picked {
            Some(Picked::Person(person)) => person.to_string(),
            Some(Picked::Group(group)) => {
                // Whoever is invited already stays in the row they are in: nobody chose them here.
                let rows = self.sheets.get(&form).map(|sheet| &sheet.rows);
                let is_invited = |who: &Recipient| {
                    let mut all = rows
                        .into_iter()
                        .flatten()
                        .flat_map(RecipientList::recipients);
                    all.any(|one| one.key() == who.key())
                };
                let people = group.people().iter().filter(|one| !is_invited(one));
                let people: Vec<_> = people.map(ToString::to_string).collect();
                people.join(", ")
            }
            // A directory was asked, or it is a line that is only read.
            None => return,
        };
        self.add(form, row, &people);
        self.no_people(form);
    }
}

#[cfg(test)]
#[path = "event_desk_free_tests.rs"]
mod tests;
