//! `QuickEvent`: the QML singleton behind the small panel for a new event (DESIGN §3.29, "Quick"). The day and the time are read from
//! what is typed; the event stands in the grid meanwhile.

use core::pin::Pin;
use std::collections::VecDeque;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::calendar::{
    Act, CalendarEvent, EventDraft, EventTime, EventWish, ListedCalendar, Quick, Wall, on_the_wall,
    read_title,
};
use my_mail_core::{CalendarId, CalendarTime, Command, Event, OccurrenceTime, Timestamp};

use super::agenda_text;
use super::calendar_change::About;
use super::calendar_change_text::{Doing, quoted};
use super::calendar_text::{Names, Words, shape};
use super::calendar_view::editing::{HOUR, NewEvent, later, moment, when};
use super::event_desk::Opening;
use super::event_forms;
use super::hub;
use super::mail_data::MailData;
use super::reading_view::{Notice, Offer};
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
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, when_text, READ, NOTIFY)]
        #[qproperty(QString, calendar_text, READ, NOTIFY)]
        #[qproperty(QString, shape, READ, NOTIFY)]
        #[qproperty(QString, colour, READ, NOTIFY)]
        #[qproperty(QString, read_text, READ, NOTIFY)]
        #[qproperty(QVariant, calendars, READ, NOTIFY)]
        #[qproperty(bool, can_save, READ, NOTIFY)]
        #[qproperty(bool, has_form, READ, NOTIFY)]
        type QuickEvent = super::QuickEventRust;

        /// This was typed.
        #[qinvokable]
        fn set_title(self: Pin<&mut QuickEvent>, text: &QString);

        /// Another calendar.
        #[qinvokable]
        fn choose_calendar(self: Pin<&mut QuickEvent>, index: i32);

        /// `Enter`.
        #[qinvokable]
        fn save(self: Pin<&mut QuickEvent>);

        /// The form goes on with it.
        #[qinvokable]
        fn more_options(self: Pin<&mut QuickEvent>);

        /// The panel was closed: the event goes, and what was typed can be brought back with the toast's Undo.
        #[qinvokable]
        fn close(self: Pin<&mut QuickEvent>);

        /// It closes, and nothing is thrown away.
        #[qsignal]
        fn finished(self: Pin<&mut QuickEvent>);
    }

    impl cxx_qt::Threading for QuickEvent {}
    impl cxx_qt::Initialize for QuickEvent {}
}

/// One of the calendars that take events.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    text: String,
    shape: &'static str,
    colour: &'static str,
    chosen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Places(Vec<Place>);

impl ToQt for Places {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(|one| {
            object([
                ("text", text(&one.text)),
                ("shape", text(one.shape)),
                ("colour", text(one.colour)),
                ("chosen", QVariant::from(&one.chosen)),
            ])
        }))
    }
}

/// The properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Face {
    title: String,
    when_text: String,
    calendar_text: String,
    shape: &'static str,
    colour: &'static str,
    read_text: String,
    calendars: Places,
    can_save: bool,
}

/// An event that was thrown away before it was saved, for "Undo".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Thrown {
    time: OccurrenceTime,
    typed: String,
    calendar: Option<CalendarId>,
}

/// "Discarded “Lunch with Sam”", with the way back to it.
fn tell_discarded(title: &str, thrown: Thrown) {
    hub::tell(Notice {
        text: format!("Discarded {}", quoted(title)),
        offer: Some(("Undo", Offer::QuickEvent(thrown))),
        error: false,
        undoable: true,
    });
}

/// "Couldn't save “Lunch with Sam”.", with the way back to it when no panel shows it.
fn not_saved(why: String, made: Made) -> Notice {
    let offer = match made {
        Made::Lost(_, thrown) => Some(("Try again", Offer::QuickEvent(thrown))),
        Made::Over | Made::Stays => None,
    };
    Notice {
        offer,
        ..Notice::error(why)
    }
}

/// Writes on it, in the calendar.
pub(crate) fn bring_back(thrown: Thrown) {
    hub::run_command("show-calendar");
    hub::quick_event(move |quick: Pin<&mut qobject::QuickEvent>| quick.again(&thrown));
}

/// An event that was sent off, until the core has answered.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Saving {
    title: String,
    /// What was typed: it is here until it is known to be stored.
    typed: Thrown,
    /// The panel still shows it.
    is_shown: bool,
}

/// What an answer of the core means for the panel.
#[derive(Debug, PartialEq, Eq)]
enum Made {
    /// The panel is done with it.
    Over,
    /// The panel stays as it is: with what was typed, or with another event.
    Stays,
    /// It isn't stored, and no panel shows it any more: its title and what was typed.
    Lost(String, Thrown),
}

/// The panel without Qt.
#[derive(Debug, Default)]
struct QuickLogic {
    data: MailData,
    calendars: Vec<ListedCalendar>,
    /// The time it was begun at.
    time: Option<OccurrenceTime>,
    typed: String,
    /// The one chosen last, also for the next event.
    calendar: Option<CalendarId>,
    /// Those that were sent off, the first one first: the core answers in that order.
    saving: VecDeque<Saving>,
}

/// The title without what was read from it, and when the event is then.
fn read(
    typed: &str,
    begun: OccurrenceTime,
    calendar: &Calendar,
    wall: &Wall,
) -> (Quick, OccurrenceTime) {
    let today = calendar
        .today()
        .unwrap_or_else(|| wall.day_of(calendar.now()));
    let quick = read_title(typed.trim(), today, calendar.date_order());
    let first = match begun {
        OccurrenceTime::AllDay(first, _) => first,
        OccurrenceTime::Timed(start, _) => wall.day_of(start),
    };
    let day = quick.day.unwrap_or(first);
    let time = match (quick.from, begun) {
        (Some(from), _) => {
            let start = moment(day, from, wall);
            let end = match quick.until {
                Some(until) if until > from => moment(day, until, wall),
                Some(until) => moment(day.plus(1), until, wall),
                // As long as it was, for a time that was chosen in the grid.
                None => match begun {
                    OccurrenceTime::Timed(from, until) => {
                        later(start, until.unix_millis() - from.unix_millis())
                    }
                    OccurrenceTime::AllDay(..) => later(start, HOUR),
                },
            };
            OccurrenceTime::Timed(start, end)
        }
        (None, OccurrenceTime::AllDay(first, until)) => {
            let days = until.epoch_days() - first.epoch_days();
            OccurrenceTime::AllDay(day, day.plus(days))
        }
        (None, OccurrenceTime::Timed(start, end)) if quick.day.is_some() => {
            let at = moment(day, wall.at(start).minute, wall);
            OccurrenceTime::Timed(at, later(at, end.unix_millis() - start.unix_millis()))
        }
        (None, begun) => begun,
    };
    (quick, time)
}

impl QuickLogic {
    fn takes(&self) -> impl Iterator<Item = &ListedCalendar> {
        let calendars = self.calendars.iter();
        calendars.filter(|one| one.rights.add && !one.is_going)
    }

    /// The calendars are these now. Whoever chose another one for new events wants it here too.
    fn set_calendars(&mut self, listed: Vec<ListedCalendar>) {
        let for_new = |all: &[ListedCalendar]| {
            all.iter()
                .find(|one| one.offers.is_for_new)
                .map(|one| one.id)
        };
        if !self.calendars.is_empty() && for_new(&self.calendars) != for_new(&listed) {
            self.calendar = None;
        }
        self.calendars = listed;
    }

    /// Where it goes: the calendar chosen here last, else the one for new events.
    fn place(&self) -> Option<&ListedCalendar> {
        let chosen = self.takes().find(|one| Some(one.id) == self.calendar);
        let for_new = || self.takes().find(|one| one.offers.is_for_new);
        chosen.or_else(for_new).or_else(|| self.takes().next())
    }

    fn begin(&mut self, time: OccurrenceTime, typed: &str) {
        self.time = Some(time);
        typed.clone_into(&mut self.typed);
        self.leave();
    }

    /// The panel doesn't show any more what is being saved.
    fn leave(&mut self) {
        for one in &mut self.saving {
            one.is_shown = false;
        }
    }

    /// The event in the panel was sent off, and the core has not answered.
    fn is_saving(&self) -> bool {
        self.saving.iter().any(|one| one.is_shown)
    }

    /// What stands in the panel, as it can be brought back.
    fn thrown(&self, time: OccurrenceTime) -> Thrown {
        Thrown {
            time,
            typed: self.typed.clone(),
            calendar: self.calendar,
        }
    }

    /// The panel was closed. What was typed can be brought back, with the title it would have had; not when nothing was, or when it is
    /// being saved: then it is not thrown away, and comes back by [`Self::made`] when it can't be stored.
    fn throw_away(&mut self, calendar: &Calendar, wall: &Wall) -> Option<(String, Thrown)> {
        let time = self.time.take()?;
        if self.is_saving() {
            self.leave();
            return None;
        }
        if self.typed.trim().is_empty() {
            return None;
        }
        let (quick, _) = read(&self.typed, time, calendar, wall);
        Some((quick.title, self.thrown(time)))
    }

    fn bring_back(&mut self, thrown: &Thrown) {
        self.begin(thrown.time, &thrown.typed);
        self.calendar = thrown.calendar;
    }

    fn name(&self, one: &ListedCalendar) -> String {
        format!("{} · {}", self.data.name(one.account), one.name)
    }

    fn face(&self, calendar: &Calendar, wall: &Wall) -> Face {
        let (Some(begun), Some(place)) = (self.time, self.place()) else {
            return Face::default();
        };
        let (quick, time) = read(&self.typed, begun, calendar, wall);
        let in_words = match time {
            OccurrenceTime::AllDay(first, until) => CalendarTime::AllDay { first, until },
            OccurrenceTime::Timed(start, end) => CalendarTime::Timed { start, end },
        };
        let what = match (quick.day.is_some(), quick.from.is_some()) {
            (false, false) => "",
            (true, false) => "The day was",
            (false, true) => "The time was",
            (true, true) => "The day and the time were",
        };
        Face {
            title: self.typed.clone(),
            when_text: agenda_text::when(in_words, None, calendar.today(), calendar),
            calendar_text: self.name(place),
            shape: shape(place.look.shape),
            colour: place.look.colour(),
            read_text: if what.is_empty() {
                String::new()
            } else {
                format!(
                    "{what} read from what you typed. The title will be “{}”.",
                    quick.title
                )
            },
            calendars: Places(
                self.takes()
                    .map(|one| Place {
                        text: self.name(one),
                        shape: shape(one.look.shape),
                        colour: one.look.colour(),
                        chosen: one.id == place.id,
                    })
                    .collect(),
            ),
            can_save: !self.is_saving(),
        }
    }

    /// The event as it stands in the grid.
    fn new_event(&self, calendar: &Calendar, wall: &Wall) -> Option<NewEvent> {
        let (begun, place) = (self.time?, self.place()?);
        let (quick, time) = read(&self.typed, begun, calendar, wall);
        Some(NewEvent {
            time,
            title: quick.title,
            account: place.account,
            calendar: place.id,
            look: place.look,
        })
    }

    /// The core stored what was sent off first, or didn't. An answer to an event before the one that is written now says nothing of this one.
    fn made(&mut self, is_made: bool) -> Made {
        match (self.saving.pop_front(), is_made) {
            (Some(one), true) if one.is_shown => {
                self.time = None;
                Made::Over
            }
            (Some(one), false) if !one.is_shown && !one.typed.typed.trim().is_empty() => {
                Made::Lost(one.title, one.typed)
            }
            _ => Made::Stays,
        }
    }

    /// The form goes on with what stands here; nothing while it is being saved.
    fn more(&mut self, calendar: &Calendar, wall: &Wall) -> Option<Opening> {
        if self.is_saving() {
            return None;
        }
        let new = self.new_event(calendar, wall)?;
        (self.time, self.calendar) = (None, Some(new.calendar));
        Some(Opening::New {
            calendar: Some(new.calendar),
            time: new.time,
            title: new.title,
            with_people: false,
        })
    }

    /// What is asked of the core; once, until it answered.
    fn save(&mut self, calendar: &Calendar, wall: &Wall) -> Option<(Act, About)> {
        if self.is_saving() {
            return None;
        }
        let new = self.new_event(calendar, wall)?;
        let time: EventTime = on_the_wall(new.time, wall)?;
        let names = Names::default();
        let words = Words {
            calendar,
            wall,
            names: &names,
        };
        self.calendar = Some(new.calendar);
        let typed = self.thrown(self.time?);
        self.saving.push_back(Saving {
            title: new.title.clone(),
            typed,
            is_shown: true,
        });
        let draft = EventDraft {
            time,
            says: EventWish {
                title: Some(new.title.clone()),
                ..EventWish::default()
            },
        };
        let about = About {
            title: new.title,
            calendar: Some(new.calendar),
            doing: Doing::Make(when(new.time, &words)),
            day: None,
            dropped: None,
            row: -1,
        };
        Some((
            Act::Make {
                calendar: new.calendar,
                draft: Box::new(draft),
            },
            about,
        ))
    }
}

/// The Rust side of `QuickEvent`.
pub struct QuickEventRust {
    title: QString,
    when_text: QString,
    calendar_text: QString,
    shape: QString,
    colour: QString,
    read_text: QString,
    calendars: QVariant,
    can_save: bool,
    /// "More options" leads to the form.
    has_form: bool,
    face: Face,
    logic: QuickLogic,
}

impl Default for QuickEventRust {
    fn default() -> Self {
        Self {
            title: QString::default(),
            when_text: QString::default(),
            calendar_text: QString::default(),
            shape: QString::default(),
            colour: QString::default(),
            read_text: QString::default(),
            calendars: Places::default().to_qt(),
            can_save: false,
            has_form: true,
            face: Face::default(),
            logic: QuickLogic::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::QuickEvent {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_quick_event(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("QuickEvent created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_) | Event::Calendar(CalendarEvent::Calendars(_))
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let told = thread.queue(move |quick| {
                quick.with(|logic, _, _| match event {
                    Event::Calendar(CalendarEvent::Calendars(listed)) => {
                        logic.set_calendars(listed);
                    }
                    event => {
                        logic.data.apply(&event);
                    }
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

impl qobject::QuickEvent {
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut QuickLogic, &Calendar, &Wall)) {
        let (calendar, wall) = (Calendar::system(Timestamp::now()), Wall::system());
        call(&mut self.as_mut().rust_mut().logic, &calendar, &wall);
        let next = self.logic.face(&calendar, &wall);
        show_face!(self, next, {
            title => title_changed,
            when_text => when_text_changed,
            calendars => calendars_changed,
            shape => shape_changed,
            colour => colour_changed,
            calendar_text => calendar_text_changed,
            read_text => read_text_changed,
            can_save => can_save_changed,
        });
    }

    /// The grid shows it as it is now.
    fn stand(self: Pin<&mut Self>, begins: bool) {
        let (calendar, wall) = (Calendar::system(Timestamp::now()), Wall::system());
        let new = self.logic.new_event(&calendar, &wall);
        if new.is_some() || !begins {
            hub::calendar_view(move |view| view.set_new(new, begins));
        }
    }

    /// A new event at this time, with what was typed already. Without a calendar that takes it there is none.
    pub(crate) fn begin(mut self: Pin<&mut Self>, time: OccurrenceTime, typed: &str) {
        self.as_mut().with(|logic, _, _| logic.begin(time, typed));
        self.stand(true);
    }

    fn set_title(mut self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.as_mut().with(|logic, _, _| logic.typed = text);
        self.stand(false);
    }

    fn choose_calendar(mut self: Pin<&mut Self>, index: i32) {
        self.as_mut().with(|logic, _, _| {
            let chosen = usize::try_from(index)
                .ok()
                .and_then(|index| logic.takes().nth(index))
                .map(|one| one.id);
            logic.calendar = chosen.or(logic.calendar);
        });
        self.stand(false);
    }

    fn save(self: Pin<&mut Self>) {
        self.with(|logic, calendar, wall| {
            if let Some((act, about)) = logic.save(calendar, wall) {
                hub::calendar_question(move |question| question.ask(act, about));
            }
        });
    }

    /// The core stored it, or didn't: then the panel stays with what was typed, and where it is closed already the toast has it.
    pub(crate) fn made(mut self: Pin<&mut Self>, is_made: bool) {
        let mut made = Made::Stays;
        self.as_mut().with(|logic, _, _| made = logic.made(is_made));
        match made {
            Made::Over => {
                self.as_mut().finished();
                self.stand(false);
            }
            Made::Stays => {}
            Made::Lost(title, thrown) => tell_discarded(&title, thrown),
        }
    }

    /// The core couldn't store it, and says why. Where the panel is closed already the toast leads back to what was typed.
    pub(crate) fn not_made(mut self: Pin<&mut Self>, why: String) {
        let mut made = Made::Stays;
        self.as_mut().with(|logic, _, _| made = logic.made(false));
        hub::tell(not_saved(why, made));
    }

    fn more_options(mut self: Pin<&mut Self>) {
        let mut form = None;
        self.as_mut()
            .with(|logic, calendar, wall| form = logic.more(calendar, wall));
        if let Some(form) = form {
            self.as_mut().finished();
            self.stand(false);
            event_forms::open(form);
        }
    }

    fn close(mut self: Pin<&mut Self>) {
        let mut thrown = None;
        self.as_mut()
            .with(|logic, calendar, wall| thrown = logic.throw_away(calendar, wall));
        self.stand(false);
        if let Some((title, thrown)) = thrown {
            tell_discarded(&title, thrown);
        }
    }

    /// "Undo" of that: the panel is there again, with what was typed.
    fn again(mut self: Pin<&mut Self>, thrown: &Thrown) {
        self.as_mut().with(|logic, _, _| logic.bring_back(thrown));
        self.stand(true);
    }
}

#[cfg(test)]
#[path = "quick_event_tests.rs"]
mod tests;
