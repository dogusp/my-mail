//! What the server says of the events of a calendar: the pages of its rounds, and what a call of ours came to. News, cursor and
//! what is shown of them are one transaction.
//!
//! **A page that names a part of a series never stands for the whole of it.** A reading from the start takes a number, and
//! whatever is named gets the highest number given so far, whichever round named it. When the reading is through, what has a
//! lower one is gone, unless something in it did not say what it was about.
//!
//! **Much at once** goes in [`PIECE`] by piece, and others have the store's thread in between. What the news say is gone stays on
//! the screen until the last piece, which alone has the cursor: cut off before it, the round is read once more. Of one series at most
//! [`MOST_PARTS`] occurrences that differ are kept; the others are left out, and the views say so.
//!
//! Something that came by our own call and was not said whole is marked to be read whole.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use my_mail_model::{CalendarId, EventKind, EventNews, RemoteId, StoredEvent, Timestamp};
use rusqlite::params;

use super::large::Safe;
use super::outcomes;
use super::rows::{self, CalendarRow, DAY, EventRow};
use super::shown::{self, Touched};
use super::windows::{self, WindowId, WindowRow};
use crate::db::Db;
use crate::{Store, StoreError};

/// So many occurrences of one series can differ from it here, the latest ones: every change of the series works all of them out.
pub const MOST_PARTS: usize = 1_000;

/// So many news are stored at once.
const PIECE: usize = 100;

/// What a round of changes brought, as `CalendarRound` of the provider says it. `Debug` shows no event.
#[derive(Clone, PartialEq, Eq)]
pub struct CalendarPage {
    /// What is new, in this order.
    pub news: Vec<EventNews>,
    /// Where the next one begins.
    pub cursor: String,
    /// It is a reading from the start, or a part of one.
    pub is_full: bool,
    /// Such a reading begins with it.
    pub begins: bool,
    /// So many entries did not say what they are about.
    pub unnamed: usize,
    /// There is more now.
    pub has_more: bool,
    /// These did not come for too long.
    pub stuck: Vec<RemoteId>,
}

impl std::fmt::Debug for CalendarPage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CalendarPage")
            .field("news", &self.news.len())
            .field("is_full", &self.is_full)
            .field("begins", &self.begins)
            .field("unnamed", &self.unnamed)
            .field("has_more", &self.has_more)
            .field("stuck", &self.stuck.len())
            .finish_non_exhaustive()
    }
}

/// Whose news it is.
#[derive(Clone, Copy)]
pub(super) enum From<'a> {
    /// Of a round of this window, one of all of the calendar where the server counts; none elsewhere.
    Round {
        window: i64,
        all: &'a [WindowRow],
    },
    /// The whole of one event, asked for by itself.
    Whole,
    OurCall,
}

impl Store {
    /// Stores a page of a calendar's changes with its cursor. `false` when the window is not there any more: then the page is
    /// for nothing.
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]; nothing is stored then.
    pub async fn apply_calendar_page(
        &self,
        window: WindowId,
        page: CalendarPage,
        now: Timestamp,
    ) -> Result<bool, StoreError> {
        let mut page = page;
        let mut news = std::mem::take(&mut page.news);
        latest_first(&mut news);
        let page = Arc::new(page);
        let mut old = Old::default();
        let mut is_first = true;
        loop {
            let rest = news.split_off(news.len().min(PIECE));
            let is_last = rest.is_empty();
            let (page, before) = (Arc::clone(&page), std::mem::take(&mut old));
            let left = self.step_with(Safe::Later, news, move |db, news| {
                let piece = Piece {
                    news,
                    old: &before,
                    is_first,
                    is_last,
                };
                apply(db, window, &page, &piece, now)
            });
            match left.await? {
                Some(left) => old = left,
                None => return Ok(false),
            }
            if is_last {
                return Ok(true);
            }
            is_first = false;
            news = rest;
        }
    }
}

impl Store {
    /// Stores what the server said when one event was asked for by itself ([`Store::events_to_read`], or one the user opened whose
    /// description is missing or old).
    ///
    /// # Errors
    ///
    /// The write errors of [`Store::add_account`]; nothing is stored then.
    pub async fn put_read_event(
        &self,
        calendar: CalendarId,
        news: Vec<EventNews>,
    ) -> Result<(), StoreError> {
        let mut news = news;
        latest_first(&mut news);
        let mut old = Old::default();
        loop {
            let rest = news.split_off(news.len().min(PIECE));
            let is_last = rest.is_empty();
            let before = std::mem::take(&mut old);
            let left = self.step_with(Safe::Later, news, move |db, news| {
                let Some(calendar) = rows::calendar(db, calendar.raw())? else {
                    return Ok(Old::default());
                };
                let mut touched = Touched::default();
                let old = take_piece(
                    db,
                    &calendar,
                    news,
                    From::Whole,
                    before.clone(),
                    &mut touched,
                )?;
                if !is_last {
                    shown::work_out(db, touched)?;
                    return Ok(old);
                }
                old.go(db, calendar.id, &mut touched)?;
                shown::work_out(db, touched)?;
                outcomes::look_for_lost(db)?;
                Ok(Old::default())
            });
            old = left.await?;
            if is_last {
                return Ok(());
            }
            news = rest;
        }
    }
}

fn last_pass(db: Db<'_>) -> Result<i64, StoreError> {
    let last = db.first("SELECT last FROM sync_passes WHERE id = 1", [], |row| {
        row.get(0)
    })?;
    last.ok_or_else(|| db.invalid("sync_passes", "last"))
}

/// The news of each file, those of its occurrences that are left out first when there are too many at the end.
pub(super) fn latest_first(news: &mut [EventNews]) {
    let begins_file = |_: &EventNews, next: &EventNews| !matches!(next, EventNews::Replaced(_));
    let part = |one: &EventNews| match one {
        EventNews::Event(stored) => stored.event.key().map(|key| Reverse(key.to_string())),
        _ => None,
    };
    for file in news.chunk_by_mut(begins_file) {
        if file.iter().filter(|one| part(one).is_some()).count() > MOST_PARTS {
            file.sort_by_cached_key(part);
        }
    }
}

/// What the news of a round said is gone, unless it comes again in a later piece of them.
#[derive(Default, Clone)]
pub(super) struct Old {
    /// Events, with the print of the text they had: another one was written meanwhile.
    events: BTreeMap<i64, Vec<u8>>,
    /// Occurrences that were left out, by series.
    days: BTreeSet<(String, String)>,
}

impl Old {
    pub(super) fn add(&mut self, db: Db<'_>, event: i64) -> Result<(), StoreError> {
        let print = db.first(
            "SELECT print FROM event_texts WHERE event_id = ?1",
            [event],
            |row| row.get(0),
        )?;
        self.events.extend(print.map(|print| (event, print)));
        Ok(())
    }

    /// It is gone.
    pub(super) fn go(
        self,
        db: Db<'_>,
        calendar: i64,
        touched: &mut Touched,
    ) -> Result<(), StoreError> {
        for (event, print) in self.events {
            let row = EventRow::of(db, event)?;
            let gone = db.run(
                "DELETE FROM event_texts WHERE event_id = ?1 AND print = ?2",
                params![event, print],
            )?;
            if let Some(row) = row.filter(|_| gone > 0) {
                touched.family(row.calendar, row.family());
            }
        }
        for (series, key) in self.days {
            let gone = db.run(
                "DELETE FROM event_left_out WHERE calendar_id = ?1 AND series = ?2 AND key = ?3",
                params![calendar, series, key],
            )?;
            if gone > 0 {
                touched.family(calendar, &series);
            }
        }
        Ok(())
    }
}

/// A part of a page, stored in one transaction.
struct Piece<'a> {
    news: &'a [EventNews],
    old: &'a Old,
    is_first: bool,
    is_last: bool,
}

/// `None` when there is no such window; otherwise what may still be gone.
fn apply(
    db: Db<'_>,
    window: WindowId,
    page: &CalendarPage,
    piece: &Piece<'_>,
    now: Timestamp,
) -> Result<Option<Old>, StoreError> {
    let Some(mut window) = WindowRow::of(db, window)? else {
        return Ok(None);
    };
    let Some(calendar) = rows::calendar(db, window.calendar)? else {
        return Ok(None);
    };
    if piece.is_first && page.is_full && (page.begins || !window.is_pass_open) {
        db.run("UPDATE sync_passes SET last = last + 1 WHERE id = 1", [])?;
        window.pass = last_pass(db)?;
        window.is_pass_open = true;
        window.unnamed = 0;
    }
    if piece.is_first && window.is_pass_open {
        let unnamed = i64::try_from(page.unnamed).unwrap_or(i64::MAX);
        window.unnamed = window.unnamed.saturating_add(unnamed);
    }
    let mut touched = Touched::default();
    let windows = if calendar.is_counted_there {
        WindowRow::all(db, calendar.id)?
    } else {
        Vec::new()
    };
    let from = From::Round {
        window: window.id,
        all: &windows,
    };
    let old = take_piece(
        db,
        &calendar,
        piece.news,
        from,
        piece.old.clone(),
        &mut touched,
    )?;
    if !piece.is_last {
        window.write(db)?;
        shown::work_out(db, touched)?;
        return Ok(Some(old));
    }
    old.go(db, calendar.id, &mut touched)?;
    for id in &page.stuck {
        db.run(
            "UPDATE events SET stuck_since = coalesce(stuck_since, ?3) WHERE calendar_id = ?1 AND remote_id = ?2",
            params![calendar.id, id.as_str(), now.unix_millis()],
        )?;
    }
    if !page.has_more {
        if window.is_pass_open && window.unnamed == 0 {
            take_away(db, &calendar, &window, &mut touched)?;
        }
        window.is_pass_open = false;
        window.synced_at = Some(now.unix_millis());
        window.heard_before = window.heard;
        window.heard = last_pass(db)?;
    }
    window.cursor = Some(page.cursor.clone());
    window.write(db)?;
    if !page.has_more && calendar.is_counted_there {
        hear(
            db,
            calendar.id,
            &WindowRow::all(db, calendar.id)?,
            &mut touched,
        )?;
    }
    shown::work_out(db, touched)?;
    if window.is_main && window.synced_at.is_some() && calendar.record.calendar.is_main {
        windows::take_over_agenda(db, calendar.id)?;
    }
    outcomes::look_for_lost(db)?;
    Ok(Some(Old::default()))
}

/// What the server still had to say of our own series, and has said by now. Each window speaks for what lies in it, and the
/// series is its own again when all of them have spoken.
pub(super) fn hear(
    db: Db<'_>,
    calendar: i64,
    windows: &[WindowRow],
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let ours: Vec<(i64, i64)> = db.all(
        "SELECT id, is_ours FROM events WHERE calendar_id = ?1 AND is_ours > 0",
        [calendar],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    for (event, call) in ours {
        if !windows.iter().any(|window| window.has_heard(call)) {
            continue;
        }
        let Some(row) = EventRow::of(db, event)? else {
            continue;
        };
        touched.family(calendar, row.family());
        let mut is_heard = windows.iter().all(|window| window.has_heard(call));
        if !is_heard && !row.key.is_empty() {
            let time = rows::text(db, event)?.and_then(|text| shown::known(&text.event));
            is_heard = time.is_none_or(|time| {
                windows
                    .iter()
                    .any(|window| window.has_heard(call) && window.has(time))
            });
        }
        if is_heard {
            db.run("UPDATE events SET is_ours = 0 WHERE id = ?1", [event])?;
        }
    }
    Ok(())
}

/// Stores news, in their order.
pub(super) fn take(
    db: Db<'_>,
    calendar: &CalendarRow,
    news: &[EventNews],
    from: From<'_>,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let old = take_piece(db, calendar, news, from, Old::default(), touched)?;
    old.go(db, calendar.id, touched)
}

fn take_piece(
    db: Db<'_>,
    calendar: &CalendarRow,
    news: &[EventNews],
    from: From<'_>,
    old: Old,
    touched: &mut Touched,
) -> Result<Old, StoreError> {
    if matches!(from, From::OurCall) && calendar.is_counted_there {
        // A round that ends later knows by its number whether it can speak for this.
        db.run("UPDATE sync_passes SET last = last + 1 WHERE id = 1", [])?;
    }
    let mut taking = Taking {
        db,
        calendar,
        from,
        pass: last_pass(db)?,
        old,
        room: Room::Unknown,
        touched,
    };
    for one in news {
        match one {
            EventNews::Replaced(id) => {
                taking.everything_goes(id)?;
                taking.name(id)?;
            }
            EventNews::Removed(id) => taking.removed(id)?,
            EventNews::Unreadable(id) => taking.name(id)?,
            EventNews::LeftOut { series, key } => {
                taking.leave_out(series.as_str(), &key.to_string(), false)?;
            }
            EventNews::Event(stored) => taking.event(stored)?,
        }
    }
    Ok(taking.old)
}

/// What is known of the room a series has for occurrences that differ.
enum Room {
    Unknown,
    /// At least for so many more.
    Left(String, usize),
    /// For none before this one.
    None(String, String),
}

struct Taking<'a, 't> {
    db: Db<'a>,
    calendar: &'a CalendarRow,
    from: From<'a>,
    pass: i64,
    /// What goes unless it comes again.
    old: Old,
    room: Room,
    touched: &'t mut Touched,
}

impl Taking<'_, '_> {
    /// All that is stored under an id: an event, a series with everything of it, or one occurrence.
    fn everything_goes(&mut self, id: &RemoteId) -> Result<(), StoreError> {
        let mut rows = EventRow::named(self.db, self.calendar.id, id.as_str())?;
        rows.extend(EventRow::parts(self.db, self.calendar.id, id.as_str())?);
        for row in rows {
            self.old.add(self.db, row.id)?;
            self.touched.family(self.calendar.id, row.family());
        }
        let days = self.db.all(
            "SELECT key FROM event_left_out WHERE calendar_id = ?1 AND series = ?2",
            params![self.calendar.id, id.as_str()],
            |row| Ok((id.as_str().to_owned(), row.get(0)?)),
        )?;
        self.old.days.extend(days);
        self.touched.family(self.calendar.id, id.as_str());
        Ok(())
    }

    /// A window says that something is gone when it went to where another one looks, too. What is not in this one and in
    /// another is that one's to say.
    fn removed(&mut self, id: &RemoteId) -> Result<(), StoreError> {
        let From::Round { window, all } = self.from else {
            return self.everything_goes(id);
        };
        if all.len() < 2 {
            return self.everything_goes(id);
        }
        let mut rows = EventRow::named(self.db, self.calendar.id, id.as_str())?;
        rows.extend(EventRow::parts(self.db, self.calendar.id, id.as_str())?);
        let mut is_elsewhere = false;
        let mut gone = Vec::new();
        for row in rows {
            let time = rows::text(self.db, row.id)?
                .filter(|text| !matches!(text.event.kind, EventKind::Series(_)))
                .and_then(|text| shown::known(&text.event));
            let is_in = |is_this: bool| {
                time.is_some_and(|time| {
                    all.iter()
                        .any(|one| (one.id == window) == is_this && one.has(time))
                })
            };
            if !is_in(true) && is_in(false) {
                is_elsewhere = true;
            } else {
                gone.push(row);
            }
        }
        if !is_elsewhere {
            return self.everything_goes(id);
        }
        for row in gone.iter().filter(|row| !row.key.is_empty()) {
            self.old.add(self.db, row.id)?;
            self.touched.family(self.calendar.id, row.family());
        }
        Ok(())
    }

    /// It is there, whatever it is.
    fn name(&self, id: &RemoteId) -> Result<(), StoreError> {
        for column in ["remote_id", "series"] {
            self.db.run(
                &format!(
                    "UPDATE events SET seen_pass = ?3 WHERE calendar_id = ?1 AND {column} = ?2 AND seen_pass <> ?3"
                ),
                params![self.calendar.id, id.as_str(), self.pass],
            )?;
        }
        self.db.run(
            "UPDATE event_left_out SET seen_pass = ?3 WHERE calendar_id = ?1 AND series = ?2",
            params![self.calendar.id, id.as_str(), self.pass],
        )?;
        Ok(())
    }

    /// The series of an occurrence that was named, itself alone: it says nothing of the others.
    fn name_series(&self, series: &str) -> Result<(), StoreError> {
        self.db.run(
            "UPDATE events SET seen_pass = ?3 WHERE calendar_id = ?1 AND remote_id = ?2 AND key = '' AND seen_pass <> ?3",
            params![self.calendar.id, series, self.pass],
        )?;
        Ok(())
    }

    /// An occurrence does not take place; or it does, and there is no room for it.
    fn leave_out(&mut self, series: &str, key: &str, for_room: bool) -> Result<(), StoreError> {
        self.old.days.remove(&(series.to_owned(), key.to_owned()));
        let was = self.db.exists(
            "SELECT 1 FROM event_left_out WHERE calendar_id = ?1 AND series = ?2 AND key = ?3",
            params![self.calendar.id, series, key],
        )?;
        self.db.run(
            "INSERT INTO event_left_out (calendar_id, series, key, seen_pass, for_room) VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (calendar_id, series, key) DO UPDATE SET seen_pass = excluded.seen_pass, for_room = excluded.for_room",
            params![self.calendar.id, series, key, self.pass, for_room],
        )?;
        self.name_series(series)?;
        if let Some(part) = EventRow::part(self.db, self.calendar.id, series, key)? {
            self.old.add(self.db, part.id)?;
            self.touched.family(self.calendar.id, series);
        } else if !was {
            self.touched.root(self.calendar.id, series);
        }
        Ok(())
    }

    /// Whether there is room for one more occurrence that differs; an older one gives way to it. Those that go unless they come
    /// again take none. Where the server counts, every occurrence has a row, and the window says how many there can be.
    fn has_room(&mut self, series: &str, key: &str) -> Result<bool, StoreError> {
        if self.calendar.is_counted_there {
            return Ok(true);
        }
        match &mut self.room {
            Room::Left(of, left) if of == series && *left > 0 => {
                *left -= 1;
                return Ok(true);
            }
            Room::None(of, oldest) if of == series && key < oldest.as_str() => return Ok(false),
            _ => {}
        }
        let there: Vec<(i64, String, bool)> = self.db.all(
            "SELECT e.id, e.key, EXISTS (SELECT 1 FROM item_changes AS c WHERE c.event_id = e.id) FROM events AS e \
             JOIN event_texts AS t ON t.event_id = e.id WHERE e.calendar_id = ?1 AND e.series = ?2 ORDER BY e.key",
            params![self.calendar.id, series],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let stay: Vec<_> = there
            .into_iter()
            .filter(|(event, _, _)| !self.old.events.contains_key(event))
            .collect();
        if stay.len() < MOST_PARTS {
            // One of them is this one.
            self.room = Room::Left(series.to_owned(), MOST_PARTS - stay.len() - 1);
            return Ok(true);
        }
        // What the user is changing stays, whatever it is.
        let oldest = stay.into_iter().find(|(_, _, is_changed)| !is_changed);
        if let Some((_, oldest, _)) = oldest.filter(|(_, oldest, _)| oldest.as_str() < key) {
            self.leave_out(series, &oldest, true)?;
            Ok(true)
        } else {
            self.room = Room::None(series.to_owned(), key.to_owned());
            Ok(false)
        }
    }

    fn event(&mut self, stored: &StoredEvent) -> Result<(), StoreError> {
        let event = &stored.event;
        let place = match &event.kind {
            EventKind::Occurrence { series, key, .. } => Some((series.as_str(), key.to_string())),
            EventKind::Single | EventKind::Series(_) => None,
        };
        let row = match &place {
            None => EventRow::root(self.db, self.calendar.id, event.id.as_str())?,
            Some((series, key)) => self.occurrence(event.id.as_str(), series, key)?,
        };
        let stays = |row: &EventRow| !self.old.events.contains_key(&row.id);
        if let Some((series, key)) = &place
            && !row.as_ref().is_some_and(stays)
            && !self.has_room(series, key)?
        {
            self.name_series(series)?;
            return self.leave_out(series, key, true);
        }
        let row = match row {
            Some(row) => row,
            None => self.insert(event.id.as_str(), place.as_ref())?,
        };
        let was_old = self.old.events.remove(&row.id).is_some();
        let had_text = self
            .db
            .exists("SELECT 1 FROM event_texts WHERE event_id = ?1", [row.id])?;
        let is_new = rows::write_text(self.db, row.id, stored)?;
        let is_whole =
            event.description.is_some() && (stored.kept.is_some() || stored.kept_with.is_some());
        let to_read = match (is_whole, self.from) {
            (true, _) => Some(false),
            (false, From::OurCall) => Some(true),
            (false, From::Round { .. } | From::Whole) => None,
        };
        let left: i64 = self
            .db
            .first(
                "SELECT is_ours FROM events WHERE id = ?1",
                [row.id],
                |row| row.get(0),
            )?
            .unwrap_or(0);
        let is_ours = matches!(self.from, From::OurCall)
            && self.calendar.is_counted_there
            && matches!(event.kind, EventKind::Series(_));
        self.db.run(
            "UPDATE events SET remote_id = ?2, seen_pass = ?3, stuck_since = NULL, to_read = coalesce(?4, to_read), \
             is_ours = ?5, to_index = to_index + ?6 WHERE id = ?1",
            params![
                row.id,
                event.id.as_str(),
                self.pass,
                to_read,
                match (is_ours, place.is_none() && row.ours > 0) {
                    (true, _) => self.pass,
                    // A round that named it can have begun before our call.
                    (false, true) => left,
                    (false, false) => 0,
                },
                is_new
            ],
        )?;
        if is_ours {
            self.set_aside(event.id.as_str())?;
        }
        let Some((series, key)) = place else {
            if is_new || was_old || is_ours {
                self.touched.family(self.calendar.id, event.id.as_str());
            }
            return Ok(());
        };
        if let EventKind::Occurrence { series, .. } = &event.kind {
            self.name_series(series.as_str())?;
        }
        self.old.days.remove(&(series.to_owned(), key.clone()));
        let was_left_out = self.db.run(
            "DELETE FROM event_left_out WHERE calendar_id = ?1 AND series = ?2 AND key = ?3",
            params![self.calendar.id, series, key],
        )? > 0;
        // Which occurrences the series still says is different only when one begins to speak for itself.
        if was_left_out || row.ours > 0 {
            self.touched.family(self.calendar.id, series);
        } else if is_new || !had_text {
            self.touched.part(&row);
        }
        Ok(())
    }

    /// We changed a series, and what the lists said of its occurrences is that of another version: until they come again each is
    /// what its series says. Those that differ stay. Nothing is thrown away: a list that knew our change already does not say
    /// it once more.
    fn set_aside(&mut self, series: &str) -> Result<(), StoreError> {
        for part in EventRow::parts(self.db, self.calendar.id, series)? {
            let is_plain = rows::text(self.db, part.id)?.is_some_and(|text| {
                !matches!(text.event.kind, EventKind::Occurrence { differs: true, .. })
            });
            if is_plain {
                self.db.run(
                    "UPDATE events SET is_ours = ?2 WHERE id = ?1",
                    [part.id, self.pass],
                )?;
            }
        }
        Ok(())
    }

    /// The row of an occurrence: by its series and when it was planned, or by its own id when it is another one by now.
    fn occurrence(
        &mut self,
        id: &str,
        series: &str,
        key: &str,
    ) -> Result<Option<EventRow>, StoreError> {
        let calendar = self.calendar.id;
        let by_place = EventRow::part(self.db, calendar, series, key)?;
        if by_place.is_some() || id == series {
            return Ok(by_place);
        }
        let Some(mut moved) = EventRow::named(self.db, calendar, id)?.pop() else {
            return Ok(None);
        };
        self.touched.family(calendar, moved.family());
        if moved.key.is_empty() {
            // It was an event of its own, and is part of a series now.
            self.old.add(self.db, moved.id)?;
            return Ok(None);
        }
        self.db.run(
            "UPDATE events SET series = ?2, key = ?3 WHERE id = ?1",
            params![moved.id, series, key],
        )?;
        moved.series = Some(series.to_owned());
        key.clone_into(&mut moved.key);
        self.touched.family(calendar, series);
        Ok(Some(moved))
    }

    fn insert(&self, id: &str, place: Option<&(&str, String)>) -> Result<EventRow, StoreError> {
        let (series, key) = place.map_or((None, ""), |(series, key)| (Some(*series), key.as_str()));
        self.db.run(
            "INSERT INTO events (calendar_id, remote_id, series, key, kind) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                self.calendar.id,
                id,
                series,
                key,
                if series.is_some() { 2 } else { 0 }
            ],
        )?;
        Ok(EventRow {
            id: self.db.connection.last_insert_rowid(),
            calendar: self.calendar.id,
            remote: id.to_owned(),
            key: key.to_owned(),
            series: series.map(str::to_owned),
            ours: 0,
        })
    }
}

/// The end of a reading from the start: what it did not name is gone. Where the server counts for a span, only what lies in
/// that span; a series goes with the last of its occurrences.
fn take_away(
    db: Db<'_>,
    calendar: &CalendarRow,
    window: &WindowRow,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let unnamed: Vec<(EventRow, i64)> = db
        .all(
            "SELECT e.id, e.waits FROM events AS e JOIN event_texts AS t ON t.event_id = e.id \
             WHERE e.calendar_id = ?1 AND e.seen_pass < ?2",
            params![calendar.id, window.pass],
            |row| Ok((row.get::<_, i64>(0)?, row.get(1)?)),
        )?
        .into_iter()
        .filter_map(|(id, waits)| match EventRow::of(db, id) {
            Ok(row) => row.map(|row| Ok((row, waits))),
            Err(error) => Some(Err(error)),
        })
        .collect::<Result<_, _>>()?;
    for (row, waits) in unnamed {
        if calendar.is_counted_there && !lies_in(db, &row, waits, window)? {
            continue;
        }
        touched.family(calendar.id, row.family());
        db.run("DELETE FROM event_texts WHERE event_id = ?1", [row.id])?;
    }
    if calendar.is_counted_there {
        series_without_occurrences(db, calendar.id, touched)?;
    } else {
        let gone = db.all(
            "DELETE FROM event_left_out WHERE calendar_id = ?1 AND seen_pass < ?2 RETURNING series",
            params![calendar.id, window.pass],
            |row| row.get::<_, String>(0),
        )?;
        for series in gone {
            touched.family(calendar.id, &series);
        }
    }
    Ok(())
}

/// Where the server counts, a series without any occurrence that is stored is not to be known here either.
pub(super) fn series_without_occurrences(
    db: Db<'_>,
    calendar: i64,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let gone: Vec<(i64, String)> = db.all(
        "SELECT e.id, e.remote_id FROM events AS e JOIN event_texts AS t ON t.event_id = e.id \
         WHERE e.calendar_id = ?1 AND e.kind = 1 AND e.is_ours = 0 AND NOT EXISTS (SELECT 1 FROM events AS p \
           JOIN event_texts AS s ON s.event_id = p.id WHERE p.calendar_id = ?1 AND p.series = e.remote_id)",
        [calendar],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    for (event, remote) in gone {
        db.run("DELETE FROM event_texts WHERE event_id = ?1", [event])?;
        touched.family(calendar, &remote);
    }
    Ok(())
}

/// Whether the server's word puts a row into the span of a window. A series lies nowhere.
fn lies_in(db: Db<'_>, row: &EventRow, waits: i64, window: &WindowRow) -> Result<bool, StoreError> {
    let time = if waits == 0 {
        db.first(
            "SELECT kind, all_day, starts, ends FROM events WHERE id = ?1",
            [row.id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, bool>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            },
        )?
        .and_then(|(kind, all_day, from, until)| (kind != 1).then_some((all_day, from?, until?)))
    } else {
        // What is shown can be somewhere else than what the server has.
        rows::text(db, row.id)?.and_then(|text| {
            let is_series = matches!(text.event.kind, EventKind::Series(_));
            shown::known(&text.event).filter(|_| !is_series)
        })
    };
    Ok(time.is_some_and(|time| window.has(time)))
}

/// Whether a time touches a span of moments. Whole days are those of UTC, as such a server sends them.
pub(super) const fn is_within(
    (all_day, from, until): (bool, i64, i64),
    start: i64,
    end: i64,
) -> bool {
    let unit = if all_day { DAY } else { 1 };
    let (from, until) = (from.saturating_mul(unit), until.saturating_mul(unit));
    from < end && (until > start || (from == until && from >= start))
}
