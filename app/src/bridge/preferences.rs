//! `Preferences`: the QML singleton of Settings → Appearance and Settings → Mail (ARCHITECTURE
//! §9.13). What it shows and what a choice changes is worked out in `preferences_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList};
use my_mail_core::{
    Command, Event, MailCommand, MailEvent, ReadingCommand, ReadingEvent, SettingChange,
    StorageCommand,
};

use super::hub;
use super::preferences_view::{self as choices, Face, PreferencesView};
use super::session::desktop_draws_title_bars;
use super::sign_in::send;
use super::values::{ToQt, show_face};
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qlist.h");
        /// A list of switches.
        type QList_bool = cxx_qt_lib::QList<bool>;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QStringList, accent_names, READ, CONSTANT)]
        #[qproperty(QStringList, accent_colours, READ, NOTIFY)]
        #[qproperty(i32, theme, READ, NOTIFY)]
        #[qproperty(QString, theme_note, READ, NOTIFY)]
        #[qproperty(i32, accent, READ, NOTIFY)]
        #[qproperty(QString, accent_note, READ, NOTIFY)]
        #[qproperty(i32, density, READ, NOTIFY)]
        #[qproperty(i32, text_size, READ, NOTIFY)]
        #[qproperty(i32, text_smallest, READ, CONSTANT)]
        #[qproperty(i32, text_largest, READ, CONSTANT)]
        #[qproperty(i32, text_step, READ, CONSTANT)]
        #[qproperty(QString, text_size_text, READ, NOTIFY)]
        #[qproperty(bool, can_text_shrink, READ, NOTIFY)]
        #[qproperty(bool, can_text_grow, READ, NOTIFY)]
        #[qproperty(i32, motion, READ, NOTIFY)]
        #[qproperty(bool, dark_messages, READ, NOTIFY)]
        #[qproperty(bool, desktop_title_bar, READ, NOTIFY)]
        #[qproperty(bool, can_use_desktop_title_bar, READ, CONSTANT)]
        #[qproperty(bool, conversations, READ, NOTIFY)]
        #[qproperty(bool, previews, READ, NOTIFY)]
        #[qproperty(i32, mark_read, READ, NOTIFY)]
        #[qproperty(i32, after_move, READ, NOTIFY)]
        #[qproperty(QStringList, focused_accounts, READ, NOTIFY)]
        #[qproperty(QStringList, focused_addresses, READ, NOTIFY)]
        #[qproperty(QList_bool, focused_on, READ, NOTIFY)]
        #[qproperty(QString, senders_text, READ, NOTIFY)]
        #[qproperty(i32, keep_for, READ, NOTIFY)]
        #[qproperty(QString, keep_text, READ, NOTIFY)]
        #[qproperty(QString, space_text, READ, NOTIFY)]
        #[qproperty(QString, space_warning, READ, NOTIFY)]
        #[qproperty(bool, can_free_space, READ, NOTIFY)]
        type Preferences = super::PreferencesRust;

        /// Settings → Mail is seen: what it says of the mail follows the core.
        #[qinvokable]
        fn open(self: &Preferences);

        /// It is not any more.
        #[qinvokable]
        fn close(self: &Preferences);

        /// System, Light or Dark.
        #[qinvokable]
        fn set_theme(self: &Preferences, index: i32);

        /// "System" or one of the colours.
        #[qinvokable]
        fn set_accent(self: &Preferences, index: i32);

        /// How close the rows are.
        #[qinvokable]
        fn set_density(self: &Preferences, index: i32);

        /// How much moves.
        #[qinvokable]
        fn set_motion(self: &Preferences, index: i32);

        /// When a message counts as read.
        #[qinvokable]
        fn set_mark_read(self: &Preferences, index: i32);

        /// What is opened after the open message left.
        #[qinvokable]
        fn set_after_move(self: &Preferences, index: i32);

        /// How long text and files are kept.
        #[qinvokable]
        fn set_keep_for(self: &Preferences, index: i32);

        /// So many steps larger or smaller.
        #[qinvokable]
        fn step_text_size(self: &Preferences, step: i32);

        /// Whether messages with colours of their own are darkened in the dark theme.
        #[qinvokable]
        fn set_dark_messages(self: &Preferences, on: bool);

        /// Whether the desktop draws the title bar.
        #[qinvokable]
        fn set_desktop_title_bar(self: &Preferences, on: bool);

        /// Whether the list has conversations.
        #[qinvokable]
        fn set_conversations(self: &Preferences, on: bool);

        /// Whether the list shows the first words.
        #[qinvokable]
        fn set_previews(self: &Preferences, on: bool);

        /// Whether an account has Focused and Other.
        #[qinvokable]
        fn set_focused(self: &Preferences, account: i32, on: bool);

        /// Removes the texts and files that are kept.
        #[qinvokable]
        fn free_space(self: Pin<&mut Preferences>);
    }

    impl cxx_qt::Threading for Preferences {}
    impl cxx_qt::Initialize for Preferences {}
}

/// The Rust side of `Preferences`.
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub struct PreferencesRust {
    accent_names: QStringList,
    accent_colours: QStringList,
    theme: i32,
    theme_note: QString,
    accent: i32,
    accent_note: QString,
    density: i32,
    text_size: i32,
    text_smallest: i32,
    text_largest: i32,
    text_step: i32,
    text_size_text: QString,
    can_text_shrink: bool,
    can_text_grow: bool,
    motion: i32,
    dark_messages: bool,
    desktop_title_bar: bool,
    /// The desktop can draw one: the setting is offered.
    can_use_desktop_title_bar: bool,
    conversations: bool,
    previews: bool,
    mark_read: i32,
    after_move: i32,
    focused_accounts: QStringList,
    focused_addresses: QStringList,
    focused_on: QList<bool>,
    senders_text: QString,
    keep_for: i32,
    keep_text: QString,
    space_text: QString,
    space_warning: QString,
    can_free_space: bool,
    face: Face,
    view: PreferencesView,
}

impl Default for PreferencesRust {
    fn default() -> Self {
        let [text_smallest, text_largest, text_step] = choices::text_sizes();
        let view = PreferencesView::default();
        let face = view.face(&hub::settings());
        Self {
            accent_names: choices::accent_names().to_qt(),
            accent_colours: face.accent_colours.to_qt(),
            theme: face.theme.to_qt(),
            theme_note: face.theme_note.to_qt(),
            accent: face.accent.to_qt(),
            accent_note: face.accent_note.to_qt(),
            density: face.density.to_qt(),
            text_size: face.text_size.to_qt(),
            text_smallest,
            text_largest,
            text_step,
            text_size_text: face.text_size_text.to_qt(),
            can_text_shrink: face.can_text_shrink.to_qt(),
            can_text_grow: face.can_text_grow.to_qt(),
            motion: face.motion.to_qt(),
            dark_messages: face.dark_messages.to_qt(),
            desktop_title_bar: face.desktop_title_bar.to_qt(),
            can_use_desktop_title_bar: desktop_draws_title_bars(),
            conversations: face.conversations.to_qt(),
            previews: face.previews.to_qt(),
            mark_read: face.mark_read.to_qt(),
            after_move: face.after_move.to_qt(),
            focused_accounts: face.focused_accounts.to_qt(),
            focused_addresses: face.focused_addresses.to_qt(),
            focused_on: face.focused_on.to_qt(),
            senders_text: face.senders_text.to_qt(),
            keep_for: face.keep_for.to_qt(),
            keep_text: face.keep_text.to_qt(),
            space_text: face.space_text.to_qt(),
            space_warning: face.space_warning.to_qt(),
            can_free_space: face.can_free_space.to_qt(),
            face,
            view,
        }
    }
}

impl cxx_qt::Initialize for qobject::Preferences {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_preferences(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Preferences created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Appearance(_)
                    | Event::Accounts(_)
                    | Event::Mail(MailEvent::Focused(_))
                    | Event::Reading(ReadingEvent::AllowedSenders(_))
                    | Event::Storage(_)
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |preferences| preferences.apply(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        let dark = context.appearance.current().dark;
        self.as_mut().rust_mut().view.dark(dark);
        send(Command::QueryAccounts);
        self.refresh_settings();
    }
}

fn change(change: Option<SettingChange>) {
    if let Some(change) = change {
        hub::change_setting(change);
    }
}

impl qobject::Preferences {
    fn apply(mut self: Pin<&mut Self>, event: &Event) {
        let (changed, notice) = self.as_mut().rust_mut().view.apply(event);
        if let Some(notice) = notice {
            hub::tell(notice);
        }
        if changed {
            self.refresh_settings();
        }
    }

    /// Shows the settings as they are now.
    pub(crate) fn refresh_settings(mut self: Pin<&mut Self>) {
        let next = self.view.face(&hub::settings());
        show_face!(self, next, {
            theme => theme_changed,
            theme_note => theme_note_changed,
            accent => accent_changed,
            accent_note => accent_note_changed,
            accent_colours => accent_colours_changed,
            density => density_changed,
            text_size => text_size_changed,
            text_size_text => text_size_text_changed,
            can_text_shrink => can_text_shrink_changed,
            can_text_grow => can_text_grow_changed,
            motion => motion_changed,
            dark_messages => dark_messages_changed,
            desktop_title_bar => desktop_title_bar_changed,
            conversations => conversations_changed,
            previews => previews_changed,
            mark_read => mark_read_changed,
            after_move => after_move_changed,
            focused_accounts => focused_accounts_changed,
            focused_addresses => focused_addresses_changed,
            focused_on => focused_on_changed,
            senders_text => senders_text_changed,
            keep_for => keep_for_changed,
            keep_text => keep_text_changed,
            space_text => space_text_changed,
            space_warning => space_warning_changed,
            can_free_space => can_free_space_changed,
        });
    }

    fn open(&self) {
        send(Command::Storage(StorageCommand::Query));
        send(Command::Mail(MailCommand::QueryFocused));
        send(Command::Reading(ReadingCommand::QueryAllowedSenders));
    }

    fn close(&self) {
        send(Command::Storage(StorageCommand::Close));
    }

    fn set_theme(&self, index: i32) {
        change(choices::theme(index));
    }

    fn set_accent(&self, index: i32) {
        change(choices::accent(index));
    }

    fn set_density(&self, index: i32) {
        change(choices::density(index));
    }

    fn set_motion(&self, index: i32) {
        change(choices::motion(index));
    }

    fn set_mark_read(&self, index: i32) {
        change(choices::mark_read(index));
    }

    fn set_after_move(&self, index: i32) {
        change(choices::after_move(index));
    }

    fn set_keep_for(&self, index: i32) {
        change(choices::keep_for(index));
    }

    fn step_text_size(&self, step: i32) {
        change(choices::text_size(&hub::settings(), step));
    }

    fn set_dark_messages(&self, on: bool) {
        hub::change_setting(SettingChange::DarkMessages(on));
    }

    fn set_desktop_title_bar(&self, on: bool) {
        hub::change_setting(SettingChange::DesktopTitleBar(on));
    }

    fn set_conversations(&self, on: bool) {
        hub::change_setting(SettingChange::Conversations(on));
    }

    fn set_previews(&self, on: bool) {
        hub::change_setting(SettingChange::Previews(on));
    }

    fn set_focused(&self, account: i32, on: bool) {
        if let Some(command) = self.view.set_focused(account, on) {
            send(command);
        }
    }

    fn free_space(mut self: Pin<&mut Self>) {
        let command = self.as_mut().rust_mut().view.free_space();
        if let Some(command) = command {
            send(command);
            self.refresh_settings();
        }
    }
}
