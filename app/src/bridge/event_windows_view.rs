//! Which events have a window of their own (ARCHITECTURE §9.14, DESIGN §3.28). Each window is a look of the core's with a number of its own, so
//! that it and the quick look can be open together. Plain Rust, tested without Qt.

use std::cell::RefCell;

use my_mail_core::calendar::{CalendarCommand, CalendarEvent, Key, WaitingChange};

/// The number of the quick look among the core's looks; the windows have those after it.
pub(crate) const QUICK: u64 = 1;

/// What the name of a window begins with, in QML and as the owner of a question. A form has a number alone.
const PREFIX: &str = "event-";

/// The window of a look as QML calls it.
pub(crate) fn name(look: u64) -> String {
    format!("{PREFIX}{look}")
}

/// The window QML calls by `name`; none for an empty one, which is the quick look.
pub(crate) fn window_of(name: &str) -> Option<u64> {
    let look = name.strip_prefix(PREFIX)?.parse().ok()?;
    (look > QUICK).then_some(look)
}

/// What is to be done after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(CalendarCommand),
    /// The event has a window already, which comes to the front.
    Raise(u64),
}

/// The windows.
#[derive(Debug, Default)]
pub(crate) struct EventWindowsDesk {
    /// In the order they were opened: the look, and its event.
    windows: Vec<(u64, Key)>,
    /// How many there were.
    opened: u64,
    /// The changes that wait, as the core told of them last: a window that opens later has to know them too.
    waiting: Vec<WaitingChange>,
    effects: Vec<Effect>,
}

impl EventWindowsDesk {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// Opens a window for the event, or brings the one it has to the front.
    pub(crate) fn open(&mut self, key: Key) {
        if let Some((look, _)) = self.windows.iter().find(|(_, of)| *of == key) {
            self.effects.push(Effect::Raise(*look));
            return;
        }
        self.opened += 1;
        self.windows.push((QUICK + self.opened, key));
    }

    /// Its window closes: the core has nothing more to tell about it.
    pub(crate) fn close(&mut self, look: u64) {
        let before = self.windows.len();
        self.windows.retain(|(of, _)| *of != look);
        if self.windows.len() != before {
            self.effects
                .push(Effect::Send(CalendarCommand::LookAt { look, key: None }));
        }
    }

    pub(crate) fn windows(&self) -> Vec<u64> {
        self.windows.iter().map(|(look, _)| *look).collect()
    }

    /// The event of a window.
    pub(crate) fn key_of(&self, look: u64) -> Option<Key> {
        let window = self.windows.iter().find(|(of, _)| *of == look);
        window.map(|(_, key)| key.clone())
    }

    pub(crate) fn waiting(&self) -> Vec<WaitingChange> {
        self.waiting.clone()
    }

    pub(crate) fn apply(&mut self, event: &CalendarEvent) {
        if let CalendarEvent::Changes(waiting) = event {
            self.waiting.clone_from(waiting);
        }
    }
}

thread_local! {
    static DESK: RefCell<EventWindowsDesk> = RefCell::default();
}

/// Calls `call` with the windows. They are of the interface's thread.
pub(crate) fn with<R>(call: impl FnOnce(&mut EventWindowsDesk) -> R) -> R {
    DESK.with_borrow_mut(call)
}

#[cfg(test)]
mod tests {
    use my_mail_core::AccountId;
    use my_mail_core::calendar::{Deed, EventId, ItemChangeId, Stands, ToldGuests, WhyNot};

    use super::*;

    fn key(event: i64) -> Key {
        Key::Stored {
            event: EventId::from_raw(event).expect("an event"),
            occurrence: None,
        }
    }

    #[test]
    fn an_event_has_one_window() {
        let mut desk = EventWindowsDesk::default();
        desk.open(key(3));
        desk.open(key(5));
        // The first number is the quick look's.
        assert_eq!(desk.windows(), [2, 3]);
        assert_eq!(desk.take_effects(), []);
        desk.open(key(3));
        assert_eq!(desk.windows(), [2, 3]);
        assert_eq!(desk.take_effects(), [Effect::Raise(2)]);
        assert_eq!(
            [desk.key_of(2), desk.key_of(3), desk.key_of(QUICK)],
            [Some(key(3)), Some(key(5)), None]
        );
    }

    #[test]
    fn a_window_that_closes_looks_no_more_and_its_number_is_not_used_again() {
        let mut desk = EventWindowsDesk::default();
        desk.open(key(3));
        desk.close(2);
        let ends = CalendarCommand::LookAt { look: 2, key: None };
        assert_eq!(desk.take_effects(), [Effect::Send(ends)]);
        desk.close(2);
        assert_eq!(desk.take_effects(), [], "once");
        assert_eq!(desk.key_of(2), None);
        desk.open(key(3));
        assert_eq!(
            desk.windows(),
            [3],
            "a late answer to the first is none to this"
        );
    }

    #[test]
    fn what_waits_is_known_to_a_window_that_opens_later() {
        let change = WaitingChange {
            id: ItemChangeId::from_raw(9).expect("a change"),
            step: 40,
            account: AccountId::random(),
            key: Some(key(3)),
            title: "Design review".to_owned(),
            deed: Deed::Change,
            stands: Stands::Failed(WhyNot::Refused),
            guests: 0,
            needed_by: Vec::new(),
            told: ToldGuests::default(),
            told_before: ToldGuests::default(),
            moved: None,
        };
        let mut desk = EventWindowsDesk::default();
        desk.apply(&CalendarEvent::Changes(vec![change.clone()]));
        desk.apply(&CalendarEvent::Calendars(Vec::new()));
        assert_eq!(desk.waiting(), [change]);
        desk.apply(&CalendarEvent::Changes(Vec::new()));
        assert_eq!(desk.waiting(), []);
    }

    #[test]
    fn a_window_has_a_name_that_no_form_can_have() {
        assert_eq!(name(2), "event-2");
        assert_eq!(window_of("event-2"), Some(2));
        for other in ["", "2", "event-", "event-1", "event-x", "quick"] {
            assert_eq!(window_of(other), None, "{other}");
        }
    }
}
