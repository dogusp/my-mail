//! `CalendarSettings`: the QML singleton of Settings → Calendar (ARCHITECTURE §9.14, DESIGN §3.31). What it shows and what a choice changes
//! is worked out in `calendar_settings_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QVariant};
use my_mail_core::calendar::{CalendarChange, CalendarCommand, CalendarEvent};
use my_mail_core::{Command, Event, SettingChange, Timestamp};

use super::calendar_settings_view::{CalendarSettingsView, Face, HoursEnd};
use super::hub;
use super::sign_in::send;
use super::values::{ToQt, show_face};
use super::when::Calendar;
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
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QStringList, week_starts, READ, NOTIFY)]
        #[qproperty(i32, week_start, READ, NOTIFY)]
        #[qproperty(QVariant, days, READ, NOTIFY)]
        #[qproperty(QString, from_text, READ, NOTIFY)]
        #[qproperty(QString, until_text, READ, NOTIFY)]
        #[qproperty(QString, hours_problem, READ, NOTIFY)]
        #[qproperty(QString, mailbox_text, READ, NOTIFY)]
        #[qproperty(bool, week_numbers, READ, NOTIFY)]
        #[qproperty(QString, zone_text, READ, NOTIFY)]
        #[qproperty(QStringList, calendars, READ, NOTIFY)]
        #[qproperty(i32, calendar, READ, NOTIFY)]
        #[qproperty(QStringList, reminders, READ, NOTIFY)]
        #[qproperty(i32, reminder, READ, NOTIFY)]
        #[qproperty(bool, online, READ, NOTIFY)]
        type CalendarSettings = super::CalendarSettingsRust;

        /// The page is shown: the core tells what counts, and goes on doing so.
        #[qinvokable]
        fn open(self: Pin<&mut CalendarSettings>);

        /// Nobody looks any more.
        #[qinvokable]
        fn close(self: Pin<&mut CalendarSettings>);

        /// The day the week begins with; the first row is the desktop's.
        #[qinvokable]
        fn set_week_start(self: Pin<&mut CalendarSettings>, index: i32);

        /// One works on that day from now on, or no longer.
        #[qinvokable]
        fn toggle_day(self: Pin<&mut CalendarSettings>, index: i32);

        /// When work begins, as it is typed.
        #[qinvokable]
        fn set_from(self: Pin<&mut CalendarSettings>, text: &QString);

        /// When it ends.
        #[qinvokable]
        fn set_until(self: Pin<&mut CalendarSettings>, text: &QString);

        /// Whether the numbers of the weeks are shown.
        #[qinvokable]
        fn set_week_numbers(self: Pin<&mut CalendarSettings>, on: bool);

        /// Where new events go.
        #[qinvokable]
        fn set_calendar(self: Pin<&mut CalendarSettings>, index: i32);

        /// How long before the start new events remind.
        #[qinvokable]
        fn set_reminder(self: Pin<&mut CalendarSettings>, index: i32);

        /// Whether new events get a link for an online meeting once somebody is invited.
        #[qinvokable]
        fn set_online(self: Pin<&mut CalendarSettings>, on: bool);
    }

    impl cxx_qt::Threading for CalendarSettings {}
    impl cxx_qt::Initialize for CalendarSettings {}
}

/// The Rust side of `CalendarSettings`.
#[derive(Default)]
pub struct CalendarSettingsRust {
    week_starts: QStringList,
    week_start: i32,
    days: QVariant,
    from_text: QString,
    until_text: QString,
    hours_problem: QString,
    mailbox_text: QString,
    week_numbers: bool,
    zone_text: QString,
    calendars: QStringList,
    calendar: i32,
    reminders: QStringList,
    reminder: i32,
    online: bool,
    face: Face,
    view: CalendarSettingsView,
}

/// Keeps a choice; the settings have it at once.
pub(super) fn change(change: Option<CalendarChange>) {
    if let Some(change) = change {
        hub::change_setting(SettingChange::Calendar(change));
    }
}

fn is_shown(is_shown: bool) {
    send(Command::Calendar(CalendarCommand::Preferences { is_shown }));
}

impl cxx_qt::Initialize for qobject::CalendarSettings {
    fn initialize(mut self: Pin<&mut Self>) {
        // An array from the start.
        self.as_mut().rust_mut().days = Face::default().days.to_qt();
        self.as_mut().refresh_settings();
        let thread = self.qt_thread();
        hub::attach_calendar_settings(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "CalendarSettings created without an application context; it shows the defaults"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::Calendar(CalendarEvent::Preferences(_) | CalendarEvent::Calendars(_))
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let told = thread.queue(move |settings| {
                settings.with(|view| {
                    view.apply(&event);
                });
            });
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
    }
}

impl qobject::CalendarSettings {
    /// Lets the page do something, then shows what counts now.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut CalendarSettingsView)) {
        call(&mut self.as_mut().rust_mut().view);
        let calendar = Calendar::system(Timestamp::now());
        let settings = hub::settings().calendar;
        let next = self.view.face(&settings, &calendar);
        if self.face == next {
            return;
        }
        tracing::debug!(
            week_start = next.week_start,
            week_numbers = next.week_numbers,
            second_zone = settings.second_zone.is_some(),
            hours_wrong = !next.hours_problem.is_empty(),
            "calendar settings shown"
        );
        show_face!(self, next, {
            week_starts => week_starts_changed,
            week_start => week_start_changed,
            days => days_changed,
            from_text => from_text_changed,
            until_text => until_text_changed,
            hours_problem => hours_problem_changed,
            mailbox_text => mailbox_text_changed,
            week_numbers => week_numbers_changed,
            zone_text => zone_text_changed,
            calendars => calendars_changed,
            calendar => calendar_changed,
            reminders => reminders_changed,
            reminder => reminder_changed,
            online => online_changed,
        });
    }

    /// Shows the settings as they are now.
    pub(crate) fn refresh_settings(self: Pin<&mut Self>) {
        self.with(|_| ());
    }

    fn open(self: Pin<&mut Self>) {
        is_shown(true);
        self.with(CalendarSettingsView::turned);
    }

    fn close(self: Pin<&mut Self>) {
        is_shown(false);
        self.with(CalendarSettingsView::turned);
    }

    fn set_week_start(self: Pin<&mut Self>, index: i32) {
        let settings = hub::settings().calendar;
        self.with(|_| change(CalendarSettingsView::week_start(index, &settings)));
    }

    fn toggle_day(self: Pin<&mut Self>, index: i32) {
        let settings = hub::settings().calendar;
        self.with(|view| change(view.toggle_day(index, &settings)));
    }

    fn type_hours(self: Pin<&mut Self>, end: HoursEnd, text: &QString) {
        let settings = hub::settings().calendar;
        let text = text.to_string();
        self.with(|view| change(view.type_hours(end, &text, &settings)));
    }

    fn set_from(self: Pin<&mut Self>, text: &QString) {
        self.type_hours(HoursEnd::From, text);
    }

    fn set_until(self: Pin<&mut Self>, text: &QString) {
        self.type_hours(HoursEnd::Until, text);
    }

    fn set_week_numbers(self: Pin<&mut Self>, on: bool) {
        self.with(|_| change(Some(CalendarChange::WeekNumbers(on))));
    }

    fn set_calendar(self: Pin<&mut Self>, index: i32) {
        // The list of the left pane asks for it, and says what goes wrong.
        if let Some(calendar) = self.view.calendar(index) {
            hub::calendars(move |calendars| calendars.use_for_new(calendar));
        }
    }

    fn set_reminder(self: Pin<&mut Self>, index: i32) {
        self.with(|_| change(CalendarSettingsView::reminder(index)));
    }

    fn set_online(self: Pin<&mut Self>, on: bool) {
        self.with(|_| change(Some(CalendarChange::Online(on))));
    }
}
