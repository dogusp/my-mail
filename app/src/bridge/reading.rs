//! `Reading`: the QML singleton list model of the reading pane, one row for each message shown
//! (ARCHITECTURE §9.5). What it shows and asks is worked out in `reading_view.rs`; this object keeps
//! the rows Qt sees and changes them range by range, never all at once.

use core::pin::Pin;
use std::cell::Cell;
use std::rc::Rc;

use cxx::UniquePtr;
use cxx_qt::casting::Upcast;
use cxx_qt::{CxxQtType, QObject, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QObjectMutPtr, QString, QStringList,
    QVariant, QVector,
};
use my_mail_core::{
    ActionCommand, Command, Event, InvitationAnswer, MailAction, MailCommand, MailEvent, MarkRead,
    MessageId, PaneId, ReadingCommand, Timestamp,
};

use super::acting;
use super::desktop::ffi::copy_to_clipboard;
use super::desktop::parent_window;
use super::hub;
use super::reading_part::qobject::{QAbstractListModel, ReadingPart, new_reading_part};
use super::reading_view::{
    Edit, Effect, Face, Gist, PARTS, ReadingView, Row, Selection, edits, gist,
};
use super::sign_in::send;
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
        /// A list of strings.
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
        #[qproperty(QString, folder_text, READ, NOTIFY)]
        #[qproperty(QString, count_text, READ, NOTIFY)]
        #[qproperty(QString, order_text, READ, NOTIFY)]
        #[qproperty(QString, missing_text, READ, NOTIFY)]
        #[qproperty(QString, subject, READ, NOTIFY)]
        #[qproperty(bool, unread, READ, NOTIFY)]
        #[qproperty(bool, flagged, READ, NOTIFY)]
        #[qproperty(f64, zoom, READ, NOTIFY)]
        #[qproperty(QStringList, allowed_senders, READ, NOTIFY)]
        type Reading = super::ReadingRust;

        /// Folds or unfolds a message of a conversation.
        #[qinvokable]
        fn set_open(self: Pin<&mut Reading>, row: i32, open: bool);

        /// Unfolds messages in place of the line that stands for them.
        #[qinvokable]
        fn show_more(self: Pin<&mut Reading>, row: i32);

        /// Turns a long conversation round: the oldest at the top, or the newest again.
        #[qinvokable]
        fn turn_round(self: Pin<&mut Reading>);

        /// Asks for the body again.
        #[qinvokable]
        fn try_again(self: Pin<&mut Reading>, row: i32);

        /// Loads the remote pictures of this message, this once.
        #[qinvokable]
        fn show_pictures(self: Pin<&mut Reading>, row: i32);

        /// Loads those of its sender from now on.
        #[qinvokable]
        fn always_show_pictures(self: Pin<&mut Reading>, row: i32);

        /// Takes a sender off `allowedSenders`.
        #[qinvokable]
        fn block_pictures(self: Pin<&mut Reading>, index: i32);

        /// Puts the address of a row of Details on the clipboard.
        #[qinvokable]
        fn copy_address(self: Pin<&mut Reading>, row: i32, person: i32);

        /// Puts the technical text of an error on the clipboard.
        #[qinvokable]
        fn copy_error_details(self: Pin<&mut Reading>, row: i32);

        /// Opens a file in the user's application for it.
        #[qinvokable]
        fn open_attachment(self: Pin<&mut Reading>, row: i32, attachment: i32);

        /// Saves a file where the user chooses.
        #[qinvokable]
        fn save_attachment(self: Pin<&mut Reading>, row: i32, attachment: i32);

        /// Saves all files of a message in a folder the user chooses.
        #[qinvokable]
        fn save_all_attachments(self: Pin<&mut Reading>, row: i32);

        /// Does again what failed.
        #[qinvokable]
        fn try_attachment_again(self: Pin<&mut Reading>, row: i32, attachment: i32);

        /// `accepted`, `tentative` or `declined`.
        #[qinvokable]
        fn answer_invitation(self: Pin<&mut Reading>, row: i32, answer: &QString);

        /// Takes a cancelled meeting out of the calendar.
        #[qinvokable]
        fn remove_from_calendar(self: Pin<&mut Reading>, row: i32);

        /// Opens a link of the message, or asks first.
        #[qinvokable]
        fn open_link(self: Pin<&mut Reading>, row: i32, url: &QString);

        /// The link under the pointer or the keyboard; empty when there is none.
        #[qinvokable]
        fn point_at_link(self: Pin<&mut Reading>, url: &QString);

        /// Bring `row` on screen; -1: something else is shown, from its top.
        #[qsignal]
        fn reveal_requested(self: Pin<&mut Reading>, row: i32);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut Reading>, text: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Reading>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Reading>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Reading>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Reading>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Reading>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Reading, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        /// Deletes the object once nothing of the current call needs it.
        #[inherit]
        #[cxx_name = "deleteLater"]
        fn delete_later(self: Pin<&mut Reading>);
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Reading, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Reading) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Reading, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Reading {}
    impl cxx_qt::Initialize for Reading {}

    #[namespace = "rust::cxxqtlib1"]
    unsafe extern "C++" {
        include!("cxx-qt-lib/common.h");

        #[cxx_name = "make_unique"]
        fn new_reading() -> UniquePtr<Reading>;
    }
}

/// The roles, from `Qt::UserRole` (256) on, with their QML names.
const ROLES: [&str; 25] = [
    "moreText",
    "heading",
    "open",
    "unread",
    "sender",
    "address",
    "initials",
    "summary",
    "time",
    "preview",
    "spokenName",
    "nameMismatch",
    "picturesBlocked",
    "picturesFrom",
    "bodyState",
    "bodyText",
    "page",
    "paper",
    "errorReason",
    "errorDetails",
    // The lists, in the order of `Row::parts`.
    "people",
    "invitation",
    "attachments",
    "quotes",
    "links",
];
const FIRST_ROLE: i32 = 256;

/// A row as Qt knows it, with the models of the lists in it.
struct Held {
    row: Rc<Row>,
    parts: [UniquePtr<ReadingPart>; 5],
}

impl Held {
    fn new(row: Rc<Row>) -> Self {
        let mut at = 0;
        let parts = PARTS.map(|roles| {
            let mut part = new_reading_part();
            if let Some(mut model) = part.as_mut() {
                model.as_mut().set_roles(roles);
                model.update(row.parts[at].clone());
            }
            at += 1;
            part
        });
        Self { row, parts }
    }

    fn change(&mut self, row: Rc<Row>) {
        for (part, rows) in self.parts.iter_mut().zip(&row.parts) {
            if let Some(model) = part.as_mut() {
                model.update(rows.clone());
            }
        }
        self.row = row;
    }

    /// The model of a list, for QML.
    fn part(&self, at: usize) -> QVariant {
        let Some(model) = self.parts.get(at).and_then(UniquePtr::as_ref) else {
            return QVariant::default();
        };
        let base: *const QAbstractListModel = Upcast::<QAbstractListModel>::upcast(model);
        // SAFETY: `QObject` is the only base of `QAbstractItemModel`, and that of
        // `QAbstractListModel`, so all of them are at the same address. The object lives as long as
        // its row, and is deleted by Qt's event loop after the row went (`retire`): Qt's own guards
        // clear what still points at it. QML never owns what a model's role gives it.
        let object = unsafe { QObjectMutPtr::from_raw(base.cast_mut().cast::<QObject>()) };
        QVariant::from(&object)
    }

    /// The row is gone. Its models go when the delegates that show them have.
    fn retire(self) {
        for part in self.parts {
            let part = part.into_raw();
            // SAFETY: the pointer comes from the `UniquePtr` that owned it; Qt deletes it.
            if let Some(part) = unsafe { part.as_mut() } {
                unsafe { Pin::new_unchecked(part) }.delete_later();
            }
        }
    }
}

thread_local! {
    /// What the next `Reading` is for: it is made without arguments, as QML makes the reading pane's.
    static WINDOW: Cell<Option<(PaneId, MessageId)>> = const { Cell::new(None) };
}

/// The `Reading` of a window of its own, which shows this message and nothing else.
pub(crate) fn window_reading(pane: PaneId, message: MessageId) -> UniquePtr<qobject::Reading> {
    WINDOW.set(Some((pane, message)));
    let reading = qobject::new_reading();
    WINDOW.set(None);
    reading
}

/// The window of this `Reading` goes: Qt deletes both when nothing of the current call needs them.
pub(crate) fn retire(reading: UniquePtr<qobject::Reading>) {
    // SAFETY: the pointer comes from the `UniquePtr` that owned it; Qt deletes it.
    if let Some(reading) = unsafe { reading.into_raw().as_mut() } {
        unsafe { Pin::new_unchecked(reading) }.delete_later();
    }
}

/// The Rust side of `Reading`.
pub struct ReadingRust {
    /// The message of the window it is for; none in the reading pane.
    window: Option<MessageId>,
    state: QString,
    folder_text: QString,
    count_text: QString,
    order_text: QString,
    missing_text: QString,
    subject: QString,
    unread: bool,
    flagged: bool,
    zoom: f64,
    allowed_senders: QStringList,
    /// The rows as Qt knows them.
    rows: Vec<Held>,
    face: Face,
    /// What the log was told last.
    gist: Gist,
    view: ReadingView,
}

impl Default for ReadingRust {
    fn default() -> Self {
        let window = WINDOW.get();
        let view = window.map_or_else(ReadingView::default, |(pane, message)| {
            ReadingView::of_window(pane, message)
        });
        let face = view.face();
        Self {
            window: window.map(|(_, message)| message),
            state: QString::from(face.state),
            folder_text: QString::default(),
            count_text: QString::default(),
            order_text: QString::default(),
            missing_text: QString::default(),
            subject: QString::default(),
            unread: false,
            flagged: false,
            zoom: zoom(),
            allowed_senders: QStringList::default(),
            rows: Vec::new(),
            face,
            gist: Gist::default(),
            view,
        }
    }
}

/// How large bodies are drawn, 1 for their own size.
fn zoom() -> f64 {
    f64::from(hub::settings().body_zoom) / 100.0
}

impl cxx_qt::Initialize for qobject::Reading {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        let in_window = self.window.is_some();
        if in_window {
            hub::attach_window_reading(thread.clone());
        } else {
            hub::attach_reading(thread.clone());
        }
        let Some(context) = context::get() else {
            tracing::error!("Reading created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Reading(_) | Event::FileChosen { .. } | Event::Mail(MailEvent::Sync(_))
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let shown = thread.queue(move |reading| {
                reading.with(|view| match event {
                    Event::Reading(event) => view.apply(event),
                    Event::FileChosen { request, chosen } => view.chosen(request, chosen),
                    Event::Mail(MailEvent::Sync(sync)) => {
                        view.synced(sync.account, &sync.status.activity);
                    }
                    _ => {}
                });
            });
            match shown {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        if in_window {
            self.show();
        } else {
            self.select(hub::selection());
        }
    }
}

/// Marks a message as read because it was, if the user wants that.
fn mark_read(message: MessageId) {
    if hub::settings().mark_read != MarkRead::Never {
        send(Command::Mail(MailCommand::Do(ActionCommand::Act {
            selection: my_mail_core::Selection::Messages(vec![message]),
            action: MailAction::Read(true),
        })));
    }
}

fn qt_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

impl qobject::Reading {
    /// Lets the view logic do something, then shows what came of it.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut ReadingView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.show();
    }

    /// The same for a call about a row (or a place in another list); a negative one is nothing.
    fn with_row(self: Pin<&mut Self>, row: i32, call: impl FnOnce(&mut ReadingView, usize)) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view| call(view, row));
        }
    }

    /// Shows what the view logic has now: the rows, the properties, and last what it asks for, so
    /// that whoever hears of it sees everything in place.
    fn show(mut self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        let next = self.view.rows(&calendar);
        let before: Vec<Rc<Row>> = self.rows.iter().map(|held| Rc::clone(&held.row)).collect();
        for edit in edits(&before, &next) {
            self.as_mut().replay(edit);
        }
        debug_assert!(
            self.rows.iter().map(|held| &held.row).eq(next.iter()),
            "Qt sees the view's rows"
        );
        self.as_mut().show_face();
        self.tell_commands();
        let gist = gist(&next);
        if gist != self.gist {
            tracing::debug!(
                state = self.face.state,
                pane = gist.pane,
                messages = gist.messages,
                open = gist.open,
                body = gist.body,
                pictures_blocked = gist.pictures_blocked,
                answer = gist.answer,
                files = gist.files,
                "message shown"
            );
            self.as_mut().rust_mut().gist = gist;
        }
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => {
                    if let Command::Reading(ReadingCommand::Open { pane, .. }) = &command {
                        tracing::debug!(pane = pane.0, "message opening");
                    }
                    send(command);
                }
                Effect::Reveal => self.as_mut().reveal_requested(-1),
                Effect::Seen(message) => mark_read(message),
                Effect::Announce(text) => self.as_mut().announcement(QString::from(&text)),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::Copy(text) => copy_to_clipboard(&QString::from(&text)),
            }
        }
    }

    /// Makes one edit, with Qt's notifications around it.
    fn replay(mut self: Pin<&mut Self>, edit: Edit) {
        let root = QModelIndex::default();
        match edit {
            Edit::Remove { at, count } => {
                let last = qt_index(at + count - 1);
                // SAFETY: an edit's range is not empty and is in the rows (tested); exactly those
                // rows go between the two calls.
                let gone: Vec<Held> = unsafe {
                    self.as_mut().begin_remove_rows(&root, qt_index(at), last);
                    let gone = self
                        .as_mut()
                        .rust_mut()
                        .rows
                        .drain(at..at + count)
                        .collect();
                    self.as_mut().end_remove_rows();
                    gone
                };
                gone.into_iter().for_each(Held::retire);
            }
            Edit::Insert { at, rows } => {
                let held: Vec<Held> = rows.into_iter().map(Held::new).collect();
                let last = qt_index(at + held.len() - 1);
                // SAFETY: as above, for the rows that come.
                unsafe {
                    self.as_mut().begin_insert_rows(&root, qt_index(at), last);
                    self.as_mut().rust_mut().rows.splice(at..at, held);
                    self.end_insert_rows();
                }
            }
            Edit::Change { at, row } => {
                self.as_mut().rust_mut().rows[at].change(row);
                let index = self.index(qt_index(at), 0, &root);
                self.data_changed(&index, &index, &QVector::default());
            }
        }
    }

    /// Copies the view's words into the properties and notifies those that changed; the state last,
    /// so that what a view shows for it is there already.
    fn show_face(mut self: Pin<&mut Self>) {
        let next = self.view.face();
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        macro_rules! text {
            ($field:ident, $notify:ident) => {
                if before.$field != next.$field {
                    self.as_mut().rust_mut().$field = QString::from(&*next.$field);
                    self.as_mut().$notify();
                }
            };
        }
        text!(folder_text, folder_text_changed);
        text!(count_text, count_text_changed);
        text!(order_text, order_text_changed);
        text!(missing_text, missing_text_changed);
        text!(subject, subject_changed);
        if before.unread != next.unread {
            self.as_mut().rust_mut().unread = next.unread;
            self.as_mut().unread_changed();
        }
        if before.flagged != next.flagged {
            self.as_mut().rust_mut().flagged = next.flagged;
            self.as_mut().flagged_changed();
        }
        if before.allowed_senders != next.allowed_senders {
            let mut names = QStringList::default();
            for name in &next.allowed_senders {
                names.append(QString::from(name));
            }
            self.as_mut().rust_mut().allowed_senders = names;
            self.as_mut().allowed_senders_changed();
        }
        text!(state, state_changed);
    }

    /// The list has something else selected.
    pub(crate) fn select(self: Pin<&mut Self>, selection: Selection) {
        self.with(|view| view.select(selection));
    }

    /// What the open folder holds.
    pub(crate) fn show_folder(self: Pin<&mut Self>, counts: String) {
        self.with(|view| view.set_folder_text(counts));
    }

    /// A minute went by: "Today" may be another day.
    pub(crate) fn minute(self: Pin<&mut Self>) {
        self.show();
    }

    /// Another window came to the front: commands act on what that shows.
    pub(crate) fn front_changed(self: Pin<&mut Self>) {
        self.tell_commands();
    }

    /// Whether commands act on what this shows.
    pub(crate) fn is_front(&self) -> bool {
        hub::front() == self.window
    }

    /// The settings changed.
    pub(crate) fn refresh_settings(mut self: Pin<&mut Self>) {
        let zoom = zoom();
        if (self.zoom - zoom).abs() > f64::EPSILON {
            self.as_mut().rust_mut().zoom = zoom;
            self.zoom_changed();
        }
    }

    fn set_open(self: Pin<&mut Self>, row: i32, open: bool) {
        self.with_row(row, |view, row| view.set_open(row, open));
    }

    fn show_more(self: Pin<&mut Self>, row: i32) {
        self.with_row(row, ReadingView::show_more);
    }

    fn turn_round(self: Pin<&mut Self>) {
        self.with(ReadingView::turn_round);
    }

    fn try_again(self: Pin<&mut Self>, row: i32) {
        self.with_row(row, ReadingView::try_again);
    }

    fn show_pictures(self: Pin<&mut Self>, row: i32) {
        self.with_row(row, ReadingView::show_pictures);
    }

    fn always_show_pictures(self: Pin<&mut Self>, row: i32) {
        self.with_row(row, ReadingView::always_show_pictures);
    }

    fn block_pictures(self: Pin<&mut Self>, index: i32) {
        self.with_row(index, ReadingView::block_pictures);
    }

    fn copy_address(self: Pin<&mut Self>, row: i32, person: i32) {
        if let Ok(person) = usize::try_from(person) {
            self.with_row(row, |view, row| view.copy_address(row, person));
        }
    }

    fn copy_error_details(self: Pin<&mut Self>, row: i32) {
        self.with_row(row, ReadingView::copy_error_details);
    }

    fn open_attachment(self: Pin<&mut Self>, row: i32, attachment: i32) {
        if let Ok(file) = usize::try_from(attachment) {
            self.with_row(row, |view, row| {
                view.open_attachment(row, file, parent_window());
            });
        }
    }

    fn save_attachment(self: Pin<&mut Self>, row: i32, attachment: i32) {
        if let Ok(file) = usize::try_from(attachment) {
            self.with_row(row, |view, row| {
                view.save_attachment(row, file, parent_window());
            });
        }
    }

    fn save_all_attachments(self: Pin<&mut Self>, row: i32) {
        self.with_row(row, |view, row| view.save_all(row, parent_window()));
    }

    fn try_attachment_again(self: Pin<&mut Self>, row: i32, attachment: i32) {
        if let Ok(file) = usize::try_from(attachment) {
            self.with_row(row, |view, row| {
                view.try_attachment_again(row, file, parent_window());
            });
        }
    }

    /// Answers the invitation shown, from the palette.
    pub(crate) fn answer_shown(self: Pin<&mut Self>, answer: InvitationAnswer) {
        let answer = match answer {
            InvitationAnswer::Accepted => "accepted",
            InvitationAnswer::Tentative => "tentative",
            InvitationAnswer::Declined => "declined",
        };
        self.with(|view| {
            if let Some(row) = view.invitation_row() {
                view.answer_invitation(row, answer);
            }
        });
    }

    /// "Block pictures from…", of everybody shown.
    pub(crate) fn block_all_pictures(self: Pin<&mut Self>) {
        self.with(ReadingView::block_all_pictures);
    }

    /// What the commands go by: whether an invitation can be answered, whose pictures load, and
    /// which message a reply is to.
    fn tell_commands(&self) {
        if hub::front() != self.window {
            return;
        }
        let invitation = self.view.invitation_row().is_some();
        let senders = &self.face.allowed_senders;
        let changed = acting::with(|acting| {
            let mut changed = acting.invitation != invitation || acting.allowed_senders != *senders;
            let newest = self.view.to_answer();
            changed |= std::mem::replace(&mut acting.newest, newest.clone()) != newest;
            acting.invitation = invitation;
            acting.allowed_senders.clone_from(senders);
            changed
        });
        if changed {
            hub::acting_changed();
        }
    }

    fn answer_invitation(self: Pin<&mut Self>, row: i32, answer: &QString) {
        let answer = answer.to_string();
        self.with_row(row, |view, row| view.answer_invitation(row, &answer));
    }

    fn remove_from_calendar(self: Pin<&mut Self>, row: i32) {
        self.with_row(row, ReadingView::remove_from_calendar);
    }

    fn open_link(self: Pin<&mut Self>, row: i32, url: &QString) {
        let url = url.to_string();
        self.with_row(row, |view, row| view.open_link(row, url, parent_window()));
    }

    fn point_at_link(self: Pin<&mut Self>, url: &QString) {
        let url = super::reading_text::clean(&url.to_string());
        hub::status(move |status| status.point_at(&url));
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let held = usize::try_from(index.row())
            .ok()
            .and_then(|at| self.rows.get(at));
        let Some(held) = held else {
            return QVariant::default();
        };
        let row = &held.row;
        let text = |text: &str| QVariant::from(&QString::from(text));
        match role - FIRST_ROLE {
            0 => text(&row.more),
            1 => text(&row.heading),
            2 => QVariant::from(&row.open),
            3 => QVariant::from(&row.unread),
            4 => text(&row.sender),
            5 => text(&row.address),
            6 => text(&row.initials),
            7 => text(&row.summary),
            8 => text(&row.time),
            9 => text(&row.preview),
            10 => text(&row.spoken_name),
            11 => QVariant::from(&row.name_mismatch),
            12 => QVariant::from(&row.pictures_blocked),
            13 => text(&row.pictures_from),
            14 => text(row.body_state),
            15 => text(&row.body_text),
            16 => text(&row.page),
            17 => QVariant::from(&row.paper),
            18 => text(&row.error_reason),
            19 => text(&row.error_details),
            part => {
                usize::try_from(part - 20).map_or_else(|_| QVariant::default(), |at| held.part(at))
            }
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (offset, name) in (0..).zip(ROLES) {
            roles.insert(FIRST_ROLE + offset, QByteArray::from(name));
        }
        roles
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            qt_index(self.rows.len())
        }
    }
}
