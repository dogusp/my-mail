//! The time zones of appointments ([MS-OXOCAL] 2.2.1.39 to 2.2.1.43): how the clocks go, and in newer files the name
//! Windows has for the zone.
//!
//! What a clock shows is worked out with the rules in the file, not with the system's: the process that reads a file can
//! open nothing else.

use std::fmt::Write as _;

use jiff::ToSpan as _;
use jiff::civil::{Date, DateTime, Weekday};
use my_mail_ical::{iana_zone, windows_zone};

use super::bytes::Bytes;

/// The most rules of a zone: one for each year that had another.
const MOST_RULES: usize = 1000;
/// No clock is further from UTC, in minutes.
const FURTHEST: u32 = 24 * 60;

/// When the clocks change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Change {
    /// 0 for every year.
    year: i16,
    month: i8,
    /// Sunday is 0.
    weekday: i8,
    /// Which one of that weekday in the month, 5 for the last; with a year, the day of the month.
    day: i8,
    hour: i8,
    minute: i8,
}

/// What stands where a change of the clocks may be.
enum Said {
    Change(Change),
    /// They do not change.
    Never,
}

impl Said {
    fn change(self) -> Option<Change> {
        match self {
            Self::Change(change) => Some(change),
            Self::Never => None,
        }
    }
}

impl Change {
    /// Reads a `SYSTEMTIME`. `None` when it is none.
    fn read(rest: &mut Bytes<'_>) -> Option<Said> {
        let mut short = || rest.u16();
        let (year, month) = (short()?, short()?);
        let (weekday, day, hour, minute) = (short()?, short()?, short()?, short()?);
        rest.take(4)?;
        if month == 0 {
            return Some(Said::Never);
        }
        let small = |value: u16, most: i8| i8::try_from(value).ok().filter(|value| *value <= most);
        let change = Self {
            year: i16::try_from(year).ok()?,
            month: small(month, 12)?,
            weekday: small(weekday, 6)?,
            day: small(day, 31).filter(|day| *day > 0 && (year != 0 || *day <= 5))?,
            hour: small(hour, 23)?,
            minute: small(minute, 59)?,
        };
        Some(Said::Change(change))
    }

    /// When it is in `year`, on the clock before it.
    fn at(self, year: i16) -> Option<DateTime> {
        let day = if self.year == 0 {
            let weekday = Weekday::from_sunday_zero_offset(self.weekday).ok()?;
            let first = Date::new(year, self.month, 1).ok()?;
            let which = if self.day == 5 { -1 } else { self.day };
            first.nth_weekday_of_month(which, weekday).ok()?
        } else {
            Date::new(year, self.month, self.day).ok()?
        };
        Some(day.at(self.hour, self.minute, 0, 0))
    }
}

/// How the clocks go: what has to be added to them for UTC, in minutes, and when that changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rule {
    bias: i32,
    standard_bias: i32,
    daylight_bias: i32,
    /// Both, or none for a zone whose clocks do not change.
    changes: Option<(Change, Change)>,
}

impl Rule {
    fn new(
        [bias, standard_bias, daylight_bias]: [i32; 3],
        standard: Option<Change>,
        daylight: Option<Change>,
    ) -> Option<Self> {
        let rule = Self {
            bias,
            standard_bias,
            daylight_bias,
            changes: standard.zip(daylight),
        };
        let is_near = |more: i32| {
            bias.checked_add(more)
                .is_some_and(|all| all.unsigned_abs() < FURTHEST)
        };
        (is_near(standard_bias) && is_near(daylight_bias)).then_some(rule)
    }

    /// Reads `PidLidTimeZoneStruct`.
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let mut rest = Bytes(bytes);
        let biases = [rest.i32()?, rest.i32()?, rest.i32()?];
        let _year = rest.u16()?;
        let standard = Change::read(&mut rest)?.change();
        let _year = rest.u16()?;
        let daylight = Change::read(&mut rest)?.change();
        Self::new(biases, standard, daylight)
    }

    /// The same clocks at every time.
    fn is_same(&self, other: &Self) -> bool {
        // What summer has does not matter where there is none.
        self.bias + self.standard_bias == other.bias + other.standard_bias
            && self.changes == other.changes
            && (self.changes.is_none()
                || self.bias + self.daylight_bias == other.bias + other.daylight_bias)
    }

    const fn winter(&self) -> i32 {
        -(self.bias + self.standard_bias)
    }

    const fn summer(&self) -> i32 {
        -(self.bias + self.daylight_bias)
    }

    /// How far the clocks are ahead of UTC at a time in UTC, in minutes.
    fn ahead(&self, at: DateTime) -> i32 {
        let (winter, summer) = (self.winter(), self.summer());
        let year = shift(at, winter).map_or_else(|| at.year(), DateTime::year);
        let bounds = self.changes.and_then(|(standard, daylight)| {
            let starts = shift(daylight.at(year)?, -winter)?;
            let ends = shift(standard.at(year)?, -summer)?;
            Some((starts, ends))
        });
        let is_summer = bounds.is_some_and(|(starts, ends)| {
            if starts < ends {
                (starts..ends).contains(&at)
            } else {
                // South of the equator it is summer when the year begins.
                !(ends..starts).contains(&at)
            }
        });
        if is_summer { summer } else { winter }
    }

    /// Describes it as a calendar file does, by the name `name`, which is written as it is given.
    pub(super) fn describe(&self, name: &str) -> String {
        let mut text = format!("BEGIN:VTIMEZONE\r\nTZID:{name}\r\n");
        let (winter, summer) = (self.winter(), self.summer());
        let mut part = |kind: &str, from: i32, to: i32, change: Option<Change>| {
            // A year before anybody had such a calendar, so that the rule holds for all of it.
            let start = change.and_then(|change| Some((change, change.at(1970)?)));
            let (rule, start) = match start {
                Some((change, start)) if change.year == 0 => {
                    let which = if change.day == 5 { -1 } else { change.day };
                    let days = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];
                    let day = usize::try_from(change.weekday).ok();
                    let day = day.and_then(|day| days.get(day)).unwrap_or(&"SU");
                    let month = change.month;
                    let rule = format!("RRULE:FREQ=YEARLY;BYMONTH={month};BYDAY={which}{day}\r\n");
                    (rule, start)
                }
                // Only that one year. Every year has it on the same day then, as Outlook takes it.
                Some((change, start)) => {
                    let (month, day) = (change.month, change.day);
                    let rule = format!("RRULE:FREQ=YEARLY;BYMONTH={month};BYMONTHDAY={day}\r\n");
                    (rule, start)
                }
                None => (String::new(), DateTime::constant(1970, 1, 1, 0, 0, 0, 0)),
            };
            let start = start.strftime("%Y%m%dT%H%M%S");
            let _ = write!(
                text,
                "BEGIN:{kind}\r\nDTSTART:{start}\r\n{rule}TZOFFSETFROM:{}\r\nTZOFFSETTO:{}\r\nEND:{kind}\r\n",
                offset(from),
                offset(to),
            );
        };
        match self.changes {
            Some((standard, daylight)) => {
                part("STANDARD", summer, winter, Some(standard));
                part("DAYLIGHT", winter, summer, Some(daylight));
            }
            None => part("STANDARD", winter, winter, None),
        }
        text.push_str("END:VTIMEZONE\r\n");
        text
    }
}

/// `+0130`.
fn offset(minutes: i32) -> String {
    let sign = if minutes < 0 { '-' } else { '+' };
    let minutes = minutes.abs();
    format!("{sign}{:02}{:02}", minutes / 60, minutes % 60)
}

fn shift(at: DateTime, minutes: i32) -> Option<DateTime> {
    at.checked_add(minutes.minutes()).ok()
}

/// A zone with its name and what its clocks did year by year.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Definition {
    pub(super) name: String,
    /// The first year of each rule.
    rules: Vec<(u16, Rule)>,
}

impl Definition {
    /// Reads `PidLidAppointmentTimeZoneDefinitionRecur` and those beside it.
    pub(super) fn read(bytes: &[u8]) -> Option<Self> {
        let mut rest = Bytes(bytes);
        if rest.take(2)? != [2, 1] {
            return None;
        }
        let size = usize::from(rest.u16()?);
        let mut head = Bytes(rest.take(size)?);
        head.take(2)?;
        let length = usize::from(head.u16()?);
        let name = head.take(length * 2)?.as_chunks::<2>().0;
        let name = char::decode_utf16(name.iter().map(|unit| u16::from_le_bytes(*unit)))
            .map(|letter| letter.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect::<String>();
        let count = usize::from(head.u16()?);
        let mut rules = Vec::new();
        for _ in 0..count.min(MOST_RULES) {
            if rest.take(2)? != [2, 1] {
                return None;
            }
            let _size_and_flags = rest.take(4)?;
            let year = rest.u16()?;
            rest.take(14)?;
            let biases = [rest.i32()?, rest.i32()?, rest.i32()?];
            let (standard, daylight) = (
                Change::read(&mut rest)?.change(),
                Change::read(&mut rest)?.change(),
            );
            rules.push((year, Rule::new(biases, standard, daylight)?));
        }
        rules.sort_by_key(|(year, _)| *year);
        (!rules.is_empty()).then(|| Self {
            name: name.trim_matches(['\0', ' ']).to_owned(),
            rules,
        })
    }

    /// What a clock there shows at a time in UTC.
    pub(super) fn clock(&self, at: DateTime) -> Option<DateTime> {
        let year = u16::try_from(at.year()).ok()?;
        let next = self.rules.partition_point(|(first, _)| *first <= year);
        // Before the first rule there was nothing else to know.
        let (_, rule) = self.rules.get(next.saturating_sub(1))?;
        shift(at, rule.ahead(at))
    }

    fn has(&self, rule: &Rule) -> bool {
        self.rules.iter().any(|(_, own)| own.is_same(rule))
    }
}

/// The name everybody has for a zone; `None` for one nobody else knows.
pub(super) fn known(name: &str) -> Option<&str> {
    let is_utc = ["UTC", "tzone://Microsoft/Utc", "Etc/UTC"]
        .iter()
        .any(|utc| utc.eq_ignore_ascii_case(name));
    if is_utc {
        return Some("UTC");
    }
    // Programs that are not Outlook write what they have.
    iana_zone(name).or_else(|| windows_zone(name).map(|_| name))
}

/// The zone of an appointment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Zone {
    /// One everybody knows, by the name IANA has for it.
    Known(String, Definition),
    /// One that has only its rules.
    Own(Rule),
}

impl Zone {
    /// The zone of a series: `rule` is the older way to say it, and counts where the two differ, as then a program that
    /// knew only that changed it ([MS-OXOCAL] 2.2.1.41).
    pub(super) fn of(definition: Option<Definition>, rule: Option<Rule>) -> Option<Self> {
        match (definition, rule) {
            (Some(definition), Some(rule)) if !definition.has(&rule) => Some(Self::Own(rule)),
            (Some(definition), _) => Some(match known(&definition.name).map(str::to_owned) {
                Some(name) => Self::Known(name, definition),
                None => Self::Own(definition.rules.last()?.1),
            }),
            (None, rule) => rule.map(Self::Own),
        }
    }

    /// What a clock there shows at a time in UTC.
    pub(super) fn clock(&self, at: DateTime) -> Option<DateTime> {
        match self {
            Self::Known(_, definition) => definition.clock(at),
            Self::Own(rule) => shift(at, rule.ahead(at)),
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use jiff::civil::date;
    use proptest::prelude::*;

    use super::*;

    /// A `SYSTEMTIME`: month, weekday, which one, hour.
    fn change([month, weekday, day, hour]: [u16; 4]) -> Vec<u8> {
        let all = [0, month, weekday, day, hour, 0, 0, 0];
        all.iter().flat_map(|one| one.to_le_bytes()).collect()
    }

    const NEVER: [u16; 4] = [0; 4];
    /// The last Sunday of October at three, and of March at two.
    pub(crate) const BERLIN: ([i32; 3], [u16; 4], [u16; 4]) =
        ([-60, 0, -60], [10, 0, 5, 3], [3, 0, 5, 2]);
    /// Ahead of UTC by ten hours, and by eleven from October to April.
    const SYDNEY: ([i32; 3], [u16; 4], [u16; 4]) = ([-600, 0, -60], [4, 0, 1, 3], [10, 0, 1, 2]);
    const TOKYO: ([i32; 3], [u16; 4], [u16; 4]) = ([-540, 0, -60], NEVER, NEVER);

    /// Three numbers of minutes, and the month, weekday, which one and hour of both changes.
    type Clocks = ([i32; 3], [u16; 4], [u16; 4]);

    /// `PidLidTimeZoneStruct`.
    pub(crate) fn structure((biases, standard, daylight): Clocks) -> Vec<u8> {
        let mut out = biases.map(i32::to_le_bytes).concat();
        for one in [standard, daylight] {
            out.extend([0; 2]);
            out.extend(change(one));
        }
        out
    }

    /// `PidLidAppointmentTimeZoneDefinitionRecur`, with a rule from each year.
    pub(crate) fn definition(name: &str, rules: &[(u16, Clocks)]) -> Vec<u8> {
        let name = name.encode_utf16().collect::<Vec<_>>();
        let short = |value: usize| u16::try_from(value).unwrap().to_le_bytes();
        let mut out = vec![2, 1];
        out.extend(short(6 + name.len() * 2));
        out.extend([2, 0]);
        out.extend(short(name.len()));
        out.extend(name.iter().flat_map(|unit| unit.to_le_bytes()));
        out.extend(short(rules.len()));
        for (year, (biases, standard, daylight)) in rules {
            out.extend([2, 1, 0x3e, 0, 2, 0]);
            out.extend(year.to_le_bytes());
            out.extend([0; 14]);
            out.extend(biases.map(i32::to_le_bytes).concat());
            out.extend(change(*standard));
            out.extend(change(*daylight));
        }
        out
    }

    #[test]
    fn clocks_go_as_the_rules_say() {
        let hour = |rule, at: DateTime| {
            let rule = Rule::read(&structure(rule)).unwrap();
            rule.ahead(at) / 60
        };
        // To the minute, in 2014.
        for (at, ahead) in [
            (date(2014, 1, 1).at(0, 0, 0, 0), 1),
            (date(2014, 3, 30).at(0, 59, 0, 0), 1),
            (date(2014, 3, 30).at(1, 0, 0, 0), 2),
            (date(2014, 10, 26).at(0, 59, 0, 0), 2),
            (date(2014, 10, 26).at(1, 0, 0, 0), 1),
        ] {
            assert_eq!(hour(BERLIN, at), ahead, "{at}");
        }
        for (at, ahead) in [
            (date(2014, 1, 1).at(0, 0, 0, 0), 11),
            (date(2014, 4, 5).at(15, 59, 0, 0), 11),
            (date(2014, 4, 5).at(16, 0, 0, 0), 10),
            (date(2014, 10, 4).at(15, 59, 0, 0), 10),
            (date(2014, 10, 4).at(16, 0, 0, 0), 11),
            // Already the next year there.
            (date(2014, 12, 31).at(20, 0, 0, 0), 11),
        ] {
            assert_eq!(hour(SYDNEY, at), ahead, "{at}");
        }
        assert_eq!(hour(TOKYO, date(2014, 7, 1).at(0, 0, 0, 0)), 9);
        // At the very ends nothing breaks.
        assert_eq!(hour(TOKYO, DateTime::MAX), 9);
        assert_eq!(hour(SYDNEY, DateTime::MIN), 11);
    }

    #[test]
    fn a_definition_knows_what_changed() {
        // Istanbul: no summer time since 2016, and three hours ahead.
        let summer = ([-120, 0, -60], [10, 0, 5, 4], [3, 0, 5, 3]);
        let still = ([-180, 0, -60], NEVER, NEVER);
        let bytes = definition("Turkey Standard Time", &[(2016, still), (2010, summer)]);
        let zone = Definition::read(&bytes).unwrap();
        let hour = |year| zone.clock(date(year, 1, 5).at(8, 0, 0, 0)).unwrap().hour();
        assert_eq!([2009, 2014, 2016, 2030].map(hour), [10, 10, 11, 11]);
        assert_eq!(zone.name, "Turkey Standard Time");
        for end in 0..bytes.len() {
            assert_eq!(Definition::read(&bytes[..end]), None);
        }
        assert_eq!(Definition::read(&definition("x", &[])), None);
        let mut other = bytes.clone();
        other[0] = 3;
        assert_eq!(Definition::read(&other), None);
    }

    #[test]
    fn which_zone_counts() {
        let berlin = Rule::read(&structure(BERLIN)).unwrap();
        let tokyo = Rule::read(&structure(TOKYO)).unwrap();
        let named = |name| Definition::read(&definition(name, &[(2000, BERLIN)]));
        let name = |zone: Option<Zone>| match zone {
            Some(Zone::Known(name, _)) => name,
            Some(Zone::Own(rule)) if rule == berlin => "Berlin's rule".to_owned(),
            Some(Zone::Own(_)) => "Tokyo's rule".to_owned(),
            None => "none".to_owned(),
        };
        let windows = "W. Europe Standard Time";
        assert_eq!(name(Zone::of(named(windows), None)), "Europe/Berlin");
        assert_eq!(
            name(Zone::of(named(windows), Some(berlin))),
            "Europe/Berlin"
        );
        // Changed by a program that did not know the name.
        assert_eq!(name(Zone::of(named(windows), Some(tokyo))), "Tokyo's rule");
        assert_eq!(name(Zone::of(named("Mine"), None)), "Berlin's rule");
        assert_eq!(name(Zone::of(None, Some(tokyo))), "Tokyo's rule");
        assert_eq!(name(Zone::of(None, None)), "none");
        assert_eq!(known("tzone://Microsoft/Utc"), Some("UTC"));
        assert_eq!(known("Europe/Berlin"), Some("Europe/Berlin"));
        assert_eq!(known("Mine"), None);
    }

    #[test]
    fn rules_that_are_none() {
        let read =
            |biases, standard, daylight| Rule::read(&structure((biases, standard, daylight)));
        let [standard, daylight] = [BERLIN.1, BERLIN.2];
        for biases in [
            [1440, 0, 0],
            [i32::MAX, 1, 0],
            [i32::MIN, 0, -1],
            [0, 0, -1440],
        ] {
            assert_eq!(read(biases, standard, daylight), None);
        }
        for wrong in [
            [13, 0, 1, 2],
            [3, 7, 1, 2],
            [3, 0, 6, 2],
            [3, 0, 0, 2],
            [3, 0, 1, 24],
        ] {
            assert_eq!(read([0; 3], wrong, daylight), None);
        }
        // Only one of the two: they do not change.
        assert_eq!(read([0; 3], standard, NEVER).unwrap().changes, None);
    }

    #[test]
    fn a_description_says_the_same_as_the_rule() {
        use my_mail_ical::{Calendar, CalendarTime};
        let own = jiff::tz::TimeZone::UTC;
        for made in [
            BERLIN,
            SYDNEY,
            TOKYO,
            ([210, 0, -60], [11, 0, 1, 2], [3, 0, 2, 2]),
        ] {
            let rule = Rule::read(&structure(made)).unwrap();
            let text = format!(
                "BEGIN:VCALENDAR\r\n{}END:VCALENDAR\r\n",
                rule.describe("Mine")
            );
            let calendar = Calendar::read(text.as_bytes()).unwrap();
            for index in 0..3000_i32 {
                // Every nine hours and a bit, over three years. At noon, no clock is changed.
                let at = date(2014, 1, 1).at(0, 7, 0, 0) + (index * 547).minutes();
                let there = shift(at, rule.ahead(at)).unwrap();
                if there.hour() < 5 {
                    continue;
                }
                let time = CalendarTime::Zoned(there, "Mine".to_owned());
                let moment = calendar.zones().moment(&time, &own).unwrap();
                assert_eq!(CalendarTime::from_moment(moment).clock(), at, "{made:?}");
            }
        }
    }

    proptest! {
        #[test]
        fn any_bytes_are_read(bytes: Vec<u8>) {
            let _ = (Rule::read(&bytes), Definition::read(&bytes));
        }

        #[test]
        fn a_changed_definition_is_read(
            at in 0..160_usize,
            new: u8,
            year in 1..9999_i16,
            month in 1..=12_i8,
        ) {
            let mut bytes = definition("Mine", &[(2000, BERLIN), (2010, SYDNEY)]);
            let at = at % bytes.len();
            bytes[at] = new;
            if let Some(zone) = Definition::read(&bytes) {
                let there = date(year, month, 1).at(12, 0, 0, 0);
                prop_assert!(zone.clock(there).is_some());
            }
        }
    }
}
