//! `Writing`: the QML singleton of Settings → Writing (ARCHITECTURE §9.7). What it shows and what a
//! choice changes is worked out in `writing_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QList, QString, QStringList};
use my_mail_core::writing::{WritingCommand, WritingEvent};
use my_mail_core::{Command, Event};

use super::desktop::parent_window;
use super::editor::{clipboard_picture, files_on_clipboard};
use super::hub;
use super::sign_in::send;
use super::values::{ToQt, show_face};
use super::writing_view::{Effect, Face, WritingView, undo_times};
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qbytearray.h");
        /// The bytes of a picture.
        type QByteArray = cxx_qt_lib::QByteArray;
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qlist.h");
        /// A list of places.
        type QList_i32 = cxx_qt_lib::QList<i32>;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QStringList, signature_names, READ, NOTIFY)]
        #[qproperty(i32, current, READ, NOTIFY)]
        #[qproperty(QString, html, READ = html, NOTIFY = content_replaced)]
        #[qproperty(QString, text_missing, READ, NOTIFY)]
        #[qproperty(QStringList, account_titles, READ, NOTIFY)]
        #[qproperty(QList_i32, new_choices, READ, NOTIFY)]
        #[qproperty(QList_i32, reply_choices, READ, NOTIFY)]
        #[qproperty(QStringList, undo_times, READ, CONSTANT)]
        #[qproperty(i32, undo_time, READ, NOTIFY)]
        type Writing = super::WritingRust;

        /// What the chosen signature says, for the editor.
        fn html(self: &Writing) -> QString;

        /// The editor reads `html` again.
        #[qsignal]
        fn content_replaced(self: Pin<&mut Writing>);

        /// A picture of the signatures, by name; `place` puts it at the cursor.
        #[qsignal]
        fn picture_ready(self: Pin<&mut Writing>, name: QString, bytes: QByteArray, place: bool);

        /// The page has its editor: it gets the pictures.
        #[qinvokable]
        fn open(self: Pin<&mut Writing>);

        /// Edits another signature.
        #[qinvokable]
        fn select(self: Pin<&mut Writing>, index: i32);

        /// Adds one, and edits it.
        #[qinvokable]
        fn add(self: Pin<&mut Writing>);

        /// Names the one that is edited.
        #[qinvokable]
        fn rename(self: Pin<&mut Writing>, name: &QString);

        /// Deletes it; the toast can bring it back.
        #[qinvokable]
        fn remove_current(self: Pin<&mut Writing>);

        /// What it says now.
        #[qinvokable]
        fn set_html(self: Pin<&mut Writing>, html: &QString);

        /// Of what was pasted into it only the words came.
        #[qinvokable]
        fn pasted_in_part(self: Pin<&mut Writing>);

        /// Lets the user choose a picture for it.
        #[qinvokable]
        fn choose_picture(self: Pin<&mut Writing>);

        /// Takes the picture on the clipboard into it.
        #[qinvokable]
        fn take_clipboard(self: Pin<&mut Writing>, primary: bool);

        /// Which signature an account starts with; -1 for none.
        #[qinvokable]
        fn choose(self: Pin<&mut Writing>, account: i32, replies: bool, signature: i32);

        /// How long a message waits after Send.
        #[qinvokable]
        fn set_undo_time(self: Pin<&mut Writing>, index: i32);
    }

    impl cxx_qt::Threading for Writing {}
    impl cxx_qt::Initialize for Writing {}
}

/// The Rust side of `Writing`.
pub struct WritingRust {
    signature_names: QStringList,
    current: i32,
    text_missing: QString,
    account_titles: QStringList,
    new_choices: QList<i32>,
    reply_choices: QList<i32>,
    undo_times: QStringList,
    undo_time: i32,
    face: Face,
    view: WritingView,
}

impl Default for WritingRust {
    fn default() -> Self {
        let view = WritingView::default();
        let face = view.face(&hub::settings());
        Self {
            signature_names: face.signature_names.to_qt(),
            current: face.current,
            text_missing: face.text_missing.to_qt(),
            account_titles: face.account_titles.to_qt(),
            new_choices: face.new_choices.to_qt(),
            reply_choices: face.reply_choices.to_qt(),
            undo_times: undo_times().to_qt(),
            undo_time: face.undo_time,
            face,
            view,
        }
    }
}

impl cxx_qt::Initialize for qobject::Writing {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_writing(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Writing created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::FileChosen { .. }
                    | Event::Writing(
                        WritingEvent::Signatures(_)
                            | WritingEvent::SignaturePicture { .. }
                            | WritingEvent::SignaturePictureRefused { .. }
                            | WritingEvent::SignaturesFailed { .. }
                    )
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |writing| writing.with(|view| view.apply(&event))) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        send(Command::Writing(WritingCommand::QuerySignatures));
    }
}

impl qobject::Writing {
    /// Lets the view logic do something, then shows what came of it.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut WritingView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.as_mut().refresh_settings();
        let effects = self.as_mut().rust_mut().view.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::Set(change) => hub::change_setting(change),
                Effect::Replaced => self.as_mut().content_replaced(),
                Effect::Picture(name, bytes, place) => self.as_mut().picture_ready(
                    QString::from(&name),
                    QByteArray::from(&*bytes),
                    place,
                ),
                Effect::Tell(notice) => hub::tell(notice),
            }
        }
    }

    /// Shows what there is and the settings as they are now.
    pub(crate) fn refresh_settings(mut self: Pin<&mut Self>) {
        let next = self.view.face(&hub::settings());
        show_face!(self, next, {
            signature_names => signature_names_changed,
            current => current_changed,
            text_missing => text_missing_changed,
            account_titles => account_titles_changed,
            new_choices => new_choices_changed,
            reply_choices => reply_choices_changed,
            undo_time => undo_time_changed,
        });
    }

    /// Asks again for what could not be written down.
    pub(crate) fn save_again(self: Pin<&mut Self>) {
        self.with(WritingView::save_again);
    }

    fn html(&self) -> QString {
        QString::from(&self.view.html())
    }

    fn open(self: Pin<&mut Self>) {
        self.with(WritingView::show_pictures);
    }

    fn select(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.with(|view| view.select(index));
        }
    }

    fn add(self: Pin<&mut Self>) {
        self.with(WritingView::add);
    }

    fn rename(self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        self.with(|view| view.rename(&name));
    }

    fn remove_current(self: Pin<&mut Self>) {
        self.with(WritingView::remove);
    }

    fn set_html(self: Pin<&mut Self>, html: &QString) {
        let html = html.to_string();
        self.with(|view| view.set_html(html));
    }

    fn pasted_in_part(self: Pin<&mut Self>) {
        self.with(WritingView::pasted_in_part);
    }

    fn choose_picture(self: Pin<&mut Self>) {
        self.with(|view| view.choose_picture(parent_window()));
    }

    fn take_clipboard(self: Pin<&mut Self>, primary: bool) {
        let (files, bytes) = (files_on_clipboard(primary), clipboard_picture(primary));
        self.with(|view| view.attach(files, bytes));
    }

    fn choose(self: Pin<&mut Self>, account: i32, replies: bool, signature: i32) {
        if let Ok(account) = usize::try_from(account) {
            let signature = usize::try_from(signature).ok();
            self.with(|view| view.choose(account, replies, signature));
        }
    }

    fn set_undo_time(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.with(|view| view.set_undo_time(index));
        }
    }
}
