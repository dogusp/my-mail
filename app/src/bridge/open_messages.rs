//! `OpenMessages`: the QML singleton list model of the messages with a window of their own (ARCHITECTURE
//! §9.13), one row for each. What is open and which is in front is kept in `open_messages_view.rs`.
//!
//! A window shows its message through a `Reading` of its own. Commands, menus and pickers are those of
//! the main window: they act on the message of the window in front, as they do on a search result.

use core::pin::Pin;

use cxx::UniquePtr;
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::writing::ComposeId;
use my_mail_core::{Command, MessageId, ReadingCommand, SettingChange, WindowSize};

use super::acting::{self, OpenFile};
use super::compose::run;
use super::hub;
use super::open_messages_view::{OpenView, Opened, Window, name};
use super::reading::{qobject::Reading, retire, window_reading};
use super::sign_in::send;
use super::values::{list_model, part, text};
use super::writing_desk as desk;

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
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(i32, window_width, READ, NOTIFY)]
        #[qproperty(i32, window_height, READ, NOTIFY)]
        type OpenMessages = super::OpenMessagesRust;

        /// The user closed a window.
        #[qinvokable]
        fn close(self: Pin<&mut OpenMessages>, window_id: &QString);

        /// A window came to the front, or left it.
        #[qinvokable]
        fn set_active(self: Pin<&mut OpenMessages>, window_id: &QString, active: bool);

        /// The size the user gave a window, for the next one.
        #[qinvokable]
        fn keep_size(self: Pin<&mut OpenMessages>, width: i32, height: i32);

        /// The message has a window already: it comes to the front.
        #[qsignal]
        fn raise_requested(self: Pin<&mut OpenMessages>, window_id: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut OpenMessages>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut OpenMessages>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut OpenMessages>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut OpenMessages>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut OpenMessages>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &OpenMessages, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &OpenMessages, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &OpenMessages) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &OpenMessages, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for OpenMessages {}
    impl cxx_qt::Initialize for OpenMessages {}
}

const ROLES: [&str; 3] = ["windowId", "replyDraft", "reading"];

/// A window: its message, and the answer that is written in it.
#[derive(Clone, PartialEq)]
struct Shown {
    message: MessageId,
    reply: Option<ComposeId>,
    /// The `Reading` it shows. A role, not the answer of a method: QML would take what a method gives
    /// it for its own, and delete it.
    reading: QVariant,
}

/// The Rust side of `OpenMessages`.
pub struct OpenMessagesRust {
    window_width: i32,
    window_height: i32,
    /// The rows as Qt knows them.
    rows: Vec<Shown>,
    readings: Vec<(MessageId, UniquePtr<Reading>)>,
    /// Those of the windows that went last.
    leaving: Vec<UniquePtr<Reading>>,
    view: OpenView,
}

/// The size of the last window that was changed; 0 before there is one.
fn size() -> (i32, i32) {
    let side = |side: u32| i32::try_from(side).unwrap_or(0);
    hub::settings()
        .message_window
        .map_or((0, 0), |size| (side(size.width), side(size.height)))
}

impl Default for OpenMessagesRust {
    fn default() -> Self {
        let (window_width, window_height) = size();
        Self {
            window_width,
            window_height,
            rows: Vec::new(),
            readings: Vec::new(),
            leaving: Vec::new(),
            view: OpenView::default(),
        }
    }
}

fn cell(row: &Shown, role: &str) -> QVariant {
    match role {
        "replyDraft" => text(&row.reply.map_or_else(String::new, |id| id.0.to_string())),
        "reading" => row.reading.clone(),
        _ => text(&name(row.message)),
    }
}

list_model!(qobject::OpenMessages, Shown, ROLES, cell);

impl cxx_qt::Initialize for qobject::OpenMessages {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_open_messages(self.qt_thread());
    }
}

impl qobject::OpenMessages {
    /// The same for a message that is a file.
    pub(crate) fn open_file(self: Pin<&mut Self>, file: OpenFile) {
        let message = file.message;
        acting::with(|acting| {
            if !acting.files.contains(&file) {
                acting.files.push(file);
            }
        });
        self.open_message(message);
    }

    /// Opens a window for a message, or brings the one it has to the front.
    pub(crate) fn open_message(mut self: Pin<&mut Self>, message: MessageId) {
        match self.as_mut().rust_mut().view.open(message) {
            Opened::Already(message) => {
                self.raise_requested(QString::from(&name(message)));
            }
            Opened::New(Window { message, pane }) => {
                let file = acting::with(|acting| {
                    let mut files = acting.files.iter();
                    files
                        .find(|file| file.message == message)
                        .map(|file| file.name.clone())
                });
                let reading = window_reading(pane, message, file);
                self.as_mut().rust_mut().readings.push((message, reading));
                self.windows_changed();
            }
        }
    }

    /// The message was archived, deleted or moved in its window, or the user closed that.
    pub(crate) fn close_message(mut self: Pin<&mut Self>, message: MessageId) {
        let Some((_, window)) = self.as_mut().rust_mut().view.close(message) else {
            return;
        };
        acting::with(|acting| acting.files.retain(|file| file.message != message));
        self.windows_changed();
        hub::set_front(self.view.front());
        send(Command::Reading(ReadingCommand::CloseWindow {
            pane: window.pane,
        }));
    }

    /// The rows follow in `refresh`: what is written in a window that goes is handed over first.
    fn windows_changed(&self) {
        let messages = self.view.messages();
        tracing::debug!(windows = messages.len(), "message windows");
        hub::set_open_messages(messages.clone());
        run(|desk| desk.message_windows(messages));
    }

    /// Shows the windows there are now, and what is written in them.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let rows: Vec<Shown> = desk::with(|desk| {
            let shown = |message| Shown {
                message,
                reply: desk.over(message),
                reading: self.reading_of(message),
            };
            self.view.messages().into_iter().map(shown).collect()
        });
        // One answer in the place of another: the view of the first goes first.
        let replaced = |before: &Shown, now: &Shown| {
            before.message == now.message && before.reply.is_some() && before.reply != now.reply
        };
        let both = self.rows.iter().zip(&rows);
        if self.rows.len() == rows.len() && both.clone().any(|(old, new)| replaced(old, new)) {
            let without = both
                .map(|(old, new)| Shown {
                    reply: old.reply.filter(|_| !replaced(old, new)),
                    ..old.clone()
                })
                .collect();
            self.as_mut().show_rows(without);
        }
        self.as_mut().show_rows(rows);
        let mut own = self.rust_mut();
        let (stay, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut own.readings)
            .into_iter()
            .partition(|(message, _)| own.view.is_open(*message));
        own.readings = stay;
        if gone.is_empty() {
            return;
        }
        // Qt takes a window down in several turns of its event loop, and what is left of it still reads
        // what it showed. So that stays until the next window goes.
        let gone = gone.into_iter().map(|(_, reading)| reading).collect();
        for reading in std::mem::replace(&mut own.leaving, gone) {
            retire(reading);
        }
    }

    /// What the window shows.
    fn reading_of(&self, message: MessageId) -> QVariant {
        self.readings
            .iter()
            .find(|(own, _)| *own == message)
            .and_then(|(_, reading)| reading.as_ref())
            // SAFETY: an object of the bridge; it goes after its window (`close_message`).
            .map_or_else(QVariant::default, |reading| unsafe { part(reading) })
    }

    fn close(self: Pin<&mut Self>, window_id: &QString) {
        if let Some(message) = self.view.message(&window_id.to_string()) {
            self.close_message(message);
        }
    }

    fn set_active(mut self: Pin<&mut Self>, window_id: &QString, active: bool) {
        let Some(message) = self.view.message(&window_id.to_string()) else {
            return;
        };
        if self.as_mut().rust_mut().view.activated(message, active) {
            hub::set_front(self.view.front());
        }
    }

    fn keep_size(mut self: Pin<&mut Self>, width: i32, height: i32) {
        let (Ok(wide), Ok(high)) = (u32::try_from(width), u32::try_from(height)) else {
            return;
        };
        hub::change_setting(SettingChange::MessageWindow(WindowSize {
            width: wide,
            height: high,
        }));
        let (width, height) = size();
        if self.window_width != width {
            self.as_mut().rust_mut().window_width = width;
            self.as_mut().window_width_changed();
        }
        if self.window_height != height {
            self.as_mut().rust_mut().window_height = height;
            self.window_height_changed();
        }
    }
}
