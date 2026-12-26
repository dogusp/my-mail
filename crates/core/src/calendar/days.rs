//! The user's wall clock, and the days a view shows.

use jiff::civil;
use jiff::tz::TimeZone;
use my_mail_model::{Day, Timestamp, Weekday, Weekdays};

use crate::times::plus_months;

pub(super) const MINUTE: i64 = 60_000;
/// The minutes a clock shows in a day, however long the day is.
pub(super) const DAY_MINUTES: u16 = 1_440;

/// How many days the agenda shows, and how many it goes on by.
const AGENDA_DAYS: i32 = 8;
const AGENDA_STEP: i32 = 7;
/// So many days are shown where not all of them have room, and otherwise one.
const FEW_DAYS: usize = 3;

/// A time as the clock on the user's wall shows it: a day, and the minutes since midnight. 1,440 is the end of the day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WallTime {
    /// The day.
    pub day: Day,
    /// The minutes since midnight, 0 to 1,440.
    pub minute: u16,
}

impl WallTime {
    /// The minutes since the first day there is, as if every day had 24 hours.
    pub(super) fn in_minutes(self) -> i64 {
        i64::from(self.day.epoch_days()) * i64::from(DAY_MINUTES) + i64::from(self.minute)
    }

    /// The time that is so many minutes; the nearest one there is, beyond the calendar's ends.
    pub(super) fn from_minutes(minutes: i64) -> Self {
        let day = minutes.div_euclid(i64::from(DAY_MINUTES));
        let far = i32::try_from(day).unwrap_or(if day < 0 { i32::MIN } else { i32::MAX });
        Self {
            day: Day::EPOCH.plus(far),
            minute: u16::try_from(minutes.rem_euclid(i64::from(DAY_MINUTES))).unwrap_or(0),
        }
    }
}

/// The clock on the user's wall, which is one of a time zone.
#[derive(Debug, Clone)]
pub struct Wall {
    pub(super) zone: TimeZone,
}

fn civil_date(day: Day) -> Option<civil::Date> {
    let (year, month, date) = day.date();
    civil::Date::new(
        year.try_into().ok()?,
        month.try_into().ok()?,
        date.try_into().ok()?,
    )
    .ok()
}

impl Wall {
    /// The clock of `zone`.
    #[must_use]
    pub const fn new(zone: TimeZone) -> Self {
        Self { zone }
    }

    /// What it shows at `at`, to the minute that has begun. A moment no calendar has is the nearest day.
    #[must_use]
    pub fn at(&self, at: Timestamp) -> WallTime {
        let millis = at.unix_millis();
        let known = jiff::Timestamp::from_millisecond(millis)
            .ok()
            .and_then(|moment| {
                let there = self.zone.to_datetime(moment);
                let day = Day::new(
                    there.year().try_into().ok()?,
                    there.month().try_into().ok()?,
                    there.day().try_into().ok()?,
                )?;
                let minute =
                    u16::try_from(there.hour()).ok()? * 60 + u16::try_from(there.minute()).ok()?;
                Some(WallTime { day, minute })
            });
        known.unwrap_or_else(|| WallTime::from_minutes(millis.div_euclid(MINUTE)))
    }

    /// What it shows when something ends at `end`: where the clocks change at that very moment, the time before the change. What
    /// goes on until the hour that is left out ends at two and not at three.
    #[must_use]
    pub(super) fn at_end(&self, end: Timestamp) -> WallTime {
        let before = Timestamp::from_unix_millis(end.unix_millis().saturating_sub(MINUTE));
        WallTime::from_minutes(self.at(before).in_minutes() + 1)
    }

    /// The day it is at `at`.
    #[must_use]
    pub fn day_of(&self, at: Timestamp) -> Day {
        self.at(at).day
    }

    /// The moment it shows `time`. A time the clocks skip in spring is the one as far after the change; one they show twice
    /// in autumn is the first.
    #[must_use]
    pub fn moment(&self, time: WallTime) -> Timestamp {
        if time.minute >= DAY_MINUTES {
            return self.start_of(time.day.plus(1));
        }
        let local = || {
            let clock = civil::Time::new(
                (time.minute / 60).try_into().ok()?,
                (time.minute % 60).try_into().ok()?,
                0,
                0,
            )
            .ok()?;
            let there = civil_date(time.day)?.to_datetime(clock);
            let moment = there.to_zoned_datetime(self.zone.clone()).ok()?;
            Some(moment.timestamp().as_millisecond())
        };
        // Only at the ends of the calendar is there none.
        Timestamp::from_unix_millis(local().unwrap_or_else(|| time.in_minutes() * MINUTE))
    }

    /// When `day` begins here. Not always at midnight: some places change their clocks then.
    #[must_use]
    pub fn start_of(&self, day: Day) -> Timestamp {
        let local = || {
            let date = civil_date(day)?;
            let start = date
                .to_zoned_datetime(self.zone.clone())
                .and_then(|noon| noon.start_of_day())
                .ok()?;
            Some(start.timestamp().as_millisecond())
        };
        Timestamp::from_unix_millis(
            local()
                .unwrap_or_else(|| i64::from(day.epoch_days()) * i64::from(DAY_MINUTES) * MINUTE),
        )
    }

    /// How many minutes `day` lasts here: 1,440, except when the clocks change.
    #[must_use]
    pub fn length_of(&self, day: Day) -> u16 {
        let (from, until) = (self.start_of(day), self.start_of(day.plus(1)));
        u16::try_from((until.unix_millis() - from.unix_millis()) / MINUTE).unwrap_or(DAY_MINUTES)
    }

    /// What the clock of `other` shows at each full hour of `day` here, for a second column of hours. An hour the clocks skip
    /// here is what it is after the change.
    #[must_use]
    pub fn hours_in(&self, day: Day, other: &Self) -> Vec<WallTime> {
        (0..24)
            .map(|hour| {
                other.at(self.moment(WallTime {
                    day,
                    minute: hour * 60,
                }))
            })
            .collect()
    }
}

/// A view of the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum View {
    /// One day.
    Day,
    /// The days one works on, of one week.
    WorkWeek,
    /// A week.
    Week,
    /// A month.
    Month,
    /// The list of the coming days.
    Agenda,
}

/// How the user's week is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkWeek {
    /// The day it begins with.
    pub starts: Weekday,
    /// The days one works on. Without any, Monday to Friday stand for them.
    pub works: Weekdays,
}

impl Default for WorkWeek {
    fn default() -> Self {
        Self {
            starts: Weekday::Monday,
            works: monday_to_friday(),
        }
    }
}

/// When one works, in minutes since midnight: the lighter part of a work day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkHours {
    /// When it begins.
    pub from: u16,
    /// When it ends.
    pub until: u16,
}

impl Default for WorkHours {
    fn default() -> Self {
        Self {
            from: 8 * 60,
            until: 17 * 60,
        }
    }
}

fn monday_to_friday() -> Weekdays {
    Weekday::ALL.into_iter().take(5).collect()
}

impl WorkWeek {
    /// Whether one works on `day`.
    #[must_use]
    pub fn is_work_day(&self, day: Day) -> bool {
        let works = if self.works.is_empty() {
            monday_to_friday()
        } else {
            self.works
        };
        works.has(Weekday::of(day))
    }

    /// The first day of the week `day` is in.
    #[must_use]
    pub fn start_of_week(&self, day: Day) -> Day {
        let back = (i32::from(day.weekday()) - self.starts as i32).rem_euclid(7);
        day.plus(-back)
    }
}

/// The number of the week `day` is in. Where weeks begin on Monday, as ISO 8601 counts: the first week has the year's first
/// Thursday. Elsewhere the first week is the one 1 January is in.
#[must_use]
pub fn week_number(day: Day, starts: Weekday) -> u8 {
    let week = WorkWeek {
        starts,
        works: Weekdays::default(),
    };
    let first = week.start_of_week(day);
    // The year of a week is that of its Thursday, or of its last day.
    let deciding = if starts == Weekday::Monday { 3 } else { 6 };
    let (year, ..) = first.plus(deciding).date();
    // The first week has 4 January, or the 1st, in it.
    let known = Day::new(year, 1, if starts == Weekday::Monday { 4 } else { 1 }).unwrap_or(day);
    let weeks = (first.epoch_days() - week.start_of_week(known).epoch_days()) / 7;
    u8::try_from(weeks + 1).unwrap_or(1)
}

/// Which way to go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    /// "Earlier".
    Earlier,
    /// "Later".
    Later,
}

/// The days a view shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stretch {
    /// Which view.
    pub view: View,
    /// The day it was asked for; a month is that of it.
    pub anchor: Day,
    /// The days, in order. Not all of them follow each other: work days are the user's choice.
    pub days: Vec<Day>,
    /// All days the view has were shown: a whole week, and not three days for want of room.
    pub is_whole: bool,
}

impl Stretch {
    /// The days of `view` around `anchor`, where `fits` days have room beside each other. Where they have none, there are
    /// three from `anchor` on, or one.
    #[must_use]
    pub fn new(view: View, anchor: Day, fits: usize, week: &WorkWeek) -> Self {
        let from = |first: Day, count: i32| (0..count).map(move |ahead| first.plus(ahead));
        let few = if fits >= FEW_DAYS { FEW_DAYS } else { 1 };
        let (mut days, is_whole): (Vec<Day>, bool) = match view {
            View::Day => (vec![anchor], true),
            View::Agenda => (from(anchor, AGENDA_DAYS).collect(), true),
            View::Week if fits >= 7 => (from(week.start_of_week(anchor), 7).collect(), true),
            View::Week => (from(anchor, 7).take(few).collect(), false),
            View::WorkWeek => {
                let is_work = |day: &Day| week.is_work_day(*day);
                let whole: Vec<Day> = from(week.start_of_week(anchor), 7)
                    .filter(is_work)
                    .collect();
                if whole.len() <= fits.max(1) {
                    (whole, true)
                } else {
                    (from(anchor, 21).filter(is_work).take(few).collect(), false)
                }
            }
            View::Month => (month_days(anchor, *week), true),
        };
        // At the end of the calendar the last day would be there several times.
        days.dedup();
        Self {
            view,
            anchor,
            days,
            is_whole,
        }
    }

    /// The first day shown.
    #[must_use]
    pub fn first(&self) -> Day {
        self.days.first().copied().unwrap_or(self.anchor)
    }

    /// The last day shown.
    #[must_use]
    pub fn last(&self) -> Day {
        self.days.last().copied().unwrap_or(self.anchor)
    }

    /// The day to ask for to see what comes before or after: as many days further as are shown, so that none is passed over.
    #[must_use]
    pub fn next(&self, direction: Direction, week: &WorkWeek) -> Day {
        let sign = match direction {
            Direction::Earlier => -1,
            Direction::Later => 1,
        };
        let count = i32::try_from(self.days.len()).unwrap_or(1);
        match self.view {
            View::Day => self.anchor.plus(sign),
            View::Agenda => self.anchor.plus(sign * AGENDA_STEP),
            View::Month => plus_months(self.anchor, sign),
            View::Week | View::WorkWeek if self.is_whole => self.anchor.plus(sign * 7),
            View::Week => self.anchor.plus(sign * count),
            View::WorkWeek => {
                let (mut day, mut left) = match direction {
                    Direction::Earlier => (self.first(), count),
                    Direction::Later => (self.last(), 1),
                };
                // A work day comes within a week.
                for _ in 0..count * 7 {
                    if left == 0 {
                        break;
                    }
                    day = day.plus(sign);
                    left -= i32::from(week.is_work_day(day));
                }
                day
            }
        }
    }

    /// The day to ask for when the view or the room for it changes: today, if it is on the screen or was asked for (on a Saturday the
    /// work week around it doesn't show it), and otherwise what one was looking at.
    #[must_use]
    pub fn anchor_for(&self, view: View, today: Day) -> Day {
        let shows_today = match self.view {
            // Days of other months stand there too.
            View::Month => {
                self.anchor.date().0 == today.date().0 && self.anchor.date().1 == today.date().1
            }
            _ => self.anchor == today || self.days.contains(&today),
        };
        match (shows_today, self.view, view) {
            (true, ..) => today,
            (false, View::Month, View::Month) => self.anchor,
            (false, View::Month, _) => {
                let (_, _, date) = self.anchor.date();
                self.anchor.plus(1 - i32::from(date))
            }
            (false, _, View::Month) => self.anchor,
            (false, ..) if self.is_whole && self.view != View::Agenda => self.first(),
            (false, ..) => self.anchor,
        }
    }
}

/// The weeks that show the month of `day`: five, or six where it needs them.
fn month_days(day: Day, week: WorkWeek) -> Vec<Day> {
    let (_, _, date) = day.date();
    let first = day.plus(1 - i32::from(date));
    let last = plus_months(first, 1).plus(-1).max(first);
    let start = week.start_of_week(first);
    let weeks = ((last.epoch_days() - start.epoch_days()) / 7 + 1).max(5);
    (0..weeks * 7).map(|ahead| start.plus(ahead)).collect()
}

#[cfg(test)]
pub(super) mod tests {
    use proptest::prelude::*;

    use super::*;

    pub(in crate::calendar) fn day(year: u16, month: u8, date: u8) -> Day {
        Day::new(year, month, date).unwrap()
    }

    pub(in crate::calendar) fn wall(zone: &str) -> Wall {
        Wall::new(TimeZone::get(zone).unwrap())
    }

    pub(in crate::calendar) fn time(day: Day, hour: u16, minute: u16) -> WallTime {
        WallTime {
            day,
            minute: hour * 60 + minute,
        }
    }

    fn dates(stretch: &Stretch) -> Vec<u8> {
        stretch.days.iter().map(|day| day.date().2).collect()
    }

    #[test]
    fn days_have_the_length_the_clocks_give_them() {
        let berlin = wall("Europe/Berlin");
        assert_eq!(berlin.length_of(day(2026, 12, 15)), 1_440);
        assert_eq!(berlin.length_of(day(2027, 3, 28)), 1_380);
        assert_eq!(berlin.length_of(day(2027, 10, 31)), 1_500);
        // Half an hour there.
        let lord_howe = wall("Australia/Lord_Howe");
        assert_eq!(lord_howe.length_of(day(2026, 10, 4)), 1_410);
        // The day begins at one o'clock.
        let beirut = wall("Asia/Beirut");
        let first = beirut.start_of(day(2026, 3, 29));
        assert_eq!(beirut.at(first), time(day(2026, 3, 29), 1, 0));
    }

    #[test]
    fn a_skipped_time_is_after_the_change_and_a_double_one_the_first() {
        let berlin = wall("Europe/Berlin");
        let skipped = berlin.moment(time(day(2027, 3, 28), 2, 30));
        assert_eq!(berlin.at(skipped), time(day(2027, 3, 28), 3, 30));
        let twice = berlin.moment(time(day(2027, 10, 31), 2, 30));
        let again = Timestamp::from_unix_millis(twice.unix_millis() + 60 * MINUTE);
        assert_eq!(berlin.at(twice), berlin.at(again));
        let end = WallTime {
            day: day(2027, 10, 31),
            minute: DAY_MINUTES,
        };
        assert_eq!(berlin.moment(end), berlin.start_of(day(2027, 11, 1)));
    }

    #[test]
    fn a_second_clock_goes_by_the_day() {
        let (berlin, new_york) = (wall("Europe/Berlin"), wall("America/New_York"));
        let hours = berlin.hours_in(day(2026, 12, 15), &new_york);
        assert_eq!(hours.len(), 24);
        assert_eq!(hours[0], time(day(2026, 12, 14), 18, 0));
        assert_eq!(hours[9], time(day(2026, 12, 15), 3, 0));
        // America changes its clocks two weeks earlier.
        let march = berlin.hours_in(day(2027, 3, 16), &new_york);
        assert_eq!(march[9], time(day(2027, 3, 16), 4, 0));
        let india = berlin.hours_in(day(2026, 12, 15), &wall("Asia/Kolkata"));
        assert_eq!(india[9], time(day(2026, 12, 15), 13, 30));
    }

    #[test]
    fn times_beyond_the_calendar_are_its_ends() {
        let berlin = wall("Europe/Berlin");
        assert_eq!(
            berlin.day_of(Timestamp::from_unix_millis(i64::MAX)),
            day(9999, 12, 31)
        );
        assert_eq!(
            berlin.day_of(Timestamp::from_unix_millis(i64::MIN)),
            day(1, 1, 1)
        );
        let _ = berlin.start_of(day(9999, 12, 31));
        let _ = berlin.moment(time(day(1, 1, 1), 0, 0));
    }

    #[test]
    fn weeks_are_numbered_as_the_board_and_the_standard_do() {
        for (of, number) in [
            (day(2026, 12, 15), 51),
            (day(2026, 12, 28), 53),
            (day(2027, 1, 3), 53),
            (day(2027, 1, 4), 1),
            (day(2024, 12, 30), 1),
            (day(2023, 1, 1), 52),
        ] {
            assert_eq!(week_number(of, Weekday::Monday), number, "{of}");
        }
        for (of, number) in [
            (day(2026, 12, 26), 52),
            (day(2026, 12, 27), 1),
            (day(2027, 1, 2), 1),
            (day(2027, 1, 3), 2),
        ] {
            assert_eq!(week_number(of, Weekday::Sunday), number, "{of}");
        }
    }

    #[test]
    fn a_view_shows_its_days() {
        let week = WorkWeek::default();
        let tuesday = day(2026, 12, 15);
        let shown = |view, fits| dates(&Stretch::new(view, tuesday, fits, &week));
        assert_eq!(shown(View::Day, 9), [15]);
        assert_eq!(shown(View::WorkWeek, 5), [14, 15, 16, 17, 18]);
        assert_eq!(shown(View::Week, 7), [14, 15, 16, 17, 18, 19, 20]);
        assert_eq!(shown(View::WorkWeek, 4), [15, 16, 17]);
        assert_eq!(shown(View::Week, 6), [15, 16, 17]);
        assert_eq!(shown(View::Week, 2), [15]);
        assert_eq!(shown(View::WorkWeek, 0), [15]);
        assert_eq!(shown(View::Agenda, 1), [15, 16, 17, 18, 19, 20, 21, 22]);
        let sunday = WorkWeek {
            starts: Weekday::Sunday,
            ..week
        };
        assert_eq!(
            dates(&Stretch::new(View::Week, tuesday, 7, &sunday)),
            [13, 14, 15, 16, 17, 18, 19]
        );
    }

    #[test]
    fn a_month_has_five_or_six_weeks() {
        let week = WorkWeek::default();
        let month = |of| Stretch::new(View::Month, of, 1, &week);
        let december = month(day(2026, 12, 15));
        assert_eq!(
            (december.days.len(), december.first(), december.last()),
            (35, day(2026, 11, 30), day(2027, 1, 3))
        );
        assert_eq!(month(day(2027, 2, 28)).days.len(), 35);
        assert_eq!(month(day(2027, 5, 5)).days.len(), 42);
        assert!(month(day(9999, 12, 15)).days.contains(&day(9999, 12, 31)));
    }

    #[test]
    fn work_days_are_the_users_and_never_none() {
        let some = WorkWeek {
            starts: Weekday::Monday,
            works: [Weekday::Monday, Weekday::Wednesday].into_iter().collect(),
        };
        let shown = Stretch::new(View::WorkWeek, day(2026, 12, 15), 2, &some);
        assert_eq!((dates(&shown), shown.is_whole), (vec![14, 16], true));
        let few = Stretch::new(View::WorkWeek, day(2026, 12, 15), 1, &some);
        assert_eq!((dates(&few), few.is_whole), (vec![16], false));
        assert_eq!(few.next(Direction::Later, &some), day(2026, 12, 21));
        assert_eq!(few.next(Direction::Earlier, &some), day(2026, 12, 14));
        let none = WorkWeek {
            works: Weekdays::default(),
            ..some
        };
        assert_eq!(
            Stretch::new(View::WorkWeek, day(2026, 12, 19), 5, &none)
                .days
                .len(),
            5
        );
    }

    #[test]
    fn earlier_and_later_go_by_what_is_shown() {
        let week = WorkWeek::default();
        let go = |view, fits, on| {
            let shown = Stretch::new(view, on, fits, &week);
            (
                shown.next(Direction::Earlier, &week),
                shown.next(Direction::Later, &week),
            )
        };
        let tuesday = day(2026, 12, 15);
        assert_eq!(
            go(View::Day, 1, tuesday),
            (day(2026, 12, 14), day(2026, 12, 16))
        );
        assert_eq!(
            go(View::Week, 7, tuesday),
            (day(2026, 12, 8), day(2026, 12, 22))
        );
        assert_eq!(
            go(View::Week, 3, tuesday),
            (day(2026, 12, 12), day(2026, 12, 18))
        );
        // Tuesday to Thursday; Friday, Monday and Tuesday come next, Thursday, Friday and Monday were before.
        assert_eq!(
            go(View::WorkWeek, 3, tuesday),
            (day(2026, 12, 10), day(2026, 12, 18))
        );
        assert_eq!(
            go(View::Agenda, 1, tuesday),
            (day(2026, 12, 8), day(2026, 12, 22))
        );
        assert_eq!(
            go(View::Month, 1, day(2027, 1, 31)),
            (day(2026, 12, 31), day(2027, 2, 28))
        );
    }

    #[test]
    fn another_view_shows_today_or_what_one_looked_at() {
        let week = WorkWeek::default();
        let today = day(2026, 12, 17);
        let now = Stretch::new(View::Week, day(2026, 12, 15), 7, &week);
        assert_eq!(now.anchor_for(View::Week, today), today);
        assert_eq!(now.anchor_for(View::Month, today), today);
        let later = Stretch::new(View::Week, day(2027, 1, 13), 7, &week);
        assert_eq!(later.anchor_for(View::Day, today), day(2027, 1, 11));
        assert_eq!(later.anchor_for(View::Month, today), day(2027, 1, 13));
        // On a Saturday the work week shows Monday to Friday. The day it was opened on is today all the same, and another week's isn't.
        let saturday = day(2026, 12, 19);
        let work = Stretch::new(View::WorkWeek, saturday, 7, &week);
        assert!(work.is_whole && !work.days.contains(&saturday));
        assert_eq!(work.anchor_for(View::Day, saturday), saturday);
        assert_eq!(work.anchor_for(View::Day, today), today);
        let next = Stretch::new(View::WorkWeek, saturday.plus(7), 7, &week);
        assert_eq!(next.anchor_for(View::Day, saturday), day(2026, 12, 21));
        let few = Stretch::new(View::Week, day(2027, 1, 13), 3, &week);
        assert_eq!(few.anchor_for(View::Week, today), day(2027, 1, 13));
        // 30 November stands in December's first week.
        let december = Stretch::new(View::Month, day(2026, 12, 15), 1, &week);
        assert_eq!(
            december.anchor_for(View::Week, day(2026, 11, 30)),
            day(2026, 12, 1)
        );
        assert_eq!(december.anchor_for(View::Week, today), today);
        assert_eq!(
            december.anchor_for(View::Month, day(2027, 6, 1)),
            day(2026, 12, 15)
        );
    }

    pub(in crate::calendar) const ZONES: [&str; 6] = [
        "Europe/Berlin",
        "America/New_York",
        "Australia/Lord_Howe",
        "Asia/Beirut",
        "Asia/Kolkata",
        "Pacific/Apia",
    ];

    proptest! {
        #[test]
        fn a_moment_is_found_again(
            zone in proptest::sample::select(&ZONES[..]),
            minutes in 0_i64..60_000_000,
        ) {
            let wall = wall(zone);
            let moment = Timestamp::from_unix_millis(minutes * MINUTE);
            let shown = wall.at(moment);
            // The same, or the first of two.
            prop_assert_eq!(wall.at(wall.moment(shown)), shown);
            prop_assert!(wall.moment(shown) <= moment);
            prop_assert_eq!(wall.day_of(wall.start_of(shown.day)), shown.day);
            prop_assert!(wall.start_of(shown.day) <= moment);
            prop_assert!(moment < wall.start_of(shown.day.plus(1)));
        }

        #[test]
        fn going_on_passes_no_day_over(
            ahead in 0_i32..4_000,
            fits in 1_usize..8,
            view in proptest::sample::select(&[View::Day, View::WorkWeek, View::Week][..]),
            works in proptest::collection::btree_set(0_usize..7, 0..7),
        ) {
            let week = WorkWeek {
                starts: Weekday::Monday,
                works: works.into_iter().map(|day| Weekday::ALL[day]).collect(),
            };
            let here = Stretch::new(view, day(2026, 1, 1).plus(ahead), fits, &week);
            let there = Stretch::new(view, here.next(Direction::Later, &week), fits, &week);
            prop_assert!(!here.days.is_empty() && here.days.len() <= fits.max(1).max(3));
            prop_assert!(here.last() < there.first());
            for between in here.last().epoch_days() + 1..there.first().epoch_days() {
                let between = Day::EPOCH.plus(between);
                prop_assert!(view == View::WorkWeek && !week.is_work_day(between));
            }
            let back = Stretch::new(view, there.next(Direction::Earlier, &week), fits, &week);
            prop_assert_eq!(back.days, here.days);
        }
    }
}
