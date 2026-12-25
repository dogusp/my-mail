//! `CalendarView`: the QML singleton list model of what the calendar draws (ARCHITECTURE §9.14). What it shows and asks is worked out
//! in `calendar_view.rs`; this object keeps the pieces Qt sees and changes them range by range, never all at once.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QStringList, QVariant, QVector,
};
use my_mail_core::calendar::{Act, By, CalendarChange, CalendarCommand, Key, Wall};
use my_mail_core::{CalendarId, Command, Day, Event, SettingChange, Timestamp};

use super::calendar_change_text::Doing;
use super::calendar_rows::{DayFace, Piece};
use super::calendar_search::qobject::CalendarSearch;
use super::calendar_view::editing::{Line, NewEvent};
use super::calendar_view::{Bar, BarAction, CalendarLogic, Effect, Face};
use super::event_desk::Opening;
use super::event_forms;
use super::event_windows;
use super::hub;
use super::list_rows::{Step, plan};
use super::sign_in::send;
use super::values::{FIRST_ROLE, ToQt, list, object, role_names, text};
use super::when::Calendar;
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
        include!("cxx-qt-lib/qstringlist.h");
        /// A list of texts.
        type QStringList = cxx_qt_lib::QStringList;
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
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, page_title, READ, NOTIFY)]
        #[qproperty(QString, page_note, READ, NOTIFY)]
        #[qproperty(QString, page_action, READ, NOTIFY)]
        #[qproperty(QString, view, READ, NOTIFY)]
        #[qproperty(QString, title_text, READ, NOTIFY)]
        #[qproperty(QString, week_text, READ, NOTIFY)]
        #[qproperty(QVariant, days, READ, NOTIFY)]
        #[qproperty(QStringList, weeks, READ, NOTIFY)]
        #[qproperty(QStringList, hours, READ, NOTIFY)]
        #[qproperty(bool, week_numbers, READ, NOTIFY)]
        #[qproperty(QStringList, second_hours, READ, NOTIFY)]
        #[qproperty(QString, zone_here, READ, NOTIFY)]
        #[qproperty(QString, zone_there, READ, NOTIFY)]
        #[qproperty(i32, work_from, READ, NOTIFY)]
        #[qproperty(i32, work_until, READ, NOTIFY)]
        #[qproperty(i32, hour_height, READ, NOTIFY)]
        #[qproperty(bool, can_grow, READ, NOTIFY)]
        #[qproperty(bool, can_shrink, READ, NOTIFY)]
        #[qproperty(i32, lanes, READ, NOTIFY)]
        #[qproperty(i32, now_day, READ, NOTIFY)]
        #[qproperty(i32, now_minute, READ, NOTIFY)]
        #[qproperty(QString, now_text, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(i32, current_row, READ, NOTIFY)]
        #[qproperty(i32, cursor_day, READ, NOTIFY)]
        #[qproperty(i32, cursor_from, READ, NOTIFY)]
        #[qproperty(i32, cursor_until, READ, NOTIFY)]
        #[qproperty(QString, cursor_spoken, READ, NOTIFY)]
        #[qproperty(QString, widest_time, READ, NOTIFY)]
        #[qproperty(bool, marks, READ, NOTIFY)]
        #[qproperty(QVariant, bars, READ, NOTIFY)]
        #[qproperty(bool, dragging, READ, NOTIFY)]
        #[qproperty(QString, drag_day_text, READ, NOTIFY)]
        #[qproperty(QString, drag_time_text, READ, NOTIFY)]
        #[qproperty(i32, edit_row, READ, NOTIFY)]
        #[qproperty(QString, edit_text, READ, NOTIFY)]
        #[qproperty(QString, edit_problem, READ, NOTIFY)]
        #[qproperty(QVariant, menu, READ, NOTIFY)]
        type CalendarView = super::CalendarViewRust;

        /// Somebody sees the calendar, or no longer does.
        #[qinvokable]
        fn set_shown(self: Pin<&mut CalendarView>, shown: bool);

        /// So many days have room, so many events beside each other in one, and so many lines in a day of a month.
        /// In a narrow month `lines` is how many marks have room before a "+2" of one digit.
        #[qinvokable]
        fn set_room(
            self: Pin<&mut CalendarView>,
            days: i32,
            columns: i32,
            lines: i32,
            narrow: bool,
        );

        /// `day`, `work-week`, `week`, `month` or `agenda`.
        #[qinvokable]
        fn show_view(self: Pin<&mut CalendarView>, view: &QString);

        /// What comes before (-1) or after (1).
        #[qinvokable]
        fn go(self: Pin<&mut CalendarView>, step: i32);

        /// A `week` or a `month` on or back, in any view.
        #[qinvokable]
        fn go_by(self: Pin<&mut CalendarView>, what: &QString, step: i32);

        /// Today.
        #[qinvokable]
        fn go_today(self: Pin<&mut CalendarView>);

        /// Taller (1) or lower (-1) hours.
        #[qinvokable]
        fn taller_hours(self: Pin<&mut CalendarView>, step: i32);

        /// Whether the numbers of the weeks are shown.
        #[qinvokable]
        fn set_week_numbers(self: &CalendarView, on: bool);

        /// The next stop of the keys; `screen` is how many minutes of the day are on it.
        #[qinvokable]
        #[cxx_name = "move"]
        fn move_keys(self: Pin<&mut CalendarView>, direction: &QString, screen: i32);

        /// Makes the free time that is chosen longer (1) or shorter (-1).
        #[qinvokable]
        fn stretch(self: Pin<&mut CalendarView>, step: i32);

        /// A press on a piece.
        #[qinvokable]
        fn open(self: Pin<&mut CalendarView>, row: i32);

        /// `Enter`.
        #[qinvokable]
        fn open_chosen(self: Pin<&mut CalendarView>);

        /// The pointer was pressed at a free time.
        #[qinvokable]
        fn press_time(self: Pin<&mut CalendarView>, day: i32, minute: i32);

        /// It is held, and is there now.
        #[qinvokable]
        fn pull_time(self: Pin<&mut CalendarView>, day: i32, minute: i32);

        /// It was let go.
        #[qinvokable]
        fn release_time(self: Pin<&mut CalendarView>);

        /// The press was taken away.
        #[qinvokable]
        fn let_go_time(self: Pin<&mut CalendarView>);

        /// A click on the free room of a day of a month.
        #[qinvokable]
        fn press_day(self: Pin<&mut CalendarView>, day: i32);

        /// A day of a month is chosen, and nothing opens.
        #[qinvokable]
        fn choose_day(self: Pin<&mut CalendarView>, day: i32);

        /// A click on its number.
        #[qinvokable]
        fn open_day(self: Pin<&mut CalendarView>, day: i32);

        /// The button of the page.
        #[qinvokable]
        fn page_acted(self: Pin<&mut CalendarView>);

        /// A button of a bar.
        #[qinvokable]
        fn bar_acted(self: Pin<&mut CalendarView>, bar: &QString, action: &QString);

        /// What stands in a row.
        #[qinvokable]
        fn piece_at(self: &CalendarView, row: i32) -> QString;

        /// Where it begins, in minutes.
        #[qinvokable]
        fn top_at(self: &CalendarView, row: i32) -> i32;

        /// Where it ends.
        #[qinvokable]
        fn bottom_at(self: &CalendarView, row: i32) -> i32;

        /// `Ctrl+N`: a new event at the time that is chosen, or at the next full hour.
        #[qinvokable]
        fn new_event(self: Pin<&mut CalendarView>);

        /// `Ctrl+Shift+Q`: the form of a meeting at that time, which begins in its people.
        #[qinvokable]
        fn new_meeting(self: Pin<&mut CalendarView>);

        /// A double click on an event, and `Ctrl+O`.
        #[qinvokable]
        fn open_window(self: Pin<&mut CalendarView>, row: i32);

        /// A letter or a digit begins an event; false for every other key.
        #[qinvokable]
        fn type_title(self: Pin<&mut CalendarView>, text: &QString) -> bool;

        /// The title of the chosen event is typed over it.
        #[qinvokable]
        fn rename(self: Pin<&mut CalendarView>);

        /// This is its title now.
        #[qinvokable]
        fn accept_title(self: Pin<&mut CalendarView>, text: &QString);

        /// It stays as it was.
        #[qinvokable]
        fn cancel_title(self: Pin<&mut CalendarView>);

        /// `Delete`.
        #[qinvokable]
        fn delete_chosen(self: Pin<&mut CalendarView>);

        /// "Move to a calendar…".
        #[qinvokable]
        fn move_to_calendar(self: Pin<&mut CalendarView>);

        /// Fills `menu` for a piece, or for the free time that is chosen with -1.
        #[qinvokable]
        fn open_menu(self: Pin<&mut CalendarView>, row: i32);

        /// A line of it was chosen.
        #[qinvokable]
        fn run_menu(self: Pin<&mut CalendarView>, id: &QString);

        /// The pointer takes an event, or its lower edge, at a time of a day.
        #[qinvokable]
        fn grab(self: Pin<&mut CalendarView>, row: i32, day: i32, minute: i32, at_end: bool);

        /// It is there now; `fine` in steps of five minutes.
        #[qinvokable]
        fn drag_to(self: Pin<&mut CalendarView>, day: i32, minute: i32, fine: bool);

        /// What is held is put down where it is.
        #[qinvokable]
        #[cxx_name = "drop"]
        fn drop_held(self: Pin<&mut CalendarView>);

        /// It goes back to its place.
        #[qinvokable]
        fn put_back(self: Pin<&mut CalendarView>);

        /// It is put down on a calendar of the left pane.
        #[qinvokable]
        fn drop_on_calendar(self: Pin<&mut CalendarView>, id: &QString);

        /// A key moves the chosen event: `earlier`, `later`, `day-before` or `day-after`.
        #[qinvokable]
        fn nudge(self: Pin<&mut CalendarView>, what: &QString);

        /// The quick look at the event of this piece.
        #[qsignal]
        fn look_requested(self: Pin<&mut CalendarView>, row: i32);

        /// The calendars the chosen event can go to.
        #[qsignal]
        fn target_requested(self: Pin<&mut CalendarView>);

        /// The panel of a new event, beside this piece.
        #[qsignal]
        fn quick_requested(self: Pin<&mut CalendarView>, row: i32);

        /// The keys came to another place.
        #[qsignal]
        fn key_moved(self: Pin<&mut CalendarView>);

        /// Scroll the hours to `minute`.
        #[qsignal]
        fn reveal_requested(self: Pin<&mut CalendarView>, minute: i32, at_third: bool);

        /// The list of a day opens at this piece, or in the middle for -1.
        #[qsignal]
        fn day_list_requested(self: Pin<&mut CalendarView>, row: i32);

        /// "Add a calendar account".
        #[qsignal]
        fn account_wanted(self: Pin<&mut CalendarView>);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut CalendarView>, text: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut CalendarView>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut CalendarView>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut CalendarView>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut CalendarView>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut CalendarView>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &CalendarView, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &CalendarView, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &CalendarView) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &CalendarView, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for CalendarView {}
    impl cxx_qt::Initialize for CalendarView {}
}

/// The roles of a piece, by their QML names.
pub(super) const ROLES: [&str; 30] = [
    "piece",
    "eventKey",
    "week",
    "day",
    "days",
    "lane",
    "topMinute",
    "bottomMinute",
    "from",
    "until",
    "column",
    "wide",
    "columns",
    "crowded",
    "fromEarlier",
    "goesOn",
    "title",
    "timeText",
    "rangeText",
    "placeText",
    "shape",
    "colour",
    "meaning",
    "over",
    "signs",
    "current",
    "moreText",
    "spokenName",
    "held",
    "movable",
];

pub(super) fn cell(piece: &Piece, role: &str) -> QVariant {
    let count = |number: usize| QVariant::from(&qt_index(number));
    let number = |number: u16| QVariant::from(&i32::from(number));
    let is = |yes: bool| QVariant::from(&yes);
    match role {
        "piece" => text(piece.kind),
        "eventKey" => text(&piece.event),
        "week" => count(piece.week),
        "day" => count(piece.day),
        "days" => count(piece.days),
        "lane" => count(piece.lane),
        "topMinute" => number(piece.top),
        "bottomMinute" => number(piece.bottom),
        "from" => number(piece.from),
        "until" => number(piece.until),
        "column" => count(piece.column),
        "wide" => number(piece.wide.into()),
        "columns" => number(piece.columns.into()),
        "crowded" => is(piece.crowded),
        "fromEarlier" => is(piece.from_earlier),
        "goesOn" => is(piece.goes_on),
        "title" => text(&piece.title),
        "timeText" => text(&piece.time),
        "rangeText" => text(&piece.range),
        "placeText" => text(&piece.place),
        "shape" => text(piece.shape),
        "colour" => text(piece.colour),
        "meaning" => text(piece.meaning),
        "over" => is(piece.over),
        "signs" => text(&piece.signs),
        "current" => is(piece.current),
        "moreText" => text(&piece.more),
        "spokenName" => text(&piece.spoken),
        "held" => text(piece.held),
        "movable" => text(piece.movable),
        _ => QVariant::default(),
    }
}

pub(super) fn qt_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

fn days_value(days: &[DayFace]) -> QVariant {
    list(days.iter().map(|day| {
        let (from, until, words) = day.clock.unwrap_or_default();
        object([
            ("key", text(&day.key)),
            ("number", text(&day.number)),
            ("label", text(&day.label)),
            ("weekday", text(day.weekday)),
            ("today", QVariant::from(&day.today)),
            ("work", QVariant::from(&day.work)),
            ("outside", QVariant::from(&day.outside)),
            ("spoken", text(&day.spoken)),
            ("clockFrom", QVariant::from(&i32::from(from))),
            ("clockUntil", QVariant::from(&i32::from(until))),
            ("clockText", text(words)),
        ])
    }))
}

fn bars_value(bars: &[Bar]) -> QVariant {
    list(bars.iter().map(|bar| {
        let actions = bar.actions.iter().map(|action| {
            object([
                ("id", text(action.id())),
                ("text", text(action.text())),
                ("kind", text(action.kind())),
                ("opens", QVariant::from(&(*action == BarAction::ShowWhich))),
            ])
        });
        object([
            ("id", text(&bar.id)),
            ("icon", text(bar.icon)),
            ("text", text(&bar.text)),
            ("actions", list(actions)),
        ])
    }))
}

/// The lines of a menu, as `Menu` draws them.
pub(super) fn menu_value(lines: &[Line]) -> QVariant {
    list(lines.iter().map(|line| {
        menu_line(
            line.id,
            line.text,
            "",
            line.keys,
            line.group,
            line.destructive,
        )
    }))
}

/// A line of a menu, with words under it or none.
pub(super) fn menu_line(
    id: &str,
    words: &str,
    below: &str,
    keys: &str,
    group: &str,
    destructive: bool,
) -> QVariant {
    object([
        ("command", text(id)),
        ("text", text(words)),
        ("below", text(below)),
        ("keys", text(keys)),
        ("icon", text("")),
        ("destructive", QVariant::from(&destructive)),
        ("group", text(group)),
        ("available", QVariant::from(&true)),
    ])
}

/// The Rust side of `CalendarView`.
#[allow(clippy::struct_excessive_bools)] // The QML properties.
pub struct CalendarViewRust {
    state: QString,
    page_title: QString,
    page_note: QString,
    page_action: QString,
    view: QString,
    title_text: QString,
    week_text: QString,
    days: QVariant,
    weeks: QStringList,
    hours: QStringList,
    week_numbers: bool,
    second_hours: QStringList,
    zone_here: QString,
    zone_there: QString,
    work_from: i32,
    work_until: i32,
    hour_height: i32,
    can_grow: bool,
    can_shrink: bool,
    lanes: i32,
    now_day: i32,
    now_minute: i32,
    now_text: QString,
    empty_text: QString,
    current_row: i32,
    cursor_day: i32,
    cursor_from: i32,
    cursor_until: i32,
    cursor_spoken: QString,
    widest_time: QString,
    marks: bool,
    bars: QVariant,
    dragging: bool,
    drag_day_text: QString,
    drag_time_text: QString,
    edit_row: i32,
    edit_text: QString,
    edit_problem: QString,
    menu: QVariant,
    /// The pieces as Qt knows them.
    rows: Vec<Piece>,
    face: Face,
    logic: CalendarLogic,
}

impl Default for CalendarViewRust {
    fn default() -> Self {
        let logic = CalendarLogic::default();
        let face = logic.face(&Calendar::system(Timestamp::now()), &Wall::system());
        Self {
            state: QString::from(face.state),
            page_title: QString::default(),
            page_note: QString::default(),
            page_action: QString::default(),
            view: QString::from(face.view),
            title_text: QString::default(),
            week_text: QString::default(),
            days: days_value(&[]),
            weeks: QStringList::default(),
            hours: face.hours.to_qt(),
            week_numbers: false,
            second_hours: QStringList::default(),
            zone_here: QString::default(),
            zone_there: QString::default(),
            work_from: face.work.0,
            work_until: face.work.1,
            hour_height: face.hour_height,
            can_grow: face.can_grow,
            can_shrink: face.can_shrink,
            lanes: 0,
            now_day: -1,
            now_minute: 0,
            now_text: QString::default(),
            empty_text: QString::default(),
            current_row: -1,
            cursor_day: -1,
            cursor_from: 0,
            cursor_until: 0,
            cursor_spoken: QString::default(),
            widest_time: QString::from(face.widest_time),
            marks: false,
            bars: bars_value(&[]),
            dragging: false,
            drag_day_text: QString::default(),
            drag_time_text: QString::default(),
            edit_row: -1,
            edit_text: QString::default(),
            edit_problem: QString::default(),
            menu: menu_value(&[]),
            rows: Vec::new(),
            face,
            logic,
        }
    }
}

impl cxx_qt::Initialize for qobject::CalendarView {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_calendar_view(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("CalendarView created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !CalendarLogic::wants(event) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let shown = thread.queue(move |view| {
                view.with(|logic, calendar, wall| {
                    logic.apply(&event, calendar, wall);
                });
            });
            match shown {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        // What was left at the last end may have been said before this was there.
        send(Command::Calendar(CalendarCommand::TellAfter));
    }
}

/// Copies the parts of the face that changed into their properties, and only then tells of them, so that nobody sees half of a change.
macro_rules! show {
    ($view:ident, $before:ident, $next:ident, { $($field:ident of $of:ident => $changed:ident = $value:expr),+ $(,)? }) => {{
        let mut told = Vec::<fn(Pin<&mut Self>)>::new();
        $(
            if $before.$of != $next.$of {
                $view.as_mut().rust_mut().$field = $value;
                told.push(|view| view.$changed());
            }
        )+
        for tell in told {
            tell($view.as_mut());
        }
    }};
}

/// Shows an event the user came to from outside of the calendar: the card, or a reminder.
pub(crate) fn show_event(key: Key, day: Option<Day>) {
    match (key, day) {
        (Key::Old(event), _) => {
            hub::calendar_view(qobject::CalendarView::show_agenda);
            hub::agenda(move |agenda| agenda.open_at(&event));
        }
        (key, Some(day)) => hub::calendar_view(move |view| view.show_chosen(key, day)),
        (_, None) => hub::calendar_view(qobject::CalendarView::show_agenda),
    }
    hub::run_command("show-calendar");
}

impl qobject::CalendarView {
    /// Lets the view logic do something, then shows what came of it.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut CalendarLogic, &Calendar, &Wall)) {
        let (calendar, wall) = (Calendar::system(Timestamp::now()), Wall::system());
        call(&mut self.as_mut().rust_mut().logic, &calendar, &wall);
        self.show(&calendar, &wall);
    }

    fn act(self: Pin<&mut Self>, call: impl FnOnce(&mut CalendarLogic)) {
        self.with(|logic, _, _| call(logic));
    }

    /// The pieces, then the properties, and last what is asked for, so that whoever hears of it sees everything in place.
    fn show(mut self: Pin<&mut Self>, calendar: &Calendar, wall: &Wall) {
        let steps = plan(&self.rows, self.logic.pieces(), |piece| piece.key.clone());
        for step in steps {
            self.as_mut().replay(step);
        }
        debug_assert_eq!(self.rows, self.logic.pieces(), "Qt sees the view's pieces");
        let current = self.logic.current().map_or(-1, qt_index);
        if self.current_row != current {
            self.as_mut().rust_mut().current_row = current;
            self.as_mut().current_row_changed();
        }
        self.as_mut().show_face(calendar, wall);
        let effects = self.as_mut().rust_mut().logic.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(Command::Calendar(command)),
                Effect::KeyMoved => self.as_mut().key_moved(),
                Effect::Reveal(minute, at_third) => {
                    // The hours may be on their way to the screen: they hear of it when they are there.
                    let reveal = self
                        .qt_thread()
                        .queue(move |view| view.reveal_requested(minute, at_third));
                    if reveal.is_err() {
                        tracing::debug!("the calendar is going away; nothing is revealed");
                    }
                }
                Effect::Announce(words) => self.as_mut().announcement(QString::from(&words)),
                Effect::ListDay(day, at_piece) => {
                    hub::calendar_day(move |list| list.expect(day));
                    let row = if at_piece { self.current_row } else { -1 };
                    self.as_mut().day_list_requested(row);
                }
                // What was written and not sent is written on.
                Effect::Look(Key::Draft(draft), _) => event_forms::open(Opening::Resume(draft)),
                Effect::Look(key, row) => {
                    hub::event_details(move |details| details.look(key));
                    self.as_mut().look_requested(row);
                }
                Effect::Window(key) => event_windows::open(key),
                Effect::Act(act, about) => {
                    hub::calendar_question(move |question| question.ask(act, about));
                }
                Effect::Quick(time, typed) => {
                    hub::quick_event(move |quick| quick.begin(time, &typed));
                }
                Effect::Form(how) => event_forms::open(how),
                Effect::ChooseCalendar(key, calendar) => {
                    hub::calendar_target(move |target| target.expect(key, calendar, None));
                    self.as_mut().target_requested();
                }
                Effect::Tell(notice) => hub::tell(notice),
                Effect::ShowWhat(id) => hub::calendar_question(move |question| {
                    question.with(|logic| logic.show_since(id));
                }),
                Effect::SignIn(account) => hub::sign_in_again(account),
                Effect::AddAccount => self.as_mut().account_wanted(),
            }
        }
    }

    /// Copies the words and numbers into the properties and tells of those that changed, the state last.
    fn show_face(mut self: Pin<&mut Self>, calendar: &Calendar, wall: &Wall) {
        let next = self.logic.face(calendar, wall);
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before == next {
            return;
        }
        let now = next.now.clone().unwrap_or((-1, 0, String::new()));
        let cursor = next.cursor.unwrap_or((-1, 0, 0));
        show!(self, before, next, {
            days of days => days_changed = days_value(&next.days),
            weeks of weeks => weeks_changed = next.weeks.to_qt(),
            week_numbers of week_numbers => week_numbers_changed = next.week_numbers,
            hours of hours => hours_changed = next.hours.to_qt(),
            second_hours of second_hours => second_hours_changed = next.second_hours.to_qt(),
            zone_here of zone_here => zone_here_changed = QString::from(&next.zone_here),
            zone_there of zone_there => zone_there_changed = QString::from(&next.zone_there),
            work_from of work => work_from_changed = next.work.0,
            work_until of work => work_until_changed = next.work.1,
            hour_height of hour_height => hour_height_changed = next.hour_height,
            can_grow of can_grow => can_grow_changed = next.can_grow,
            can_shrink of can_shrink => can_shrink_changed = next.can_shrink,
            lanes of lanes => lanes_changed = next.lanes,
            now_minute of now => now_minute_changed = now.1,
            now_text of now => now_text_changed = QString::from(&now.2),
            now_day of now => now_day_changed = now.0,
            empty_text of empty => empty_text_changed = QString::from(next.empty),
            cursor_from of cursor => cursor_from_changed = cursor.1,
            cursor_until of cursor => cursor_until_changed = cursor.2,
            cursor_spoken of cursor_spoken => cursor_spoken_changed = QString::from(&next.cursor_spoken),
            cursor_day of cursor => cursor_day_changed = cursor.0,
            widest_time of widest_time => widest_time_changed = QString::from(next.widest_time),
            marks of marks => marks_changed = next.marks,
            bars of bars => bars_changed = bars_value(&next.bars),
            drag_day_text of edit => drag_day_text_changed = QString::from(&next.edit.day),
            drag_time_text of edit => drag_time_text_changed = QString::from(&next.edit.time),
            dragging of edit => dragging_changed = next.edit.dragging,
            edit_text of edit => edit_text_changed = QString::from(&next.edit.text),
            edit_problem of edit => edit_problem_changed = QString::from(next.edit.problem),
            edit_row of edit => edit_row_changed = next.edit.row.map_or(-1, qt_index),
            title_text of title => title_text_changed = QString::from(&next.title),
            week_text of week => week_text_changed = QString::from(&next.week),
            page_title of page_title => page_title_changed = QString::from(next.page_title),
            page_note of page_note => page_note_changed = QString::from(&next.page_note),
            page_action of page_action => page_action_changed = QString::from(next.page_action),
            view of view => view_changed = QString::from(next.view),
            state of state => state_changed = QString::from(next.state),
        });
        tracing::debug!(
            state = next.state,
            view = next.view,
            pieces = self.rows.len(),
            "calendar shown"
        );
    }

    /// Makes one step, with Qt's notifications around it.
    fn replay(mut self: Pin<&mut Self>, step: Step<Piece>) {
        let root = QModelIndex::default();
        // SAFETY: each begin call is paired with its end call right after the rows change; a step's range is not empty and is in the
        // rows (tested).
        unsafe {
            match step {
                Step::Remove { first, count } => {
                    let last = qt_index(first + count - 1);
                    self.as_mut()
                        .begin_remove_rows(&root, qt_index(first), last);
                    self.as_mut().rust_mut().rows.drain(first..first + count);
                    self.end_remove_rows();
                }
                Step::Insert { first, rows } => {
                    let last = qt_index(first + rows.len() - 1);
                    self.as_mut()
                        .begin_insert_rows(&root, qt_index(first), last);
                    self.as_mut().rust_mut().rows.splice(first..first, rows);
                    self.end_insert_rows();
                }
                Step::Change { at, row } => {
                    self.as_mut().rust_mut().rows[at] = row;
                    let at = self.index(qt_index(at), 0, &root);
                    self.data_changed(&at, &at, &QVector::default());
                }
            }
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row())
            .ok()
            .and_then(|row| self.rows.get(row));
        let role = usize::try_from(role - FIRST_ROLE)
            .ok()
            .and_then(|role| ROLES.get(role));
        match (row, role) {
            (Some(piece), Some(role)) => cell(piece, role),
            _ => QVariant::default(),
        }
    }

    #[allow(clippy::unused_self, reason = "Qt calls it on the object")]
    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        role_names(&ROLES)
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            qt_index(self.rows.len())
        }
    }

    fn piece(&self, row: i32) -> Option<&Piece> {
        self.rows.get(usize::try_from(row).ok()?)
    }

    /// A minute went by: the clock's conventions or its time zone may be others now.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        self.with(CalendarLogic::lay_out);
    }

    /// Goes elsewhere in the calendar: what was searched for gives way to it (DESIGN §3.30).
    fn leave_for(self: Pin<&mut Self>, call: impl FnOnce(&mut CalendarLogic)) {
        hub::calendar_search(CalendarSearch::close);
        self.act(call);
    }

    /// Another day was named, or the list of a day leads to it.
    pub(crate) fn go_to(self: Pin<&mut Self>, day: Day) {
        self.leave_for(|logic| logic.go_to(day));
    }

    pub(crate) fn show_day(self: Pin<&mut Self>, day: Day) {
        self.leave_for(|logic| logic.show_day(day));
    }

    /// The card leads to the agenda.
    pub(crate) fn show_agenda(self: Pin<&mut Self>) {
        self.leave_for(|logic| logic.show_view("agenda"));
    }

    /// Shows an event on its day, chosen.
    fn show_chosen(self: Pin<&mut Self>, key: Key, day: Day) {
        self.leave_for(move |logic| logic.show_chosen(key, day));
    }

    /// The list of a day was closed.
    pub(crate) fn list_closed() {
        send(Command::Calendar(CalendarCommand::ListDay { day: None }));
    }

    fn set_shown(self: Pin<&mut Self>, shown: bool) {
        self.act(|logic| logic.set_shown(shown));
        if !shown {
            hub::calendar_search(CalendarSearch::close);
        }
        hub::status(move |status| status.show_calendar(shown));
        hub::agenda(move |agenda| agenda.calendar_open(shown));
    }

    fn set_room(self: Pin<&mut Self>, days: i32, columns: i32, lines: i32, narrow: bool) {
        self.with(|logic, calendar, wall| {
            logic.set_room(days, columns, lines, narrow);
            logic.lay_out(calendar, wall);
        });
    }

    fn show_view(self: Pin<&mut Self>, view: &QString) {
        let view = view.to_string();
        self.leave_for(|logic| logic.show_view(&view));
    }

    fn go(self: Pin<&mut Self>, step: i32) {
        self.leave_for(|logic| logic.go(step, By::View));
    }

    fn go_by(self: Pin<&mut Self>, what: &QString, step: i32) {
        let by = if what.to_string() == "month" {
            By::Month
        } else {
            By::Week
        };
        self.leave_for(|logic| logic.go(step, by));
    }

    fn go_today(self: Pin<&mut Self>) {
        self.leave_for(CalendarLogic::go_today);
    }

    fn taller_hours(self: Pin<&mut Self>, step: i32) {
        self.act(|logic| {
            logic.taller(step);
        });
    }

    /// The core shows the view anew with them.
    fn set_week_numbers(&self, on: bool) {
        hub::change_setting(SettingChange::Calendar(CalendarChange::WeekNumbers(on)));
    }

    fn move_keys(self: Pin<&mut Self>, direction: &QString, screen: i32) {
        let direction = direction.to_string();
        self.act(|logic| logic.press(&direction, screen));
    }

    fn stretch(self: Pin<&mut Self>, step: i32) {
        self.with(|logic, calendar, wall| logic.stretch(step, calendar, wall));
    }

    fn open(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.act(|logic| logic.open(row));
        }
    }

    fn open_chosen(self: Pin<&mut Self>) {
        self.with(CalendarLogic::open_chosen);
    }

    fn press_time(self: Pin<&mut Self>, day: i32, minute: i32) {
        self.act(|logic| logic.press_time(day, minute));
    }

    fn pull_time(self: Pin<&mut Self>, _day: i32, minute: i32) {
        self.act(|logic| logic.pull_time(minute));
    }

    fn release_time(self: Pin<&mut Self>) {
        self.with(CalendarLogic::release_time);
    }

    fn let_go_time(self: Pin<&mut Self>) {
        self.act(CalendarLogic::let_go_time);
    }

    /// Does something that shows in the pieces.
    fn edit(self: Pin<&mut Self>, call: impl FnOnce(&mut CalendarLogic, &Calendar, &Wall)) {
        self.with(|logic, calendar, wall| {
            call(logic, calendar, wall);
            logic.lay_out(calendar, wall);
        });
    }

    fn type_title(mut self: Pin<&mut Self>, text: &QString) -> bool {
        let text = text.to_string();
        let mut begins = false;
        self.as_mut()
            .with(|logic, calendar, wall| begins = logic.type_title(&text, calendar, wall));
        begins
    }

    fn rename(self: Pin<&mut Self>) {
        self.edit(|logic, _, _| logic.rename(None));
    }

    fn accept_title(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.edit(|logic, _, wall| logic.accept_title(&text, wall));
    }

    fn cancel_title(self: Pin<&mut Self>) {
        self.edit(|logic, _, _| logic.cancel_title());
    }

    fn delete_chosen(self: Pin<&mut Self>) {
        self.with(|logic, _, wall| logic.delete(None, wall));
    }

    /// Something the quick look decided about an event.
    pub(crate) fn perform(self: Pin<&mut Self>, key: &Key, act: Act, doing: Doing) {
        self.with(|logic, _, wall| logic.perform(key, act, doing, wall));
    }

    fn move_to_calendar(self: Pin<&mut Self>) {
        self.act(|logic| logic.choose_calendar(None));
    }

    /// The calendar an event goes to was chosen.
    pub(crate) fn move_to(self: Pin<&mut Self>, key: Key, to: CalendarId, name: &str) {
        self.edit(|logic, _, wall| logic.move_to(to, name, Some(key), wall));
    }

    fn open_menu(mut self: Pin<&mut Self>, row: i32) {
        let mut lines = Vec::new();
        self.as_mut()
            .act(|logic| lines = logic.menu(usize::try_from(row).ok()));
        self.as_mut().rust_mut().menu = menu_value(&lines);
        self.menu_changed();
    }

    fn run_menu(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.edit(|logic, calendar, wall| logic.run_menu(&id, calendar, wall));
    }

    fn grab(self: Pin<&mut Self>, row: i32, day: i32, minute: i32, at_end: bool) {
        self.edit(|logic, _, _| logic.grab(row, day, minute, at_end));
    }

    fn drag_to(self: Pin<&mut Self>, day: i32, minute: i32, fine: bool) {
        self.edit(|logic, _, _| logic.drag_to(day, minute, fine));
    }

    fn drop_held(self: Pin<&mut Self>) {
        self.edit(CalendarLogic::drop_held);
    }

    pub(crate) fn put_back(self: Pin<&mut Self>) {
        self.edit(|logic, _, _| logic.put_back());
    }

    pub(crate) fn landed(self: Pin<&mut Self>) {
        self.edit(|logic, _, _| logic.landed());
    }

    fn drop_on_calendar(self: Pin<&mut Self>, id: &QString) {
        let to = id.to_string().parse().ok().and_then(CalendarId::from_raw);
        if let Some(to) = to {
            self.edit(|logic, _, wall| logic.move_held_to(to, wall));
        } else {
            self.put_back();
        }
    }

    fn nudge(self: Pin<&mut Self>, what: &QString) {
        let what = what.to_string();
        self.edit(|logic, calendar, wall| logic.nudge(&what, calendar, wall));
    }

    /// The panel has a new event, which stands in the grid; `begins` when it was just opened.
    pub(crate) fn set_new(mut self: Pin<&mut Self>, new: Option<NewEvent>, begins: bool) {
        self.as_mut().edit(|logic, _, _| logic.set_new(new));
        if begins {
            let row = self.logic.new_piece().map_or(-1, qt_index);
            self.quick_requested(row);
        }
    }

    fn open_window(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.act(|logic| logic.open_window(row));
        }
    }

    fn new_event(self: Pin<&mut Self>) {
        self.with(|logic, calendar, wall| logic.begin_new("", None, calendar, wall));
    }

    fn new_meeting(self: Pin<&mut Self>) {
        self.with(CalendarLogic::new_meeting);
    }

    fn press_day(self: Pin<&mut Self>, day: i32) {
        self.act(|logic| logic.press_day(day));
    }

    fn choose_day(self: Pin<&mut Self>, day: i32) {
        self.act(|logic| logic.choose_day(day));
    }

    fn open_day(self: Pin<&mut Self>, day: i32) {
        self.act(|logic| logic.open_day(day));
    }

    fn page_acted(self: Pin<&mut Self>) {
        self.act(CalendarLogic::page_acted);
    }

    /// The button of a bar. Its menu is there when this returns.
    fn bar_acted(mut self: Pin<&mut Self>, bar: &QString, action: &QString) {
        let (bar, action) = (bar.to_string(), action.to_string());
        let mut lines = None;
        self.as_mut()
            .with(|logic, _, wall| lines = logic.bar_acted(&bar, &action, wall));
        if let Some(lines) = lines {
            let lines = lines
                .iter()
                .map(|(id, title)| menu_line(id, title, "", "", "1", false));
            self.as_mut().rust_mut().menu = list(lines);
            self.menu_changed();
        }
    }

    fn piece_at(&self, row: i32) -> QString {
        QString::from(self.piece(row).map_or("", |piece| piece.kind))
    }

    fn top_at(&self, row: i32) -> i32 {
        self.piece(row).map_or(0, |piece| piece.top.into())
    }

    fn bottom_at(&self, row: i32) -> i32 {
        self.piece(row).map_or(0, |piece| piece.bottom.into())
    }
}
