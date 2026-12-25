//! The left pane of the calendar: what can be done with the calendars themselves.
//!
//! The rules are pure functions of what the store has; the hub does what the user asks for ([`super::hub`]).

use my_mail_model::{AccountId, CalendarId};
use my_mail_store::{CalendarContents, ShownCalendar};

/// No calendar has a longer name; the servers cut it, or refuse it.
const LONGEST_NAME: usize = 250;

/// What the user does with the calendars.
#[derive(Clone, PartialEq, Eq)]
pub enum ListAct {
    /// Show the events of a calendar, or hide them.
    Show {
        /// Which.
        calendar: CalendarId,
        /// Whether they are shown.
        is_shown: bool,
    },
    /// Show the events of this one, and of no other.
    ShowOnly {
        /// Which.
        calendar: CalendarId,
    },
    /// Give it a colour, on this computer only.
    Colour {
        /// Which.
        calendar: CalendarId,
        /// The colour, as a place in [`SWATCHES`](super::SWATCHES).
        swatch: usize,
    },
    /// New events go there from now on.
    UseForNew {
        /// Which.
        calendar: CalendarId,
    },
    /// Give it another name.
    Rename {
        /// Which.
        calendar: CalendarId,
        /// The name as it was typed.
        name: String,
    },
    /// Make a new one.
    Make {
        /// In this account.
        account: AccountId,
        /// The name as it was typed.
        name: String,
    },
    /// Delete it at the server, with everything in it. Nothing brings it back.
    Delete {
        /// Which.
        calendar: CalendarId,
        /// What the user was told goes with it; `None` when they were not asked yet.
        knows: Option<Goes>,
    },
    /// Take a colleague's out of the list. The server hears nothing of it.
    TakeOut {
        /// Which.
        calendar: CalendarId,
    },
    /// Put one back that was taken out: the same, by the id it had.
    BringBack {
        /// Which it was.
        calendar: CalendarId,
    },
}

impl std::fmt::Debug for ListAct {
    /// Without names.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Show { calendar, is_shown } => {
                write!(formatter, "Show({calendar:?}, {is_shown})")
            }
            Self::ShowOnly { calendar } => write!(formatter, "ShowOnly({calendar:?})"),
            Self::Colour { calendar, swatch } => {
                write!(formatter, "Colour({calendar:?}, {swatch})")
            }
            Self::UseForNew { calendar } => write!(formatter, "UseForNew({calendar:?})"),
            Self::Rename { calendar, .. } => write!(formatter, "Rename({calendar:?})"),
            Self::Make { account, .. } => write!(formatter, "Make({account:?})"),
            Self::Delete { calendar, knows } => {
                write!(formatter, "Delete({calendar:?}, {})", knows.is_some())
            }
            Self::TakeOut { calendar } => write!(formatter, "TakeOut({calendar:?})"),
            Self::BringBack { calendar } => write!(formatter, "BringBack({calendar:?})"),
        }
    }
}

/// What came of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListAnswer {
    /// It is so now, or was already. What the server has to do goes to it like any change.
    Done,
    /// The user has to be told first what goes with the calendar; nothing was done. The same with [`ListAct::Delete::knows`] deletes it.
    AsksToDelete(Box<Goes>),
    /// It is out of the list. [`ListAct::BringBack`] is the way back, until my-mail ends.
    TakenOut,
    /// It can't be done, and nothing was.
    Cannot(ListCannot),
}

/// Why something can't be done with a calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListCannot {
    /// The calendar or the account is not there any more.
    Gone,
    /// It is the account's main one, where invitations arrive.
    Main,
    /// Its server doesn't allow it, or it is somebody else's.
    NotAllowed,
    /// Without the server it can't be done.
    Offline,
    /// An event is on its way into it or out of it.
    StillMoving,
    /// So many things in it are not at the server yet.
    HasChanges(u32),
    /// It has no name.
    NoName,
    /// Its name is too long.
    NameTooLong,
    /// Another calendar of the account has that name.
    NameTaken,
    /// The database could not be written.
    NotWritten,
}

/// What goes with a calendar that is deleted. `Debug` shows no title.
#[derive(Clone, PartialEq, Eq)]
pub struct Goes {
    /// What is in it.
    pub contents: CalendarContents,
    /// New events went there; they go to this one afterwards. `None` when they went to another one, or there is none.
    pub new_events_go_to: Option<CalendarId>,
}

impl std::fmt::Debug for Goes {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Goes")
            .field("events", &self.contents.events)
            .field("changes", &self.contents.changes)
            .finish_non_exhaustive()
    }
}

impl Goes {
    /// Whether more is lost than somebody was told who `knows` of that.
    pub(super) fn is_more_than(&self, knows: &Self) -> bool {
        let (now, told) = (&self.contents, &knows.contents);
        now.events > told.events
            || now.changes > told.changes
            || now.invited_count > told.invited_count
            || self.new_events_go_to != knows.new_events_go_to
    }
}

/// What is offered for a calendar in its menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Offers {
    /// New events go there now.
    pub is_for_new: bool,
    /// It can be given another name.
    pub rename: bool,
    /// How it can go.
    pub delete: Removal,
}

/// How a calendar can go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Removal {
    /// It can be deleted.
    Yes,
    /// It is a colleague's: it can be taken out of the list ([`ListAct::TakeOut`]).
    FromList,
    /// It can't: invitations arrive there.
    Main,
    /// It can't: its server says no.
    #[default]
    NotAllowed,
    /// Not now: the server can't be reached.
    Offline,
    /// Not now: an event is on its way into it or out of it.
    StillMoving,
    /// It is just being deleted.
    Going,
}

/// Whether the user can add events to it.
pub(super) const fn takes_events(calendar: &ShownCalendar) -> bool {
    calendar.record.calendar.rights.add && !calendar.is_going
}

/// The calendar new events go to: the one the user chose, and otherwise the main one of the first account that has any; `but` is left out.
pub(super) fn for_new_events(
    all: &[ShownCalendar],
    order: &[AccountId],
    but: Option<CalendarId>,
) -> Option<CalendarId> {
    let open = || {
        all.iter()
            .filter(|one| takes_events(one) && Some(one.id) != but)
    };
    let own = |account: &AccountId| {
        let of_account = || open().filter(|one| one.account == *account);
        let main = of_account().find(|one| one.record.calendar.is_main);
        main.or_else(|| of_account().find(|one| !one.is_opened))
    };
    let chosen = open().find(|one| one.is_for_new);
    chosen
        .or_else(|| order.iter().find_map(own))
        .map(|one| one.id)
}

/// How `calendar` can go.
pub(super) fn removal(calendar: &ShownCalendar, is_offline: bool) -> Removal {
    let remote = &calendar.record.calendar;
    if calendar.is_going {
        Removal::Going
    } else if calendar.is_opened {
        Removal::FromList
    } else if remote.is_main {
        Removal::Main
    } else if !remote.rights.remove {
        Removal::NotAllowed
    } else if is_offline {
        Removal::Offline
    } else if calendar.is_moving {
        Removal::StillMoving
    } else {
        Removal::Yes
    }
}

/// Whether it can be given another name.
pub(super) const fn can_be_renamed(calendar: &ShownCalendar) -> bool {
    calendar.record.calendar.rights.rename && !calendar.is_opened && !calendar.is_going
}

/// A name as it was typed, in one line and without what can't be seen. `but` has the name already.
pub(super) fn checked_name(
    typed: &str,
    account: AccountId,
    but: Option<CalendarId>,
    all: &[ShownCalendar],
) -> Result<String, ListCannot> {
    let words = typed.split(|sign: char| sign.is_whitespace() || sign.is_control());
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    let name = words.join(" ");
    if name.is_empty() {
        return Err(ListCannot::NoName);
    }
    if name.chars().count() > LONGEST_NAME {
        return Err(ListCannot::NameTooLong);
    }
    let folded = name.to_lowercase();
    let is_taken = all
        .iter()
        .filter(|one| one.account == account && Some(one.id) != but && !one.is_going)
        .any(|one| one.record.calendar.name.to_lowercase() == folded);
    if is_taken {
        return Err(ListCannot::NameTaken);
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::super::tests::shown::calendar;
    use super::*;

    fn id(number: i64) -> CalendarId {
        CalendarId::from_raw(number).unwrap()
    }

    /// The first account's main one and another, and the second account's only one, which is not its main one.
    fn three() -> ([AccountId; 2], Vec<ShownCalendar>) {
        let accounts = [AccountId::random(), AccountId::random()];
        let all = vec![
            calendar(1, accounts[0], None),
            calendar(2, accounts[0], None),
            calendar(3, accounts[1], None),
        ];
        (accounts, all)
    }

    #[test]
    fn new_events_go_where_the_user_wants_and_else_to_the_main_calendar() {
        let (accounts, mut all) = three();
        assert_eq!(for_new_events(&all, &accounts, None), Some(id(1)));
        let turned = [accounts[1], accounts[0]];
        assert_eq!(for_new_events(&all, &turned, None), Some(id(3)));
        assert_eq!(for_new_events(&all, &accounts, Some(id(1))), Some(id(2)));
        all[2].is_for_new = true;
        assert_eq!(for_new_events(&all, &accounts, None), Some(id(3)));
        assert_eq!(for_new_events(&all, &accounts, Some(id(3))), Some(id(1)));
        // One that takes none, or goes, is none for them.
        all[2].record.calendar.rights.add = false;
        assert_eq!(for_new_events(&all, &accounts, None), Some(id(1)));
        all[0].is_going = true;
        // A colleague's is only for them when it was chosen.
        all[1].is_opened = true;
        assert_eq!(for_new_events(&all, &accounts, None), None);
        all[1].is_for_new = true;
        assert_eq!(for_new_events(&all, &accounts, None), Some(id(2)));
    }

    #[test]
    fn a_calendar_goes_as_its_kind_and_its_server_let_it() {
        let account = AccountId::random();
        let plain = calendar(2, account, None);
        assert_eq!(removal(&plain, false), Removal::Yes);
        assert_eq!(removal(&plain, true), Removal::Offline);
        let with = |change: fn(&mut ShownCalendar)| {
            let mut one = plain.clone();
            change(&mut one);
            (removal(&one, false), removal(&one, true))
        };
        let moving = with(|one| one.is_moving = true);
        assert_eq!(moving, (Removal::StillMoving, Removal::Offline));
        #[allow(clippy::type_complexity, reason = "a table of cases")]
        let cases: [(fn(&mut ShownCalendar), Removal); 4] = [
            (|one| one.record.calendar.is_main = true, Removal::Main),
            (
                |one| one.record.calendar.rights.remove = false,
                Removal::NotAllowed,
            ),
            (|one| one.is_opened = true, Removal::FromList),
            (|one| one.is_going = true, Removal::Going),
        ];
        for (change, wanted) in cases {
            assert_eq!(with(change), (wanted, wanted));
        }
    }

    #[test]
    fn only_the_users_own_get_another_name() {
        let plain = calendar(2, AccountId::random(), None);
        assert!(can_be_renamed(&plain));
        let cases: [fn(&mut ShownCalendar); 3] = [
            |one| one.record.calendar.rights.rename = false,
            |one| one.is_opened = true,
            |one| one.is_going = true,
        ];
        for change in cases {
            let mut one = plain.clone();
            change(&mut one);
            assert!(!can_be_renamed(&one));
        }
    }

    #[test]
    fn a_name_is_one_line_and_its_calendars_own() {
        let (accounts, mut all) = three();
        let check =
            |typed: &str, all: &[ShownCalendar]| checked_name(typed, accounts[0], Some(id(2)), all);
        assert_eq!(
            check("  Team\n\u{7}  events ", &all).as_deref(),
            Ok("Team events")
        );
        assert_eq!(check(" \t\n", &all), Err(ListCannot::NoName));
        assert_eq!(check(&"é".repeat(250), &all), Ok("é".repeat(250)));
        assert_eq!(check(&"é".repeat(251), &all), Err(ListCannot::NameTooLong));
        assert_eq!(check("calendar 1", &all), Err(ListCannot::NameTaken));
        // Its own name in other letters is nobody else's, and neither is one of another account.
        assert_eq!(check("CALENDAR 2", &all).as_deref(), Ok("CALENDAR 2"));
        assert_eq!(check("Calendar 3", &all).as_deref(), Ok("Calendar 3"));
        all[0].is_going = true;
        assert_eq!(check("Calendar 1", &all).as_deref(), Ok("Calendar 1"));
    }

    #[test]
    fn more_than_the_user_knows_of_is_asked_about_again() {
        let told = Goes {
            contents: CalendarContents {
                events: 3,
                invited_count: 1,
                changes: 2,
                ..CalendarContents::default()
            },
            new_events_go_to: None,
        };
        assert!(!told.is_more_than(&told));
        let with = |change: fn(&mut Goes)| {
            let mut now = told.clone();
            change(&mut now);
            now.is_more_than(&told)
        };
        assert!(with(|goes| goes.contents.events += 1));
        assert!(with(|goes| goes.contents.invited_count += 1));
        assert!(with(|goes| goes.contents.changes += 1));
        assert!(with(|goes| goes.new_events_go_to = CalendarId::from_raw(1)));
        assert!(!with(|goes| goes.contents.events -= 1));
        assert!(!with(|goes| goes.contents.changes = 0));
    }

    #[test]
    fn a_log_shows_no_names() {
        let account = AccountId::random();
        let make = ListAct::Make {
            account,
            name: "Mara".to_owned(),
        };
        let rename = ListAct::Rename {
            calendar: id(1),
            name: "Mara".to_owned(),
        };
        assert!(!format!("{make:?} {rename:?}").contains("Mara"));
    }
}
