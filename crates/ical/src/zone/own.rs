//! A zone as a file describes it (`VTIMEZONE`, RFC 5545 3.6.5), made one jiff can count with.
//!
//! Its parts say from when on which offset holds, each with a first time, more of them or a rule. All of them are
//! written out as `TZif` (RFC 8536), the form the system's own zones have, so that there is one way to count with
//! zones, not two.
//!
//! Counted are the changes from 1800 to 2200; after that the last offset stays. Outlook's zones begin in 1601.

use jiff::Timestamp;
use jiff::civil::{Date, date};
use jiff::tz::{Offset, TimeZone};

use super::parse_offset;
use crate::content::Component;
use crate::recur::{Rule, RuleRun, Steps};
use crate::time::CalendarTime;

const FIRST: Date = date(1800, 1, 1);
const LAST: Date = date(2200, 1, 1);
/// The most changes of one zone: more than any real one has had.
const MAX_CHANGES: usize = 4000;
/// The most parts of one zone.
const MAX_PARTS: usize = 400;
/// The most rules read from one part. Real ones have one.
const MAX_RULES: usize = 8;

/// From when on an offset holds.
struct Change {
    at: Timestamp,
    before: Offset,
    after: Offset,
    is_summer: bool,
}

/// `None` when nothing in it can be used. With it: how many of at most `most` steps it took.
pub(super) fn zone(component: &Component, most: u32) -> (Option<TimeZone>, u32) {
    // For the whole zone: a rule without an end that is never met must not cost again in every part.
    let most = most.min(50_000);
    let mut steps = Steps::new(most);
    let zone = count(component, &mut steps);
    // Also one without any rule costs something.
    (zone, most - steps.left() + 20)
}

fn count(component: &Component, steps: &mut Steps) -> Option<TimeZone> {
    let mut changes = Vec::new();
    for part in component.components().iter().take(MAX_PARTS) {
        let is_summer = part.is("DAYLIGHT");
        if is_summer || part.is("STANDARD") {
            read_part(part, is_summer, steps, &mut changes);
        }
    }
    changes.sort_by_key(|change: &Change| change.at);
    changes.dedup_by_key(|change| change.at);
    let first = changes.first()?;
    if changes.iter().all(|change| change.after == first.after) && first.before == first.after {
        return Some(TimeZone::fixed(first.after));
    }
    TimeZone::tzif("described in a file", &to_tzif(&changes)?).ok()
}

fn read_part(part: &Component, is_summer: bool, steps: &mut Steps, changes: &mut Vec<Change>) {
    let offset = |name: &str| part.value(name).and_then(parse_offset);
    let Some(after) = offset("TZOFFSETTO") else {
        return;
    };
    let before = offset("TZOFFSETFROM").unwrap_or(after);
    let Some(start) = part.property("DTSTART").and_then(CalendarTime::read) else {
        return;
    };
    // The times in it are on the clock as it was before the change.
    let clock = TimeZone::fixed(before);
    let mut add = |at: Timestamp| {
        if changes.len() < MAX_CHANGES {
            changes.push(Change {
                at,
                before,
                after,
                is_summer,
            });
        }
    };
    let moment = |time: &CalendarTime| match time {
        CalendarTime::Utc(at) => Offset::UTC.to_timestamp(*at).ok(),
        time => before.to_timestamp(time.clock()).ok(),
    };
    if let Some(at) = moment(&start) {
        add(at);
    }
    for time in part.all("RDATE").flat_map(CalendarTime::read_all) {
        if let Some(at) = moment(&time) {
            add(at);
        }
    }
    for property in part.all("RRULE").take(MAX_RULES) {
        let Ok(rule) = Rule::parse(property.value()) else {
            continue;
        };
        let mut run = RuleRun::after(&rule, start.clock(), &clock);
        run.skip_to(FIRST.at(0, 0, 0, 0));
        run.stop_at(LAST.at(0, 0, 0, 0));
        while let Some((_, at)) = run.next(steps) {
            add(at);
        }
    }
}

/// Writes the changes as `TZif`, version 2.
fn to_tzif(changes: &[Change]) -> Option<Vec<u8>> {
    let mut types = vec![(changes.first()?.before, false)];
    let mut which = Vec::with_capacity(changes.len());
    for change in changes {
        let kind = (change.after, change.is_summer);
        let at = types.iter().position(|known| *known == kind);
        let at = at.unwrap_or_else(|| {
            types.push(kind);
            types.len() - 1
        });
        // More than 256 different offsets are no zone.
        which.push(u8::try_from(at).ok()?);
    }
    // The first block is for programs that know only version 1; it says nothing, but must be there.
    let mut out = header(0, 1)?;
    out.extend([0; 6]);
    out.extend(NAME);
    out.extend(header(changes.len(), types.len())?);
    for change in changes {
        out.extend(change.at.as_second().to_be_bytes());
    }
    out.extend(which);
    for (offset, is_summer) in types {
        out.extend(offset.seconds().to_be_bytes());
        out.extend([u8::from(is_summer), 0]);
    }
    out.extend(NAME);
    // No rule for the time after the last change.
    out.extend(b"\n\n");
    Some(out)
}

/// What the clock's offsets are called. Nobody sees it.
const NAME: &[u8] = b"ZONE\0";

fn header(changes: usize, types: usize) -> Option<Vec<u8>> {
    let mut out = b"TZif2".to_vec();
    out.extend([0; 15]);
    for count in [0, 0, 0, changes, types, NAME.len()] {
        out.extend(u32::try_from(count).ok()?.to_be_bytes());
    }
    Some(out)
}
