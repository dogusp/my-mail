//! `KeyPage`: the QML singleton of Settings → Encryption and of the steps over it (ARCHITECTURE §9.18). What it shows and does is
//! worked out in `keys_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::keys::{KeyReminder, KeysEvent};
use my_mail_core::{Command, Event, SearchEvent, SettingChange, Settings, Timestamp};
use zeroize::Zeroizing;

use super::desktop::{ffi::copy_to_clipboard, parent_window};
use super::hub;
use super::keys_view::{AccountRow, Effect, Face, Inside, KeysView, Line};
use super::sign_in::send;
use super::values::{ToQt, list, object, show_face, text};
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// A list of objects.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QVariant, rows, READ, NOTIFY)]
        #[qproperty(i32, ask_when, READ, NOTIFY)]
        #[qproperty(QString, people, READ, NOTIFY)]
        #[qproperty(i32, damaged_files, READ, NOTIFY)]
        #[qproperty(bool, can_work, READ, NOTIFY)]
        #[qproperty(QVariant, inside, READ, NOTIFY)]
        #[qproperty(bool, signs, READ, NOTIFY)]
        #[qproperty(bool, offers, READ, NOTIFY)]
        #[qproperty(QString, failure, READ, NOTIFY)]
        #[qproperty(QString, failure_details, READ, NOTIFY)]
        #[qproperty(QString, step, READ, NOTIFY)]
        #[qproperty(i32, piece, READ, NOTIFY)]
        #[qproperty(i32, turns, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, message, READ, NOTIFY)]
        #[qproperty(bool, busy, READ, NOTIFY)]
        #[qproperty(QString, busy_text, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(QString, passphrase_problem, READ, NOTIFY)]
        #[qproperty(QString, notice, READ, NOTIFY)]
        #[qproperty(QString, file_name, READ, NOTIFY)]
        #[qproperty(QString, file_note, READ, NOTIFY)]
        #[qproperty(bool, needs_password, READ, NOTIFY)]
        #[qproperty(QVariant, lines, READ, NOTIFY)]
        #[qproperty(bool, first_key, READ, NOTIFY)]
        #[qproperty(bool, send_along, READ, NOTIFY)]
        #[qproperty(bool, can_publish, READ, NOTIFY)]
        type KeyPage = super::KeysRust;

        /// The page is seen: the core tells it, and every change of it.
        #[qinvokable]
        fn open(self: Pin<&mut KeyPage>);

        /// It isn't any more.
        #[qinvokable]
        fn leave(self: Pin<&mut KeyPage>);

        /// The button of an account's row.
        #[qinvokable]
        fn act(self: Pin<&mut KeyPage>, row: i32);

        /// When the passphrase is asked for.
        #[qinvokable]
        fn set_ask_when(self: Pin<&mut KeyPage>, index: i32);

        /// Whether encrypted mail is found by its text.
        #[qinvokable]
        fn find_inside(self: Pin<&mut KeyPage>, on: bool);

        /// Whether every message is signed.
        #[qinvokable]
        fn set_signs_all(self: &KeyPage, on: bool);

        /// Whether encrypting is offered when everybody can read it.
        #[qinvokable]
        fn set_offers_encryption(self: &KeyPage, on: bool);

        /// What went wrong, onto the clipboard.
        #[qinvokable]
        fn copy_details(self: &KeyPage);

        /// "Continue" under what encryption can't do.
        #[qinvokable]
        fn go_on(self: Pin<&mut KeyPage>);

        /// Makes a new key, or lets the user choose a file with one.
        #[qinvokable]
        fn begin(self: Pin<&mut KeyPage>, makes: bool);

        /// The field of a new passphrase was left.
        #[qinvokable]
        fn look_at_passphrase(self: Pin<&mut KeyPage>, passphrase: &QString);

        /// It is typed on.
        #[qinvokable]
        fn passphrase_changes(self: Pin<&mut KeyPage>, passphrase: &QString);

        /// The button under a new passphrase. False if it isn't good enough.
        #[qinvokable]
        fn take_passphrase(self: Pin<&mut KeyPage>, passphrase: &QString, again: &QString) -> bool;

        /// No backup now.
        #[qinvokable]
        fn later(self: Pin<&mut KeyPage>);

        /// Lets the user choose a file with a key.
        #[qinvokable]
        fn choose_file(self: Pin<&mut KeyPage>);

        /// Opens the chosen file with its password.
        #[qinvokable]
        fn open_file(self: Pin<&mut KeyPage>, password: &QString);

        /// Whether the public key goes along with messages.
        #[qinvokable]
        fn set_goes_along(self: Pin<&mut KeyPage>, on: bool);

        /// The last step is done; `publishes` puts the key on the public list.
        #[qinvokable]
        fn finish(self: Pin<&mut KeyPage>, publishes: bool);

        /// The button of a line of one's own key.
        #[qinvokable]
        fn press(self: Pin<&mut KeyPage>, line: &QString);

        /// Asks before a key is removed.
        #[qinvokable]
        fn ask_to_remove(self: Pin<&mut KeyPage>);

        /// Removes it.
        #[qinvokable]
        fn remove(self: Pin<&mut KeyPage>);

        /// Shows the folder the damaged files with keys are in.
        #[qinvokable]
        fn show_damaged(self: Pin<&mut KeyPage>);

        /// Asks before they are deleted.
        #[qinvokable]
        fn ask_to_delete_damaged(self: Pin<&mut KeyPage>);

        /// Deletes them.
        #[qinvokable]
        fn delete_damaged(self: Pin<&mut KeyPage>);

        /// Saves a backup first.
        #[qinvokable]
        fn save_first(self: Pin<&mut KeyPage>);

        /// Unlocks a key.
        #[qinvokable]
        fn unlock(self: Pin<&mut KeyPage>, passphrase: &QString, until_closed: bool);

        /// Closes the step.
        #[qinvokable]
        fn close(self: Pin<&mut KeyPage>);
    }

    impl cxx_qt::Threading for KeyPage {}
    impl cxx_qt::Initialize for KeyPage {}
}

impl ToQt for Inside {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        object([
            ("on", QVariant::from(&self.is_on)),
            ("ready", QVariant::from(&self.is_ready)),
            ("text", text(self.text)),
            ("problem", text(self.problem)),
        ])
    }
}

impl ToQt for Vec<AccountRow> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(|row| {
            object([
                ("name", text(&row.name)),
                ("address", text(&row.address)),
                ("icon", text(row.icon)),
                ("text", text(&row.text)),
                ("warning", text(&row.warning)),
                ("action", text(row.action)),
            ])
        }))
    }
}

impl ToQt for Vec<Line> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        let groups = |line: &Line| {
            let lines = line.groups.iter();
            list(lines.map(|groups| list(groups.iter().map(|group| text(group)))))
        };
        list(self.iter().map(|line| {
            object([
                ("lineId", text(&line.id)),
                ("name", text(&line.name)),
                ("text", text(&line.text)),
                ("action", text(line.action)),
                ("groups", groups(line)),
                ("spoken", list(line.spoken.iter().map(|one| text(one)))),
            ])
        }))
    }
}

/// The Rust side of `KeyPage`.
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub struct KeysRust {
    rows: QVariant,
    ask_when: i32,
    people: QString,
    damaged_files: i32,
    can_work: bool,
    inside: QVariant,
    signs: bool,
    offers: bool,
    failure: QString,
    failure_details: QString,
    step: QString,
    piece: i32,
    turns: i32,
    title: QString,
    message: QString,
    busy: bool,
    busy_text: QString,
    problem: QString,
    passphrase_problem: QString,
    notice: QString,
    file_name: QString,
    file_note: QString,
    needs_password: bool,
    lines: QVariant,
    first_key: bool,
    send_along: bool,
    can_publish: bool,
    face: Face,
    view: KeysView,
}

impl Default for KeysRust {
    fn default() -> Self {
        let face = Face::default();
        let settings = Settings::default();
        Self {
            rows: face.rows.to_qt(),
            ask_when: face.ask_when.to_qt(),
            people: face.people.to_qt(),
            damaged_files: face.damaged_files.to_qt(),
            can_work: face.can_work.to_qt(),
            inside: face.inside.to_qt(),
            signs: settings.sign_mail,
            offers: settings.offer_encryption,
            failure: face.failure.to_qt(),
            failure_details: face.failure_details.to_qt(),
            step: face.step.to_qt(),
            piece: face.piece.to_qt(),
            turns: face.turns.to_qt(),
            title: face.title.to_qt(),
            message: face.message.to_qt(),
            busy: face.busy.to_qt(),
            busy_text: face.busy_text.to_qt(),
            problem: face.problem.to_qt(),
            passphrase_problem: face.passphrase_problem.to_qt(),
            notice: face.notice.to_qt(),
            file_name: face.file_name.to_qt(),
            file_note: face.file_note.to_qt(),
            needs_password: face.needs_password.to_qt(),
            lines: face.lines.to_qt(),
            first_key: face.first_key.to_qt(),
            send_along: face.send_along.to_qt(),
            can_publish: face.can_publish.to_qt(),
            face,
            view: KeysView::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::KeyPage {
    fn initialize(mut self: Pin<&mut Self>) {
        self.as_mut().refresh_settings();
        let thread = self.qt_thread();
        hub::attach_keys(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("KeyPage created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::FileChosen { .. }
                    | Event::Keys(
                        KeysEvent::Page(_)
                            | KeysEvent::Done { .. }
                            | KeysEvent::NotDone { .. }
                            | KeysEvent::Counted { .. }
                    )
                    | Event::Search(SearchEvent::InsideEncrypted(_))
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |keys| keys.with(|view, _| view.apply(&event))) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
    }
}

impl qobject::KeyPage {
    /// Lets the view logic do something, then shows what came of it.
    fn with<R>(mut self: Pin<&mut Self>, call: impl FnOnce(&mut KeysView, &Calendar) -> R) -> R {
        let calendar = Calendar::system(Timestamp::now());
        let done = call(&mut self.as_mut().rust_mut().view, &calendar);
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::Tell(notice) => hub::tell(notice),
            }
        }
        let next = self.view.face(&calendar);
        show_face!(self, next, {
            rows => rows_changed,
            ask_when => ask_when_changed,
            people => people_changed,
            damaged_files => damaged_files_changed,
            can_work => can_work_changed,
            inside => inside_changed,
            failure => failure_changed,
            failure_details => failure_details_changed,
            step => step_changed,
            title => title_changed,
            message => message_changed,
            busy => busy_changed,
            busy_text => busy_text_changed,
            problem => problem_changed,
            passphrase_problem => passphrase_problem_changed,
            notice => notice_changed,
            file_name => file_name_changed,
            file_note => file_note_changed,
            needs_password => needs_password_changed,
            lines => lines_changed,
            first_key => first_key_changed,
            send_along => send_along_changed,
            can_publish => can_publish_changed,
            piece => piece_changed,
            turns => turns_changed,
        });
        done
    }

    /// "Bring in a key…" at a message that can't be opened.
    pub(crate) fn bring_in(self: Pin<&mut Self>) {
        self.with(|view, _| view.bring_in_from_a_message(parent_window()));
    }

    /// The bar over the list was pressed.
    pub(crate) fn act_on_reminder(self: Pin<&mut Self>, reminder: KeyReminder) {
        self.with(|view, _| view.act_on_reminder(reminder, parent_window()));
    }

    fn open(self: Pin<&mut Self>) {
        self.with(|view, _| view.open());
    }

    fn leave(self: Pin<&mut Self>) {
        self.with(|view, _| view.leave());
    }

    fn act(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, _| view.act(row, parent_window()));
        }
    }

    fn set_ask_when(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.with(|view, _| view.set_ask_when(index));
        }
    }

    fn find_inside(self: Pin<&mut Self>, on: bool) {
        self.with(|view, _| view.find_inside(on));
    }

    /// Shows the settings as they are now.
    pub(crate) fn refresh_settings(mut self: Pin<&mut Self>) {
        let settings = hub::settings();
        if self.signs != settings.sign_mail {
            self.as_mut().rust_mut().signs = settings.sign_mail;
            self.as_mut().signs_changed();
        }
        if self.offers != settings.offer_encryption {
            self.as_mut().rust_mut().offers = settings.offer_encryption;
            self.offers_changed();
        }
    }

    fn set_signs_all(&self, on: bool) {
        hub::change_setting(SettingChange::SignMail(on));
    }

    fn set_offers_encryption(&self, on: bool) {
        hub::change_setting(SettingChange::OfferEncryption(on));
    }

    fn copy_details(&self) {
        copy_to_clipboard(&self.failure_details);
    }

    fn go_on(self: Pin<&mut Self>) {
        self.with(|view, _| view.go_on_from_limits());
    }

    fn begin(self: Pin<&mut Self>, makes: bool) {
        self.with(|view, _| view.begin(makes, parent_window()));
    }

    fn look_at_passphrase(self: Pin<&mut Self>, passphrase: &QString) {
        let passphrase = Zeroizing::new(passphrase.to_string());
        self.with(|view, _| view.look_at_passphrase(&passphrase));
    }

    fn passphrase_changes(self: Pin<&mut Self>, passphrase: &QString) {
        let passphrase = Zeroizing::new(passphrase.to_string());
        self.with(|view, _| view.passphrase_changes(&passphrase));
    }

    fn take_passphrase(self: Pin<&mut Self>, passphrase: &QString, again: &QString) -> bool {
        let passphrase = Zeroizing::new(passphrase.to_string());
        let again = Zeroizing::new(again.to_string());
        self.with(|view, _| view.take_passphrase(&passphrase, &again, parent_window()))
    }

    fn later(self: Pin<&mut Self>) {
        self.with(|view, _| view.later());
    }

    fn choose_file(self: Pin<&mut Self>) {
        self.with(|view, _| view.choose_file(parent_window()));
    }

    fn open_file(self: Pin<&mut Self>, password: &QString) {
        let password = Zeroizing::new(password.to_string());
        self.with(|view, _| view.open_file(&password));
    }

    fn set_goes_along(self: Pin<&mut Self>, on: bool) {
        self.with(|view, _| view.set_send_along(on));
    }

    fn finish(self: Pin<&mut Self>, publishes: bool) {
        self.with(|view, _| view.finish(publishes));
    }

    fn press(self: Pin<&mut Self>, line: &QString) {
        let line = line.to_string();
        self.with(|view, _| view.press(&line, parent_window()));
    }

    fn ask_to_remove(self: Pin<&mut Self>) {
        self.with(|view, _| view.ask_to_remove());
    }

    fn remove(self: Pin<&mut Self>) {
        self.with(|view, _| view.remove());
    }

    fn show_damaged(self: Pin<&mut Self>) {
        self.with(|view, _| view.show_damaged(parent_window()));
    }

    fn ask_to_delete_damaged(self: Pin<&mut Self>) {
        self.with(|view, _| view.ask_to_delete_damaged());
    }

    fn delete_damaged(self: Pin<&mut Self>) {
        self.with(|view, _| view.delete_damaged());
    }

    fn save_first(self: Pin<&mut Self>) {
        self.with(|view, _| view.save_first());
    }

    fn unlock(self: Pin<&mut Self>, passphrase: &QString, until_closed: bool) {
        let passphrase = Zeroizing::new(passphrase.to_string());
        self.with(|view, _| view.unlock(&passphrase, until_closed));
    }

    fn close(self: Pin<&mut Self>) {
        self.with(|view, _| view.close());
    }
}
