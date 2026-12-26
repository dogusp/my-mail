//! What the user does with the events of a view (DESIGN §3.29, §4.4): dragging them by pointer and by keys, renaming in place, the menus,
//! and a new event while it is written. Where a drag would lead is worked out by the core's own functions, the ones that carry it out, so
//! that it lands where it was shown.

use my_mail_core::calendar::{
    Act, CalendarCommand, EventWish, Goal, Key, ListedCalendar, Look, Meaning, Nudge, On, Pointed,
    Pull as Drag, Row, Saving, Shift, ShownView, Step, View, Wall, WallTime, nudged, overlapping,
    pulled,
};
use my_mail_core::commands::{KeyPlace, place_key};
use my_mail_core::{AccountId, CalendarId, Day, EventPhase, OccurrenceTime, Place, Timestamp};

use super::super::agenda_text;
use super::super::calendar_change::About;
use super::super::calendar_change_text::{self as sentences, Doing};
use super::super::calendar_rows::{self as rows, PieceKey};
use super::super::calendar_text::Words;
use super::super::event_desk::Opening;
use super::super::when::Calendar;
use super::{CalendarLogic, Effect, SERIES, minute_of, window_of};

/// How it is held.
#[derive(Debug, Clone, PartialEq, Eq)]
enum How {
    Pointer {
        from: WallTime,
        is_end: bool,
        pull: Option<Drag>,
    },
    Keys(Vec<Nudge>),
}

/// The keys took an event past the days that were shown, and the view went along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Away {
    /// Where the event was, and the view it was taken in: there it goes back to.
    home: Day,
    view: View,
    /// The day it is on now.
    day: Day,
    /// The request that brings that day, until it is there.
    awaits: Option<u64>,
}

/// An event that is being moved.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    key: Key,
    /// As it was when it was taken: the view doesn't have it any more when it went along.
    row: Row,
    away: Option<Away>,
    how: How,
    /// It was put down for this time: it stays there while the core has not answered, also while a question is open.
    dropped: Option<OccurrenceTime>,
    /// The core took it: the next view has it there.
    is_taken: bool,
}

/// A title being typed over an event.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Renamed {
    key: Key,
    before: String,
    problem: &'static str,
}

/// A new event, as its panel has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NewEvent {
    pub(crate) time: OccurrenceTime,
    pub(crate) title: String,
    pub(crate) account: AccountId,
    pub(crate) calendar: CalendarId,
    pub(crate) look: Look,
}

/// A line of a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Line {
    pub(crate) id: &'static str,
    pub(crate) text: &'static str,
    pub(crate) keys: &'static str,
    pub(crate) group: &'static str,
    pub(crate) destructive: bool,
}

/// What is being done in the view.
#[derive(Debug, Default)]
pub(super) struct Editing {
    held: Option<Held>,
    renamed: Option<Renamed>,
    new: Option<NewEvent>,
    calendars: Vec<ListedCalendar>,
    /// The event its menu was opened for; `None` for free time.
    menu_of: Option<Key>,
    /// The day the user was on last by a key or a click.
    went_to: Option<Day>,
}

impl Editing {
    pub(super) fn went_to(&mut self, day: Option<Day>) {
        self.went_to = day;
    }

    pub(super) fn set_calendars(&mut self, listed: &[ListedCalendar]) {
        listed.clone_into(&mut self.calendars);
    }

    /// Only that there is something is known of what is in this calendar: there is nothing to fill a window with.
    pub(super) fn is_only_busy(&self, row: &Row) -> bool {
        row.calendar.is_some_and(|id| {
            let listed = self.calendars.iter().find(|calendar| calendar.id == id);
            listed.is_some_and(|calendar| !calendar.rights.see_details)
        })
    }

    /// New events have a calendar to go to.
    pub(super) fn can_add(&self) -> bool {
        self.calendars.iter().any(|one| one.offers.is_for_new)
    }

    /// Whether the calendar lets events be changed. What nobody knows of yet can be tried: the core says no where it has to.
    fn may_change(&self, row: &Row) -> bool {
        matches!(row.key, Key::Stored { .. })
            && row.meaning != Meaning::Cancelled
            && row.calendar.is_none_or(|id| {
                let listed = self.calendars.iter().find(|calendar| calendar.id == id);
                listed.is_none_or(|calendar| calendar.rights.change)
            })
    }
}

/// The words and numbers the views draw of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct EditFace {
    pub(crate) dragging: bool,
    pub(crate) day: String,
    pub(crate) time: String,
    pub(crate) row: Option<usize>,
    pub(crate) text: String,
    pub(crate) problem: &'static str,
}

/// When it would be.
fn time_of(held: &Held, row: &Row, wall: &Wall) -> OccurrenceTime {
    if let Some(time) = held.dropped {
        return time;
    }
    match &held.how {
        How::Pointer { pull: None, .. } => row.time,
        How::Pointer {
            pull: Some(pull), ..
        } => pulled(row.time, pull, wall),
        How::Keys(nudges) => nudges.iter().fold(row.time, |time, nudge| {
            nudged(time, *nudge, wall).unwrap_or(time)
        }),
    }
}

impl Held {
    /// The view has it where it was dropped, or doesn't have it any more.
    fn is_over(&self, view: &ShownView, wall: &Wall) -> bool {
        match view.rows.iter().find(|row| row.key == self.key) {
            Some(row) => self.dropped == Some(row.time),
            // On other days than its own it can't be there: the view went along with it.
            None => self.away.is_none() || is_in(self.row.time, view, wall),
        }
    }
}

/// The day it begins on.
pub(crate) fn first_day(time: OccurrenceTime, wall: &Wall) -> Day {
    match time {
        OccurrenceTime::AllDay(first, _) => first,
        OccurrenceTime::Timed(start, _) => wall.day_of(start),
    }
}

/// Whether something at this time can be seen in the view: it is drawn on the day it begins, one of whole days on each of them.
fn is_in(time: OccurrenceTime, view: &ShownView, wall: &Wall) -> bool {
    let (first, until) = match time {
        OccurrenceTime::AllDay(first, until) => (first, until),
        OccurrenceTime::Timed(start, _) => {
            let day = wall.day_of(start);
            (day, day.plus(1))
        }
    };
    let mut days = view.days.iter().map(|shown| shown.day);
    days.any(|day| day >= first && day < until)
}

/// "Thu 17 December" and "11:00–12:30", which is empty for whole days.
fn places(time: OccurrenceTime, words: &Words<'_>) -> (String, String) {
    let day = first_day(time, words.wall);
    (
        sentences::short_day(day, words.calendar),
        words.times(time).1,
    )
}

/// "Thu 17 December, 14:00".
pub(crate) fn when(time: OccurrenceTime, words: &Words<'_>) -> String {
    let (day, _) = places(time, words);
    let from = words.times(time).0;
    if from.is_empty() {
        day
    } else {
        format!("{day}, {from}")
    }
}

impl CalendarLogic {
    pub(super) fn row_of(&self, key: &Key) -> Option<&Row> {
        self.shown.as_ref()?.rows.iter().find(|row| row.key == *key)
    }

    /// The event of a piece.
    fn key_at(&self, piece: usize) -> Option<Key> {
        match &self.pieces.get(piece)?.key {
            PieceKey::Bar(key, _) | PieceKey::Timed(key, _) => Some(key.clone()),
            _ => None,
        }
    }

    /// The event the keys are on.
    pub(crate) fn chosen_key(&self) -> Option<Key> {
        let view = self.shown.as_ref()?;
        match view.chosen?.on {
            On::Event(row) => view.rows.get(row).map(|row| row.key.clone()),
            _ => None,
        }
    }

    /// What is held, with its event as the view has it, or as it was while the view shows other days.
    fn held_row(&self) -> Option<(&Held, &Row)> {
        let held = self.editing.held.as_ref()?;
        Some((held, self.row_of(&held.key).unwrap_or(&held.row)))
    }

    fn about(&self, key: &Key, doing: Doing, wall: &Wall) -> Option<About> {
        self.row_of(key).map(|row| self.about_row(row, doing, wall))
    }

    fn about_row(&self, row: &Row, doing: Doing, wall: &Wall) -> About {
        About {
            title: row.title.clone(),
            calendar: row.calendar,
            doing,
            day: Some(first_day(row.time, wall)),
            dropped: None,
            row: self
                .pieces
                .iter()
                .position(|piece| piece.held.is_empty() && piece.shows(&row.key))
                .map_or(-1, super::whole),
        }
    }

    /// Puts into the pieces what the core doesn't lay out: the old place, the new one, and an event that is being written.
    pub(super) fn lay_over(&mut self, words: &Words<'_>) {
        let Some(view) = &self.shown else {
            return;
        };
        // It went while it was held, or while its title was typed.
        let is_there = |key: &Key| view.rows.iter().any(|row| row.key == *key);
        self.editing
            .held
            .take_if(|held| held.is_over(view, words.wall));
        self.editing
            .renamed
            .take_if(|renamed| !is_there(&renamed.key));
        for piece in &mut self.pieces {
            let (PieceKey::Bar(key, _) | PieceKey::Timed(key, _)) = &piece.key else {
                continue;
            };
            let row = view.rows.iter().find(|row| row.key == *key);
            piece.movable = if row.is_some_and(|row| self.editing.may_change(row)) {
                "move"
            } else {
                ""
            };
            piece.held = if self
                .editing
                .held
                .as_ref()
                .is_some_and(|held| held.key == *key)
            {
                "lifted"
            } else {
                ""
            };
        }
        if let Some(held) = &self.editing.held {
            let row = view.rows.iter().find(|row| row.key == held.key);
            let row = row.unwrap_or(&held.row);
            let time = time_of(held, row, words.wall);
            let lane = self
                .pieces
                .iter()
                .find(|piece| piece.held == "lifted")
                .map_or(0, |piece| piece.lane);
            let moved = Row {
                time,
                ..row.clone()
            };
            if let Some(piece) = rows::floating(&moved, view, words, lane) {
                self.pieces.push(rows::Piece {
                    held: "new",
                    ..piece
                });
            }
        }
        if let Some(new) = &self.editing.new {
            let row = Row {
                key: Key::Draft(0),
                account: new.account,
                calendar: Some(new.calendar),
                look: new.look,
                title: if new.title.trim().is_empty() {
                    "(No title)".to_owned()
                } else {
                    new.title.clone()
                },
                place: Place {
                    room: String::new(),
                    online: None,
                },
                is_online: false,
                time: new.time,
                meaning: Meaning::Draft,
                phase: EventPhase::Ahead,
                saving: Saving::Saved,
                is_private: false,
                repeats: false,
                has_people: false,
                joins: false,
                is_untold: false,
                is_first_only: false,
                overlaps: None,
            };
            self.pieces.extend(rows::floating(&row, view, words, 0));
        }
    }

    pub(crate) fn edit_face(&self, calendar: &Calendar, wall: &Wall) -> EditFace {
        let words = Words {
            calendar,
            wall,
            names: &self.names,
        };
        let mut face = EditFace::default();
        if let Some((held, row)) = self.held_row().filter(|(held, _)| held.dropped.is_none()) {
            face.dragging = true;
            (face.day, face.time) = places(time_of(held, row, wall), &words);
        }
        if let Some(renamed) = &self.editing.renamed {
            face.row = self
                .pieces
                .iter()
                .position(|piece| piece.held.is_empty() && piece.shows(&renamed.key));
            face.text.clone_from(&renamed.before);
            face.problem = renamed.problem;
        }
        face
    }

    /// The piece of the event that is being written.
    pub(crate) fn new_piece(&self) -> Option<usize> {
        self.pieces
            .iter()
            .position(|piece| piece.key == PieceKey::Floating && piece.held.is_empty())
    }

    // ----- Dragging -----

    fn hold(&mut self, key: Key, how: How) -> bool {
        let is_free = self.editing.new.is_none()
            && self
                .editing
                .held
                .as_ref()
                .is_none_or(|held| held.dropped.is_none());
        let row = self
            .row_of(&key)
            .filter(|row| is_free && self.editing.may_change(row))
            .cloned();
        let Some(row) = row else {
            return false;
        };
        self.editing.renamed = None;
        self.editing.held = Some(Held {
            key,
            row,
            away: None,
            how,
            dropped: None,
            is_taken: false,
        });
        true
    }

    fn wall_time(&self, day: i32, minute: i32) -> Option<WallTime> {
        Some(WallTime {
            day: self.day_at(usize::try_from(day).ok()?)?,
            minute: minute_of(minute).min(1_439),
        })
    }

    /// The pointer takes an event at a time of a day, or its lower edge.
    pub(crate) fn grab(&mut self, piece: i32, day: i32, minute: i32, is_end: bool) {
        let key = usize::try_from(piece).ok().and_then(|at| self.key_at(at));
        if let (Some(key), Some(from)) = (key, self.wall_time(day, minute)) {
            self.hold(
                key,
                How::Pointer {
                    from,
                    is_end,
                    pull: None,
                },
            );
        }
    }

    /// The pointer goes on; `fine` in steps of five minutes.
    pub(crate) fn drag_to(&mut self, day: i32, minute: i32, fine: bool) {
        let Some(to) = self.wall_time(day, minute) else {
            return;
        };
        if let Some(Held {
            how: How::Pointer { from, is_end, pull },
            dropped: None,
            ..
        }) = &mut self.editing.held
        {
            *pull = Some(Drag {
                is_end: *is_end,
                from: *from,
                to,
                step: if fine { Step::Five } else { Step::Quarter },
            });
        }
    }

    /// A key moves it; the first one takes it.
    pub(crate) fn nudge(&mut self, what: &str, calendar: &Calendar, wall: &Wall) {
        let nudge = match what {
            "earlier" => Nudge::Earlier,
            "later" => Nudge::Later,
            "day-before" => Nudge::DayBefore,
            "day-after" => Nudge::DayAfter,
            "shorter" => Nudge::Shorter,
            "longer" => Nudge::Longer,
            _ => return,
        };
        let is_held = matches!(
            &self.editing.held,
            Some(Held {
                how: How::Keys(_),
                dropped: None,
                ..
            })
        );
        if !is_held {
            let Some(key) = self.chosen_key() else {
                return;
            };
            if !self.hold(key, How::Keys(Vec::new())) {
                return;
            }
        }
        let Some((held, row)) = self.held_row() else {
            return;
        };
        let time = time_of(held, row, wall);
        let is_on_the_way = held.away.is_some_and(|away| away.awaits.is_some());
        // What can't be is not kept: the next key goes on from where it is.
        let next = nudged(time, nudge, wall);
        if let Some(Held {
            how: How::Keys(nudges),
            ..
        }) = &mut self.editing.held
            && next.is_some()
        {
            nudges.push(nudge);
        }
        let time = next.unwrap_or(time);
        let is_seen = self
            .shown
            .as_ref()
            .is_some_and(|view| is_in(time, view, wall));
        if is_seen && !is_on_the_way {
            let words = self.spoken_place(calendar, wall);
            self.effects.push(Effect::Announce(words));
        } else {
            // Nothing is put down where nobody sees it. Where it is, is said when that day is there.
            self.go_along(time, self.view, wall);
        }
    }

    /// Shows the day of what the keys hold.
    fn go_along(&mut self, time: OccurrenceTime, to: View, wall: &Wall) {
        let (day, before) = (first_day(time, wall), self.view);
        self.ask(to, Goal::Day(day));
        let request = self.request;
        if let Some(held) = &mut self.editing.held {
            held.away = Some(Away {
                home: first_day(held.row.time, wall),
                view: held.away.map_or(before, |away| away.view),
                day,
                awaits: Some(request),
            });
        }
    }

    /// Shows an event on its day and chooses it, in a view that is asked for.
    fn find(&mut self, key: Key, day: Day, view: View) {
        if self.is_seen {
            self.came_for = Some((key, day));
            self.ask(view, Goal::Day(day));
        } else {
            self.view = view;
        }
    }

    /// "Thursday 17 December, 11:00 to 12:30. Overlaps nothing. Enter to move it there, Escape to put it back."
    fn spoken_place(&self, calendar: &Calendar, wall: &Wall) -> String {
        let (Some((held, row)), Some(view)) = (self.held_row(), &self.shown) else {
            return String::new();
        };
        let time = time_of(held, row, wall);
        let words = Words {
            calendar,
            wall,
            names: &self.names,
        };
        let overlap = if matches!(time, OccurrenceTime::AllDay(..)) {
            String::new()
        } else {
            let others = view
                .rows
                .iter()
                .enumerate()
                .filter(|(_, other)| other.key != row.key && other.meaning.takes_time())
                .map(|(place, other)| (place, other.time));
            let found = overlapping(time, others);
            let first = found.first().and_then(|place| view.rows.get(*place));
            match first {
                None => " Overlaps nothing.".to_owned(),
                Some(first) => format!(
                    " {}.",
                    agenda_text::overlaps(
                        Some(&agenda_text::title(&first.title, first.is_private)),
                        found.len() - 1
                    )
                ),
            }
        };
        format!(
            "{}{overlap} Enter to move it there, Escape to put it back.",
            words.spoken_time(time)
        )
    }

    /// Puts it down where it is.
    pub(crate) fn drop_held(&mut self, calendar: &Calendar, wall: &Wall) {
        let held = self
            .held_row()
            .filter(|(held, _)| held.dropped.is_none())
            .map(|(held, row)| (held.clone(), row.clone()));
        let Some((held, row)) = held else {
            return;
        };
        let (before, time) = (row.time, time_of(&held, &row, wall));
        let by = match held.how {
            How::Pointer { pull: None, .. } => None,
            How::Pointer {
                pull: Some(pull), ..
            } => Some(Shift::Pulled(pull)),
            How::Keys(nudges) => Some(Shift::Nudged(nudges)),
        };
        let words = Words {
            calendar,
            wall,
            names: &self.names,
        };
        let same_day = |time| places(time, &words).0;
        let to = if same_day(time) == same_day(before) && !words.times(time).0.is_empty() {
            words.times(time).0
        } else {
            when(time, &words)
        };
        let doing = Doing::Time(when(time, &words));
        let about = self.about_row(&row, doing, wall);
        match by {
            Some(by) if time != before => {
                if let Some(held) = &mut self.editing.held {
                    held.dropped = Some(time);
                    if let Some(away) = &mut held.away {
                        away.day = first_day(time, wall);
                    }
                }
                self.effects.push(Effect::Act(
                    Act::Shift { key: held.key, by },
                    About {
                        dropped: Some(to),
                        ..about
                    },
                ));
            }
            _ => self.put_back(),
        }
    }

    /// What is held goes onto a calendar of the left pane.
    pub(crate) fn move_held_to(&mut self, to: CalendarId, wall: &Wall) {
        let listed = self.editing.calendars.iter().find(|one| one.id == to);
        let name = listed.map(|one| self.names.of_calendar(one.account, &one.name));
        match name {
            Some(name) => self.move_to(to, &name, None, wall),
            None => self.put_back(),
        }
    }

    /// Onto a calendar of the left pane, or from the picker.
    pub(crate) fn move_to(&mut self, to: CalendarId, name: &str, key: Option<Key>, wall: &Wall) {
        let held = self.editing.held.as_ref().map(|held| held.key.clone());
        let Some(key) = key.or(held) else {
            return;
        };
        let series = self.row_of(&key).is_some_and(|row| row.repeats);
        let doing = Doing::Move {
            to: name.to_owned(),
            series,
        };
        match self.about(&key, doing, wall) {
            Some(about) => {
                self.editing.held = None;
                self.effects.push(Effect::Act(Act::Move { key, to }, about));
            }
            None => self.editing.held = None,
        }
    }

    /// Back to its place; also when nothing came of a drop. The view goes back there too.
    pub(crate) fn put_back(&mut self) {
        let held = self.editing.held.take();
        if let Some((key, away)) = held.and_then(|held| Some((held.key, held.away?))) {
            self.find(key, away.home, away.view);
        }
    }

    /// What was dropped is changed. It stays where it is until the view that has it there.
    pub(crate) fn landed(&mut self) {
        let Some(held) = &mut self.editing.held else {
            return;
        };
        held.is_taken = true;
        // It is another day's now, and stays the one that is chosen.
        if let Some(away) = held.away {
            let key = held.key.clone();
            self.find(key, away.day, self.view);
        }
    }

    /// Another view came.
    pub(super) fn view_came(&mut self, calendar: &Calendar, wall: &Wall) {
        let view = self.shown.as_ref();
        self.editing
            .held
            .take_if(|held| held.is_taken || view.is_some_and(|view| held.is_over(view, wall)));
        let (Some((held, row)), Some(view)) = (self.held_row(), &self.shown) else {
            return;
        };
        if held.dropped.is_some() || matches!(held.how, How::Pointer { .. }) {
            return;
        }
        let time = time_of(held, row, wall);
        let is_answer = held
            .away
            .is_some_and(|away| away.awaits == Some(view.request));
        match (is_in(time, view, wall), is_answer) {
            (true, false) => {}
            (true, true) => {
                let words = self.spoken_place(calendar, wall);
                self.effects.push(Effect::Announce(words));
                if let Some(away) = self
                    .editing
                    .held
                    .as_mut()
                    .and_then(|held| held.away.as_mut())
                {
                    away.awaits = None;
                }
            }
            // It is no day of work: the whole week has it.
            (false, true) if view.view == View::WorkWeek => {
                self.go_along(time, View::Week, wall);
            }
            // The user went somewhere else.
            (false, _) => self.editing.held = None,
        }
    }

    pub(super) const fn is_held(&self) -> bool {
        self.editing.held.is_some()
    }

    // ----- Renaming -----

    pub(crate) fn rename(&mut self, key: Option<Key>) {
        let row = key
            .or_else(|| self.chosen_key())
            .and_then(|key| self.row_of(&key).cloned())
            .filter(|row| self.editing.may_change(row));
        if let Some(row) = row {
            self.editing.renamed = Some(Renamed {
                key: row.key,
                before: row.title,
                problem: "",
            });
        }
    }

    pub(crate) fn accept_title(&mut self, title: &str, wall: &Wall) {
        let Some(renamed) = &mut self.editing.renamed else {
            return;
        };
        let title = title.trim();
        if title.is_empty() {
            renamed.problem = "Give the event a title.";
            return;
        }
        let (key, is_same) = (renamed.key.clone(), renamed.before == title);
        self.editing.renamed = None;
        if is_same {
            return;
        }
        let wish = EventWish {
            title: Some(title.to_owned()),
            ..EventWish::default()
        };
        if let Some(about) = self.about(&key, Doing::Change, wall) {
            self.effects.push(Effect::Act(
                Act::Change {
                    key,
                    wish: Box::new(wish),
                },
                About {
                    title: title.to_owned(),
                    ..about
                },
            ));
        }
    }

    pub(crate) fn cancel_title(&mut self) {
        self.editing.renamed = None;
    }

    // ----- Deleting, menus -----

    /// Something that was decided beside the grid, in the quick look. The question about it stands at the event.
    pub(crate) fn perform(&mut self, key: &Key, act: Act, doing: Doing, wall: &Wall) {
        if let Some(about) = self.about(key, doing, wall) {
            self.effects.push(Effect::Act(act, about));
        }
    }

    /// What was written and not sent, by its number, and its title. Nothing of it is in a calendar yet.
    fn draft(&self, key: &Key) -> Option<(i64, String)> {
        let Key::Draft(draft) = key else { return None };
        let row = self
            .row_of(key)
            .filter(|row| row.meaning == Meaning::Draft)?;
        Some((*draft, row.title.clone()))
    }

    pub(crate) fn delete(&mut self, key: Option<Key>, wall: &Wall) {
        let Some(key) = key.or_else(|| self.chosen_key()) else {
            return;
        };
        if let Some((draft, title)) = self.draft(&key) {
            self.effects.push(Effect::Form(Opening::Drop(draft, title)));
            return;
        }
        if let Some(about) = self.about(&key, Doing::Delete, wall) {
            let note = String::new();
            self.effects
                .push(Effect::Act(Act::Delete { key, note }, about));
        }
    }

    /// The menu of a piece, or of free time for `None`.
    pub(crate) fn menu(&mut self, piece: Option<usize>) -> Vec<Line> {
        let line = |id, text, keys, group| Line {
            id,
            text,
            keys,
            group,
            destructive: false,
        };
        let key = piece.and_then(|piece| self.key_at(piece));
        self.editing.menu_of.clone_from(&key);
        // The menu is that of the chosen event.
        if let Some((key, day)) = key
            .clone()
            .filter(|key| self.chosen_key().as_ref() != Some(key))
            .zip(
                piece
                    .and_then(|piece| self.pieces.get(piece))
                    .and_then(|piece| self.day_at(piece.week * 7 + piece.day)),
            )
        {
            self.send(CalendarCommand::Point(Pointed::Event { key, day }));
        }
        let own = |id| place_key(KeyPlace::Calendar, id);
        let Some(row) = key.as_ref().and_then(|key| self.row_of(key)) else {
            return vec![line("new", "New event", own("new-event"), "1")];
        };
        let deletes = Line {
            destructive: true,
            ..line("delete", "Delete", own("delete"), "3")
        };
        if row.meaning == Meaning::Draft {
            return vec![line("edit", "Edit", "", "1"), deletes];
        }
        if !matches!(row.key, Key::Stored { .. }) {
            return Vec::new();
        }
        let mut lines = Vec::new();
        if self.editing.may_change(row) {
            lines.push(line("edit", "Edit", "", "1"));
            lines.push(line("rename", "Rename", own("rename"), "1"));
            lines.push(line(
                "move",
                "Move to a calendar…",
                own("move-to-calendar"),
                "2",
            ));
        }
        lines.push(deletes);
        lines
    }

    pub(crate) fn run_menu(&mut self, id: &str, calendar: &Calendar, wall: &Wall) {
        if let Some(series) = id.strip_prefix(SERIES) {
            // The number is its place in the menu, which stays as it was opened.
            let event = series
                .parse()
                .ok()
                .and_then(|at: usize| self.menu_of_series.get(at));
            self.effects.extend(event.map(|event| window_of(*event)));
            return;
        }
        let key = self.editing.menu_of.take();
        match id {
            "new" => self.begin_new("", None, calendar, wall),
            "edit" => self.edit(key),
            "rename" => self.rename(key),
            "move" => self.choose_calendar(key),
            "delete" => self.delete(key, wall),
            _ => {}
        }
    }

    /// "Move to a calendar…", for this event or the chosen one.
    pub(crate) fn choose_calendar(&mut self, key: Option<Key>) {
        let row = key
            .or_else(|| self.chosen_key())
            .and_then(|key| self.row_of(&key))
            .filter(|row| self.editing.may_change(row));
        if let Some(row) = row {
            let (key, calendar) = (row.key.clone(), row.calendar);
            self.effects.push(Effect::ChooseCalendar(key, calendar));
        }
    }

    // ----- A new event -----

    /// Begins an event at the time that is chosen, with what was typed already. `now` for none that is chosen.
    pub(crate) fn begin_new(
        &mut self,
        typed: &str,
        at: Option<OccurrenceTime>,
        calendar: &Calendar,
        wall: &Wall,
    ) {
        let time = at.unwrap_or_else(|| self.time_of_new(calendar, wall));
        self.effects.push(Effect::Quick(time, typed.to_owned()));
    }

    /// "New meeting": the form at that time, which begins in its people.
    pub(crate) fn new_meeting(&mut self, calendar: &Calendar, wall: &Wall) {
        let time = self.time_of_new(calendar, wall);
        self.effects.push(Effect::Form(Opening::New {
            calendar: None,
            time,
            title: String::new(),
            with_people: true,
        }));
    }

    /// The form of an event of the calendar.
    fn edit(&mut self, key: Option<Key>) {
        let Some(key) = key.or_else(|| self.chosen_key()) else {
            return;
        };
        if let Some((draft, _)) = self.draft(&key) {
            self.effects.push(Effect::Form(Opening::Resume(draft)));
        } else if matches!(key, Key::Stored { .. }) {
            let title = self.row_of(&key).map(|row| row.title.clone());
            self.effects.push(Effect::Form(Opening::Edit {
                key,
                title: title.unwrap_or_default(),
            }));
        }
    }

    /// The time that is chosen, or the next full hour. At the weekend a work week ends before today, and the keys begin on its last day:
    /// where nobody went, nothing begins.
    fn time_of_new(&self, calendar: &Calendar, wall: &Wall) -> OccurrenceTime {
        let chosen = self.shown.as_ref().and_then(|view| {
            let cursor = view.chosen?;
            let day = view.days.get(cursor.day)?.day;
            let today = wall.at(calendar.now()).day;
            let is_over = view.view == View::WorkWeek
                && view.days.iter().all(|one| one.day < today)
                && today.epoch_days() - day.epoch_days() <= i32::from(today.weekday());
            if is_over && self.editing.went_to != Some(day) {
                return None;
            }
            Some(match cursor.on {
                On::Free { from, until } => {
                    OccurrenceTime::Timed(moment(day, from, wall), moment(day, until, wall))
                }
                On::Day => OccurrenceTime::AllDay(day, day.plus(1)),
                _ => return None,
            })
        });
        let next_hour = || {
            let now = wall.at(calendar.now());
            let start = moment(now.day, (now.minute / 60 + 1) * 60, wall);
            OccurrenceTime::Timed(start, later(start, HOUR))
        };
        chosen.unwrap_or_else(next_hour)
    }

    /// A letter or a digit begins an event, and is the first of its title; everything else keeps its key.
    pub(crate) fn type_title(&mut self, text: &str, calendar: &Calendar, wall: &Wall) -> bool {
        let mut letters = text.chars();
        let begins = letters.next().is_some_and(char::is_alphanumeric) && letters.next().is_none();
        let is_grid = self.view != View::Agenda && self.shown.is_some();
        if !begins || !is_grid || self.is_held() {
            return false;
        }
        self.begin_new(text, None, calendar, wall);
        true
    }

    /// The panel says what the new event is, or that there is none any more.
    pub(crate) fn set_new(&mut self, new: Option<NewEvent>) {
        self.editing.new = new;
    }
}

pub(crate) const HOUR: i64 = 3_600_000;

pub(crate) fn later(at: Timestamp, millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(at.unix_millis().saturating_add(millis))
}

/// The moment of a minute of a day; the last one is the beginning of the next.
pub(crate) fn moment(day: Day, minute: u16, wall: &Wall) -> Timestamp {
    let (day, minute) = if minute >= 1_440 {
        (day.plus(1), 0)
    } else {
        (day, minute)
    };
    wall.moment(WallTime { day, minute })
}

#[cfg(test)]
#[path = "calendar_editing_tests.rs"]
mod tests;
