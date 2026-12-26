//! `Notifications`: the QML singleton for Settings → Notifications (ARCHITECTURE §9.10), and the
//! interface's side of the desktop's notifications (§9.9): it tells the core whether the main window
//! is the active one and what waits in the Outbox, and does what a click on a notification asks.
//! What that is, is worked out in `notifications_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::calendar::CalendarCommand;
use my_mail_core::writing::{OutboxMessage, WritingCommand, WritingEvent};
use my_mail_core::{Activation, Command, Event, MailEvent, SettingChange, Timestamp};
use my_mail_system::notice_rights;

use super::calendar;
use super::desktop::ffi::follow_active_window;
use super::desktop::raise_window;
use super::event_desk::day_of_week;
use super::hub;
use super::notifications_view::{Effect, NotificationsView, asked, level, level_name};
use super::sign_in::send;
use super::when::Calendar;
use crate::chrome;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(bool, show_notifications, READ, NOTIFY)]
        #[qproperty(QString, level, READ, NOTIFY)]
        #[qproperty(bool, show_next_meeting, READ, NOTIFY)]
        #[qproperty(bool, show_reminders, READ, NOTIFY)]
        #[qproperty(bool, show_icon_number, READ, NOTIFY)]
        #[qproperty(i32, unread, READ, NOTIFY)]
        #[qproperty(bool, is_refused, READ, NOTIFY)]
        type Notifications = super::NotificationsRust;

        /// Whether there are notifications at all.
        #[qinvokable]
        fn set_show_notifications(self: &Notifications, show: bool);

        /// Whether the next meeting has its card under the folders.
        #[qinvokable]
        fn set_show_next_meeting(self: &Notifications, show: bool);

        /// Whether events remind of themselves.
        #[qinvokable]
        fn set_show_reminders(self: &Notifications, show: bool);

        /// Whether the number of unread mail is on my-mail's icon.
        #[qinvokable]
        fn set_show_icon_number(self: &Notifications, show: bool);

        /// Asks the system whether the user refused my-mail its notifications; `isRefused` says it a moment later. Only macOS knows.
        #[qinvokable]
        fn ask_refused(self: &Notifications);

        /// Opens the system's page where they can be allowed.
        #[qinvokable]
        fn open_system_settings(self: &Notifications);

        /// How much a notification shows: `full`, `sender` or `hidden`; anything else does nothing.
        #[qinvokable]
        fn set_level(self: &Notifications, level: &QString);
    }

    impl cxx_qt::Threading for Notifications {}
    impl cxx_qt::Initialize for Notifications {}
}

/// The Rust side of `Notifications`.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a property QML reads"
)]
pub struct NotificationsRust {
    show_notifications: bool,
    level: QString,
    show_next_meeting: bool,
    show_reminders: bool,
    show_icon_number: bool,
    /// The unread mail in all inboxes.
    unread: i32,
    /// The user told the system that my-mail may show none.
    is_refused: bool,
    view: NotificationsView,
}

impl Default for NotificationsRust {
    fn default() -> Self {
        let settings = hub::settings();
        Self {
            show_notifications: settings.notifications,
            level: QString::from(level_name(settings.notification_content)),
            show_next_meeting: settings.next_meeting,
            show_reminders: settings.reminders,
            show_icon_number: settings.icon_number,
            unread: 0,
            is_refused: false,
            view: NotificationsView::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::Notifications {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_notifications(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Notifications created without an application context: no clicks");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let queued = match event {
                Event::Notify(event) => {
                    let event = event.clone();
                    thread.queue(move |_| {
                        tracing::debug!(kind = event.kind(), "notification clicked");
                        run(asked(event));
                    })
                }
                Event::Writing(WritingEvent::Outbox(messages)) => {
                    let messages = messages.clone();
                    thread.queue(move |notifications| notifications.outbox(&messages))
                }
                Event::Mail(MailEvent::Favourites(favourites)) => {
                    let unread = favourites.counts.all_inboxes_unread;
                    thread.queue(move |notifications| notifications.unread_mail(unread))
                }
                _ => return Delivery::Delivered,
            };
            match queued {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::Writing(WritingCommand::QueryOutbox));
        self.as_mut().minute();
        follow_active_window(|active| {
            hub::notifications(move |notifications| notifications.window_active(active));
        });
    }
}

/// Does what is asked, in order.
fn run(effects: impl IntoIterator<Item = Effect>) {
    for effect in effects {
        match effect {
            Effect::Notify(command) => send(Command::Notify(command)),
            Effect::Mail(command) => send(Command::Mail(command)),
            Effect::Week(day) => {
                let week_starts = day_of_week(day);
                send(Command::Calendar(CalendarCommand::Desktop { week_starts }));
            }
            Effect::Raise(Activation(token)) => raise_window(token.as_deref().unwrap_or_default()),
            Effect::Outbox => hub::open_outbox(None),
            Effect::Event(key, day) => calendar::show_event(key, Some(day)),
            Effect::Inbox(account) => {
                hub::run_command("show-mail");
                hub::folders(move |folders| folders.show_inbox(account));
            }
            Effect::Message(account, message) => {
                hub::run_command("show-mail");
                hub::folders(move |folders| {
                    folders.show_inbox(Some(account));
                    // After the list it opens.
                    hub::open_message(message);
                });
            }
        }
    }
}

impl qobject::Notifications {
    fn window_active(mut self: Pin<&mut Self>, active: bool) {
        hub::main_in_front(active);
        let told = self.as_mut().rust_mut().view.window_active(active);
        if told.is_some() {
            tracing::debug!(active, "main window active");
        }
        run(told);
    }

    /// A minute went by: the system may write times in another way now, or begin its weeks with another day.
    pub(crate) fn minute(mut self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        let (clock, starts) = (calendar.clock_command(), calendar.week_start());
        let mut this = self.as_mut().rust_mut();
        let told = [this.view.clock(clock), this.view.week(starts)];
        run(told.into_iter().flatten());
    }

    fn outbox(mut self: Pin<&mut Self>, messages: &[OutboxMessage]) {
        run(self.as_mut().rust_mut().view.outbox(messages));
    }

    fn unread_mail(mut self: Pin<&mut Self>, unread: u32) {
        let unread = i32::try_from(unread).unwrap_or(i32::MAX);
        if self.unread != unread {
            self.as_mut().rust_mut().unread = unread;
            self.as_mut().unread_changed();
            self.show_number();
        }
    }

    /// Puts the number on the icon, or takes it away.
    fn show_number(&self) {
        chrome::icon_number(if self.show_icon_number {
            self.unread
        } else {
            0
        });
    }

    /// Shows the settings as they are now.
    pub(crate) fn refresh_settings(mut self: Pin<&mut Self>) {
        let settings = hub::settings();
        if self.show_notifications != settings.notifications {
            self.as_mut().rust_mut().show_notifications = settings.notifications;
            self.as_mut().show_notifications_changed();
        }
        if self.show_next_meeting != settings.next_meeting {
            self.as_mut().rust_mut().show_next_meeting = settings.next_meeting;
            self.as_mut().show_next_meeting_changed();
        }
        if self.show_reminders != settings.reminders {
            self.as_mut().rust_mut().show_reminders = settings.reminders;
            self.as_mut().show_reminders_changed();
        }
        if self.show_icon_number != settings.icon_number {
            self.as_mut().rust_mut().show_icon_number = settings.icon_number;
            self.as_mut().show_icon_number_changed();
            self.show_number();
        }
        let next = QString::from(level_name(settings.notification_content));
        if self.level != next {
            self.as_mut().rust_mut().level = next;
            self.level_changed();
        }
    }

    fn ask_refused(&self) {
        let thread = self.qt_thread();
        notice_rights::ask(move |is_refused| {
            // Nobody asks any more once it is gone.
            let _ = thread.queue(move |notifications| notifications.refused(is_refused));
        });
    }

    fn refused(mut self: Pin<&mut Self>, is_refused: bool) {
        if self.is_refused != is_refused {
            self.as_mut().rust_mut().is_refused = is_refused;
            self.is_refused_changed();
        }
    }

    fn open_system_settings(&self) {
        // It waits for the system.
        std::thread::spawn(notice_rights::open_settings);
    }

    fn set_show_notifications(&self, show: bool) {
        hub::change_setting(SettingChange::Notifications(show));
    }

    fn set_show_next_meeting(&self, show: bool) {
        hub::change_setting(SettingChange::NextMeeting(show));
    }

    fn set_show_reminders(&self, show: bool) {
        hub::change_setting(SettingChange::Reminders(show));
    }

    fn set_show_icon_number(&self, show: bool) {
        hub::change_setting(SettingChange::IconNumber(show));
    }

    fn set_level(&self, name: &QString) {
        if let Some(content) = level(&name.to_string()) {
            hub::change_setting(SettingChange::NotificationContent(content));
        }
    }
}
