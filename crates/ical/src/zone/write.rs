//! A zone the system knows, described for others (`VTIMEZONE`).
//!
//! RFC 5545 wants every zone a file names to be described in it. The description is made from what the system
//! says: the changes of the clock from the time of the event on, as a rule where they follow one.

use jiff::civil::{Date, DateTime, Weekday};
use jiff::tz::{Offset, TimeZone};

use super::by_database;
use crate::content::{Component, Property};
use crate::time::CalendarTime;

/// How many years are looked at to find the rule. In 28 years every date has been on every day of the week.
const YEARS: i16 = 30;
/// How many years are written one by one where no rule fits (Morocco's follow the moon).
const YEARS_LISTED: i16 = 20;

struct Change {
    /// What the clock showed when it was changed, before that.
    at: DateTime,
    before: Offset,
    after: Offset,
    is_summer: bool,
    name: String,
}

/// Describes the zone called `name` from the beginning of the year of `since` on. `None` for a name the system
/// does not know, and for UTC, which needs none.
pub(crate) fn definition(name: &str, since: Date) -> Option<Component> {
    let zone = by_database(name).filter(|zone| *zone != TimeZone::UTC)?;
    let year = since.year().clamp(1900, 9000);
    let start = Date::new(year, 1, 1).ok()?.at(0, 0, 0, 0);
    let from = zone.to_timestamp(start).ok()?;
    let until = Date::new(year + YEARS, 1, 1).ok()?.at(0, 0, 0, 0);
    let first = zone.to_offset_info(from);
    let (first_offset, first_dst) = (first.offset(), first.dst().is_dst());
    let first_name = first.abbreviation().to_owned();

    let mut changes = Vec::new();
    let mut before = first_offset;
    for change in zone.following(from) {
        let at = before.to_datetime(change.timestamp());
        if at >= until {
            break;
        }
        changes.push(Change {
            at,
            before,
            after: change.offset(),
            is_summer: change.dst().is_dst(),
            name: change.abbreviation().to_owned(),
        });
        before = change.offset();
    }

    let mut described = Component::new("VTIMEZONE");
    described.push(Property::text("TZID", name));
    if let Some(iana) = zone.iana_name().filter(|iana| *iana != name) {
        described.push(Property::raw("X-LIC-LOCATION", iana));
    }
    // What holds at the start, up to the first change.
    let first = Change {
        at: start,
        before: first_offset,
        after: first_offset,
        is_summer: first_dst,
        name: first_name,
    };
    described.components_mut().push(part(&first, None));

    let (rules_from, rules) = find_rules(&changes, year + YEARS - 1);
    for change in changes.iter().take_while(|change| {
        change.at.year() < rules_from
            && (rules_from < i16::MAX || change.at.year() < year + YEARS_LISTED)
    }) {
        described.components_mut().push(part(change, None));
    }
    for (change, rule) in rules {
        described.components_mut().push(part(change, Some(&rule)));
    }
    Some(described)
}

/// The year from which on the changes follow rules, with the first change of each and its rule. When they follow
/// none, or there are no more changes, there are no rules and the year is the last there is.
fn find_rules(changes: &[Change], last_year: i16) -> (i16, Vec<(&Change, String)>) {
    const NONE: (i16, Vec<(&Change, String)>) = (i16::MAX, Vec::new());
    let of_year = |year: i16| {
        let from = changes.partition_point(|change| change.at.year() < year);
        let to = changes.partition_point(|change| change.at.year() <= year);
        &changes[from..to]
    };
    let shape = |year: i16| {
        of_year(year)
            .iter()
            .map(|change| {
                let at = change.at;
                let weekday = at.date().weekday();
                (at.month(), weekday, at.time(), change.before, change.after)
            })
            .collect::<Vec<_>>()
    };
    let last = shape(last_year);
    if last.is_empty() {
        return NONE;
    }
    let mut from = last_year;
    while from > i16::MIN && shape(from - 1) == last {
        from -= 1;
    }
    // Fewer years prove nothing about which week it is.
    if last_year - from < 8 {
        return NONE;
    }
    let rules = (0..last.len()).map(|index| {
        let days: Vec<Date> = (from..=last_year)
            .filter_map(|year| of_year(year).get(index))
            .map(|change| change.at.date())
            .collect();
        Some((of_year(from).get(index)?, rule(&days)?))
    });
    match rules.collect::<Option<Vec<_>>>() {
        Some(rules) => (from, rules),
        None => NONE,
    }
}

/// The rule of days in the same month and on the same day of the week, one in each year.
fn rule(days: &[Date]) -> Option<String> {
    let first = days.first()?;
    let weekday = day_code(first.weekday());
    let month = first.month();
    let is_last = |day: &Date| day.day() + 7 > day.days_in_month();
    if days.iter().all(is_last) {
        return Some(format!("FREQ=YEARLY;BYMONTH={month};BYDAY=-1{weekday}"));
    }
    let week = |day: &Date| (day.day() - 1) / 7 + 1;
    if days.iter().all(|day| week(day) == week(first)) {
        return Some(format!(
            "FREQ=YEARLY;BYMONTH={month};BYDAY={}{weekday}",
            week(first)
        ));
    }
    // "The Friday before the last Sunday", "the first Sunday from the 2nd on".
    let from = days.iter().map(|day| day.day()).min()?;
    let to = days.iter().map(|day| day.day()).max()?;
    let list: Vec<String> = (from..=to).map(|day| day.to_string()).collect();
    (list.len() == 7).then(|| {
        format!(
            "FREQ=YEARLY;BYMONTH={month};BYDAY={weekday};BYMONTHDAY={}",
            list.join(",")
        )
    })
}

pub(crate) const fn day_code(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "MO",
        Weekday::Tuesday => "TU",
        Weekday::Wednesday => "WE",
        Weekday::Thursday => "TH",
        Weekday::Friday => "FR",
        Weekday::Saturday => "SA",
        Weekday::Sunday => "SU",
    }
}

fn part(change: &Change, rule: Option<&str>) -> Component {
    let mut part = Component::new(if change.is_summer {
        "DAYLIGHT"
    } else {
        "STANDARD"
    });
    part.push(CalendarTime::Floating(change.at).to_property("DTSTART"));
    if let Some(rule) = rule {
        part.push(Property::raw("RRULE", rule));
    }
    part.push(Property::raw("TZOFFSETFROM", write_offset(change.before)));
    part.push(Property::raw("TZOFFSETTO", write_offset(change.after)));
    part.push(Property::raw("TZNAME", &change.name));
    part
}

fn write_offset(offset: Offset) -> String {
    let seconds = offset.seconds();
    let sign = if seconds < 0 { '-' } else { '+' };
    let all = seconds.unsigned_abs();
    let mut out = format!("{sign}{:02}{:02}", all / 3600, all / 60 % 60);
    if !all.is_multiple_of(60) {
        out = format!("{out}{:02}", all % 60);
    }
    out
}
