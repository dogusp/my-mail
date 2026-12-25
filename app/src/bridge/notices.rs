//! `Notices`: the QML singleton of what the main window reminds of (ARCHITECTURE §9.13). What it says and
//! does is worked out in `notices_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::commands::find;
use my_mail_core::keys::KeysEvent;
use my_mail_core::writing::WritingEvent;
use my_mail_core::{AppCommand, Command, Event, MessageId, ReadingEvent, Timestamp};

use super::compose;
use super::desktop::ffi::copy_to_clipboard;
use super::desktop::{allow_new_window, parent_window, raise_window};
use super::hub;
use super::notices_view::{Effect, Face, LINK_COMMAND, NoticesView, taught};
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
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(bool, main_window, READ, NOTIFY)]
        #[qproperty(QString, keyring_text, READ, NOTIFY)]
        #[qproperty(QString, keyring_action, READ, NOTIFY)]
        #[qproperty(bool, warns_of_question, READ, NOTIFY)]
        #[qproperty(QString, replies_text, READ, NOTIFY)]
        #[qproperty(QString, replies_action, READ, NOTIFY)]
        #[qproperty(QString, key_text, READ, NOTIFY)]
        #[qproperty(QString, key_action, READ, NOTIFY)]
        #[qproperty(bool, key_can_wait, READ, NOTIFY)]
        #[qproperty(bool, ask_mail_links, READ, NOTIFY)]
        #[qproperty(QString, waiting_text, READ, NOTIFY)]
        #[qproperty(bool, teach_keys, READ, NOTIFY)]
        #[qproperty(QString, link_command, READ, CONSTANT)]
        #[qproperty(QVariant, taught_keys, READ, CONSTANT)]
        type Notices = super::NoticesRust;

        /// The button of the bar about the keyring, and "Continue" on the card before macOS asks.
        #[qinvokable]
        fn act_on_keyring(self: Pin<&mut Notices>);

        /// "Not now" on that card.
        #[qinvokable]
        fn leave_keyring(self: Pin<&mut Notices>);

        /// The words of the bar about automatic replies.
        #[qinvokable]
        fn show_replies(self: Pin<&mut Notices>);

        /// Its button.
        #[qinvokable]
        fn act_on_replies(self: Pin<&mut Notices>);

        /// The question about mail links is answered, for good.
        #[qinvokable]
        fn answer_mail_links(self: Pin<&mut Notices>);

        /// The button of the bar about a key.
        #[qinvokable]
        fn act_on_key(self: Pin<&mut Notices>);

        /// "In a month".
        #[qinvokable]
        fn key_later(self: Pin<&mut Notices>);

        /// Copies the command that has the desktop open mail links here.
        #[qinvokable]
        fn copy_link_command(self: &Notices);

        /// Has the desktop open a mail link.
        #[qinvokable]
        fn try_mail_link(self: &Notices);

        /// The key of a command was pressed.
        #[qinvokable]
        fn key_used(self: &Notices, command_id: &QString);

        /// The lesson about the keys was read.
        #[qinvokable]
        fn got_it(self: Pin<&mut Notices>);

        /// Settings → Automatic replies is to be shown.
        #[qsignal]
        fn replies_page_requested(self: Pin<&mut Notices>);
    }

    impl cxx_qt::Threading for Notices {}
    impl cxx_qt::Initialize for Notices {}
}

/// The Rust side of `Notices`.
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub struct NoticesRust {
    main_window: bool,
    keyring_text: QString,
    keyring_action: QString,
    warns_of_question: bool,
    replies_text: QString,
    replies_action: QString,
    key_text: QString,
    key_action: QString,
    key_can_wait: bool,
    ask_mail_links: bool,
    waiting_text: QString,
    teach_keys: bool,
    link_command: QString,
    taught_keys: QVariant,
    face: Face,
    view: NoticesView,
}

impl Default for NoticesRust {
    fn default() -> Self {
        let by_link = context::get().is_some_and(|context| context.by_link);
        let view = NoticesView::new(by_link);
        let face = view.face(&Calendar::system(Timestamp::now()));
        let keys = taught().map(|(name, keys)| {
            object([
                ("name", text(name)),
                ("keys", list(keys.into_iter().map(text))),
            ])
        });
        Self {
            main_window: face.main_window.to_qt(),
            keyring_text: face.keyring_text.to_qt(),
            keyring_action: face.keyring_action.to_qt(),
            warns_of_question: face.warns_of_question.to_qt(),
            replies_text: face.replies_text.to_qt(),
            replies_action: face.replies_action.to_qt(),
            key_text: face.key_text.to_qt(),
            key_action: face.key_action.to_qt(),
            key_can_wait: face.key_can_wait.to_qt(),
            ask_mail_links: face.ask_mail_links.to_qt(),
            waiting_text: face.waiting_text.to_qt(),
            teach_keys: face.teach_keys.to_qt(),
            link_command: QString::from(LINK_COMMAND),
            taught_keys: list(keys),
            face,
            view,
        }
    }
}

impl cxx_qt::Initialize for qobject::Notices {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_notices(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Notices created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::Keyring(_)
                    | Event::Replies(_)
                    | Event::App(_)
                    | Event::Keys(KeysEvent::Reminder(_))
                    | Event::Reading(
                        ReadingEvent::FromFile { .. } | ReadingEvent::NoMessage { .. }
                    )
                    | Event::Writing(WritingEvent::Outbox(_))
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |notices| notices.apply(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        self.run(NoticesView::start().into());
    }
}

impl qobject::Notices {
    /// Something is said or asked there next.
    pub(crate) fn show_main_window(self: Pin<&mut Self>) {
        self.change(NoticesView::show_main_window);
    }

    fn apply(mut self: Pin<&mut Self>, event: &Event) {
        if let Some(effects) = self.as_mut().rust_mut().view.apply(event) {
            self.run(effects);
        }
    }

    fn change(mut self: Pin<&mut Self>, call: impl FnOnce(&mut NoticesView) -> Vec<Effect>) {
        let effects = call(&mut self.as_mut().rust_mut().view);
        self.run(effects);
    }

    fn run(mut self: Pin<&mut Self>, effects: Vec<Effect>) {
        let next = self.view.face(&Calendar::system(Timestamp::now()));
        let gist = |face: &Face| {
            (
                face.main_window,
                !face.keyring_text.is_empty(),
                !face.replies_text.is_empty(),
                !face.waiting_text.is_empty(),
            )
        };
        if gist(&self.face) != gist(&next) {
            let (main_window, keyring, replies, link_waits) = gist(&next);
            tracing::debug!(main_window, keyring, replies, link_waits, "reminders shown");
        }
        show_face!(self, next, {
            main_window => main_window_changed,
            keyring_text => keyring_text_changed,
            keyring_action => keyring_action_changed,
            warns_of_question => warns_of_question_changed,
            replies_text => replies_text_changed,
            replies_action => replies_action_changed,
            key_text => key_text_changed,
            key_action => key_action_changed,
            key_can_wait => key_can_wait_changed,
            ask_mail_links => ask_mail_links_changed,
            waiting_text => waiting_text_changed,
            teach_keys => teach_keys_changed,
        });
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::Raise(token) => raise_window(&token),
                Effect::ShowReplies => {
                    hub::replies(super::replies::qobject::Replies::show_on);
                    self.as_mut().replies_page_requested();
                }
                Effect::ShowKey(reminder) => hub::keys(move |keys| keys.act_on_reminder(reminder)),
                Effect::Write(link, token) => {
                    allow_new_window(&token);
                    compose::run(|desk| desk.write_to(*link));
                }
                Effect::New(token) => {
                    allow_new_window(&token);
                    compose::run(|desk| desk.write(None));
                }
                Effect::Run(command) => hub::run_in_main(command),
                Effect::Drafts(drafts, at) => {
                    compose::run(|desk| desk.open_again(drafts, at));
                }
                Effect::Messages(messages) => open_windows(messages),
                Effect::File(file, token) => {
                    allow_new_window(&token);
                    hub::open_messages(move |windows| windows.open_file(file));
                }
            }
        }
    }

    fn act_on_keyring(self: Pin<&mut Self>) {
        self.change(NoticesView::act_on_keyring);
    }

    fn leave_keyring(self: Pin<&mut Self>) {
        self.change(NoticesView::leave_keyring);
    }

    fn show_replies(self: Pin<&mut Self>) {
        self.change(|view| view.show());
    }

    fn act_on_replies(self: Pin<&mut Self>) {
        self.change(|view| view.act());
    }

    fn act_on_key(self: Pin<&mut Self>) {
        self.change(|view| view.act_on_key());
    }

    fn key_later(self: Pin<&mut Self>) {
        self.change(NoticesView::key_later);
    }

    fn answer_mail_links(self: Pin<&mut Self>) {
        self.change(NoticesView::answer_links);
    }

    fn copy_link_command(&self) {
        copy_to_clipboard(&self.link_command);
    }

    fn try_mail_link(&self) {
        let window = parent_window();
        send(Command::App(AppCommand::TryMailLink { window }));
    }

    fn key_used(&self, command_id: &QString) {
        let command = find(&command_id.to_string());
        if let Some(command) = command.and_then(|command| self.view.key_used(command.id)) {
            send(Command::App(command));
        }
    }

    fn got_it(self: Pin<&mut Self>) {
        self.change(NoticesView::got_it);
    }
}

/// The messages that had a window get one again.
fn open_windows(messages: Vec<MessageId>) {
    hub::open_messages(move |mut windows| {
        for message in messages {
            windows.as_mut().open_message(message);
        }
    });
}
