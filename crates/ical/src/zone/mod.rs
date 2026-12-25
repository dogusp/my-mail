//! Time zones: which one a file means by a name, and what moment a clock shows.
//!
//! A file names its zones as it likes (`TZID`) and says beside them how they work (`VTIMEZONE`). Which of the two
//! counts:
//!
//! 1. **A name that IANA has, or Windows**, is that zone, whatever the file says about it: the rules in files are
//!    often cut short or old, while the system's are kept up to date. Names with a path before them
//!    (`/example.org/20260101/Europe/Berlin`) and `X-LIC-LOCATION` count too.
//! 2. Otherwise **the rules in the file**.
//! 3. Otherwise a name that is an offset (`GMT+0100`).
//! 4. Otherwise nobody knows ([`ZoneSource::Unknown`]), and the time is read as if it had no zone, on the
//!    user's own clock.
//!
//! **A name is compared as text.** Where a zone is described its name is escaped (`TZID:Mine\, here`), and beside a time it is in quotes
//! (`TZID="Mine, here"`): both are one name. Some programs escape it in both places, which means the same.
//!
//! **What clocks skip and repeat**: a time that is skipped in spring is as much later as is skipped, one that comes
//! twice in autumn is the first (RFC 5545 3.3.5).

mod own;
mod write;

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::{Offset, TimeZone};
use my_mail_model::iana_zone;

use crate::content::{Component, Property};
use crate::text::unescape;
use crate::time::CalendarTime;

pub(crate) use write::{day_code, definition};

/// Names of UTC beside those IANA has.
const UTC_NAMES: [&str; 5] = [
    "Z",
    "UTC",
    "GMT",
    "tzone://Microsoft/Utc",
    "Coordinated Universal Time",
];

/// How a zone was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ZoneSource {
    /// By its name: IANA's or Windows', or an offset.
    Name,
    /// By the rules in the file.
    File,
    /// Not at all: it is the user's own zone that is given.
    Unknown,
}

/// The zone IANA, Windows or an offset gives for `name`.
#[must_use]
pub fn zone_named(name: &str) -> Option<TimeZone> {
    by_database(name).or_else(|| by_offset(name))
}

pub(crate) fn by_database(name: &str) -> Option<TimeZone> {
    // No zone has a longer name, with a path or without one.
    let name = name.trim().trim_matches('"');
    if name.is_empty() || name.len() > 200 {
        return None;
    }
    if UTC_NAMES.iter().any(|utc| utc.eq_ignore_ascii_case(name)) {
        return Some(TimeZone::UTC);
    }
    let get = |name: &str| {
        // jiff has a zone of this name for one that is not known.
        let is_real = !name.eq_ignore_ascii_case("Etc/Unknown");
        TimeZone::get(iana_zone(name).unwrap_or(name))
            .ok()
            .filter(|zone| is_real && !zone.is_unknown())
    };
    if let Some(zone) = get(name) {
        return Some(zone);
    }
    // A path before the name: IANA's own have up to three parts.
    let starts: Vec<usize> = name.match_indices('/').map(|(at, _)| at + 1).collect();
    starts
        .iter()
        .rev()
        .take(3)
        .rev()
        .filter(|_| name.starts_with('/') || name.contains("://"))
        .find_map(|start| get(&name[*start..]))
}

/// `GMT+0100`, `UTC-05:30`, `+0200`, `(UTC+01:00) Amsterdam, Berlin`.
fn by_offset(name: &str) -> Option<TimeZone> {
    let name = name.trim();
    let name = match name.strip_prefix('(') {
        // Windows' long name says the offset in winter only: with towns after it, that is not enough.
        Some(inside) => inside.strip_suffix(')')?,
        None => name,
    };
    let has_word = |word: &str| {
        name.get(..word.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(word))
    };
    let offset = if has_word("UTC") || has_word("GMT") {
        &name[3..]
    } else {
        name
    };
    parse_offset(offset).map(TimeZone::fixed)
}

/// `+0100`, `-053000`, `+01:00`.
pub(crate) fn parse_offset(text: &str) -> Option<Offset> {
    let text = text.trim();
    let (sign, digits) = match text.split_at_checked(1)? {
        ("+", digits) => (1, digits),
        ("-", digits) => (-1, digits),
        _ => return None,
    };
    let digits: String = digits.chars().filter(|letter| *letter != ':').collect();
    if !matches!(digits.len(), 2 | 4 | 6) || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let part = |at: usize| digits.get(at..at + 2).map_or(Ok(0), str::parse::<i32>).ok();
    let (hours, minutes, seconds) = (part(0)?, part(2)?, part(4)?);
    if hours > 23 || minutes > 59 || seconds > 59 {
        return None;
    }
    Offset::from_seconds(sign * (hours * 3600 + minutes * 60 + seconds)).ok()
}

/// A zone a file describes.
#[derive(Clone)]
struct Described {
    component: Component,
    /// Worked out when it is first needed: most files describe zones the system knows.
    made: OnceLock<Option<TimeZone>>,
}

/// How much the zones of one file may be counted, all together. A real one takes some thousand steps.
const MAX_STEPS: u32 = 1_000_000;

/// The time zones of a file.
#[derive(Clone)]
pub struct Zones {
    /// By their names as text.
    described: HashMap<String, Described>,
    /// What is left of [`MAX_STEPS`].
    steps: Arc<AtomicU32>,
}

impl Default for Zones {
    fn default() -> Self {
        Self {
            described: HashMap::new(),
            steps: Arc::new(AtomicU32::new(MAX_STEPS)),
        }
    }
}

impl fmt::Debug for Zones {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Zones({} described)", self.described.len())
    }
}

impl PartialEq for Zones {
    fn eq(&self, other: &Self) -> bool {
        self.described.len() == other.described.len()
            && self.described.iter().all(|(name, zone)| {
                other
                    .described
                    .get(name)
                    .is_some_and(|there| there.component == zone.component)
            })
    }
}

impl Zones {
    /// Takes the `VTIMEZONE`s out of `components`.
    pub(crate) fn take_from(components: &mut Vec<Component>) -> Self {
        let mut described = HashMap::new();
        for component in components.extract_if(.., |component| component.is("VTIMEZONE")) {
            let name = component.text("TZID").unwrap_or_default();
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            described
                .entry(name.to_owned())
                .or_insert_with(|| Described {
                    component,
                    made: OnceLock::new(),
                });
        }
        Self {
            described,
            ..Self::default()
        }
    }

    /// What the file says of the zone called `name`, as it stands beside a time, and the name as text.
    fn described(&self, name: &str) -> Option<(&str, &Described)> {
        let name = name.trim();
        let entry = self.described.get_key_value(name);
        let entry = entry.or_else(|| self.described.get_key_value(unescape(name).trim()));
        entry.map(|(name, described)| (name.as_str(), described))
    }

    /// How the file describes the zone called `name`, if it does.
    pub(crate) fn description(&self, name: &str) -> Option<&Component> {
        self.described(name).map(|(_, zone)| &zone.component)
    }

    /// Takes in a description under `name`, unless there is one.
    pub(crate) fn describe(&mut self, name: &str, component: &Component) {
        self.described.entry(name.to_owned()).or_insert_with(|| {
            let mut component = component.clone();
            component.set(Property::text("TZID", name));
            Described {
                component,
                made: OnceLock::new(),
            }
        });
    }

    /// The name as text of the zone that is meant by `name` beside a time.
    pub(crate) fn name_of<'a>(&'a self, name: &'a str) -> &'a str {
        self.described(name).map_or(name.trim(), |(name, _)| name)
    }

    /// Runs `clean` over what the file says of each. It must leave how the clocks go.
    pub(crate) fn clean(&mut self, clean: impl Fn(&mut Component)) {
        for zone in self.described.values_mut() {
            clean(&mut zone.component);
        }
    }

    /// These and those of `other`, with the names some of them have now: two files can mean different zones by one name.
    pub(crate) fn with(&self, other: &Self) -> (Self, HashMap<String, String>) {
        let mut all = self.clone();
        let mut renamed = HashMap::new();
        for (name, zone) in &other.described {
            match all.described.get(name) {
                None => {
                    all.described.insert(name.clone(), zone.clone());
                }
                // By a known name both mean the same.
                Some(there) if there.component == zone.component || by_database(name).is_some() => {
                }
                Some(_) => {
                    let mut number = 2_u32;
                    let new = loop {
                        let new = format!("{name} ({number})");
                        let is_taken = |zones: &Self| zones.described.contains_key(&new);
                        if !is_taken(&all) && !is_taken(other) {
                            break new;
                        }
                        number += 1;
                    };
                    let mut zone = zone.clone();
                    zone.component.set(Property::text("TZID", &new));
                    renamed.insert(name.clone(), new.clone());
                    all.described.insert(new, zone);
                }
            }
        }
        (all, renamed)
    }

    fn made(&self, described: &Described) -> Option<TimeZone> {
        described
            .made
            .get_or_init(|| {
                let left = self.steps.load(Ordering::Relaxed);
                let (zone, used) = own::zone(&described.component, left);
                self.steps
                    .store(left.saturating_sub(used), Ordering::Relaxed);
                zone
            })
            .clone()
    }

    /// The zone that counts although the file describes one of this name: by the name, or by the place it says it is.
    fn known(described: &Described, name: &str) -> Option<TimeZone> {
        let location = || described.component.text("X-LIC-LOCATION");
        by_database(name).or_else(|| by_database(&location()?))
    }

    /// Whether the file's own rules say another moment for `time` than the zone its name means. The name counts; but
    /// whoever wrote the file may have meant, and may show others, the other time.
    #[must_use]
    pub fn is_disputed(&self, time: &CalendarTime) -> bool {
        let CalendarTime::Zoned(at, name) = time else {
            return false;
        };
        self.described(name)
            .and_then(|(_, described)| Some((Self::known(described, name)?, self.made(described)?)))
            .is_some_and(|(known, said)| {
                known.to_timestamp(*at).ok() != said.to_timestamp(*at).ok()
            })
    }

    /// The zone a file means by `name`, and how it was found. `own` is the user's, for one nobody knows.
    #[must_use]
    pub fn find(&self, name: &str, own: &TimeZone) -> (TimeZone, ZoneSource) {
        if let Some(zone) = by_database(name) {
            return (zone, ZoneSource::Name);
        }
        if let Some((name, described)) = self.described(name) {
            if let Some(zone) = Self::known(described, name) {
                return (zone, ZoneSource::Name);
            }
            if let Some(zone) = self.made(described) {
                return (zone, ZoneSource::File);
            }
        }
        match by_offset(name) {
            Some(zone) => (zone, ZoneSource::Name),
            None => (own.clone(), ZoneSource::Unknown),
        }
    }

    /// The zone whose clock `time` is read on.
    #[must_use]
    pub fn zone_of(&self, time: &CalendarTime, own: &TimeZone) -> TimeZone {
        match time {
            CalendarTime::Day(_) | CalendarTime::Floating(_) => own.clone(),
            CalendarTime::Utc(_) => TimeZone::UTC,
            CalendarTime::Zoned(_, name) => self.find(name, own).0,
        }
    }

    /// The moment of `time`; for a whole day when it begins, where the user is. `own` is the user's zone. `None`
    /// at the very ends of what can be counted, in the year 9999.
    #[must_use]
    pub fn moment(&self, time: &CalendarTime, own: &TimeZone) -> Option<Timestamp> {
        match time {
            CalendarTime::Day(day) => day_start(*day, own),
            time => self.zone_of(time, own).to_timestamp(time.clock()).ok(),
        }
    }

    /// How a zone is described: as the file did, or, for one the system knows, with the rules from `since` on. Where the
    /// two say something different within two years, the file's rules are not passed on: they are not what is
    /// counted with here.
    pub(crate) fn definition(&self, name: &str, since: Date) -> Option<Component> {
        let Some((_, described)) = self.described(name) else {
            return definition(name, since);
        };
        let is_false = Self::known(described, name)
            .zip(self.made(described))
            .is_some_and(|(known, said)| {
                (0..48_i32)
                    .filter_map(|half| since.checked_add(jiff::Span::new().days(half * 15)).ok())
                    .map(|day| day.at(12, 0, 0, 0))
                    .any(|at| known.to_timestamp(at).ok() != said.to_timestamp(at).ok())
            });
        if is_false {
            let location = described.component.text("X-LIC-LOCATION");
            let right = [Some(name), location.as_deref()]
                .into_iter()
                .flatten()
                .find_map(|known| definition(known, since));
            if let Some(mut right) = right {
                right.set(Property::text("TZID", name));
                return Some(right);
            }
        }
        Some(described.component.clone())
    }
}

/// When `day` begins in `zone`: midnight, or the first moment after it where the clocks skip that.
pub(crate) fn day_start(day: Date, zone: &TimeZone) -> Option<Timestamp> {
    let midnight = day.to_zoned_datetime(zone.clone()).ok()?;
    Some(midnight.start_of_day().ok()?.timestamp())
}
