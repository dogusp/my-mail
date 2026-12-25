//! `Rules`: the QML singleton list model of Settings → Rules (ARCHITECTURE §9.13, DESIGN §3.42), and the way of
//! every change to a rule. What it shows and does is worked out in `rules_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QVariant};
use my_mail_core::{Command, Event, RulesCommand};

use super::hub;
use super::rules_view::{Effect, Face, Line, RulesView};
use super::sign_in::send;
use super::values::{ToQt, list_model, show_face, text};
use crate::context;
use crate::dispatch::{Delivery, Once};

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
        include!("cxx-qt-lib/qvector.h");
        /// A list of role numbers.
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QStringList, account_titles, READ, NOTIFY)]
        #[qproperty(i32, account, READ, NOTIFY)]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, page_title, READ, NOTIFY)]
        #[qproperty(QString, page_note, READ, NOTIFY)]
        #[qproperty(QString, server, READ, NOTIFY)]
        #[qproperty(bool, can_add, READ, NOTIFY)]
        #[qproperty(QString, notice_kind, READ, NOTIFY)]
        #[qproperty(QString, notice, READ, NOTIFY)]
        #[qproperty(QString, foot, READ, NOTIFY)]
        #[qproperty(QString, off_note, READ, NOTIFY)]
        type Rules = super::RulesRust;

        /// The page is seen: its rules are read.
        #[qinvokable]
        fn open(self: Pin<&mut Rules>);

        /// It is not seen any more.
        #[qinvokable]
        fn close(self: Pin<&mut Rules>);

        /// Shows the rules of the account at `index`.
        #[qinvokable]
        fn select_account(self: Pin<&mut Rules>, index: i32);

        /// "New rule…".
        #[qinvokable]
        fn new_rule(self: Pin<&mut Rules>);

        /// Opens the editor with the rule in `row`.
        #[qinvokable]
        fn edit(self: Pin<&mut Rules>, row: i32);

        /// Switches the rule in `row` on or off.
        #[qinvokable]
        fn set_on(self: Pin<&mut Rules>, row: i32, on: bool);

        /// Moves the rule in `from` to `to`, as far as it can go.
        #[qinvokable]
        fn move_rule(self: Pin<&mut Rules>, from: i32, to: i32);

        /// Runs the rule in `row` on the messages in the Inbox.
        #[qinvokable]
        fn run_now(self: Pin<&mut Rules>, row: i32);

        /// Deletes the rule in `row`; the toast has Undo.
        #[qinvokable]
        fn remove(self: Pin<&mut Rules>, row: i32);

        /// The bar's "Try again".
        #[qinvokable]
        fn try_again(self: Pin<&mut Rules>);

        /// The bar's "Edit": the rule the server did not take.
        #[qinvokable]
        fn edit_refused(self: Pin<&mut Rules>);

        /// The question before the first change at Microsoft was answered.
        #[qinvokable]
        fn answer(self: Pin<&mut Rules>, change: bool);

        /// The first change of an account at Microsoft waits for an answer.
        #[qsignal]
        fn warning_asked(self: Pin<&mut Rules>);

        /// Something for screen readers to say.
        #[qsignal]
        fn announcement(self: Pin<&mut Rules>, text: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Rules>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Rules>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Rules>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Rules>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Rules>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Rules, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Rules, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Rules) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Rules, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Rules {}
    impl cxx_qt::Initialize for Rules {}
}

const ROLES: [&str; 13] = [
    "title",
    "line",
    "problem",
    "spokenText",
    "isOn",
    "isLocked",
    "canSwitch",
    "canMove",
    "canMoveUp",
    "canMoveDown",
    "canEdit",
    "canRun",
    "canDelete",
];

/// The Rust side of `Rules`.
pub struct RulesRust {
    account_titles: QStringList,
    account: i32,
    state: QString,
    page_title: QString,
    page_note: QString,
    server: QString,
    can_add: bool,
    notice_kind: QString,
    notice: QString,
    foot: QString,
    off_note: QString,
    rows: Vec<Line>,
    face: Face,
    /// How many rules, how many of them on, how many locked, as the log was last told.
    shown: (usize, usize, usize),
    view: RulesView,
}

impl Default for RulesRust {
    fn default() -> Self {
        let view = RulesView::default();
        let face = view.face();
        Self {
            account_titles: face.account_titles.to_qt(),
            account: face.account.to_qt(),
            state: face.state.to_qt(),
            page_title: face.page_title.to_qt(),
            page_note: face.page_note.to_qt(),
            server: face.server.to_qt(),
            can_add: face.can_add.to_qt(),
            notice_kind: face.notice_kind.to_qt(),
            notice: face.notice.to_qt(),
            foot: face.foot.to_qt(),
            off_note: face.off_note.to_qt(),
            rows: Vec::new(),
            face,
            shown: (0, 0, 0),
            view,
        }
    }
}

fn cell(row: &Line, role: &str) -> QVariant {
    match role {
        "title" => text(&row.title),
        "line" => text(&row.sentence),
        "problem" => text(&row.problem),
        "spokenText" => text(&row.spoken),
        "isOn" => QVariant::from(&row.is_on),
        "isLocked" => QVariant::from(&row.is_locked),
        "canSwitch" => QVariant::from(&row.can_switch),
        "canMove" => QVariant::from(&row.can_move),
        "canMoveUp" => QVariant::from(&row.can_move_up),
        "canMoveDown" => QVariant::from(&row.can_move_down),
        "canEdit" => QVariant::from(&row.can_edit),
        "canRun" => QVariant::from(&row.can_run),
        _ => QVariant::from(&row.can_delete),
    }
}

list_model!(qobject::Rules, Line, ROLES, cell);

impl cxx_qt::Initialize for qobject::Rules {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_rules(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Rules created without an application context; it stays empty");
            return;
        };
        let sink = Box::new(move |event: &Event| {
            if !matches!(event, Event::Accounts(_) | Event::Mail(_) | Event::Rules(_)) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |rules| rules.told(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        });
        // With what the servers answered before this was there.
        context.dispatcher.attach_for(Once::Rules, sink);
        send(Command::QueryAccounts);
    }
}

impl qobject::Rules {
    fn told(self: Pin<&mut Self>, event: &Event) {
        self.with(|view| view.apply(event).unwrap_or_default());
    }

    /// Lets the view do something, shows what came of it, and does what it wants done.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut RulesView) -> Vec<Effect>) {
        let effects = call(&mut self.as_mut().rust_mut().view);
        let rows = self.view.lines();
        self.as_mut().show_rows(rows);
        let next = self.view.face();
        let on = self.rows.iter().filter(|row| row.is_on).count();
        let locked = self.rows.iter().filter(|row| row.is_locked).count();
        let shown = (self.rows.len(), on, locked);
        if (self.shown, self.face.state, self.face.notice_kind)
            != (shown, next.state, next.notice_kind)
        {
            self.as_mut().rust_mut().shown = shown;
            tracing::debug!(
                state = next.state,
                rules = self.rows.len(),
                on,
                locked,
                notice = next.notice_kind,
                "rules shown"
            );
        }
        show_face!(self, next, {
            account_titles => account_titles_changed,
            account => account_changed,
            state => state_changed,
            page_title => page_title_changed,
            page_note => page_note_changed,
            server => server_changed,
            can_add => can_add_changed,
            notice_kind => notice_kind_changed,
            notice => notice_changed,
            foot => foot_changed,
            off_note => off_note_changed,
        });
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::Announce(text) => self.as_mut().announcement(QString::from(&text)),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::Progress(notice, begins) => hub::tell_progress(notice, begins),
                Effect::ProgressOver => hub::progress_over(),
                Effect::AskWarning => self.as_mut().warning_asked(),
                Effect::NotSent => {
                    hub::rule_editor(super::rule_editor::qobject::RuleEditor::not_sent);
                }
                Effect::Edit(account, id, rule) => {
                    hub::rule_editor(move |editor| editor.edit(account, id, &rule));
                }
            }
        }
    }

    /// A change from the editor: the first one at Microsoft is asked about here.
    pub(crate) fn change(self: Pin<&mut Self>, command: RulesCommand) {
        self.with(|view| view.change(command));
    }

    fn open(self: Pin<&mut Self>) {
        self.with(RulesView::open);
    }

    fn close(self: Pin<&mut Self>) {
        self.with(RulesView::close);
    }

    fn select_account(self: Pin<&mut Self>, index: i32) {
        self.with(|view| view.select_account(index));
    }

    fn new_rule(self: Pin<&mut Self>) {
        if let Some(account) = self.view.account().filter(|_| self.face.can_add) {
            hub::rule_editor(move |editor| editor.start(account));
        }
    }

    fn edit(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.edit(row));
    }

    fn set_on(self: Pin<&mut Self>, row: i32, on: bool) {
        self.with(|view| view.switch(row, on));
    }

    fn move_rule(self: Pin<&mut Self>, from: i32, to: i32) {
        self.with(|view| view.move_row(from, to));
    }

    fn run_now(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.run_now(row));
    }

    fn remove(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.delete(row));
    }

    fn try_again(self: Pin<&mut Self>) {
        self.with(RulesView::try_again);
    }

    fn edit_refused(self: Pin<&mut Self>) {
        self.with(|view| view.edit_refused());
    }

    fn answer(self: Pin<&mut Self>, change: bool) {
        self.with(|view| view.answer(change));
    }
}
