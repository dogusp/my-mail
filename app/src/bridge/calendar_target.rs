//! `CalendarTarget`: the QML singleton list of the calendars an event can go to (DESIGN §3.29, "Move to a calendar…").

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::calendar::{CalendarEvent, Key, ListedCalendar};
use my_mail_core::palette::find_in_name;
use my_mail_core::{CalendarId, Command, Event, utf16_marks};

use super::calendar_text::shape;
use super::event_windows_view::{QUICK, name as name_of_window};
use super::hub;
use super::mail_data::MailData;
use super::sign_in::send;
use super::values::{list_model, show_face, text};
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// Qt's base class of list models.
        type QAbstractListModel;

        include!("cxx-qt-lib/qhash.h");
        /// Role numbers to role names.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A position in a model.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qvector.h");
        /// A list of role numbers.
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(i32, marked_row, READ, NOTIFY)]
        #[qproperty(QString, marked_text, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(QString, owner, READ, NOTIFY)]
        type CalendarTarget = super::CalendarTargetRust;

        /// It opens, with all of them.
        #[qinvokable]
        fn open(self: Pin<&mut CalendarTarget>);

        /// Only those whose name fits what is typed.
        #[qinvokable]
        fn search(self: Pin<&mut CalendarTarget>, text: &QString);

        /// Moves the mark.
        #[qinvokable]
        fn move_mark(self: Pin<&mut CalendarTarget>, step: i32);

        /// The event goes there.
        #[qinvokable]
        fn choose(self: Pin<&mut CalendarTarget>, row: i32);

        /// It closes.
        #[qsignal]
        fn finished(self: Pin<&mut CalendarTarget>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut CalendarTarget>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut CalendarTarget>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut CalendarTarget>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut CalendarTarget>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut CalendarTarget>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &CalendarTarget, row: i32, column: i32, parent: &QModelIndex)
        -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &CalendarTarget, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &CalendarTarget) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &CalendarTarget, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for CalendarTarget {}
    impl cxx_qt::Initialize for CalendarTarget {}
}

const ROLES: [&str; 5] = ["heading", "name", "marks", "shape", "colour"];

/// A calendar in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    calendar: CalendarId,
    heading: String,
    name: String,
    /// The account, and the calendar in it: "Work · Calendar".
    full: String,
    marks: String,
    shape: &'static str,
    colour: &'static str,
}

fn cell(line: &Line, role: &str) -> QVariant {
    match role {
        "heading" => text(&line.heading),
        "name" => text(&line.name),
        "marks" => text(&line.marks),
        "shape" => text(line.shape),
        "colour" => text(line.colour),
        _ => QVariant::default(),
    }
}

/// The properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Face {
    marked_row: i32,
    marked_text: String,
    empty_text: String,
    /// The event's window it was asked for in; empty for the calendar's own.
    owner: String,
}

/// The list without Qt.
#[derive(Debug, Default)]
struct TargetLogic {
    data: MailData,
    calendars: Vec<ListedCalendar>,
    /// The event, and the calendar it is in.
    event: Option<(Key, Option<CalendarId>)>,
    /// The look it is asked for in, when that one moves it: an event's own window, or the page beside a search. Else the calendar does.
    look: Option<u64>,
    lines: Vec<Line>,
    marked: Option<usize>,
    query: String,
}

impl TargetLogic {
    fn expect(&mut self, key: Key, calendar: Option<CalendarId>, look: Option<u64>) {
        self.look = look;
        self.event = Some((key, calendar));
        self.search("");
    }

    /// Those that take events, but for the one it is in: by account, and the best ones first while something is typed.
    fn search(&mut self, text: &str) {
        let query = text.trim();
        query.clone_into(&mut self.query);
        let from = self.event.as_ref().and_then(|(_, calendar)| *calendar);
        let takes = |one: &&ListedCalendar| one.rights.add && !one.is_going && Some(one.id) != from;
        let mut found: Vec<_> = self
            .calendars
            .iter()
            .filter(takes)
            .filter_map(|one| {
                let (score, marks) = find_in_name(query, &one.name)?;
                Some((score, one, utf16_marks(&one.name, &marks)))
            })
            .collect();
        found.sort_by_key(|(score, ..)| std::cmp::Reverse(*score));
        let mut before = None;
        let lines = found.into_iter().map(|(_, one, marks)| {
            let account = self.data.name(one.account);
            let is_new = before.replace(one.account) != Some(one.account);
            Line {
                calendar: one.id,
                heading: if is_new {
                    account.to_owned()
                } else {
                    String::new()
                },
                name: one.name.clone(),
                full: format!("{account} · {}", one.name),
                marks,
                shape: shape(one.look.shape),
                colour: one.look.colour(),
            }
        });
        self.lines = lines.collect();
        self.marked = (!self.lines.is_empty()).then_some(0);
    }

    fn move_mark(&mut self, step: i32) {
        let (Some(at), Some(last)) = (self.marked, self.lines.len().checked_sub(1)) else {
            return;
        };
        let step = isize::try_from(step).unwrap_or(0);
        self.marked = Some(at.saturating_add_signed(step).min(last));
    }

    fn face(&self) -> Face {
        let marked = self.marked.and_then(|at| self.lines.get(at));
        Face {
            marked_row: self
                .marked
                .and_then(|at| i32::try_from(at).ok())
                .unwrap_or(-1),
            marked_text: marked.map_or_else(String::new, |line| line.full.clone()),
            empty_text: if self.lines.is_empty() && !self.query.is_empty() {
                format!("No calendar matches “{}”.", self.query)
            } else {
                String::new()
            },
            owner: self
                .look
                .filter(|look| *look != QUICK)
                .map_or_else(String::new, name_of_window),
        }
    }

    /// The event, and where it goes.
    fn choose(&mut self, row: usize) -> Option<(Key, CalendarId, String)> {
        let line = self.lines.get(row)?;
        let (key, _) = self.event.take()?;
        Some((key, line.calendar, line.full.clone()))
    }
}

/// The Rust side of `CalendarTarget`.
pub struct CalendarTargetRust {
    marked_row: i32,
    marked_text: QString,
    empty_text: QString,
    owner: QString,
    rows: Vec<Line>,
    face: Face,
    logic: TargetLogic,
}

impl Default for CalendarTargetRust {
    fn default() -> Self {
        let logic = TargetLogic::default();
        let face = logic.face();
        Self {
            marked_row: face.marked_row,
            marked_text: QString::default(),
            empty_text: QString::default(),
            owner: QString::default(),
            rows: Vec::new(),
            face,
            logic,
        }
    }
}

list_model!(qobject::CalendarTarget, Line, ROLES, cell);

impl cxx_qt::Initialize for qobject::CalendarTarget {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_calendar_target(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "CalendarTarget created without an application context; it stays empty"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_) | Event::Calendar(CalendarEvent::Calendars(_))
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let told = thread.queue(move |target| {
                let logic = &mut target.rust_mut().logic;
                match event {
                    Event::Calendar(CalendarEvent::Calendars(listed)) => logic.calendars = listed,
                    event => {
                        logic.data.apply(&event);
                    }
                }
            });
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
    }
}

impl qobject::CalendarTarget {
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut TargetLogic)) {
        call(&mut self.as_mut().rust_mut().logic);
        let (lines, face) = (self.logic.lines.clone(), self.logic.face());
        self.as_mut().show_rows(lines);
        show_face!(self, face, {
            marked_text => marked_text_changed,
            empty_text => empty_text_changed,
            marked_row => marked_row_changed,
            owner => owner_changed,
        });
    }

    /// It opens for this event next, asked for in this look or in the calendar.
    pub(crate) fn expect(
        self: Pin<&mut Self>,
        key: Key,
        calendar: Option<CalendarId>,
        look: Option<u64>,
    ) {
        self.with(|logic| logic.expect(key, calendar, look));
    }

    fn open(self: Pin<&mut Self>) {
        self.with(|logic| logic.search(""));
    }

    fn search(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|logic| logic.search(&text));
    }

    fn move_mark(self: Pin<&mut Self>, step: i32) {
        self.with(|logic| logic.move_mark(step));
    }

    fn choose(mut self: Pin<&mut Self>, row: i32) {
        let row = usize::try_from(row).ok();
        let chosen = row.and_then(|row| self.as_mut().rust_mut().logic.choose(row));
        if let Some((key, to, name)) = chosen {
            match self.logic.look {
                Some(look) => hub::event_details(move |details| details.move_to(look, to, &name)),
                None => hub::calendar_view(move |view| view.move_to(key, to, &name)),
            }
            self.finished();
        }
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::AccountKind;
    use my_mail_core::calendar::{CalendarRights, EventId, Look, OccurrenceKey, Shape};

    use super::super::mail_data::tests::account;
    use super::*;

    const ALL: CalendarRights = CalendarRights {
        see_details: true,
        see_private: true,
        add: true,
        change: true,
        delete: true,
        rename: true,
        remove: true,
    };

    #[test]
    fn an_event_goes_to_another_calendar_that_takes_it() {
        let work = account(AccountKind::WorkOrSchool, "alex@example.com");
        let home = account(AccountKind::Personal, "alex@example.org");
        let look = Look {
            swatch: 0,
            shape: Shape::Square,
        };
        let mut last = 0;
        let mut one = |account: &my_mail_core::AccountSummary, name: &str, add| ListedCalendar {
            id: {
                last += 1;
                CalendarId::from_raw(last).expect("a calendar")
            },
            account: account.id,
            name: name.to_owned(),
            look,
            is_hidden: false,
            is_main: false,
            is_opened: false,
            colleague: None,
            is_closed: false,
            waits: false,
            is_going: false,
            offers: my_mail_core::calendar::Offers::default(),
            rights: CalendarRights { add, ..ALL },
        };
        let here = one(&work, "Calendar", true);
        let team = one(&work, "Team events", true);
        let mut logic = TargetLogic {
            calendars: vec![
                here.clone(),
                team.clone(),
                one(&work, "Holidays", false),
                one(&home, "Calendar", true),
            ],
            ..TargetLogic::default()
        };
        logic
            .data
            .apply(&Event::Accounts(vec![work.clone(), home.clone()]));
        let key = Key::Stored {
            event: EventId::from_raw(1).expect("an event"),
            occurrence: None::<OccurrenceKey>,
        };
        logic.expect(key.clone(), Some(here.id), None);
        assert_eq!(logic.face().owner, "");
        let shown = |logic: &TargetLogic| -> Vec<(bool, String)> {
            let lines = logic.lines.iter();
            lines
                .map(|line| (!line.heading.is_empty(), line.name.clone()))
                .collect()
        };
        assert_eq!(
            shown(&logic),
            [
                (true, "Team events".to_owned()),
                (true, "Calendar".to_owned())
            ]
        );
        logic.move_mark(1);
        logic.move_mark(1);
        assert_eq!(logic.face().marked_row, 1);
        logic.move_mark(-5);
        assert_eq!(logic.face().marked_row, 0);

        logic.search("eve");
        assert_eq!(shown(&logic), [(true, "Team events".to_owned())]);
        assert_eq!(logic.lines[0].marks, "5+3");
        logic.search("zz");
        let face = logic.face();
        assert_eq!(
            (face.marked_row, face.empty_text.as_str()),
            (-1, "No calendar matches “zz”.")
        );
        assert_eq!(logic.choose(0), None);

        logic.search("");
        let (chosen, to, name) = logic.choose(0).expect("it goes there");
        assert_eq!((chosen, to), (key.clone(), team.id));
        assert!(name.ends_with(" · Team events"), "{name}");
        assert_eq!(logic.choose(0), None, "once");

        // In an event's own window it is that one's, until the calendar asks again.
        logic.expect(key.clone(), Some(here.id), Some(2));
        assert_eq!(logic.face().owner, "event-2");
        // The page beside a search is in the calendar's own window.
        logic.expect(key.clone(), Some(here.id), Some(QUICK));
        assert_eq!(logic.face().owner, "");
        logic.expect(key, Some(here.id), None);
        assert_eq!(logic.face().owner, "");
    }
}
