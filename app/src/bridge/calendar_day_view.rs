//! What `CalendarDay` shows: one day with everything it has, and which event the keys are on. Plain Rust, tested without Qt.

use my_mail_core::calendar::{CalendarEvent, DayList, Key, Pointed, Wall};
use my_mail_core::{Day, Event};

use super::calendar_rows::{self as rows, Piece};
use super::calendar_text::{Names, Words};
use super::mail_data::MailData;
use super::when::Calendar;

/// The list of a day.
#[derive(Debug, Default)]
pub(crate) struct DayLogic {
    data: MailData,
    names: Names,
    /// The day that was asked for; `None` while no list is open.
    day: Option<Day>,
    list: Option<Box<DayList>>,
    /// What stands in it, made when it comes: a key only goes from one to the next.
    pieces: Vec<Piece>,
    chosen: Option<Key>,
}

impl DayLogic {
    pub(crate) fn apply(&mut self, event: &Event, calendar: &Calendar, wall: &Wall) {
        match event {
            Event::Calendar(CalendarEvent::DayList(list)) => {
                if self.day != Some(list.list.day) {
                    return;
                }
                let before = self.at();
                self.list = Some(list.clone());
                // One that is gone leaves the keys at its place.
                if self.at().is_none() {
                    self.go_to(before.unwrap_or(0));
                }
            }
            Event::Calendar(CalendarEvent::Calendars(listed)) => self.names.set_calendars(listed),
            event => {
                if self.data.apply(event) {
                    self.names.accounts = self
                        .data
                        .accounts()
                        .iter()
                        .map(|account| (account.id, self.data.name(account.id).to_owned()))
                        .collect();
                }
            }
        }
        self.lay_out(calendar, wall);
    }

    /// Writes everything anew: the day, a name or the clock's conventions changed.
    fn lay_out(&mut self, calendar: &Calendar, wall: &Wall) {
        let words = Words {
            calendar,
            wall,
            names: &self.names,
        };
        self.pieces = self
            .list
            .as_ref()
            .map(|list| rows::day_list(list, &words))
            .unwrap_or_default();
        self.mark();
    }

    /// The chosen one is the only one that is marked.
    fn mark(&mut self) {
        let at = self.at();
        for (place, piece) in self.pieces.iter_mut().enumerate() {
            piece.current = at == Some(place);
        }
    }

    pub(crate) fn expect(&mut self, day: Day) {
        if self.day.replace(day) != Some(day) {
            self.forget();
        }
    }

    pub(crate) fn close(&mut self) {
        self.day = None;
        self.forget();
    }

    fn forget(&mut self) {
        (self.list, self.chosen) = (None, None);
        self.pieces.clear();
    }

    pub(crate) fn day(&self) -> Option<Day> {
        self.day
    }

    pub(crate) fn title(&self, calendar: &Calendar) -> String {
        self.day
            .map(|day| calendar.long_date(day))
            .unwrap_or_default()
    }

    /// The events in the order they are listed.
    fn keys(&self) -> Vec<&Key> {
        let Some(list) = &self.list else {
            return Vec::new();
        };
        let places = list.list.all_day.iter().chain(&list.list.timed);
        places
            .filter_map(|row| Some(&list.rows.get(*row)?.key))
            .collect()
    }

    fn at(&self) -> Option<usize> {
        let chosen = self.chosen.as_ref()?;
        self.keys().into_iter().position(|key| key == chosen)
    }

    fn go_to(&mut self, at: usize) {
        let keys = self.keys();
        let at = at.min(keys.len().saturating_sub(1));
        self.chosen = keys.get(at).map(|key| (*key).clone());
    }

    pub(crate) fn go(&mut self, step: i32) {
        let at = i64::try_from(self.at().unwrap_or(0)).unwrap_or(i64::MAX);
        let at = at.saturating_add(step.into()).max(0);
        self.go_to(usize::try_from(at).unwrap_or(usize::MAX));
        self.mark();
    }

    pub(crate) fn event_at(&self, row: usize) -> Option<Pointed> {
        let key = (*self.keys().get(row)?).clone();
        Some(Pointed::Event {
            key,
            day: self.day?,
        })
    }

    pub(crate) fn rows(&self) -> &[Piece] {
        &self.pieces
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::calendar::{ListedDay, Overlapped};

    use super::super::calendar_rows::tests::{all_day, day, row, timed, wall};
    use super::super::when::tests::{NOW, calendar};
    use super::*;

    fn list(titles: &[&str]) -> Event {
        let rows: Vec<_> = titles
            .iter()
            .zip(0..)
            .map(|(title, number)| {
                let time = if number == 0 {
                    all_day(17, 18)
                } else {
                    timed(17, 9, 1)
                };
                row(number, title, time)
            })
            .collect();
        Event::Calendar(CalendarEvent::DayList(Box::new(DayList {
            list: ListedDay {
                day: day(17),
                all_day: vec![0],
                timed: (1..rows.len()).collect(),
            },
            rows,
        })))
    }

    fn hear(logic: &mut DayLogic, event: &Event) {
        logic.apply(event, &calendar(NOW), &wall());
    }

    fn chosen(logic: &DayLogic) -> Vec<&str> {
        let marked = logic.rows().iter().filter(|piece| piece.current);
        marked.map(|piece| piece.title.as_str()).collect()
    }

    #[test]
    fn the_keys_go_through_a_day_and_stay_where_one_was() {
        let mut logic = DayLogic::default();
        hear(&mut logic, &list(&["Fair", "Lunch"]));
        assert_eq!(logic.rows(), [], "nobody asked for it");
        logic.expect(day(17));
        hear(&mut logic, &list(&["Fair", "Lunch", "Review"]));
        assert_eq!(chosen(&logic), ["Fair"]);
        logic.go(-1);
        assert_eq!(chosen(&logic), ["Fair"]);
        logic.go(1);
        logic.go(1);
        logic.go(1);
        assert_eq!(chosen(&logic), ["Review"]);
        // It is gone: the last one is where it was.
        hear(&mut logic, &list(&["Fair", "Lunch"]));
        assert_eq!(chosen(&logic), ["Lunch"]);
        logic.expect(day(17));
        assert_eq!(logic.rows().len(), 2);
        logic.expect(day(18));
        assert_eq!((logic.rows().len(), logic.event_at(0)), (0, None));
        logic.close();
        assert_eq!(logic.day(), None);
    }

    /// A key writes nothing anew: every sentence is the one that was made when the day came.
    #[test]
    fn a_key_only_moves_the_mark() {
        let mut logic = DayLogic::default();
        logic.expect(day(17));
        hear(&mut logic, &list(&["Fair", "Lunch", "Review"]));
        let sentences = |logic: &DayLogic| -> Vec<*const u8> {
            let pieces = logic.rows().iter();
            pieces.map(|piece| piece.spoken.as_ptr()).collect()
        };
        let before = sentences(&logic);
        logic.go(1);
        assert_eq!(chosen(&logic), ["Lunch"]);
        assert_eq!(sentences(&logic), before);
    }

    #[test]
    fn a_crowd_names_the_first_and_counts_the_others() {
        let mut logic = DayLogic::default();
        logic.expect(day(17));
        let mut event = list(&["Fair", "Lunch", "Review"]);
        if let Event::Calendar(CalendarEvent::DayList(list)) = &mut event {
            list.rows[2].overlaps = Some(Overlapped { first: 1, more: 4 });
        }
        hear(&mut logic, &event);
        assert!(
            logic.rows()[2]
                .spoken
                .contains("Overlaps with Lunch and 4 more.")
        );
    }
}
