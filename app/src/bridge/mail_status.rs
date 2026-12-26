//! `MailStatus`: the QML singleton behind the status bar (ARCHITECTURE §9.3, DESIGN §3.1). What it
//! says is worked out in `mail_status_view.rs`; the folder's counts come from the message list.

use core::pin::Pin;
use std::time::Instant;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::calendar::CalendarCommand;
use my_mail_core::{AppCommand, AppEvent, Command, Event, LongWait, MailCommand, Timestamp};

use super::mail_status_view::{Face, News, StatusView};
use super::sign_in::send;
use super::when::Calendar;
use super::{clock, hub};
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
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, text, READ, NOTIFY)]
        #[qproperty(QString, folder_text, READ, NOTIFY)]
        #[qproperty(QString, waiting_text, READ, NOTIFY)]
        #[qproperty(QString, waiting_tip, READ, NOTIFY)]
        #[qproperty(QString, outbox_text, READ, NOTIFY)]
        #[qproperty(QString, hint, READ, NOTIFY)]
        #[qproperty(QString, sign_in_account, READ, NOTIFY)]
        #[qproperty(QString, import_text, READ, NOTIFY)]
        #[qproperty(QString, age_text, READ, NOTIFY)]
        type MailStatus = super::MailStatusRust;

        /// The user looks at how old my-mail is.
        #[qinvokable]
        fn age_seen(self: Pin<&mut MailStatus>);

        /// A state worth saying aloud.
        #[qsignal]
        fn announcement(self: Pin<&mut MailStatus>, text: QString);
    }

    impl cxx_qt::Threading for MailStatus {}
    impl cxx_qt::Initialize for MailStatus {}
}

/// The Rust side of `MailStatus`.
#[derive(Default)]
pub struct MailStatusRust {
    state: QString,
    text: QString,
    folder_text: QString,
    waiting_text: QString,
    waiting_tip: QString,
    outbox_text: QString,
    /// "Esc goes back to Inbox" while a search is shown, else empty.
    hint: QString,
    sign_in_account: QString,
    import_text: QString,
    age_text: QString,
    shown: Face,
    view: StatusView,
}

impl cxx_qt::Initialize for qobject::MailStatus {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_status(thread.clone());
        let room = hub::room();
        self.as_mut()
            .rust_mut()
            .view
            .set_room(room.one_pane(), room.opened());
        let Some(context) = context::get() else {
            tracing::error!("MailStatus created without an application context; it stays empty");
            return;
        };
        let ticks = thread.clone();
        if let Err(error) = clock::every_minute(move || ticks.queue(Self::minute).is_ok()) {
            tracing::warn!(%error, "no clock: times are only as new as the last event");
        }
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if let Event::App(AppEvent::Old { months }) = event {
                let months = *months;
                return match thread.queue(move |status| status.show_age(Some(months))) {
                    Ok(()) => Delivery::Delivered,
                    Err(_) => Delivery::Gone,
                };
            }
            let Some(news) = News::of(event) else {
                return Delivery::Delivered;
            };
            let shown = thread.queue(move |mut status| {
                if status.as_mut().rust_mut().view.take(news) {
                    status.show();
                }
            });
            match shown {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        send(Command::Mail(MailCommand::Query));
        send(Command::App(AppCommand::TellAge));
        // The changes that wait or weren't saved: they are said only when they change, which may have been before.
        send(Command::Calendar(CalendarCommand::TellAfter));
    }
}

impl qobject::MailStatus {
    /// "Bringing in mail · 38%"; empty while nothing is.
    pub(crate) fn show_import(mut self: Pin<&mut Self>, text: String) {
        if self.as_mut().rust_mut().view.set_import_text(text) {
            self.show();
        }
    }

    /// A minute went by.
    fn minute(self: Pin<&mut Self>) {
        self.show();
        hub::messages(super::messages::qobject::Messages::minute);
        hub::reading(super::reading::qobject::Reading::minute);
        hub::window_readings(super::reading::qobject::Reading::minute);
        hub::agenda_minute();
        hub::mail_files(super::mail_files::qobject::MailFiles::refresh);
        hub::search(super::search::qobject::Search::minute);
    }

    /// What the list's folder holds, the same in short, and where the selected message is there.
    pub(crate) fn show_folder(mut self: Pin<&mut Self>, text: [String; 3]) {
        self.as_mut().rust_mut().view.set_folder_text(text);
        self.show();
    }

    /// Whether the window has one pane, and whether a message is what it shows.
    pub(crate) fn show_room(mut self: Pin<&mut Self>, one_pane: bool, opened: bool) {
        self.as_mut().rust_mut().view.set_room(one_pane, opened);
        self.show();
    }

    /// How many changes of the user are not on the server yet.
    pub(crate) fn show_waiting(mut self: Pin<&mut Self>, changes: u32) {
        self.as_mut().rust_mut().view.set_waiting(changes);
        self.show();
    }

    /// What has waited for more than a day.
    pub(crate) fn show_long_waits(mut self: Pin<&mut Self>, waits: Vec<LongWait>) {
        self.as_mut().rust_mut().view.set_long_waits(waits);
        self.show();
    }

    /// How many messages wait to go out, and how many of them need the user.
    pub(crate) fn set_outbox(mut self: Pin<&mut Self>, all: usize, needing: usize) {
        self.as_mut().rust_mut().view.set_outbox(all, needing);
        self.show();
    }

    /// The outbox stands in the place of the list, or does not.
    pub(crate) fn set_outbox_shown(mut self: Pin<&mut Self>, shown: bool) {
        self.as_mut().rust_mut().view.set_outbox_shown(shown);
        self.show();
    }

    /// The calendar stands in the place of mail, or doesn't: how it stands with the calendars counts there.
    pub(crate) fn show_calendar(mut self: Pin<&mut Self>, shown: bool) {
        self.as_mut().rust_mut().view.set_calendar_shown(shown);
        self.show();
    }

    /// It is read what comes along with an event that is moved, or that is over.
    pub(crate) fn show_checking(mut self: Pin<&mut Self>, checking: bool) {
        self.as_mut().rust_mut().view.set_checking(checking);
        self.show();
    }

    /// What today holds, while the agenda is shown in place of the folder; `None` when it is not.
    pub(crate) fn show_agenda(mut self: Pin<&mut Self>, text: Option<String>) {
        self.as_mut().rust_mut().view.set_agenda_text(text);
        self.show();
    }

    /// The list of contacts and how many of their changes wait, while they are shown in place of the folder; `None` when they are not.
    pub(crate) fn show_contacts(mut self: Pin<&mut Self>, contacts: Option<(String, u32)>) {
        self.as_mut().rust_mut().view.set_contacts(contacts);
        self.show();
    }

    /// What was found and where Esc goes, while the results are shown in place of the folder; `None`
    /// when they are not.
    pub(crate) fn show_search(mut self: Pin<&mut Self>, text: Option<(String, String)>) {
        self.as_mut().rust_mut().view.set_search_text(text);
        self.show();
    }

    /// The same for a search among the events, which stands over the calendar.
    pub(crate) fn show_event_search(mut self: Pin<&mut Self>, text: Option<(String, String)>) {
        self.as_mut().rust_mut().view.set_event_search_text(text);
        self.show();
    }

    fn age_seen(self: Pin<&mut Self>) {
        self.show_age(None);
    }

    fn show_age(mut self: Pin<&mut Self>, months: Option<u32>) {
        self.as_mut().rust_mut().view.set_age(months);
        self.show();
    }

    /// Where the link under the pointer or the keyboard goes; empty when there is none.
    pub(crate) fn point_at(mut self: Pin<&mut Self>, link: &str) {
        self.as_mut().rust_mut().view.set_link(link);
        self.show();
    }

    fn show(mut self: Pin<&mut Self>) {
        let now = Timestamp::now();
        let (next, said) = self.as_mut().rust_mut().view.face(now, Instant::now());
        let tip = self.rust().view.waiting_tip(&Calendar::system(now));
        let tip = QString::from(&tip);
        if self.rust().waiting_tip != tip {
            self.as_mut().rust_mut().waiting_tip = tip;
            self.as_mut().waiting_tip_changed();
        }
        let before = std::mem::replace(&mut self.as_mut().rust_mut().shown, next.clone());
        if before.text != next.text {
            self.as_mut().rust_mut().text = QString::from(&next.text);
            self.as_mut().text_changed();
        }
        if before.folder_text != next.folder_text {
            self.as_mut().rust_mut().folder_text = QString::from(&next.folder_text);
            self.as_mut().folder_text_changed();
        }
        if before.waiting_text != next.waiting_text {
            self.as_mut().rust_mut().waiting_text = QString::from(&next.waiting_text);
            self.as_mut().waiting_text_changed();
        }
        if before.outbox_text != next.outbox_text {
            self.as_mut().rust_mut().outbox_text = QString::from(&next.outbox_text);
            self.as_mut().outbox_text_changed();
        }
        if before.hint != next.hint {
            self.as_mut().rust_mut().hint = QString::from(&next.hint);
            self.as_mut().hint_changed();
        }
        if before.sign_in_account != next.sign_in_account {
            self.as_mut().rust_mut().sign_in_account = QString::from(&next.sign_in_account);
            self.as_mut().sign_in_account_changed();
        }
        if before.import_text != next.import_text {
            self.as_mut().rust_mut().import_text = QString::from(&next.import_text);
            self.as_mut().import_text_changed();
        }
        if before.age_text != next.age_text {
            self.as_mut().rust_mut().age_text = QString::from(&next.age_text);
            self.as_mut().age_text_changed();
        }
        if before.state != next.state {
            tracing::debug!(state = next.state, "sync state shown");
            self.as_mut().rust_mut().state = QString::from(next.state);
            self.as_mut().state_changed();
        }
        if let Some(text) = said {
            self.announcement(QString::from(&text));
        }
    }
}
