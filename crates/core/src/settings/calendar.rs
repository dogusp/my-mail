//! What the user set for the calendar, and how it is written in the settings file: under `calendar`, in words a person can change.

use std::fmt;

use my_mail_model::{Weekday, Weekdays};
use serde_json::{Map, Value};

use crate::calendar::WorkHours;

/// The reminders that are offered for new events, in minutes before the start; `None` for none at all.
pub const REMINDERS: [Option<u32>; 8] = [
    None,
    Some(0),
    Some(5),
    Some(10),
    Some(15),
    Some(30),
    Some(60),
    Some(24 * 60),
];

/// The longest name of a time zone, in bytes. The longest there is has 32.
const LONGEST: usize = 40;

/// The name of a time zone, as `Europe/Berlin`. Whether there is such a zone is only known to who looks for it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ZoneName {
    // Kept in place, so that the settings stay a plain value; padded with zeros.
    name: [u8; LONGEST],
}

impl ZoneName {
    /// `None` for what can be no name of a zone.
    #[must_use]
    pub fn new(name: &str) -> Option<Self> {
        let fits = |byte: u8| byte.is_ascii_alphanumeric() || b"/_-+".contains(&byte);
        let is_name = (1..=LONGEST).contains(&name.len()) && name.bytes().all(fits);
        is_name.then(|| {
            let mut padded = [0; LONGEST];
            padded[..name.len()].copy_from_slice(name.as_bytes());
            Self { name: padded }
        })
    }

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        let end = self.name.iter().position(|byte| *byte == 0);
        let name = &self.name[..end.unwrap_or(LONGEST)];
        std::str::from_utf8(name).unwrap_or_default()
    }
}

impl fmt::Debug for ZoneName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// What the user set for the calendar. What they did not touch goes by the desktop or by their mailbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct CalendarSettings {
    /// The day the week begins with; `None`: the desktop's.
    pub week_starts: Option<Weekday>,
    /// The days one works on; `None`: the mailbox's.
    pub works: Option<Weekdays>,
    /// When one works; `None`: the mailbox's.
    pub hours: Option<WorkHours>,
    /// Whether the numbers of the weeks are shown; `None`: where the desktop's weeks begin on Monday.
    pub week_numbers: Option<bool>,
    /// The time zone of a second column of hours; `None` for no such column.
    pub second_zone: Option<ZoneName>,
    /// The reminder of new events with a time, in minutes before the start: one of [`REMINDERS`].
    pub reminder: Option<u32>,
    /// Whether a new event gets a link for an online meeting once somebody is invited.
    pub online: bool,
}

impl Default for CalendarSettings {
    fn default() -> Self {
        Self {
            week_starts: None,
            works: None,
            hours: None,
            week_numbers: None,
            second_zone: None,
            reminder: Some(15),
            online: true,
        }
    }
}

/// One setting of the calendar with its new value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CalendarChange {
    /// [`CalendarSettings::week_starts`].
    WeekStarts(Option<Weekday>),
    /// [`CalendarSettings::works`]. None at all changes nothing.
    Works(Weekdays),
    /// [`CalendarSettings::hours`]. An end that is not after the start changes nothing.
    Hours(WorkHours),
    /// [`CalendarSettings::week_numbers`].
    WeekNumbers(bool),
    /// [`CalendarSettings::second_zone`].
    SecondZone(Option<ZoneName>),
    /// [`CalendarSettings::reminder`].
    Reminder(Option<u32>),
    /// [`CalendarSettings::online`].
    Online(bool),
}

const WEEK_STARTS: &str = "week_starts";
const WORK_DAYS: &str = "work_days";
const WORK_FROM: &str = "work_from";
const WORK_UNTIL: &str = "work_until";
const WEEK_NUMBERS: &str = "week_numbers";
const SECOND_ZONE: &str = "second_zone";
const REMINDER: &str = "reminder_minutes";
const ONLINE: &str = "online_meetings";

const DAY: u16 = 24 * 60;

const fn is_sane(hours: WorkHours) -> bool {
    hours.from < hours.until && hours.until <= DAY
}

const fn word(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "monday",
        Weekday::Tuesday => "tuesday",
        Weekday::Wednesday => "wednesday",
        Weekday::Thursday => "thursday",
        Weekday::Friday => "friday",
        Weekday::Saturday => "saturday",
        Weekday::Sunday => "sunday",
    }
}

fn day_of(value: &Value) -> Option<Weekday> {
    let found = value.as_str()?;
    Weekday::ALL.into_iter().find(|day| word(*day) == found)
}

fn clock(minutes: u16) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn minutes_of(value: &Value) -> Option<u16> {
    let (hour, minute) = value.as_str()?.split_once(':')?;
    let (hour, minute): (u16, u16) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour <= 24 && minute < 60).then_some(hour * 60 + minute)
}

impl CalendarSettings {
    /// What the object under `calendar` says; the default where it says nothing that makes sense.
    pub(super) fn read(object: Option<&Value>) -> Self {
        let default = Self::default();
        let Some(object) = object.and_then(Value::as_object) else {
            return default;
        };
        let hours = || {
            let hours = WorkHours {
                from: minutes_of(object.get(WORK_FROM)?)?,
                until: minutes_of(object.get(WORK_UNTIL)?)?,
            };
            is_sane(hours).then_some(hours)
        };
        let works = object.get(WORK_DAYS).and_then(Value::as_array);
        let works = works.map(|days| days.iter().filter_map(day_of).collect::<Weekdays>());
        let reminder = object.get(REMINDER).and_then(|minutes| {
            let minutes = match minutes {
                Value::Null => None,
                some => Some(u32::try_from(some.as_u64()?).ok()?),
            };
            REMINDERS.contains(&minutes).then_some(minutes)
        });
        Self {
            week_starts: object.get(WEEK_STARTS).and_then(day_of),
            works: works.filter(|days| !days.is_empty()),
            hours: hours(),
            week_numbers: object.get(WEEK_NUMBERS).and_then(Value::as_bool),
            second_zone: object
                .get(SECOND_ZONE)
                .and_then(Value::as_str)
                .and_then(ZoneName::new),
            reminder: reminder.unwrap_or(default.reminder),
            online: object
                .get(ONLINE)
                .and_then(Value::as_bool)
                .unwrap_or(default.online),
        }
    }

    /// Writes them into what stands under `calendar`, leaving everything else there alone.
    pub(super) fn write(&self, place: &mut Value) {
        if !place.is_object() {
            *place = Value::Object(Map::new());
        }
        let Some(object) = place.as_object_mut() else {
            return;
        };
        let days = |days: Weekdays| Value::from(days.iter().map(word).collect::<Vec<_>>());
        for (name, value) in [
            (WEEK_STARTS, self.week_starts.map(|day| word(day).into())),
            (WORK_DAYS, self.works.map(days)),
            (WORK_FROM, self.hours.map(|hours| clock(hours.from).into())),
            (
                WORK_UNTIL,
                self.hours.map(|hours| clock(hours.until).into()),
            ),
            (WEEK_NUMBERS, self.week_numbers.map(Value::from)),
            (
                SECOND_ZONE,
                self.second_zone.map(|zone| zone.as_str().into()),
            ),
            (REMINDER, Some(self.reminder.into())),
            (ONLINE, Some(self.online.into())),
        ] {
            match value {
                Some(value) => object.insert(name.to_owned(), value),
                None => object.remove(name),
            };
        }
    }

    /// The settings after `change`. What makes no sense changes nothing.
    #[must_use]
    pub fn after(mut self, change: CalendarChange) -> Self {
        match change {
            CalendarChange::WeekStarts(day) => self.week_starts = day,
            CalendarChange::Works(days) if !days.is_empty() => self.works = Some(days),
            CalendarChange::Hours(hours) if is_sane(hours) => self.hours = Some(hours),
            CalendarChange::WeekNumbers(shown) => self.week_numbers = Some(shown),
            CalendarChange::SecondZone(zone) => self.second_zone = zone,
            CalendarChange::Reminder(minutes) if REMINDERS.contains(&minutes) => {
                self.reminder = minutes;
            }
            CalendarChange::Online(on) => self.online = on,
            CalendarChange::Works(_) | CalendarChange::Hours(_) | CalendarChange::Reminder(_) => {}
        }
        self
    }
}

#[cfg(test)]
pub(super) mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    fn read(value: &Value) -> CalendarSettings {
        CalendarSettings::read(Some(value))
    }

    pub(in crate::settings) fn some() -> CalendarSettings {
        CalendarSettings {
            week_starts: Some(Weekday::Sunday),
            works: Some([Weekday::Sunday, Weekday::Thursday].into_iter().collect()),
            hours: Some(WorkHours {
                from: 450,
                until: DAY,
            }),
            week_numbers: Some(false),
            second_zone: ZoneName::new("America/Argentina/ComodRivadavia"),
            reminder: None,
            online: false,
        }
    }

    pub(in crate::settings) fn any_settings() -> impl Strategy<Value = CalendarSettings> {
        let day = || proptest::sample::select(Weekday::ALL.as_slice());
        let works = proptest::sample::subsequence(Weekday::ALL.as_slice(), 1..=7);
        let hours = (0..DAY).prop_flat_map(|from| (Just(from), from + 1..=DAY));
        let zones = proptest::sample::select(vec!["UTC", "Etc/GMT+3", "Asia/Ho_Chi_Minh"]);
        (
            proptest::option::of(day()),
            proptest::option::of(works.prop_map(|days| days.into_iter().collect())),
            proptest::option::of(hours.prop_map(|(from, until)| WorkHours { from, until })),
            any::<Option<bool>>(),
            proptest::option::of(zones),
            proptest::sample::select(REMINDERS.as_slice()),
            any::<bool>(),
        )
            .prop_map(
                |(week_starts, works, hours, week_numbers, zone, reminder, online)| {
                    CalendarSettings {
                        week_starts,
                        works,
                        hours,
                        week_numbers,
                        second_zone: zone.and_then(ZoneName::new),
                        reminder,
                        online,
                    }
                },
            )
    }

    #[test]
    fn they_are_written_in_words() {
        let mut file = json!({ "work_days": 3, "from_a_newer_version": [1] });
        some().write(&mut file);
        let expected = json!({
            "week_starts": "sunday", "work_days": ["thursday", "sunday"], "work_from": "07:30",
            "work_until": "24:00", "week_numbers": false,
            "second_zone": "America/Argentina/ComodRivadavia", "reminder_minutes": null,
            "online_meetings": false, "from_a_newer_version": [1]
        });
        assert_eq!(file, expected);
        assert_eq!(read(&file), some());
        // What goes by the desktop and the mailbox again is not there any more.
        CalendarSettings::default().write(&mut file);
        let expected = json!({
            "reminder_minutes": 15, "online_meetings": true, "from_a_newer_version": [1]
        });
        assert_eq!(file, expected);
        // Something else stood there.
        let mut file = json!("all of it");
        some().write(&mut file);
        assert_eq!(read(&file), some());
    }

    #[test]
    fn what_makes_no_sense_is_the_default_and_spoils_no_other() {
        let default = CalendarSettings::default();
        assert_eq!(CalendarSettings::read(None), default);
        assert_eq!(read(&json!([1])), default);
        let nonsense = json!({
            "week_starts": "someday", "work_days": ["someday", 3], "work_from": "17:00", "work_until": "08:00",
            "week_numbers": "yes", "second_zone": "../etc/passwd ", "reminder_minutes": 7, "online_meetings": 1
        });
        assert_eq!(read(&nonsense), default);
        for (from, until) in [
            (json!("8"), json!("17:00")),
            (json!("08:60"), json!("17:00")),
            (json!("08:00"), json!("24:01")),
            (json!("08:00"), json!("25:00")),
            (json!(480), json!(1_020)),
            (json!("08:00"), json!(null)),
        ] {
            let hours = json!({ "work_from": from, "work_until": until });
            assert_eq!(read(&hours), default, "{hours}");
        }
        for minutes in [json!(-5), json!("none"), json!(1_u64 << 40)] {
            assert_eq!(read(&json!({ "reminder_minutes": minutes })), default);
        }
        let one = read(&json!({ "work_days": ["someday", "friday"], "week_starts": 1 }));
        let friday = [Weekday::Friday].into_iter().collect();
        assert_eq!(one.works, Some(friday));
    }

    #[test]
    fn every_change_changes_its_setting_and_nonsense_none() {
        let expected = some();
        let mut settings = CalendarSettings::default();
        for change in [
            CalendarChange::WeekStarts(expected.week_starts),
            CalendarChange::Works(expected.works.unwrap()),
            CalendarChange::Hours(expected.hours.unwrap()),
            CalendarChange::WeekNumbers(false),
            CalendarChange::SecondZone(expected.second_zone),
            CalendarChange::Reminder(None),
            CalendarChange::Online(false),
        ] {
            let after = settings.after(change);
            assert_ne!(after, settings, "{change:?}");
            assert_eq!(after.after(change), after);
            settings = after;
        }
        assert_eq!(settings, expected);
        let hours = |from, until| CalendarChange::Hours(WorkHours { from, until });
        for nonsense in [
            CalendarChange::Works(Weekdays::default()),
            hours(480, 480),
            hours(1_320, 360),
            hours(480, 1_441),
            CalendarChange::Reminder(Some(7)),
        ] {
            assert_eq!(settings.after(nonsense), settings, "{nonsense:?}");
        }
    }

    #[test]
    fn only_what_can_name_a_zone_is_one() {
        for name in ["UTC", "Etc/GMT+3", "America/Port-au-Prince"] {
            assert_eq!(ZoneName::new(name).unwrap().as_str(), name);
        }
        let longest = "a".repeat(LONGEST);
        assert_eq!(ZoneName::new(&longest).unwrap().as_str(), longest);
        for name in ["", "Türkiye", "a b", &format!("{longest}a")] {
            assert_eq!(ZoneName::new(name), None, "{name}");
        }
        assert_eq!(format!("{:?}", ZoneName::new("UTC").unwrap()), "UTC");
    }
}
