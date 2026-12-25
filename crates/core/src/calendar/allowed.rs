//! What can be done with an event: one answer for its menu, its keys, its buttons and for dragging it. What a server can't do
//! isn't offered; what only can't be done now says why.

use my_mail_model::{CalendarAbilities, CalendarRights, Changeable, EventRecord};

/// What is known of an event. The rows of a view know as much, except whether it was read whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct Facts {
    /// The user holds it, or nobody else is in it.
    pub is_mine: bool,
    /// Somebody else is in it.
    pub has_people: bool,
    /// How much of it the server lets be changed.
    pub changeable: Changeable,
    /// The user was invited.
    pub is_invited: bool,
    /// Another time may be proposed.
    pub takes_proposals: bool,
    /// It was called off.
    pub is_cancelled: bool,
    /// It is being moved to another calendar.
    pub is_moving: bool,
}

impl Facts {
    /// Those of an event that was read.
    #[must_use]
    pub fn of(event: &EventRecord, is_moving: bool) -> Self {
        let has_people = event.has_people();
        Self {
            is_mine: event.is_own || !has_people,
            has_people,
            changeable: event.changeable,
            is_invited: event.answer.is_some(),
            takes_proposals: event.takes_proposals,
            is_cancelled: event.is_cancelled,
            is_moving,
        }
    }
}

/// How much of it can be edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Edits {
    /// Everything.
    All,
    /// Reminder, category, "shows as" and privacy: the user's own part of somebody else's meeting.
    OwnPart,
    /// Nothing.
    Nothing,
}

/// What a drag to another time does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Times {
    /// It moves the event.
    Move,
    /// It opens "Propose a new time".
    Propose,
    /// Nothing.
    Nothing,
}

/// What `Delete` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Deletes {
    /// It deletes the event.
    Delete,
    /// It asks whether to cancel the meeting.
    Cancel {
        /// A few words can go with it.
        with_message: bool,
    },
    /// It declines the invitation.
    Decline,
    /// It takes the event out of the calendar and tells nobody: it was called off, or nobody waits for an answer.
    Remove,
    /// Nothing.
    Nothing,
}

/// To which calendars it can be moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Moves {
    /// To every calendar events can be added to.
    Anywhere,
    /// To those of the same account.
    WithinAccount,
    /// To none.
    Nowhere,
}

/// Why something that is usual can't be done with this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotNow {
    /// Its calendar can only be read: "Holidays in Germany can only be read."
    ReadOnly,
    /// It is still being moved to another calendar.
    StillMoving,
    /// It could not be read whole, or its server keeps it as it is.
    KeptAsItIs,
}

/// What can be done with an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allowed {
    /// What Edit reaches.
    pub edits: Edits,
    /// What a drag to another time, or its keys, do.
    pub times: Times,
    /// What `Delete` does.
    pub deletes: Deletes,
    /// Accept, Maybe and Decline are there.
    pub answers: bool,
    /// Another time can be proposed.
    pub proposes: bool,
    /// Where it can go.
    pub moves: Moves,
    /// "Copy to my calendar" is offered, as nothing else can be done.
    pub copies: bool,
    /// Why the usual can't be done.
    pub not_now: Option<NotNow>,
}

impl Allowed {
    /// Once it is over: its organiser has no use for another time any more.
    #[must_use]
    pub(super) const fn once_over(self) -> Self {
        let times = match self.times {
            Times::Propose => Times::Nothing,
            times => times,
        };
        Self {
            times,
            proposes: false,
            ..self
        }
    }

    const fn nothing(why: Option<NotNow>) -> Self {
        Self {
            edits: Edits::Nothing,
            times: Times::Nothing,
            deletes: Deletes::Nothing,
            answers: false,
            proposes: false,
            moves: Moves::Nowhere,
            copies: false,
            not_now: why,
        }
    }
}

/// What can be done with an event in a calendar with these rights at an account that can do this. `moves_files`: the server
/// moves every event inside the account as it is, somebody else's meeting too (`CalDAV`).
#[must_use]
pub fn allowed(
    facts: &Facts,
    rights: &CalendarRights,
    can: &CalendarAbilities,
    moves_files: bool,
) -> Allowed {
    if facts.is_moving {
        return Allowed::nothing(Some(NotNow::StillMoving));
    }
    if !rights.change && !rights.delete {
        return Allowed {
            copies: rights.see_details,
            ..Allowed::nothing(Some(NotNow::ReadOnly))
        };
    }
    if facts.is_cancelled && !facts.is_mine {
        return Allowed {
            deletes: if rights.delete {
                Deletes::Remove
            } else {
                Deletes::Nothing
            },
            ..Allowed::nothing(None)
        };
    }
    let is_kept = facts.changeable == Changeable::Nothing;
    let edits = match facts.changeable {
        _ if !rights.change => Edits::Nothing,
        Changeable::All if facts.is_mine => Edits::All,
        Changeable::All | Changeable::OwnPart => Edits::OwnPart,
        Changeable::Nothing => Edits::Nothing,
    };
    let answers = !facts.is_mine && facts.is_invited && rights.change;
    let proposes = answers && facts.takes_proposals && can.propose_time;
    let deletes = match (rights.delete, facts.is_mine) {
        (true, true) if facts.has_people => Deletes::Cancel {
            with_message: can.cancel_message,
        },
        (true, true) => Deletes::Delete,
        (_, false) if answers => Deletes::Decline,
        (true, false) => Deletes::Remove,
        (false, _) => Deletes::Nothing,
    };
    let moves = if !rights.delete {
        Moves::Nowhere
    } else if facts.is_mine && !is_kept {
        Moves::Anywhere
    } else if moves_files {
        Moves::WithinAccount
    } else {
        Moves::Nowhere
    };
    Allowed {
        edits,
        times: match edits {
            Edits::All => Times::Move,
            _ if proposes => Times::Propose,
            _ => Times::Nothing,
        },
        deletes,
        answers,
        proposes,
        moves,
        copies: false,
        not_now: is_kept.then_some(NotNow::KeptAsItIs),
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::Invitations;

    use super::*;

    const OWN: CalendarRights = CalendarRights {
        see_details: true,
        see_private: true,
        add: true,
        change: true,
        delete: true,
        rename: true,
        remove: true,
    };

    const MINE: Facts = Facts {
        is_mine: true,
        has_people: false,
        changeable: Changeable::All,
        is_invited: false,
        takes_proposals: false,
        is_cancelled: false,
        is_moving: false,
    };

    const THEIRS: Facts = Facts {
        is_mine: false,
        has_people: true,
        changeable: Changeable::OwnPart,
        is_invited: true,
        takes_proposals: true,
        ..MINE
    };

    fn can() -> CalendarAbilities {
        CalendarAbilities {
            invitations: Invitations::ByServer,
            telling_is_a_choice: false,
            free_busy: true,
            colleagues_calendars: true,
            cancel_message: true,
            propose_time: true,
            categories: true,
            private: true,
            shared_reminders: true,
            reminders: Some(1),
            files: true,
            new_calendars: true,
            show_as: Vec::new(),
        }
    }

    fn of(facts: Facts) -> Allowed {
        allowed(&facts, &OWN, &can(), false)
    }

    #[test]
    fn everything_can_be_done_with_ones_own() {
        assert_eq!(
            of(MINE),
            Allowed {
                edits: Edits::All,
                times: Times::Move,
                deletes: Deletes::Delete,
                moves: Moves::Anywhere,
                ..Allowed::nothing(None)
            }
        );
        let meeting = of(Facts {
            has_people: true,
            ..MINE
        });
        assert_eq!(meeting.deletes, Deletes::Cancel { with_message: true });
        assert_eq!((meeting.edits, meeting.answers), (Edits::All, false));
        // One's own that was called off can still be put right.
        let off = of(Facts {
            is_cancelled: true,
            ..MINE
        });
        assert_eq!((off.edits, off.deletes), (Edits::All, Deletes::Delete));
    }

    #[test]
    fn somebody_elses_meeting_is_answered() {
        let theirs = of(THEIRS);
        assert_eq!(
            theirs,
            Allowed {
                edits: Edits::OwnPart,
                times: Times::Propose,
                deletes: Deletes::Decline,
                answers: true,
                proposes: true,
                moves: Moves::Nowhere,
                copies: false,
                not_now: None,
            }
        );
        let fixed = of(Facts {
            takes_proposals: false,
            ..THEIRS
        });
        assert_eq!((fixed.times, fixed.proposes), (Times::Nothing, false));
        assert_eq!(theirs.once_over(), fixed);
        assert_eq!(of(MINE).once_over(), of(MINE));
        let cannot = CalendarAbilities {
            propose_time: false,
            ..can()
        };
        assert!(!allowed(&THEIRS, &OWN, &cannot, false).proposes);
        assert_eq!(
            allowed(&THEIRS, &OWN, &can(), true).moves,
            Moves::WithinAccount
        );
        // In it without having been asked.
        let not_asked = of(Facts {
            is_invited: false,
            ..THEIRS
        });
        assert_eq!(
            (not_asked.deletes, not_asked.answers),
            (Deletes::Remove, false)
        );
    }

    #[test]
    fn what_was_called_off_is_only_removed() {
        let off = Facts {
            is_cancelled: true,
            ..THEIRS
        };
        assert_eq!(
            of(off),
            Allowed {
                deletes: Deletes::Remove,
                ..Allowed::nothing(None)
            }
        );
        let kept = CalendarRights {
            delete: false,
            ..OWN
        };
        assert_eq!(allowed(&off, &kept, &can(), true), Allowed::nothing(None));
    }

    #[test]
    fn a_calendar_to_read_offers_a_copy() {
        let read = CalendarRights {
            see_details: true,
            ..CalendarRights::default()
        };
        let shown = allowed(&MINE, &read, &can(), true);
        assert_eq!(
            (shown.copies, shown.not_now),
            (true, Some(NotNow::ReadOnly))
        );
        // Of "Busy" there is nothing to copy.
        let busy = allowed(&MINE, &CalendarRights::default(), &can(), true);
        assert!(!busy.copies);
    }

    #[test]
    fn rights_are_kept_one_by_one() {
        let change = CalendarRights {
            delete: false,
            ..OWN
        };
        let shown = allowed(&MINE, &change, &can(), true);
        assert_eq!(
            (shown.edits, shown.deletes, shown.moves),
            (Edits::All, Deletes::Nothing, Moves::Nowhere)
        );
        let delete = CalendarRights {
            change: false,
            ..OWN
        };
        let shown = allowed(&MINE, &delete, &can(), false);
        assert_eq!(
            (shown.edits, shown.times, shown.deletes),
            (Edits::Nothing, Times::Nothing, Deletes::Delete)
        );
        assert_eq!(
            allowed(&THEIRS, &delete, &can(), false).deletes,
            Deletes::Remove
        );
    }

    #[test]
    fn what_was_not_read_whole_stays_and_can_go() {
        let kept = of(Facts {
            changeable: Changeable::Nothing,
            ..MINE
        });
        assert_eq!(
            (
                kept.edits,
                kept.times,
                kept.deletes,
                kept.moves,
                kept.not_now
            ),
            (
                Edits::Nothing,
                Times::Nothing,
                Deletes::Delete,
                Moves::Nowhere,
                Some(NotNow::KeptAsItIs)
            )
        );
    }

    #[test]
    fn what_is_being_moved_waits() {
        let moving = of(Facts {
            is_moving: true,
            ..MINE
        });
        assert_eq!(moving, Allowed::nothing(Some(NotNow::StillMoving)));
    }
}
