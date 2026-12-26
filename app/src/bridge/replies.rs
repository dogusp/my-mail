//! `Replies`: the QML singleton of Settings → Automatic replies (ARCHITECTURE §9.13), with the objects of
//! its pickers. What it shows and does is worked out in `replies_view.rs`.

use core::pin::Pin;
use std::cell::RefCell;

use cxx::UniquePtr;
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QList, QString, QStringList, QVariant};
use my_mail_core::{AccountId, Command, Day, Event, RepliesCommand, Timestamp};

use super::desktop::parent_window;
use super::hub;
use super::replies_day::qobject::{RepliesDay, new_replies_day};
use super::replies_times::qobject::{RepliesTimes, new_replies_times};
use super::replies_view::{Effect, End, Face, RepliesView};
use super::replies_zones::qobject::{RepliesZones, new_replies_zones};
use super::sign_in::send;
use super::values::{ToQt, part, show_face};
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
        include!("cxx-qt-lib/qlist.h");
        /// A list of switches.
        type QList_bool = cxx_qt_lib::QList<bool>;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QStringList, account_titles, READ, NOTIFY)]
        #[qproperty(QList_bool, accounts_on, READ, NOTIFY)]
        #[qproperty(i32, account, READ, NOTIFY)]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, page_title, READ, NOTIFY)]
        #[qproperty(QString, page_note, READ, NOTIFY)]
        #[qproperty(QString, page_action, READ, NOTIFY)]
        #[qproperty(QString, notice, READ, NOTIFY)]
        #[qproperty(QString, notice_kind, READ, NOTIFY)]
        #[qproperty(QString, notice_action, READ, NOTIFY)]
        #[qproperty(i32, mode, READ, NOTIFY)]
        #[qproperty(QString, mode_note, READ, NOTIFY)]
        #[qproperty(QString, from_day, READ, NOTIFY)]
        #[qproperty(QString, from_time, READ, NOTIFY)]
        #[qproperty(QString, until_day, READ, NOTIFY)]
        #[qproperty(QString, until_time, READ, NOTIFY)]
        #[qproperty(QString, date_problem, READ, NOTIFY)]
        #[qproperty(QString, zone_text, READ, NOTIFY)]
        #[qproperty(QStringList, text_names, READ, NOTIFY)]
        #[qproperty(i32, text, READ, NOTIFY)]
        #[qproperty(i32, audience, READ, NOTIFY)]
        #[qproperty(QString, unheard_text, READ, NOTIFY)]
        #[qproperty(QString, narrowed_text, READ, NOTIFY)]
        #[qproperty(bool, can_copy_other, READ, NOTIFY)]
        #[qproperty(QString, text_missing, READ, NOTIFY)]
        #[qproperty(QString, save_text, READ, NOTIFY)]
        #[qproperty(bool, can_save, READ, NOTIFY)]
        #[qproperty(bool, can_discard, READ, NOTIFY)]
        #[qproperty(bool, saving, READ, NOTIFY)]
        #[qproperty(QString, foot_text, READ, NOTIFY)]
        #[qproperty(QString, foot_kind, READ, NOTIFY)]
        #[qproperty(QString, html, READ, NOTIFY)]
        #[qproperty(QVariant, day, READ = day, CONSTANT)]
        #[qproperty(QVariant, times, READ = times, CONSTANT)]
        #[qproperty(QVariant, zones, READ = zones, CONSTANT)]
        type Replies = super::RepliesRust;

        /// The month a day is chosen in.
        fn day(self: &Replies) -> QVariant;

        /// The times of a day.
        fn times(self: &Replies) -> QVariant;

        /// The time zones.
        fn zones(self: &Replies) -> QVariant;

        /// The page is seen: the core reads what the server has.
        #[qinvokable]
        fn open(self: Pin<&mut Replies>);

        /// It is not any more.
        #[qinvokable]
        fn close(self: Pin<&mut Replies>);

        /// Shows the account in this place.
        #[qinvokable]
        fn select_account(self: Pin<&mut Replies>, index: i32);

        /// The page's button, or that of the bar over the form.
        #[qinvokable]
        fn act(self: Pin<&mut Replies>);

        /// Off, on or between two dates. Off is done at once.
        #[qinvokable]
        fn set_mode(self: Pin<&mut Replies>, index: i32);

        /// Edits the text for the organisation, or that for everyone else.
        #[qinvokable]
        fn select_text(self: Pin<&mut Replies>, index: i32);

        /// The text as it is in the editor.
        #[qinvokable]
        fn set_html(self: Pin<&mut Replies>, text: &QString);

        /// Of what was pasted into the text only the words came.
        #[qinvokable]
        fn pasted_in_part(self: Pin<&mut Replies>);

        /// Who outside the organisation gets one.
        #[qinvokable]
        fn set_audience(self: Pin<&mut Replies>, index: i32);

        /// The organisation's text for everyone else, too.
        #[qinvokable]
        fn copy_other(self: Pin<&mut Replies>);

        /// Turns them on, or saves the changes.
        #[qinvokable]
        fn save(self: Pin<&mut Replies>);

        /// Back to what the server has.
        #[qinvokable]
        fn discard(self: Pin<&mut Replies>);

        /// The editor has to load `html`: it is another text.
        #[qsignal]
        fn content_replaced(self: Pin<&mut Replies>);

        /// Another account comes now: what is typed in the editor belongs to the one before.
        #[qsignal]
        fn leaving(self: Pin<&mut Replies>);

        /// The dates cannot be saved: the focus goes to them.
        #[qsignal]
        fn dates_refused(self: Pin<&mut Replies>);

        /// Something a screen reader says.
        #[qsignal]
        fn announcement(self: Pin<&mut Replies>, text: QString);
    }

    impl cxx_qt::Threading for Replies {}
    impl cxx_qt::Initialize for Replies {}
}

thread_local! {
    /// The page: this object shows it, and its pickers start with what is in its form.
    static VIEW: RefCell<RepliesView> = RefCell::new(RepliesView::default());
}

fn with<R>(call: impl FnOnce(&mut RepliesView) -> R) -> R {
    VIEW.with(|view| call(&mut view.borrow_mut()))
}

/// An end of the time between two dates, as its picker starts: the day and the time.
pub(crate) fn end_of(end: End) -> Option<(Option<Day>, (u8, u8))> {
    let minute = with(|view| view.end(end))?;
    Some((minute.date(), (minute.hour, minute.minute)))
}

/// The Rust side of `Replies`.
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub struct RepliesRust {
    account_titles: QStringList,
    accounts_on: QList<bool>,
    account: i32,
    state: QString,
    page_title: QString,
    page_note: QString,
    page_action: QString,
    notice: QString,
    notice_kind: QString,
    notice_action: QString,
    mode: i32,
    mode_note: QString,
    from_day: QString,
    from_time: QString,
    until_day: QString,
    until_time: QString,
    date_problem: QString,
    zone_text: QString,
    text_names: QStringList,
    text: i32,
    audience: i32,
    unheard_text: QString,
    narrowed_text: QString,
    can_copy_other: bool,
    text_missing: QString,
    save_text: QString,
    can_save: bool,
    can_discard: bool,
    saving: bool,
    foot_text: QString,
    foot_kind: QString,
    html: QString,
    day: UniquePtr<RepliesDay>,
    times: UniquePtr<RepliesTimes>,
    zones: UniquePtr<RepliesZones>,
    face: Face,
}

impl Default for RepliesRust {
    fn default() -> Self {
        let face = with(|view| view.face(&Calendar::system(Timestamp::now())));
        Self {
            account_titles: face.account_titles.to_qt(),
            accounts_on: face.accounts_on.to_qt(),
            account: face.account.to_qt(),
            state: face.state.to_qt(),
            page_title: face.page_title.to_qt(),
            page_note: face.page_note.to_qt(),
            page_action: face.page_action.to_qt(),
            notice: face.notice.to_qt(),
            notice_kind: face.notice_kind.to_qt(),
            notice_action: face.notice_action.to_qt(),
            mode: face.mode.to_qt(),
            mode_note: face.mode_note.to_qt(),
            from_day: face.from_day.to_qt(),
            from_time: face.from_time.to_qt(),
            until_day: face.until_day.to_qt(),
            until_time: face.until_time.to_qt(),
            date_problem: face.date_problem.to_qt(),
            zone_text: face.zone_text.to_qt(),
            text_names: face.text_names.to_qt(),
            text: face.text.to_qt(),
            audience: face.audience.to_qt(),
            unheard_text: face.unheard_text.to_qt(),
            narrowed_text: face.narrowed_text.to_qt(),
            can_copy_other: face.can_copy_other.to_qt(),
            text_missing: face.text_missing.to_qt(),
            save_text: face.save_text.to_qt(),
            can_save: face.can_save.to_qt(),
            can_discard: face.can_discard.to_qt(),
            saving: face.saving.to_qt(),
            foot_text: face.foot_text.to_qt(),
            foot_kind: face.foot_kind.to_qt(),
            html: QString::default(),
            day: new_replies_day(),
            times: new_replies_times(),
            zones: new_replies_zones(),
            face,
        }
    }
}

impl cxx_qt::Initialize for qobject::Replies {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_replies(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Replies created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(event, Event::Accounts(_) | Event::Replies(_)) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |replies| replies.apply(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        send(Command::Replies(RepliesCommand::Query));
    }
}

pub(crate) fn picker<T: cxx::memory::UniquePtrTarget>(picker: &UniquePtr<T>) -> QVariant {
    // SAFETY: the three are objects of the bridge, and go with this one.
    picker
        .as_ref()
        .map_or_else(QVariant::default, |picker| unsafe { part(picker) })
}

impl qobject::Replies {
    fn day(&self) -> QVariant {
        picker(&self.day)
    }

    fn times(&self) -> QVariant {
        picker(&self.times)
    }

    fn zones(&self) -> QVariant {
        picker(&self.zones)
    }

    fn apply(mut self: Pin<&mut Self>, event: &Event) {
        if matches!(event, Event::Accounts(_)) {
            self.as_mut().leaving();
        }
        let calendar = Calendar::system(Timestamp::now());
        if let Some(effects) = with(|view| view.apply(event, &calendar)) {
            self.run(effects);
        }
    }

    /// Changes the page and shows it.
    pub(crate) fn change(self: Pin<&mut Self>, call: impl FnOnce(&mut RepliesView) -> Vec<Effect>) {
        let effects = with(call);
        self.run(effects);
    }

    /// The reminder leads to the page: to the first account that has them on.
    pub(crate) fn show_on(mut self: Pin<&mut Self>) {
        self.as_mut().leaving();
        self.change(RepliesView::show_on);
    }

    /// The page of this account.
    pub(crate) fn show(mut self: Pin<&mut Self>, account: AccountId) {
        self.as_mut().leaving();
        self.change(|view| view.show(account));
    }

    fn run(mut self: Pin<&mut Self>, effects: Vec<Effect>) {
        self.as_mut().refresh();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::ContentReplaced => self.as_mut().content_replaced(),
                Effect::DatesRefused => self.as_mut().dates_refused(),
                Effect::Announce(text) => self.as_mut().announcement(QString::from(&text)),
                Effect::Tell(notice) => hub::tell(notice),
            }
        }
    }

    fn refresh(mut self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        let (next, html) = with(|view| (view.face(&calendar), QString::from(view.html())));
        if self.html != html {
            self.as_mut().rust_mut().html = html;
            self.as_mut().html_changed();
        }
        let gist = |face: &Face| (face.state, face.mode, face.can_save, face.saving);
        if gist(&self.face) != gist(&next) {
            let (state, mode, can_save, saving) = gist(&next);
            tracing::debug!(state, mode, can_save, saving, "automatic replies shown");
        }
        show_face!(self, next, {
            account_titles => account_titles_changed,
            accounts_on => accounts_on_changed,
            account => account_changed,
            state => state_changed,
            page_title => page_title_changed,
            page_note => page_note_changed,
            page_action => page_action_changed,
            notice => notice_changed,
            notice_kind => notice_kind_changed,
            notice_action => notice_action_changed,
            mode => mode_changed,
            mode_note => mode_note_changed,
            from_day => from_day_changed,
            from_time => from_time_changed,
            until_day => until_day_changed,
            until_time => until_time_changed,
            date_problem => date_problem_changed,
            zone_text => zone_text_changed,
            text_names => text_names_changed,
            text => text_changed,
            audience => audience_changed,
            unheard_text => unheard_text_changed,
            narrowed_text => narrowed_text_changed,
            can_copy_other => can_copy_other_changed,
            text_missing => text_missing_changed,
            save_text => save_text_changed,
            can_save => can_save_changed,
            can_discard => can_discard_changed,
            saving => saving_changed,
            foot_text => foot_text_changed,
            foot_kind => foot_kind_changed,
        });
    }

    fn open(self: Pin<&mut Self>) {
        self.change(RepliesView::open);
    }

    fn close(self: Pin<&mut Self>) {
        self.change(RepliesView::close);
    }

    fn select_account(self: Pin<&mut Self>, index: i32) {
        self.change(|view| view.select_account(index));
    }

    fn act(self: Pin<&mut Self>) {
        self.change(|view| view.act(parent_window()));
    }

    fn set_mode(self: Pin<&mut Self>, index: i32) {
        self.change(|view| view.set_mode(index));
    }

    fn select_text(self: Pin<&mut Self>, index: i32) {
        self.change(|view| view.select_text(index));
    }

    fn pasted_in_part(self: Pin<&mut Self>) {
        self.change(RepliesView::pasted_in_part);
    }

    fn set_html(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.change(|view| view.set_html(text));
    }

    fn set_audience(self: Pin<&mut Self>, index: i32) {
        self.change(|view| view.set_audience(index));
    }

    fn copy_other(self: Pin<&mut Self>) {
        self.change(RepliesView::copy_other);
    }

    fn save(self: Pin<&mut Self>) {
        self.change(RepliesView::save);
    }

    fn discard(self: Pin<&mut Self>) {
        self.change(RepliesView::discard);
    }
}
