//! What is known of one event: for the quick look, its own window and the agenda's right side. It is told again whenever it
//! changes, as long as it is looked at.

use my_mail_model::{
    AccountId, CalendarAbilities, CalendarId, CutSince, Day, Description, EmailAddress, EventCall,
    EventId, EventRecord, EventTime, EventWork, Invitations, Kept, OccurrenceKey, OccurrenceTime,
    Online, SinceCut, Timestamp, Told,
};
use my_mail_sanitize::{Limits, plain_text};
use my_mail_store::{
    FoundBy, ItemCall, ItemNotice, MissingMeetings, OpenEvent, Store, StoreError, ViewSpan, Waits,
};
use my_mail_sync::Afterwards;

use super::acting::time_of;
use super::allowed::{Allowed, Facts, allowed};
use super::days::Wall;
use super::drag::overlapping;
use super::look::Look;
use super::mails::{add, held_once, title_in};
use super::shown::{Here, Listed, joins, phase};
use super::view::{Key, Meaning, Saving};
use super::waiting::guests;
use crate::agenda::Phase;
use crate::protection::Marked;

/// What came of looking at an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Looked {
    /// This is it.
    At(Box<Details>),
    /// Its calendar is not read yet; it is told once it is.
    NotReadYet,
    /// It is not there any more.
    Gone,
}

/// Everything that is said of one event. **Its words are strangers'**, as those of a mail are. `Debug` shows none of them.
#[derive(Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct Details {
    /// Which.
    pub key: Key,
    /// The account it is in.
    pub account: AccountId,
    /// The calendar it is in.
    pub calendar: CalendarId,
    /// What that one is called.
    pub calendar_name: String,
    /// How it looks.
    pub look: Look,
    /// The event as it is shown.
    pub event: EventRecord,
    /// The series it is of, for how it repeats and since when.
    pub series: Option<EventRecord>,
    /// The words about it as plain text; `None` while they are not here.
    pub words: Option<String>,
    /// When it is, here.
    pub time: OccurrenceTime,
    /// How that is meant.
    pub meaning: Meaning,
    /// Whether it is over, going on or to come.
    pub phase: Phase,
    /// "Join" is offered now.
    pub joins: bool,
    /// What can be done with it.
    pub allowed: Allowed,
    /// What is at the same time, the earliest first.
    pub overlaps: Vec<Overlap>,
    /// Whether the user is free then. `None` where nobody can say: the days are not here, or it is over.
    pub is_free: Option<bool>,
    /// Nobody can say when it takes place after its first day.
    pub is_first_only: bool,
    /// What is not shown of it, as it repeats very often. `None`: it is there in full.
    pub missing: Option<MissingMeetings>,
    /// Whether the server has it as it is shown.
    pub saving: Saving,
    /// Nobody can say whether the guests were told.
    pub told_unknown: bool,
    /// What is still to be said or done after changes of it.
    pub after: Vec<After>,
    /// Whose calendar it is shares only when they are busy: nothing else is known of it.
    pub is_only_busy: bool,
}

impl Details {
    /// The address to join it with, where that is one of a meeting service that is known here: `https`, and nothing hidden in it.
    /// An invitation comes from anybody, and "Join" is pressed in a hurry.
    #[must_use]
    pub fn join_link(&self) -> Option<&str> {
        let Online::Link { url, .. } = &self.event.online else {
            return None;
        };
        self.event.online.join_link().map(|_| url.as_str())
    }
}

impl std::fmt::Debug for Details {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Details")
            .field("key", &self.key)
            .field("time", &self.time)
            .field("allowed", &self.allowed)
            .field("saving", &self.saving)
            .field("after", &self.after)
            .finish_non_exhaustive()
    }
}

/// Another event at the same time.
#[derive(Clone, PartialEq, Eq)]
pub struct Overlap {
    /// Its title; may be empty.
    pub title: String,
    /// When it is.
    pub time: OccurrenceTime,
}

impl std::fmt::Debug for Overlap {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Overlap")
            .field("time", &self.time)
            .finish_non_exhaustive()
    }
}

/// What is still to be said or done once a change was made.
#[derive(Clone, PartialEq, Eq)]
pub struct After {
    /// Its number, for [`CalendarCommand::Seen`](super::CalendarCommand::Seen).
    pub id: i64,
    /// The account.
    pub account: AccountId,
    /// The event, while there is one.
    pub event: Option<EventId>,
    /// What was asked for.
    pub call: ItemCall,
    /// Who was told. Of a move, that it is called off where it was.
    pub told: Told,
    /// Who was told of it where it went.
    pub told_there: Told,
    /// The server made of it what was wished.
    pub is_as_wished: bool,
    /// What happened to a series while it was cut. Said is it with [`CalendarCommand::SeenCut`](super::CalendarCommand::SeenCut).
    pub since: CutSince,
    /// Where what [`CutSince::These`] names is now; `None` when nothing is named.
    pub cut: Option<Box<AfterCut>>,
    /// Since when.
    pub at: Timestamp,
    /// my-mail can tell the people by mail, should the user want that.
    pub can_mail: bool,
    /// The title of the event as it is now, or as it was when it is gone. Empty when it has none.
    pub title: String,
    /// The event as it can be shown, and its day; `None` when it is not there any more.
    pub key: Option<(Key, Day)>,
    /// How many people are in it besides the user, while it is there. Rooms are none.
    pub guests: usize,
    /// So many people the server could not tell, and my-mail could not write to them either.
    pub not_reached: usize,
    /// So many people have no mail address and were not told. The others were.
    pub no_address: usize,
    /// These were not told, as the user always encrypts to them and mails about meetings can't be encrypted. The others were, and nothing
    /// else is left in this one. [`CalendarCommand::TellReadably`](super::CalendarCommand::TellReadably) tells them.
    pub held: Option<Marked>,
}

/// Where that is what is told of a series that was cut. **Its words are strangers'.** `Debug` shows none of them.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct AfterCut {
    /// The title of the old series as it is now; empty when it has none or is gone.
    pub title: String,
    /// Its place.
    pub place: String,
    /// The day of the meeting it was cut at.
    pub on: Option<Day>,
    /// The meetings that are named, as far as they are there: those from the cut on in the new series, those before it in the old one.
    pub meetings: Vec<CutMeeting>,
}

impl std::fmt::Debug for AfterCut {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AfterCut")
            .field("meetings", &self.meetings)
            .finish_non_exhaustive()
    }
}

/// A meeting that is named after a series was cut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutMeeting {
    /// What it is named by.
    pub named: OccurrenceKey,
    /// The meeting as it can be shown.
    pub key: Key,
    /// Its day.
    pub day: Day,
    /// It is the very meeting that is named, and not only one that is on the same day: only then something may be done to it by that name.
    pub is_certain: bool,
}

impl std::fmt::Debug for After {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("After")
            .field("id", &self.id)
            .field("event", &self.event)
            .field("told", &self.told)
            .field("told_there", &self.told_there)
            .field("held", &self.held)
            .finish_non_exhaustive()
    }
}

impl After {
    /// Whether nobody knows if somebody was told.
    #[must_use]
    pub fn is_doubtful(&self) -> bool {
        self.told == Told::Unknown || self.told_there == Told::Unknown
    }

    /// Whether nobody was told and nobody said so yet: the mails could not be written.
    #[must_use]
    pub fn told_nobody(&self) -> bool {
        self.told == Told::ByMail || self.told_there == Told::ByMail
    }

    fn of(notice: &ItemNotice) -> Option<(Self, Option<Kept>)> {
        let left = match Afterwards::from_stored(&notice.what) {
            Ok(left) => left,
            Err(error) => {
                // It stays where it is: a later version may know it.
                tracing::warn!(%error, "what is left to do after a change cannot be read");
                return None;
            }
        };
        let not_reached = not_reached([&left.told, &left.told_there]);
        let after = Self {
            id: notice.id,
            account: notice.account,
            event: notice.event,
            call: left.call,
            told: left.told,
            told_there: left.told_there,
            is_as_wished: left.is_as_wished,
            since: left.since,
            cut: None,
            at: notice.at,
            // Only a server of files says who the user is, and only its events are kept as text for a mail.
            can_mail: left.held.is_some() || !left.me.is_empty() || !left.me_there.is_empty(),
            title: String::new(),
            key: None,
            guests: 0,
            not_reached,
            no_address: left.no_address,
            held: left.held.map(|held| {
                let mut people = held.here;
                // Of a move the same people are at both ends.
                add(&mut people, &held.there);
                Marked {
                    people,
                    is_certain: held.is_certain,
                }
            }),
        };
        Some((after, left.before))
    }
}

/// How many people the servers say they did not tell, each once.
fn not_reached(told: [&Told; 2]) -> usize {
    let mut all: Vec<&EmailAddress> = Vec::new();
    for told in told {
        if let Told::ByServer { not_reached } = told {
            for one in not_reached {
                if !all.contains(&one) {
                    all.push(one);
                }
            }
        }
    }
    all.len()
}

/// What is still to be said or done, the oldest first. Nothing in it says yet what the events are.
pub(super) async fn left_to_do(store: &Store) -> Result<Vec<After>, StoreError> {
    let notices = store.item_notices().await?;
    let known = notices.iter().filter_map(After::of);
    Ok(known.map(|(after, _)| after).collect())
}

/// The same with the events as they are.
pub(super) async fn left_to_say(store: &Store, wall: &Wall) -> Result<Vec<After>, StoreError> {
    let notices = store.item_notices().await?;
    let mut all = Vec::with_capacity(notices.len());
    for (mut after, before) in notices.iter().filter_map(After::of) {
        let occurrence = match (&after.call, after.event) {
            // It is the new series, which can be at another hour than the meeting it began with.
            (
                ItemCall::Event(EventCall {
                    work: EventWork::Cut { .. },
                    ..
                }),
                Some(event),
            ) => first_of(store, event, wall).await?,
            (ItemCall::Event(call), _) => call.work.seen().and_then(|seen| seen.occurrence),
            _ => None,
        };
        let open = match after.event {
            // The occurrence can be gone where the series is not.
            Some(event) => match store.open_event(event, occurrence).await? {
                Some(open) => Some((open, occurrence)),
                None => (store.open_event(event, None).await?).map(|open| (open, None)),
            },
            None => None,
        };
        if let Some((open, occurrence)) = open {
            let day = match time_of(&open.event, wall) {
                OccurrenceTime::Timed(start, _) => wall.day_of(start),
                OccurrenceTime::AllDay(first, _) => first,
            };
            let key = Key::Stored {
                event: open.id,
                occurrence,
            };
            open.event.title.as_str().clone_into(&mut after.title);
            after.guests = guests(&open.event);
            after.key = Some((key, day));
        } else if let Some(before) = before {
            after.title = title_in(before).await.unwrap_or_default();
        } else if let ItemCall::Event(call) = &after.call
            && let EventWork::Create { draft, .. }
            | EventWork::Take {
                shown: Some(draft), ..
            } = &call.work
        {
            if after.event.is_none() && after.held.is_some() {
                // It was made and is gone again: they never heard of it, and need not.
                continue;
            }
            after.title = draft.says.title.clone().unwrap_or_default();
        }
        if let CutSince::These(since) = &after.since {
            after.cut = Some(Box::new(after_cut(store, &after, since, wall).await?));
        }
        all.push(after);
    }
    Ok(held_once(all))
}

/// The day somebody here planned that meeting for.
fn planned_on(key: OccurrenceKey, wall: &Wall) -> Day {
    match key {
        OccurrenceKey::Day(day) => day,
        OccurrenceKey::Floating(at) => at.day(),
        OccurrenceKey::Utc(at) => wall.day_of(at.as_utc()),
    }
}

/// The meeting of a series that is named by `named`, or the one on the same day, with how it was found.
async fn meeting_of(
    store: &Store,
    series: EventId,
    named: OccurrenceKey,
    day: Day,
    wall: &Wall,
) -> Result<Option<(OccurrenceKey, FoundBy)>, StoreError> {
    let moments = (wall.start_of(day), wall.start_of(day.plus(1)));
    store.meeting_on(series, named, day, moments).await
}

/// The first meeting of a series, where it is counted.
async fn first_of(
    store: &Store,
    series: EventId,
    wall: &Wall,
) -> Result<Option<OccurrenceKey>, StoreError> {
    let Some(open) = store.open_event(series, None).await? else {
        return Ok(None);
    };
    let (day, named) = match time_of(&open.event, wall) {
        OccurrenceTime::Timed(start, _) => (wall.day_of(start), OccurrenceKey::at(start)),
        OccurrenceTime::AllDay(first, _) => (first, Some(OccurrenceKey::Day(first))),
    };
    match named {
        Some(named) => {
            let found = meeting_of(store, series, named, day, wall).await?;
            Ok(found.map(|(key, _)| key))
        }
        None => Ok(None),
    }
}

/// Finds what is told of a series that was cut.
async fn after_cut(
    store: &Store,
    after: &After,
    since: &SinceCut,
    wall: &Wall,
) -> Result<AfterCut, StoreError> {
    let ItemCall::Event(call) = &after.call else {
        return Ok(AfterCut::default());
    };
    let old = match call.work.seen() {
        Some(seen) => {
            let (calendar, id) = (call.calendar.clone(), seen.id.clone());
            store.event_called(after.account, calendar, id).await?
        }
        None => None,
    };
    let cut_at = call.work.seen().and_then(|seen| seen.occurrence);
    let mut cut = AfterCut {
        on: cut_at.map(|key| planned_on(key, wall)),
        ..AfterCut::default()
    };
    if let Some(old) = old
        && let Some(open) = store.open_event(old, None).await?
    {
        open.event.title.as_str().clone_into(&mut cut.title);
        open.event.place.as_str().clone_into(&mut cut.place);
    }
    // Where it only ended there is no new one, and nothing after the end is named.
    let new = after
        .event
        .filter(|_| matches!(call.work, EventWork::Cut { .. }));
    // A meeting is known by its day alone where the new series is at another hour of the same day. Where it begins on another day than the
    // old one had there, or its time is as it was, one of the same day that has another key is not the same meeting.
    let begins = match &call.work {
        EventWork::Cut { wish, .. } => wish.time.as_ref().map(EventTime::first_day),
        _ => None,
    };
    let keeps_its_days = begins.is_some_and(|day| cut.on == Some(day));
    let changed = since.changed.iter().map(|one| one.key);
    let later = since.called_off.iter().chain(&since.perhaps_called_off);
    let later = later.copied().chain(changed).map(|key| (new, key));
    let back = since.put_back.iter().map(|one| one.key);
    let earlier = since.came_back.iter().copied().chain(back);
    let earlier = earlier.map(|key| (old, key));
    for (series, named) in later.chain(earlier) {
        let day = planned_on(named, wall);
        if let Some(series) = series
            && let Some((key, by)) = meeting_of(store, series, named, day, wall).await?
            && let Some(open) = store.open_event(series, Some(key)).await?
        {
            let day = match time_of(&open.event, wall) {
                OccurrenceTime::Timed(start, _) => wall.day_of(start),
                OccurrenceTime::AllDay(first, _) => first,
            };
            let key = Key::Stored {
                event: open.id,
                occurrence: Some(key),
            };
            let is_certain = match by {
                FoundBy::Key => true,
                FoundBy::Plan => keeps_its_days,
                FoundBy::Day => false,
            };
            cut.meetings.push(CutMeeting {
                named,
                key,
                day,
                is_certain,
            });
        }
    }
    doubt_shared(&mut cut.meetings);
    Ok(cut)
}

/// One meeting can't be two of those that are named: it is only the one that has its very name.
fn doubt_shared(meetings: &mut [CutMeeting]) {
    let is_named = |one: &CutMeeting| match &one.key {
        Key::Stored { occurrence, .. } => *occurrence == Some(one.named),
        _ => false,
    };
    let shared: Vec<bool> = meetings
        .iter()
        .map(|one| {
            let mut others = meetings.iter();
            !is_named(one) && others.any(|other| other.key == one.key && other.named != one.named)
        })
        .collect();
    for (one, is_shared) in meetings.iter_mut().zip(shared) {
        one.is_certain &= !is_shared;
    }
}

/// What of a notice the user has seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Said {
    /// What happened to the series while it was cut.
    Cut,
    /// Everything else.
    Telling,
}

/// The user has seen that part of a notice; the other one stays to be said.
pub(super) async fn said(store: &Store, id: i64, part: Said) -> Result<(), StoreError> {
    let notices = store.item_notices().await?;
    let notice = notices.iter().find(|one| one.id == id);
    let left = notice.and_then(|one| Afterwards::from_stored(&one.what).ok());
    let rest = left.and_then(|left| match part {
        Said::Cut => left.without_cut(),
        Said::Telling => left.without_telling(),
    });
    match rest.as_ref().map(Afterwards::to_stored) {
        Some(Ok(what)) => store.item_notice_said(id, what).await,
        Some(Err(error)) => {
            tracing::warn!(%error, "what is left to say after a change cannot be written; all of it is said again");
            Ok(())
        }
        None => store.item_notice_seen(id).await,
    }
}

/// What an account can do as long as nobody could ask its server: nothing is offered that may not be there.
pub(super) const fn not_asked() -> CalendarAbilities {
    CalendarAbilities {
        invitations: Invitations::Unknown,
        telling_is_a_choice: true,
        free_busy: false,
        colleagues_calendars: false,
        cancel_message: false,
        propose_time: false,
        categories: false,
        private: false,
        shared_reminders: false,
        reminders: None,
        files: false,
        new_calendars: false,
        show_as: Vec::new(),
    }
}

/// What a look at an event needs beside the store.
pub(super) struct Around<'a> {
    pub(super) listed: &'a Listed,
    pub(super) here: &'a Here,
    pub(super) after: &'a [After],
    /// What the accounts can do, and whether their servers move every event as it is, as far as that is known.
    pub(super) abilities: &'a (dyn Fn(AccountId) -> (Option<CalendarAbilities>, bool) + Sync),
    /// There is a calendar of the user's own that a copy could go to.
    pub(super) takes_copies: bool,
    /// The events that are on their way to another calendar, or didn't get there.
    pub(super) moves: &'a [(EventId, Saving)],
    /// The calendars they are on their way to.
    pub(super) goes_to: &'a [(EventId, CalendarId)],
}

/// Looks at an event.
pub(super) async fn look(
    store: &Store,
    key: &Key,
    around: &Around<'_>,
) -> Result<Looked, StoreError> {
    let (event, occurrence) = match key {
        Key::Stored { event, occurrence } => (*event, *occurrence),
        Key::Old(_) => return Ok(Looked::NotReadYet),
        Key::Draft(_) => return Ok(Looked::Gone),
    };
    let open = store.open_event(event, occurrence).await?;
    let Some(open) = open.filter(|open| open.is_there) else {
        return Ok(Looked::Gone);
    };
    let Some(calendar) = around.listed.get(open.calendar) else {
        return Ok(Looked::Gone);
    };
    let series = match open.series {
        Some(series) => store.open_event(series, None).await?,
        None => None,
    };
    let here = around.here;
    let time = time_of(&open.event, &here.wall);
    let beside = beside(store, key, time, here).await?;
    let in_part = store.series_in_part().await?;
    let root = open.series.unwrap_or(open.id);
    let (abilities, moves_files) = (around.abilities)(calendar.account);
    let OpenEvent {
        event,
        waits,
        told_unknown,
        ..
    } = open;
    let meaning = Meaning::of(
        event.show_as,
        event.answer,
        event.is_tentative,
        event.is_cancelled,
    );
    let phase = phase(time, here);
    let mine = |one: &&After| {
        one.event
            .is_some_and(|event| event == open.id || event == root)
    };
    let goes_to = around.goes_to.iter().find(|(event, _)| *event == root);
    let goes_to = goes_to.and_then(|(_, to)| around.listed.get(*to));
    let stands_in = goes_to.unwrap_or(calendar);
    let moved = around.moves.iter().find(|(event, _)| *event == root);
    let moved = moved.map(|(_, saving)| *saving);
    let mut allowed = allowed(
        &Facts::of(&event, moved == Some(Saving::Moving)),
        &calendar.rights,
        &abilities.unwrap_or_else(not_asked),
        moves_files,
    );
    allowed.copies &= around.takes_copies && !event.is_cancelled;
    Ok(Looked::At(Box::new(Details {
        key: key.clone(),
        account: calendar.account,
        calendar: stands_in.id,
        calendar_name: stands_in.name.as_str().to_owned(),
        look: stands_in.look,
        words: event.description.as_ref().map(words),
        time,
        meaning,
        phase,
        joins: joins(event.online.join_link().is_some(), meaning, time, here.now),
        allowed: if phase == Phase::Past {
            allowed.once_over()
        } else {
            allowed
        },
        is_free: (beside.is_here && phase != Phase::Past)
            .then_some(beside.overlaps.is_empty())
            .filter(|_| matches!(event.time, EventTime::Timed { .. })),
        overlaps: beside.overlaps,
        is_first_only: beside.first_only.contains(&root),
        missing: in_part
            .iter()
            .find(|one| one.event == root)
            .map(|one| one.missing),
        saving: moved.unwrap_or(match waits {
            Waits::Nothing => Saving::Saved,
            Waits::ToBeSaved => Saving::Waiting,
            Waits::Question => Saving::Asks,
            Waits::Failed => Saving::Failed,
        }),
        told_unknown,
        after: around.after.iter().filter(mine).cloned().collect(),
        is_only_busy: !calendar.rights.see_details,
        series: series.map(|series| series.event),
        event,
    })))
}

/// The words of a description as people read them.
fn words(description: &Description) -> String {
    match description {
        Description::Plain(text) => text.clone(),
        Description::Html(html) => plain_text(html, &Limits::default()),
    }
}

/// What else is at a time.
pub(super) struct Beside {
    pub(super) overlaps: Vec<Overlap>,
    first_only: Vec<EventId>,
    /// Every calendar of the user's own is read for these days.
    is_here: bool,
}

/// What else is in the calendars that are shown at this time.
pub(super) async fn beside(
    store: &Store,
    key: &Key,
    time: OccurrenceTime,
    here: &Here,
) -> Result<Beside, StoreError> {
    let wall = &here.wall;
    let (from, until) = match time {
        OccurrenceTime::Timed(from, until) => (from, until),
        OccurrenceTime::AllDay(first, until) => (wall.start_of(first), wall.start_of(until)),
    };
    // Something with no length is at a moment all the same.
    let until = until.max(Timestamp::from_unix_millis(
        from.unix_millis().saturating_add(1),
    ));
    let view = store.calendar_view(ViewSpan {
        from,
        until,
        first: wall.day_of(from),
        end: wall.day_of(until).plus(1),
    });
    let view = view.await?;
    let is_other = |row: &&my_mail_store::ViewRow| {
        let signs = row.signs;
        let meaning = Meaning::of(
            row.show_as,
            row.answer,
            signs.is_tentative,
            signs.is_cancelled,
        );
        let own = Key::Stored {
            event: row.event,
            occurrence: row.key,
        };
        own != *key && meaning.takes_time()
    };
    let mut others: Vec<_> = view.rows.iter().filter(is_other).collect();
    others.sort_by_key(|row| match row.time {
        OccurrenceTime::Timed(from, _) => from,
        OccurrenceTime::AllDay(first, _) => wall.start_of(first),
    });
    let times = others.iter().map(|row| row.time).enumerate();
    let overlaps = overlapping(time, times);
    let overlaps = overlaps.into_iter().map(|place| Overlap {
        title: others[place].title.as_str().to_owned(),
        time: others[place].time,
    });
    Ok(Beside {
        overlaps: overlaps.collect(),
        first_only: view.first_day_only,
        is_here: view.not_here.is_empty() && view.from_agenda.is_empty() && !view.is_cut_off,
    })
}
