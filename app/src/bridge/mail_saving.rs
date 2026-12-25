//! `MailSaving`: the QML singleton behind the dialog in which mail, calendars and contacts are saved as files (DESIGN §3.43, ARCHITECTURE §9.16). What it shows is
//! worked out in `saving_view.rs`; its rows are in the lists of `mail_files.rs`, which also hears from the core.

use core::pin::Pin;

use cxx::UniquePtr;
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QVariant};
use my_mail_core::Timestamp;

use super::desktop::parent_window;
use super::hub;
use super::import_view::{Effect, FilesView};
use super::mail_files;
use super::replies::picker;
use super::replies_day::qobject::{RepliesDay, new_replies_day};
use super::replies_view::End;
use super::saving_view::Face;
use super::values::{list, show_face};
use super::when::Calendar;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, step, READ, NOTIFY)]
        #[qproperty(QStringList, accounts, READ, NOTIFY)]
        #[qproperty(i32, account, READ, NOTIFY)]
        #[qproperty(QString, first_text, READ, NOTIFY)]
        #[qproperty(bool, first_is_day, READ, NOTIFY)]
        #[qproperty(QString, last_text, READ, NOTIFY)]
        #[qproperty(bool, last_is_day, READ, NOTIFY)]
        #[qproperty(i32, kind, READ, NOTIFY)]
        #[qproperty(QString, place, READ, NOTIFY)]
        #[qproperty(QString, message, READ, NOTIFY)]
        #[qproperty(QVariant, notes, READ, NOTIFY)]
        #[qproperty(QVariant, buttons, READ, NOTIFY)]
        #[qproperty(QVariant, day, READ = day, CONSTANT)]
        type MailSaving = super::MailSavingRust;

        /// The month a day is chosen in.
        fn day(self: &MailSaving) -> QVariant;

        /// "Save…" on the page, or a button of the dialog, by its id.
        #[qinvokable]
        fn act(self: Pin<&mut MailSaving>, id: &QString);

        /// The check of a folder, a calendar or the contacts.
        #[qinvokable]
        fn want(self: Pin<&mut MailSaving>, row: i32);

        #[qinvokable]
        fn select_account(self: Pin<&mut MailSaving>, index: i32);

        /// 0 for a file of each folder, 1 for one of each message.
        #[qinvokable]
        fn select_kind(self: Pin<&mut MailSaving>, index: i32);

        /// "The beginning" (`first`) or "Today" (`last`).
        #[qinvokable]
        fn clear_day(self: Pin<&mut MailSaving>, end: &QString);
    }

    impl cxx_qt::Threading for MailSaving {}
    impl cxx_qt::Initialize for MailSaving {}
}

/// The Rust side of `MailSaving`.
pub struct MailSavingRust {
    step: QString,
    accounts: QStringList,
    account: i32,
    first_text: QString,
    first_is_day: bool,
    last_text: QString,
    last_is_day: bool,
    kind: i32,
    place: QString,
    message: QString,
    notes: QVariant,
    buttons: QVariant,
    day: UniquePtr<RepliesDay>,
    face: Face,
}

impl Default for MailSavingRust {
    fn default() -> Self {
        Self {
            step: QString::default(),
            accounts: QStringList::default(),
            account: -1,
            first_text: QString::default(),
            first_is_day: false,
            last_text: QString::default(),
            last_is_day: false,
            kind: 0,
            place: QString::default(),
            message: QString::default(),
            // Empty, not undefined, before there is a dialog.
            notes: list([]),
            buttons: list([]),
            day: new_replies_day(),
            face: Face {
                account: -1,
                ..Face::default()
            },
        }
    }
}

impl cxx_qt::Initialize for qobject::MailSaving {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_mail_saving(self.qt_thread());
        self.refresh();
    }
}

/// The view belongs to `MailFiles`, which shows the change and does what follows.
fn change(call: impl FnOnce(&mut FilesView) -> Vec<Effect> + Clone + Send + 'static) {
    hub::mail_files(move |files| files.change(call));
}

impl qobject::MailSaving {
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        let next = mail_files::with(|view| view.saving_face(&calendar));
        // The step last: whoever goes by it sees the rest already.
        show_face!(self, next, {
            accounts => accounts_changed,
            account => account_changed,
            first_text => first_text_changed,
            first_is_day => first_is_day_changed,
            last_text => last_text_changed,
            last_is_day => last_is_day_changed,
            kind => kind_changed,
            place => place_changed,
            message => message_changed,
            notes => notes_changed,
            buttons => buttons_changed,
            step => step_changed,
        });
    }

    fn day(&self) -> QVariant {
        picker(&self.day)
    }

    fn act(self: Pin<&mut Self>, id: &QString) {
        let (id, window) = (id.to_string(), parent_window());
        change(move |view| view.saving.act(&id, window));
    }

    fn want(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            change(move |view| view.saving.want(row));
        }
    }

    fn select_account(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            change(move |view| view.saving.select_account(index));
        }
    }

    fn select_kind(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            change(move |view| view.saving.select_kind(index));
        }
    }

    fn clear_day(self: Pin<&mut Self>, end: &QString) {
        let end = match end.to_string().as_str() {
            "first" => End::From,
            "last" => End::Until,
            _ => return,
        };
        change(move |view| view.saving.set_day(end, None));
    }
}
