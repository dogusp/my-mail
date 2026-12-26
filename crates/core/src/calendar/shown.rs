//! What a view shows, out of what the store has: pure functions of that, the time and the time zone.

use std::collections::HashMap;

use my_mail_model::{
    AccountId, Answer, CalendarId, Day, EventId, OccurrenceTime, Privacy, ShowAs, Timestamp,
};
use my_mail_provider::calendar::whose;
use my_mail_store::{
    CalendarAnswer, CalendarMonth, CalendarTime, CalendarView, ShownCalendar, ViewRow, Waits,
};

use super::days::{Direction, Stretch, View, Wall, WorkHours, WorkWeek, week_number};
use super::drag::all_overlapping;
use super::form::WrittenEvent;
use super::layout::{self, DayCounts, MARKS, Room};
use super::look::{Look, SHAPES, SWATCHES, looks, nearest_swatch};
use super::pane::Offers;
use super::preferences::Second;
use super::view::{
    AgendaDays, DayList, Fits, Key, ListedCalendar, ListedDay, Meaning, NowLine, Row, Saving,
    SecondClock, ShownDay, ShownView, Title, ViewBody,
};
use crate::agenda::{AccountTrouble, JOIN_EARLY, KeptEvent, Known, Phase, Place};

/// Where and when the user is, and how their week is.
#[derive(Debug, Clone)]
pub(super) struct Here {
    pub(super) now: Timestamp,
    pub(super) wall: Wall,
    pub(super) week: WorkWeek,
    pub(super) work: WorkHours,
    /// The numbers of the weeks are shown.
    pub(super) has_week_numbers: bool,
    /// The clock of a second column of hours.
    pub(super) second: Option<Second>,
}

impl Here {
    pub(super) fn today(&self) -> Day {
        self.wall.day_of(self.now)
    }

    /// The second column of hours beside those of `days`.
    fn second_clock(&self, days: &Stretch) -> Option<SecondClock> {
        let second = self.second.as_ref()?;
        let (here, there) = second.names.clone();
        matches!(days.view, View::Day | View::WorkWeek | View::Week).then(|| SecondClock {
            here,
            there,
            hours: self.wall.hours_in(days.first(), &second.wall),
        })
    }
}

/// How the calendars are to be shown: those there are in their order, with the looks they have.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Listed {
    pub(super) all: Vec<ListedCalendar>,
}

/// The look a calendar was given before; `None` for one that has none yet, or that lost its colour.
fn known_look(calendar: &ShownCalendar) -> Option<Look> {
    let shape = usize::try_from(calendar.own_shape?).ok()?;
    let colour = calendar.own_colour.or(calendar.record.calendar.colour)?;
    Some(Look {
        swatch: nearest_swatch(colour),
        shape: *SHAPES.get(shape)?,
    })
}

impl Listed {
    /// Gives every calendar its look. With it come those whose look has to be stored, so that none changes because another comes.
    pub(super) fn of(
        calendars: &[ShownCalendar],
    ) -> (Self, Vec<(CalendarId, my_mail_store::CalendarLook)>) {
        let known: Vec<_> = calendars
            .iter()
            .map(|one| {
                let colour = one.own_colour.or(one.record.calendar.colour);
                (known_look(one), colour)
            })
            .collect();
        let mut to_store = Vec::new();
        let given = calendars.iter().zip(looks(&known)).zip(&known);
        let all = given
            .map(|((one, look), (before, colour))| {
                if before.is_none() {
                    let shape = SHAPES.iter().position(|shape| *shape == look.shape);
                    to_store.push((
                        one.id,
                        my_mail_store::CalendarLook {
                            is_hidden: one.is_hidden,
                            // The server's stays the server's: it changes with it.
                            own_colour: colour.is_none().then(|| look.rgb()).or(one.own_colour),
                            own_shape: shape.and_then(|shape| shape.try_into().ok()),
                        },
                    ));
                }
                let remote = &one.record.calendar;
                ListedCalendar {
                    id: one.id,
                    account: one.account,
                    name: remote.name.clone(),
                    look,
                    is_hidden: one.is_hidden,
                    is_main: remote.is_main,
                    is_opened: one.is_opened,
                    colleague: one.is_opened.then(|| whose(&remote.id)).flatten(),
                    waits: one.waits,
                    is_going: one.is_going,
                    rights: remote.rights,
                    // These depend on more than the calendar alone, and are said when it is told.
                    is_closed: false,
                    offers: Offers::default(),
                }
            })
            .collect();
        (Self { all }, to_store)
    }

    pub(super) fn get(&self, id: CalendarId) -> Option<&ListedCalendar> {
        self.all.iter().find(|one| one.id == id)
    }

    /// The look of what was kept of an account before its calendars were read: that of its main one, where that is known.
    pub(super) fn main_look(&self, account: AccountId, place: usize) -> Look {
        let main = self
            .all
            .iter()
            .find(|one| one.account == account && one.is_main);
        main.map_or(
            Look {
                swatch: place % SWATCHES.len(),
                shape: SHAPES[place % SHAPES.len()],
            },
            |one| one.look,
        )
    }
}

/// What the store has of the days of a view.
#[derive(Debug, Default)]
pub(super) struct Stored {
    rows: Vec<ViewRow>,
    /// Of a month: what is known of each day, one after the other from the first.
    days: Option<Vec<DayCounts>>,
    pub(super) not_here: Vec<CalendarId>,
    pub(super) is_cut_off: bool,
    first_day_only: Vec<EventId>,
    untold: Vec<EventId>,
    /// These are on their way to another calendar, or didn't get there.
    pub(super) moves: Vec<(EventId, Saving)>,
    /// What was written and not sent, which only this computer has.
    pub(super) written: Vec<WrittenEvent>,
}

impl From<CalendarView> for Stored {
    fn from(view: CalendarView) -> Self {
        Self {
            rows: view.rows,
            days: None,
            not_here: view.not_here,
            is_cut_off: view.is_cut_off,
            first_day_only: view.first_day_only,
            untold: view.untold,
            moves: Vec::new(),
            written: Vec::new(),
        }
    }
}

impl From<CalendarMonth> for Stored {
    fn from(month: CalendarMonth) -> Self {
        let days = month.days.into_iter().map(|day| DayCounts {
            rows: day.shown,
            all: day.all,
        });
        Self {
            rows: month.rows,
            days: Some(days.collect()),
            not_here: month.not_here,
            is_cut_off: month.is_cut_off,
            first_day_only: month.first_day_only,
            untold: month.untold,
            moves: Vec::new(),
            written: Vec::new(),
        }
    }
}

/// How many events of each day of a month have to be known.
pub(super) fn most(room: Room) -> usize {
    match room {
        Room::Lines(lines) => lines.max(1),
        Room::Marks => MARKS,
    }
}

pub(super) fn phase(time: OccurrenceTime, here: &Here) -> Phase {
    let (from, until) = match time {
        OccurrenceTime::Timed(from, until) => (from, until),
        OccurrenceTime::AllDay(first, until) => {
            (here.wall.start_of(first), here.wall.start_of(until))
        }
    };
    if here.now < from {
        Phase::Ahead
    } else if here.now < until {
        Phase::Now
    } else {
        Phase::Past
    }
}

/// Whether "Join" is offered: with a link that is opened, shortly before it begins, and until it is over.
pub(super) fn joins(
    can_join: bool,
    meaning: Meaning,
    time: OccurrenceTime,
    now: Timestamp,
) -> bool {
    let OccurrenceTime::Timed(from, until) = time else {
        return false;
    };
    let early = from.unix_millis().saturating_sub(JOIN_EARLY);
    can_join && meaning != Meaning::Cancelled && now.unix_millis() >= early && now < until
}

pub(super) fn stored_row(
    row: &ViewRow,
    first_only: &[EventId],
    listed: &Listed,
    here: &Here,
) -> Option<Row> {
    let calendar = listed.get(row.calendar)?;
    let signs = row.signs;
    let meaning = Meaning::of(
        row.show_as,
        row.answer,
        signs.is_tentative,
        signs.is_cancelled,
    );
    Some(Row {
        key: Key::Stored {
            event: row.event,
            occurrence: row.key,
        },
        account: calendar.account,
        calendar: Some(calendar.id),
        look: calendar.look,
        title: row.title.as_str().to_owned(),
        place: Place {
            room: row.place.as_str().to_owned(),
            online: None,
        },
        is_online: signs.is_online,
        time: row.time,
        meaning,
        phase: phase(row.time, here),
        saving: match row.waits {
            Waits::Nothing => Saving::Saved,
            Waits::ToBeSaved => Saving::Waiting,
            Waits::Question => Saving::Asks,
            Waits::Failed => Saving::Failed,
        },
        is_private: row.privacy != Privacy::Normal,
        repeats: signs.repeats,
        has_people: signs.has_people,
        joins: joins(signs.can_join, meaning, row.time, here.now),
        is_untold: false,
        is_first_only: first_only.contains(&row.event),
        overlaps: None,
    })
}

pub(super) fn old_row(kept: &KeptEvent, look: Look, here: &Here) -> Row {
    let (entry, facts) = (&kept.entry, kept.entry.facts);
    let time = match entry.time {
        CalendarTime::Timed { start, end } => OccurrenceTime::Timed(start, end),
        CalendarTime::AllDay { first, until } => OccurrenceTime::AllDay(first, until),
    };
    let answer = match entry.answer {
        CalendarAnswer::None => (!entry.people.is_empty()).then_some(Answer::None),
        CalendarAnswer::Organiser => None,
        CalendarAnswer::Accepted => Some(Answer::Accepted),
        CalendarAnswer::Tentative => Some(Answer::Tentative),
        CalendarAnswer::Declined => Some(Answer::Declined),
    };
    let show_as = if facts.busy {
        ShowAs::Busy
    } else {
        ShowAs::Free
    };
    let meaning = Meaning::of(show_as, answer, false, facts.cancelled);
    let is_online = kept.place.online.is_some();
    Row {
        key: Key::Old(kept.id.clone()),
        account: kept.id.account,
        calendar: None,
        look,
        title: entry.title.as_str().to_owned(),
        place: kept.place.clone(),
        is_online,
        time,
        meaning,
        phase: phase(time, here),
        saving: Saving::Saved,
        is_private: facts.private,
        repeats: facts.repeats,
        has_people: !entry.people.is_empty(),
        joins: joins(is_online, meaning, time, here.now),
        is_untold: false,
        is_first_only: false,
        overlaps: None,
    }
}

/// A new event that was written and not sent, where it would be. `place` is that of its account.
fn draft_row(written: &WrittenEvent, listed: &Listed, place: usize, here: &Here) -> Row {
    // What is written can end before it begins.
    let time = match written.time {
        OccurrenceTime::Timed(from, until) => OccurrenceTime::Timed(from, until.max(from)),
        OccurrenceTime::AllDay(first, until) => {
            OccurrenceTime::AllDay(first, until.max(first.plus(1)))
        }
    };
    let calendar = written.calendar.and_then(|id| listed.get(id));
    Row {
        key: Key::Draft(written.id),
        account: written.account,
        calendar: calendar.map(|one| one.id),
        look: calendar.map_or_else(|| listed.main_look(written.account, place), |one| one.look),
        title: written.title.clone(),
        place: Place {
            room: written.place.clone(),
            online: None,
        },
        is_online: written.is_online,
        time,
        meaning: Meaning::Draft,
        phase: phase(time, here),
        saving: Saving::Saved,
        is_private: written.is_private,
        repeats: written.repeats,
        has_people: written.has_people,
        joins: false,
        is_untold: false,
        is_first_only: false,
        overlaps: None,
    }
}

/// Whether some of `time` is on `day`. What has no length is on the day it begins.
fn touches(time: OccurrenceTime, day: Day, wall: &Wall) -> bool {
    match time {
        OccurrenceTime::AllDay(first, until) => first <= day && (day < until || day == first),
        OccurrenceTime::Timed(from, until) => {
            let begins = wall.start_of(day);
            from < wall.start_of(day.plus(1)) && (until > begins || from >= begins)
        }
    }
}

/// Whole days first, then by the time they begin, the longer ones before the others.
fn order(time: OccurrenceTime) -> (bool, i64, std::cmp::Reverse<i64>) {
    match time {
        OccurrenceTime::AllDay(first, until) => (
            false,
            first.epoch_days().into(),
            std::cmp::Reverse(until.epoch_days().into()),
        ),
        OccurrenceTime::Timed(from, until) => (
            true,
            from.unix_millis(),
            std::cmp::Reverse(until.unix_millis()),
        ),
    }
}

/// The events of some days, and of a month what each of its days has.
struct Gathered {
    rows: Vec<Row>,
    counts: Option<Vec<DayCounts>>,
}

/// Puts together what the store has with what was `kept` before, for accounts whose calendars are not here yet.
fn gather(
    stored: &Stored,
    kept: &[KeptEvent],
    accounts: &[AccountId],
    listed: &Listed,
    days: &[Day],
    here: &Here,
) -> Gathered {
    let wall = &here.wall;
    let is_shown = |time| days.iter().any(|day| touches(time, *day, wall));
    // Each with its place in the store's rows, if it is one of them.
    let mut found: Vec<(Option<usize>, Row)> = Vec::new();
    for (place, row) in stored.rows.iter().enumerate() {
        if is_shown(row.time)
            && let Some(shown) = stored_row(row, &stored.first_day_only, listed, here)
        {
            let moved = stored.moves.iter().find(|(event, _)| *event == row.event);
            let shown = Row {
                is_untold: stored.untold.contains(&row.event),
                saving: moved.map_or(shown.saving, |(_, saving)| *saving),
                ..shown
            };
            found.push((Some(place), shown));
        }
    }
    let place_of = |id: AccountId| accounts.iter().position(|account| *account == id);
    for one in &stored.written {
        let row = draft_row(one, listed, place_of(one.account).unwrap_or(0), here);
        if is_shown(row.time) {
            found.push((None, row));
        }
    }
    // Nobody goes to what they declined; the store leaves those out as well.
    let kept = kept.iter();
    for one in kept.filter(|one| one.entry.answer != CalendarAnswer::Declined) {
        let place = place_of(one.id.account).unwrap_or(0);
        let row = old_row(one, listed.main_look(one.id.account, place), here);
        if is_shown(row.time) {
            found.push((None, row));
        }
    }
    found.sort_by_key(|(_, row)| order(row.time));
    let counts = stored.days.as_ref().map(|counts| {
        let places: HashMap<usize, usize> = found
            .iter()
            .enumerate()
            .filter_map(|(now, (before, _))| Some(((*before)?, now)))
            .collect();
        let with_old = |(day, counts): (&Day, &DayCounts)| {
            let mut rows: Vec<usize> = counts
                .rows
                .iter()
                .filter_map(|place| places.get(place).copied())
                .collect();
            let old = found
                .iter()
                .enumerate()
                .filter(|(_, (before, row))| before.is_none() && touches(row.time, *day, wall));
            let old: Vec<usize> = old.map(|(place, _)| place).collect();
            // One whose calendar went between two looks into the store is not counted either.
            let gone = counts.rows.len() - rows.len();
            let all = (counts.all + old.len()).saturating_sub(gone);
            rows.extend(old);
            rows.sort_unstable();
            DayCounts { rows, all }
        };
        days.iter().zip(counts).map(with_old).collect()
    });
    let mut rows: Vec<Row> = found.into_iter().map(|(_, row)| row).collect();
    let busy: Vec<(usize, Timestamp, Timestamp)> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.meaning.takes_time())
        .filter_map(|(place, row)| match row.time {
            OccurrenceTime::Timed(start, end) if start < end => Some((place, start, end)),
            _ => None,
        })
        .collect();
    for (place, found) in all_overlapping(&busy) {
        rows[place].overlaps = Some(found);
    }
    Gathered { rows, counts }
}

fn title(stretch: &Stretch) -> Title {
    match stretch.view {
        View::Month => {
            let (_, _, date) = stretch.anchor.date();
            Title::Month(stretch.anchor.plus(1 - i32::from(date)))
        }
        View::Agenda => Title::AgendaFrom(stretch.first()),
        View::Day | View::Week | View::WorkWeek if stretch.first() == stretch.last() => {
            Title::Day(stretch.first())
        }
        View::Day | View::Week | View::WorkWeek => Title::Days(stretch.first(), stretch.last()),
    }
}

/// One day with its events, as places in `rows`.
fn listed_day(day: Day, rows: &[Row], wall: &Wall) -> ListedDay {
    let on = rows.iter().enumerate();
    let on = on.filter(|(_, row)| touches(row.time, day, wall));
    let (all_day, timed): (Vec<_>, Vec<_>) =
        on.partition(|(_, row)| layout::is_bar(row.time, wall));
    let places = |found: Vec<(usize, &Row)>| found.into_iter().map(|(place, _)| place).collect();
    ListedDay {
        day,
        all_day: places(all_day),
        timed: places(timed),
    }
}

fn agenda(days: &[Day], rows: &[Row], here: &Here) -> AgendaDays {
    let today = here.today();
    let days: Vec<ListedDay> = days
        .iter()
        .map(|day| listed_day(*day, rows, &here.wall))
        .filter(|day| day.day == today || !day.all_day.is_empty() || !day.timed.is_empty())
        .collect();
    let begun = days.iter().find(|day| day.day == today).map_or(0, |day| {
        let has_begun = |place: &&usize| rows[**place].phase != Phase::Ahead;
        day.timed.iter().filter(has_begun).count()
    });
    AgendaDays { days, begun }
}

/// What a view is asked for.
#[derive(Debug, Clone)]
pub(super) struct Asked {
    pub(super) request: u64,
    pub(super) stretch: Stretch,
    pub(super) fits: Fits,
}

/// What is known of the accounts, for a view.
#[derive(Debug, Clone)]
pub(super) struct Standing {
    pub(super) known: Known,
    pub(super) troubles: Vec<AccountTrouble>,
}

/// Everything of a view.
pub(super) fn view(
    asked: &Asked,
    stored: &Stored,
    kept: &[KeptEvent],
    accounts: &[AccountId],
    listed: &Listed,
    standing: Standing,
    here: &Here,
) -> ShownView {
    let Asked {
        request,
        stretch,
        fits,
    } = asked;
    let days = &stretch.days;
    let Gathered { rows, counts } = gather(stored, kept, accounts, listed, days, here);
    let times: Vec<OccurrenceTime> = rows.iter().map(|row| row.time).collect();
    let on = |day: Day| {
        let on = rows
            .iter()
            .filter(move |row| touches(row.time, day, &here.wall));
        let on: Vec<bool> = on.map(|row| layout::is_bar(row.time, &here.wall)).collect();
        (on.len(), on.into_iter().filter(|is_bar| *is_bar).count())
    };
    let (today, month) = (here.today(), stretch.anchor.date());
    let shown_days: Vec<ShownDay> = days
        .iter()
        .enumerate()
        .map(|(place, day)| {
            let (known, all_day) = on(*day);
            let counted = counts.as_ref().and_then(|counts| counts.get(place));
            ShownDay {
                day: *day,
                is_today: *day == today,
                is_work_day: here.week.is_work_day(*day),
                is_of_month: day.date().0 == month.0 && day.date().1 == month.1,
                week: week_number(*day, here.week.starts),
                events: counted.map_or(known, |counts| counts.all),
                all_day,
            }
        })
        .collect();
    let body = match (stretch.view, counts) {
        (View::Month, counts) => ViewBody::Month(layout::month(
            &times,
            &counts.unwrap_or_else(|| vec![DayCounts::default(); days.len()]),
            stretch.first(),
            &here.wall,
            fits.month,
        )),
        (View::Agenda, _) => ViewBody::Agenda(agenda(days, &rows, here)),
        (View::Day | View::Week | View::WorkWeek, _) => {
            ViewBody::Hours(layout::grid(&times, days, &here.wall, fits.columns))
        }
    };
    let week = shown_days.first().map(|day| day.week).filter(|week| {
        let is_one = shown_days.iter().all(|day| day.week == *week);
        is_one && here.has_week_numbers && !matches!(stretch.view, View::Month | View::Agenda)
    });
    ShownView {
        request: *request,
        view: stretch.view,
        title: title(stretch),
        week,
        week_numbers: here.has_week_numbers,
        earlier: stretch.next(Direction::Earlier, &here.week),
        later: stretch.next(Direction::Later, &here.week),
        days: shown_days,
        rows,
        body,
        // The hub knows it.
        chosen: None,
        work: here.work,
        now: NowLine::on(days, here.now, &here.wall),
        second_clock: here.second_clock(stretch),
        known: standing.known,
        troubles: standing.troubles,
        not_here: stored.not_here.clone(),
        is_cut_off: stored.is_cut_off,
    }
}

/// Everything of one day.
pub(super) fn day_list(
    day: Day,
    stored: &Stored,
    kept: &[KeptEvent],
    accounts: &[AccountId],
    listed: &Listed,
    here: &Here,
) -> DayList {
    let Gathered { rows, .. } = gather(stored, kept, accounts, listed, &[day], here);
    DayList {
        list: listed_day(day, &rows, &here.wall),
        rows,
    }
}

/// A view without anything in it, where nothing can be known.
pub(super) fn empty(asked: &Asked, known: Known, here: &Here) -> ShownView {
    let standing = Standing {
        known,
        troubles: Vec::new(),
    };
    let (stored, listed) = (Stored::default(), Listed::default());
    view(asked, &stored, &[], &[], &listed, standing, here)
}
