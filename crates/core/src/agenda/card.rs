//! What the next-meeting card says (`docs/DESIGN.md` §3.1, item 5). Pure, like [`super::days`].
//!
//! A meeting that goes on stays until it ends, so that "Join" does not go away while somebody is
//! late; of several, the one that began last. Then comes the next one of today, and one after midnight
//! once it is under an hour away. A meeting it overlaps with is named beside it.

use super::days::{Here, Item, Span, countdown, on_day};
use super::view::{CardContent, CardMeeting, Countdown, Phase};

/// What the card says, and the meeting whose countdown is on it.
pub(super) fn card(items: &[Item], here: &Here<'_>) -> (CardContent, Option<Span>) {
    let now = here.now();
    let today = on_day(items, here, here.today());
    let tomorrow = here.start_of(here.today().plus(1));
    let lasts_all_day = |item: &Item| today.all_day.iter().any(|other| other.id == item.id);
    // In the order of their start.
    let meetings: Vec<(&Item, Span)> = items
        .iter()
        .filter_map(|item| Some((item, item.meeting()?)))
        .filter(|(item, span)| span.phase(now) != Phase::Past && !lasts_all_day(item))
        .collect();
    let running = meetings
        .iter()
        .rev()
        .find(|(_, span)| span.phase(now) == Phase::Now);
    let next = || {
        meetings.iter().find(|(_, span)| {
            span.phase(now) == Phase::Ahead
                && (span.start < tomorrow
                    || matches!(countdown(*span, now), Countdown::StartsIn(_)))
        })
    };
    if let Some((item, span)) = running.or_else(next) {
        let others = || {
            meetings
                .iter()
                .filter(|(other, theirs)| other.id != item.id && span.overlaps(*theirs))
        };
        let overlaps = others()
            .find(|(_, theirs)| theirs.phase(now) == Phase::Ahead)
            .or_else(|| others().next())
            .map(|(other, _)| other.entry.title.clone());
        return (
            CardContent::Meeting(meeting(item, *span, here, overlaps)),
            Some(*span),
        );
    }
    if let Some(first) = today.all_day.first() {
        let content = CardContent::AllDay {
            id: first.id.clone(),
            title: first.entry.title.clone(),
            more: today.all_day.len() - 1,
        };
        return (content, None);
    }
    if today.timed.iter().any(|(item, _)| item.meeting().is_some()) {
        return (CardContent::NothingElseToday, None);
    }
    let after = here.start_of(here.today().plus(2));
    let first = meetings
        .iter()
        .find(|(_, span)| span.start >= tomorrow && span.start < after);
    let content = CardContent::NothingToday {
        tomorrow: first.map(|(item, span)| meeting(item, *span, here, None)),
    };
    (content, first.map(|(_, span)| *span))
}

fn meeting(item: &Item, span: Span, here: &Here<'_>, overlaps: Option<String>) -> CardMeeting {
    CardMeeting {
        id: item.id.clone(),
        title: item.entry.title.clone(),
        start: span.start,
        end: span.end,
        countdown: countdown(span, here.now()),
        place: item.place(),
        overlaps,
    }
}
