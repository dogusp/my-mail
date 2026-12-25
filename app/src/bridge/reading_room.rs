//! Where a message is read in the main window (DESIGN §3.1): in the reading pane beside the list, or, where
//! that is hidden or there is no room for it, in the list's place once it is opened. Until then what the
//! list has selected is only chosen: it is not shown, not fetched and does not count as read.

use my_mail_core::ReadingTarget;
use my_mail_core::commands::CommandId;

/// What stands beside the folders when that is mail.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Place {
    #[default]
    List,
    Outbox,
    /// The results of a search.
    Results,
}

/// The state of it. What stands where is said here alone: whoever needs it asks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one flag per thing that is on screen or not
pub(crate) struct Room {
    /// The outbox stands over the list.
    outbox: bool,
    /// The results of a search stand over the list, or over the outbox.
    results: bool,
    /// The agenda covers whichever it is, and leaves it as it was.
    agenda: bool,
    /// The contacts do, in the same way.
    contacts: bool,
    /// The user wants the pane.
    pane: bool,
    /// There is room for one pane only.
    one_pane: bool,
    /// A message stands in the list's place.
    opened: bool,
    /// A command that needs to know the newest message of this conversation, which is known once it is
    /// read. The list may stay in its place meanwhile.
    waiting: Option<(ReadingTarget, CommandId)>,
}

impl Default for Room {
    fn default() -> Self {
        Self::new(true)
    }
}

impl Room {
    /// As the window begins: in the list.
    pub(crate) const fn new(pane: bool) -> Self {
        Self {
            outbox: false,
            results: false,
            agenda: false,
            contacts: false,
            pane,
            one_pane: false,
            opened: false,
            waiting: None,
        }
    }

    /// What stands beside the folders, when the agenda does not cover it.
    pub(crate) const fn place(&self) -> Place {
        if self.results {
            Place::Results
        } else if self.outbox {
            Place::Outbox
        } else {
            Place::List
        }
    }

    pub(crate) const fn outbox(&self) -> bool {
        self.outbox
    }

    pub(crate) const fn agenda(&self) -> bool {
        self.agenda
    }

    pub(crate) const fn contacts(&self) -> bool {
        self.contacts
    }

    pub(crate) fn set_outbox(&mut self, shown: bool) {
        let before = self.place();
        self.outbox = shown;
        self.moved(before);
    }

    pub(crate) fn set_results(&mut self, shown: bool) {
        let before = self.place();
        self.results = shown;
        self.moved(before);
    }

    pub(crate) fn set_agenda(&mut self, shown: bool) {
        self.agenda = shown;
    }

    pub(crate) fn set_contacts(&mut self, shown: bool) {
        self.contacts = shown;
    }

    /// A message was opened from what stood there `before`, and leaves with it. What happens underneath is
    /// another matter.
    fn moved(&mut self, before: Place) {
        if self.place() != before {
            self.leave();
        }
    }

    /// The message that is read in this place has gone, or others are there now: one is back among them.
    pub(crate) fn gone(&mut self, place: Place) {
        if self.place() == place {
            self.leave();
        }
    }

    /// Whether the pane stands beside the list.
    pub(crate) const fn beside(&self) -> bool {
        self.pane && !self.one_pane
    }

    pub(crate) const fn one_pane(&self) -> bool {
        self.one_pane
    }

    /// Whether a message stands in the list's place.
    pub(crate) const fn opened(&self) -> bool {
        self.opened
    }

    /// Whether what the list or the search has selected is read. A message of the outbox that stands there
    /// is another matter.
    pub(crate) const fn reads(&self) -> bool {
        let there = self.opened || self.waiting.is_some();
        self.beside() || (there && !matches!(self.place(), Place::Outbox))
    }

    /// The user hides or shows the pane. A message with an answer that is being written (`writing`) stays on
    /// screen.
    pub(crate) fn set_pane(&mut self, pane: bool, writing: bool) {
        self.lay_out(pane, self.one_pane, writing);
    }

    /// The window got room for one pane only, or for more again. The message the user is `reading` stays.
    pub(crate) fn set_one_pane(&mut self, one_pane: bool, reading: bool) {
        self.lay_out(self.pane, one_pane, reading);
    }

    fn lay_out(&mut self, pane: bool, one_pane: bool, stays: bool) {
        let before = self.beside();
        self.pane = pane;
        self.one_pane = one_pane;
        if before != self.beside() {
            self.opened = before && stays;
            self.waiting = None;
        }
    }

    /// Opens what is selected in the list's place.
    pub(crate) fn open(&mut self) {
        self.opened = !self.beside();
    }

    /// Back to the list. A command that waits for what is read goes on waiting, but for an answer: that would
    /// be written in the message one has just left.
    pub(crate) fn back(&mut self) {
        self.opened = false;
        let answers = |command| matches!(command, CommandId::Reply | CommandId::ReplyAll);
        self.waiting.take_if(|(_, command)| answers(*command));
    }

    /// Something else stands in the list's place, or another list: nothing is waited for either.
    pub(crate) fn leave(&mut self) {
        self.opened = false;
        self.waiting = None;
    }

    /// `command` runs once the newest message of `target` is known.
    pub(crate) fn wait(&mut self, target: ReadingTarget, command: CommandId) {
        self.waiting = Some((target, command));
    }

    /// Something is selected: what waited for another conversation is not wanted any more.
    pub(crate) fn follow(&mut self, target: Option<&ReadingTarget>) {
        self.waiting.take_if(|(wanted, _)| Some(&*wanted) != target);
    }

    /// The newest message of `target` is known: the command that waited for it.
    pub(crate) fn known(&self, target: &ReadingTarget) -> Option<CommandId> {
        let (wanted, command) = self.waiting.as_ref()?;
        (wanted == target).then_some(*command)
    }

    /// That command has run.
    pub(crate) fn done(&mut self) {
        self.waiting = None;
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::MessageId;

    use super::*;

    fn target(id: i64) -> ReadingTarget {
        ReadingTarget::Message(MessageId::from_raw(id).unwrap())
    }

    #[test]
    fn beside_the_list_everything_selected_is_read() {
        let mut room = Room::default();
        assert!(room.beside() && room.reads() && !room.opened());
        room.open();
        assert!(!room.opened(), "it is there already");
    }

    #[test]
    fn without_the_pane_only_what_is_opened_is_read() {
        let mut room = Room::new(false);
        assert!(!room.reads());
        room.open();
        assert!(room.reads() && room.opened());
        room.back();
        assert!(!room.reads());
    }

    #[test]
    fn a_result_over_the_outbox_is_read_whatever_happens_to_the_outbox() {
        let mut room = Room::new(false);
        room.set_outbox(true);
        room.open();
        assert_eq!(room.place(), Place::Outbox);
        assert!(
            room.opened() && !room.reads(),
            "a waiting mail is read there"
        );
        room.set_results(true);
        assert_eq!(room.place(), Place::Results);
        assert!(!room.opened());
        room.open();
        assert!(room.opened() && room.reads());
        // The mail goes out, and then the last one does.
        room.gone(Place::Outbox);
        assert!(room.opened() && room.reads());
        room.set_outbox(false);
        assert!(room.opened() && room.reads());
        room.set_results(false);
        assert_eq!(room.place(), Place::List);
        assert!(!room.opened());
    }

    #[test]
    fn what_was_opened_leaves_when_it_is_gone_or_others_are_there() {
        let mut room = Room::new(false);
        for (place, other) in [
            (Place::List, Place::Results),
            (Place::Outbox, Place::List),
            (Place::Results, Place::Outbox),
        ] {
            room.set_outbox(place == Place::Outbox);
            room.set_results(place == Place::Results);
            room.open();
            room.gone(other);
            assert!(room.opened(), "{place:?}");
            room.gone(place);
            assert!(!room.opened(), "{place:?}");
        }
    }

    #[test]
    fn the_agenda_and_the_contacts_leave_everything_as_it_was() {
        let mut room = Room::new(false);
        room.set_results(true);
        room.open();
        let before = room.clone();
        room.set_agenda(true);
        assert!(room.agenda() && room.opened());
        room.set_agenda(false);
        assert_eq!(room, before);
        room.set_contacts(true);
        assert!(room.contacts() && !room.agenda() && room.opened());
        room.set_contacts(false);
        assert_eq!(room, before);
    }

    #[test]
    fn going_back_takes_an_answer_back_that_was_not_begun() {
        let mut room = Room::new(false);
        for command in [CommandId::Reply, CommandId::ReplyAll] {
            room.open();
            room.wait(target(1), command);
            room.back();
            assert_eq!(room.known(&target(1)), None);
            assert!(!room.reads());
        }
    }

    #[test]
    fn hiding_the_pane_goes_to_the_list_unless_an_answer_is_written() {
        let mut room = Room::default();
        room.set_pane(false, false);
        assert!(!room.opened() && !room.reads());
        room.set_pane(true, false);
        room.set_pane(false, true);
        assert!(room.opened());
        // Told again, nothing moves.
        room.set_pane(false, false);
        assert!(room.opened());
        room.set_pane(true, false);
        assert!(room.beside() && !room.opened());
    }

    #[test]
    fn a_window_that_gets_narrow_and_wide_again_has_the_pane_as_before() {
        let mut room = Room::default();
        room.set_one_pane(true, true);
        assert!(room.one_pane() && room.opened());
        room.set_one_pane(false, true);
        assert!(room.beside() && !room.opened());
        room.set_one_pane(true, false);
        assert!(!room.opened());
        room.set_one_pane(false, false);
        // Hidden, the message stays in the list's place in every width.
        room.set_pane(false, false);
        room.open();
        room.set_one_pane(true, false);
        room.set_one_pane(false, false);
        assert!(!room.beside() && room.opened());
    }

    #[test]
    fn a_command_waits_until_its_conversation_is_read() {
        let mut room = Room::new(false);
        room.wait(target(1), CommandId::OpenWindow);
        assert!(room.reads() && !room.opened(), "the list stays");
        assert_eq!(room.known(&target(2)), None);
        assert_eq!(room.known(&target(1)), Some(CommandId::OpenWindow));
        room.done();
        assert!(!room.reads());
        assert_eq!(room.known(&target(1)), None);
    }

    #[test]
    fn a_double_click_opens_waits_and_goes_back() {
        let mut room = Room::new(false);
        room.open();
        room.wait(target(1), CommandId::OpenWindow);
        room.back();
        assert!(room.reads() && !room.opened());
        room.done();
        assert!(!room.reads());
    }

    #[test]
    fn another_selection_or_place_ends_the_waiting() {
        let mut room = Room::new(false);
        room.wait(target(1), CommandId::Reply);
        room.follow(Some(&target(1)));
        assert!(room.reads());
        room.follow(Some(&target(2)));
        assert!(!room.reads());
        room.open();
        room.wait(target(1), CommandId::Reply);
        room.follow(None);
        assert_eq!(room.known(&target(1)), None);
        room.wait(target(1), CommandId::Reply);
        room.leave();
        assert!(!room.reads());
    }
}
