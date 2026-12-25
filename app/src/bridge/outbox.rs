//! `Outbox`: the QML singleton list model of the messages that wait to go out, and of the chosen one
//! (ARCHITECTURE §9.7). What it shows and does is worked out in `outbox_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QStringList, QVariant};
use my_mail_core::writing::{DraftId, TypedPassphrase, WritingCommand, WritingEvent};
use my_mail_core::{Command, Event, Timestamp, TypedPassword};

use super::compose::run;
use super::hub;
use super::keys::qobject::KeyPage;
use super::outbox_view::{Effect, Face, OutboxView, Row};
use super::reading::key_help;
use super::row_steps::{FIRST_ROLE, qt_index, replay, role_names, steps};
use super::sign_in::send;
use super::values::{show_face, text};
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
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qvector.h");
        /// A list of role numbers.
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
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
        #[qproperty(i32, current_row, READ, NOTIFY)]
        #[qproperty(QString, count_text, READ, NOTIFY)]
        #[qproperty(QString, kind, READ, NOTIFY)]
        #[qproperty(QString, subject, READ, NOTIFY)]
        #[qproperty(QString, sender, READ, NOTIFY)]
        #[qproperty(QString, address, READ, NOTIFY)]
        #[qproperty(QString, initials, READ, NOTIFY)]
        #[qproperty(QString, recipients, READ, NOTIFY)]
        #[qproperty(QString, body_text, READ, NOTIFY)]
        #[qproperty(QString, problem_title, READ, NOTIFY)]
        #[qproperty(QString, problem_text, READ, NOTIFY)]
        #[qproperty(f64, progress, READ, NOTIFY)]
        #[qproperty(bool, can_edit, READ, NOTIFY)]
        #[qproperty(bool, has_primary, READ, NOTIFY)]
        #[qproperty(QStringList, actions, READ, NOTIFY)]
        #[qproperty(QStringList, action_texts, READ, NOTIFY)]
        #[qproperty(bool, asks_passphrase, READ, NOTIFY)]
        #[qproperty(bool, unlocking, READ, NOTIFY)]
        #[qproperty(QString, passphrase_piece, READ, NOTIFY)]
        #[qproperty(QString, passphrase_problem, READ, NOTIFY)]
        #[qproperty(bool, shown, READ, NOTIFY)]
        type Outbox = super::OutboxRust;

        /// Shows the outbox in the list's place.
        #[qinvokable]
        fn open(self: &Outbox);

        /// Chooses a message.
        #[qinvokable]
        fn select_row(self: Pin<&mut Outbox>, row: i32);

        /// Chooses a message and, where there is no reading pane, opens it in the list's place.
        #[qinvokable]
        fn open_row(self: Pin<&mut Outbox>, row: i32);

        /// Does something about the chosen message.
        #[qinvokable]
        fn act(self: Pin<&mut Outbox>, action: &QString);

        /// The passphrase of our key, for the chosen message; `kept` until my-mail closes.
        #[qinvokable]
        fn unlock(self: Pin<&mut Outbox>, passphrase: &QString, kept: bool);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut Outbox>, text: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Outbox>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Outbox>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Outbox>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Outbox>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Outbox>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Outbox, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Outbox, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Outbox) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Outbox, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Outbox {}
    impl cxx_qt::Initialize for Outbox {}
}

const ROLES: [&str; 8] = [
    "section",
    "person",
    "initials",
    "subject",
    "time",
    "kind",
    "stateText",
    "spokenName",
];

/// The Rust side of `Outbox`.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a property QML reads"
)]
pub struct OutboxRust {
    current_row: i32,
    count_text: QString,
    kind: QString,
    subject: QString,
    sender: QString,
    address: QString,
    initials: QString,
    recipients: QString,
    body_text: QString,
    problem_title: QString,
    problem_text: QString,
    progress: f64,
    can_edit: bool,
    has_primary: bool,
    actions: QStringList,
    action_texts: QStringList,
    asks_passphrase: bool,
    unlocking: bool,
    passphrase_piece: QString,
    passphrase_problem: QString,
    shown: bool,
    rows: Vec<Row>,
    face: Face,
    view: OutboxView,
}

impl Default for OutboxRust {
    fn default() -> Self {
        Self {
            current_row: -1,
            progress: -1.0,
            can_edit: false,
            has_primary: false,
            count_text: QString::default(),
            kind: QString::default(),
            subject: QString::default(),
            sender: QString::default(),
            address: QString::default(),
            initials: QString::default(),
            recipients: QString::default(),
            body_text: QString::default(),
            problem_title: QString::default(),
            problem_text: QString::default(),
            actions: QStringList::default(),
            action_texts: QStringList::default(),
            asks_passphrase: false,
            unlocking: false,
            passphrase_piece: QString::default(),
            passphrase_problem: QString::default(),
            shown: false,
            rows: Vec::new(),
            face: Face::default(),
            view: OutboxView::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::Outbox {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_outbox(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Outbox created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::Writing(
                        WritingEvent::Outbox(_)
                            | WritingEvent::OutboxText { .. }
                            | WritingEvent::UnlockedToSend { .. }
                    )
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |outbox| outbox.heard(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        send(Command::Writing(WritingCommand::QueryOutbox));
    }
}

impl qobject::Outbox {
    /// Lets the view logic do something, then shows what came of it.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut OutboxView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.as_mut().refresh();
        // The last one went: there is nothing to look at here any more.
        if self.shown && self.view.is_empty() {
            hub::close_outbox();
        }
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(Command::Writing(command)),
                Effect::Edit(draft) => run(|desk| desk.take_back(draft)),
                Effect::Deleted(draft) => run(|desk| desk.delete_unsent(draft)),
                Effect::SignIn(account) => hub::sign_in_again(account),
                Effect::BringIn => hub::keys(KeyPage::bring_in),
                Effect::KeySettings => key_help("settings", String::new(), String::new()),
                Effect::Counts(all, needing) => hub::outbox_counts(all, needing),
                Effect::Announce(words) => self.as_mut().announcement(QString::from(&words)),
            }
        }
    }

    /// The core says what waits now. When the message that is open in the list's place has gone out, one is
    /// back in the list: another one does not open by itself.
    fn heard(mut self: Pin<&mut Self>, event: &Event) {
        let before = self.view.current_draft();
        self.as_mut().with(|view| view.apply(event));
        if self.shown && before.is_some() && self.view.current_draft() != before {
            hub::outbox_message_gone();
        }
    }

    /// The next message, or the one before.
    pub(crate) fn step(self: Pin<&mut Self>, step: isize) {
        self.with(|view| view.step(step));
    }

    fn open(&self) {
        hub::open_outbox(None);
    }

    /// The outbox stands in the list's place, or leaves it.
    pub(crate) fn set_shown(mut self: Pin<&mut Self>, shown: bool, draft: Option<DraftId>) {
        if shown {
            self.as_mut().with(|view| view.opened(draft));
        }
        if self.shown != shown {
            tracing::debug!(shown, rows = self.rows.len(), "outbox on screen");
            self.as_mut().rust_mut().shown = shown;
            self.shown_changed();
        }
    }

    /// Writes everything again: a state changed, or the day did.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        let (rows, face) = (self.view.rows(&calendar), self.view.face(&calendar));
        let steps = steps(&self.rows, &rows, |row| row.draft);
        if !steps.is_empty() {
            tracing::debug!(
                rows = rows.len(),
                states = ?rows.iter().map(|row| row.kind).collect::<Vec<_>>(),
                "outbox shown"
            );
        }
        replay!(self, steps);
        show_face!(self, face, {
            count_text => count_text_changed,
            kind => kind_changed,
            subject => subject_changed,
            sender => sender_changed,
            address => address_changed,
            initials => initials_changed,
            recipients => recipients_changed,
            body_text => body_text_changed,
            problem_title => problem_title_changed,
            problem_text => problem_text_changed,
            progress => progress_changed,
            can_edit => can_edit_changed,
            has_primary => has_primary_changed,
            action_texts => action_texts_changed,
            actions => actions_changed,
            asks_passphrase => asks_passphrase_changed,
            unlocking => unlocking_changed,
            passphrase_piece => passphrase_piece_changed,
            passphrase_problem => passphrase_problem_changed,
            current_row => current_row_changed,
        });
    }

    fn select_row(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view| view.select(row));
        }
    }

    fn open_row(self: Pin<&mut Self>, row: i32) {
        self.select_row(row);
        hub::open_in_place();
    }

    fn act(self: Pin<&mut Self>, action: &QString) {
        let action = action.to_string();
        self.with(|view| view.act(&action));
    }

    fn unlock(self: Pin<&mut Self>, passphrase: &QString, kept: bool) {
        let words = TypedPassword::new(passphrase.to_string());
        if !words.is_empty() {
            self.with(|view| view.unlock(TypedPassphrase::new(words, kept)));
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        let Some(row) = row.and_then(|row| self.rows.get(row)) else {
            return QVariant::default();
        };
        match role - FIRST_ROLE {
            0 => text(row.section),
            1 => text(&row.person),
            2 => text(&row.initials),
            3 => text(&row.subject),
            4 => text(&row.time),
            5 => text(row.kind),
            6 => text(&row.state_text),
            7 => text(&row.spoken_name),
            _ => QVariant::default(),
        }
    }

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
}
