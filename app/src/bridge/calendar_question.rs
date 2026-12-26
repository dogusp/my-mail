//! `CalendarQuestion`: the QML singleton that asks before a change in the calendar (ARCHITECTURE §9.14). What is asked and what comes of
//! an answer is worked out in `calendar_change.rs`; this object shows it, and calls the seconds of a change that can be taken back.

use core::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::calendar::{Act, CalendarCommand};
use my_mail_core::{Command, Event, Timestamp};

use super::calendar::qobject::CalendarView;
use super::calendar::{menu_line, show_event};
use super::calendar_change::{About, Card, ChangeLogic, Choice, Effect, Face, more_rows};
use super::calendar_change_text::Line;
use super::calendar_since;
use super::clock;
use super::event_desk::FormId;
use super::event_forms;
use super::hub;
use super::quick_event::qobject::QuickEvent;
use super::sign_in::send;
use super::values::{list, object, text};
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
        #[qproperty(i32, serial, READ, NOTIFY)]
        #[qproperty(QString, kind, READ, NOTIFY)]
        #[qproperty(QString, owner, READ, NOTIFY)]
        #[qproperty(i32, row, READ, NOTIFY)]
        #[qproperty(QString, size, READ, NOTIFY)]
        #[qproperty(bool, dragged, READ, NOTIFY)]
        #[qproperty(QString, notice, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QVariant, words, READ, NOTIFY)]
        #[qproperty(QVariant, choices, READ, NOTIFY)]
        #[qproperty(QVariant, lines, READ, NOTIFY)]
        #[qproperty(QVariant, cards, READ, NOTIFY)]
        #[qproperty(QString, card, READ, NOTIFY)]
        #[qproperty(QString, remark, READ, NOTIFY)]
        #[qproperty(QString, remember, READ, NOTIFY)]
        #[qproperty(bool, remembered, READ, NOTIFY)]
        #[qproperty(QString, message_label, READ, NOTIFY)]
        #[qproperty(QString, message, READ, NOTIFY)]
        #[qproperty(QString, act_text, READ, NOTIFY)]
        #[qproperty(QString, act_tone, READ, NOTIFY)]
        #[qproperty(bool, can_act, READ, NOTIFY)]
        #[qproperty(QString, act_note, READ, NOTIFY)]
        #[qproperty(QString, other_text, READ, NOTIFY)]
        #[qproperty(QString, back_text, READ, NOTIFY)]
        #[qproperty(QString, focused, READ, NOTIFY)]
        type CalendarQuestion = super::CalendarQuestionRust;

        /// Which meetings of a series are meant.
        #[qinvokable]
        fn choose(self: Pin<&mut CalendarQuestion>, id: &QString);

        /// One of the two cards.
        #[qinvokable]
        fn set_card(self: Pin<&mut CalendarQuestion>, id: &QString);

        /// The check box under them.
        #[qinvokable]
        fn set_remembered(self: Pin<&mut CalendarQuestion>, on: bool);

        /// A press on a day of a line, where that leads to its meeting.
        #[qinvokable]
        fn open_day(self: Pin<&mut CalendarQuestion>, line: i32, day: i32);

        /// The button of a line.
        #[qinvokable]
        fn act_line(self: Pin<&mut CalendarQuestion>, line: i32);

        /// The main button, with what was written.
        #[qinvokable]
        fn act(self: Pin<&mut CalendarQuestion>, message: &QString);

        /// The button beside it.
        #[qinvokable]
        fn other(self: Pin<&mut CalendarQuestion>);

        /// The way back: nothing changes.
        #[qinvokable]
        fn back(self: Pin<&mut CalendarQuestion>);
    }

    impl cxx_qt::Threading for CalendarQuestion {}
    impl cxx_qt::Initialize for CalendarQuestion {}
}

/// The Rust side of `CalendarQuestion`.
pub struct CalendarQuestionRust {
    serial: i32,
    kind: QString,
    owner: QString,
    row: i32,
    size: QString,
    dragged: bool,
    notice: QString,
    title: QString,
    words: QVariant,
    choices: QVariant,
    lines: QVariant,
    cards: QVariant,
    card: QString,
    remark: QString,
    remember: QString,
    remembered: bool,
    message_label: QString,
    message: QString,
    act_text: QString,
    act_tone: QString,
    can_act: bool,
    act_note: QString,
    other_text: QString,
    back_text: QString,
    focused: QString,
    face: Face,
    logic: ChangeLogic,
    /// True until nothing counts any more, for the thread that calls the seconds.
    counts: Arc<AtomicBool>,
}

fn words_value(words: &[String]) -> QVariant {
    list(words.iter().map(|one| object([("text", text(one))])))
}

fn choices_value(choices: &[Choice]) -> QVariant {
    list(
        choices
            .iter()
            .map(|one| menu_line(one.id, &one.text, &one.below, one.keys, one.group, false)),
    )
}

fn lines_value(lines: &[Line]) -> QVariant {
    list(lines.iter().map(|line| {
        let days = line
            .days
            .iter()
            .map(|(day, words)| object([("day", text(day)), ("words", text(words))]));
        let people = line.people.iter().map(|(initials, name, answer, words)| {
            object([
                ("initials", text(initials)),
                ("name", text(name)),
                ("answer", text(answer)),
                ("words", text(words)),
            ])
        });
        object([
            ("icon", text(line.icon)),
            ("warning", QVariant::from(&line.warning)),
            ("title", text(&line.title)),
            ("words", text(&line.words)),
            ("code", text(&line.code)),
            ("days", list(days)),
            ("people", list(people)),
            ("more", text(&more_rows(line))),
            ("opens", QVariant::from(&line.opens)),
            ("act", text(line.act)),
            ("above", text(&line.above)),
        ])
    }))
}

fn cards_value(cards: &[Card]) -> QVariant {
    list(cards.iter().map(|card| {
        object([
            ("id", text(card.id)),
            ("title", text(card.title)),
            ("words", text(&card.words)),
        ])
    }))
}

impl Default for CalendarQuestionRust {
    fn default() -> Self {
        let face = Face::default();
        Self {
            serial: 0,
            kind: QString::default(),
            owner: QString::default(),
            row: face.row,
            size: QString::from(face.size),
            dragged: false,
            notice: QString::default(),
            title: QString::default(),
            words: words_value(&[]),
            choices: choices_value(&[]),
            lines: lines_value(&[]),
            cards: cards_value(&[]),
            card: QString::default(),
            remark: QString::default(),
            remember: QString::default(),
            remembered: false,
            message_label: QString::default(),
            message: QString::default(),
            act_text: QString::default(),
            act_tone: QString::from(face.tone),
            can_act: true,
            act_note: QString::default(),
            other_text: QString::default(),
            back_text: QString::from(face.back),
            focused: QString::from(face.focused),
            face,
            logic: ChangeLogic::default(),
            counts: Arc::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::CalendarQuestion {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_calendar_question(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "CalendarQuestion created without an application context; it stays empty"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !ChangeLogic::wants(event) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let told = thread.queue(move |question| {
                question.with(|logic| {
                    logic.apply(&event, Timestamp::now());
                });
            });
            match told {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        // What was left at the last end may have been said before this was there.
        send(Command::Calendar(CalendarCommand::TellAfter));
    }
}

macro_rules! show {
    ($object:ident, $before:ident, $next:ident, { $($field:ident of $of:ident => $changed:ident = $value:expr),+ $(,)? }) => {{
        let mut told = Vec::<fn(Pin<&mut Self>)>::new();
        $(
            if $before.$of != $next.$of {
                $object.as_mut().rust_mut().$field = $value;
                told.push(|object| object.$changed());
            }
        )+
        for tell in told {
            tell($object.as_mut());
        }
    }};
}

impl qobject::CalendarQuestion {
    /// Lets the logic do something, then shows what came of it.
    pub(crate) fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut ChangeLogic)) {
        call(&mut self.as_mut().rust_mut().logic);
        self.as_mut().show();
        let effects = self.as_mut().rust_mut().logic.take_effects();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(Command::Calendar(command)),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::TellInTurn(notice, seen) => {
                    hub::tell_in_turn(notice, seen.map(Command::Calendar));
                }
                Effect::TellBoth(notice, second) => hub::tell_both_in_turn(notice, second),
                Effect::Count {
                    step,
                    notice,
                    second,
                    starts,
                } => {
                    hub::tell_step(step, notice, second, starts);
                    if starts {
                        self.as_mut().call_the_seconds();
                    }
                }
                Effect::CountOver(step) => hub::step_over(step),
                Effect::PutBack => hub::calendar_view(CalendarView::put_back),
                Effect::Landed => hub::calendar_view(CalendarView::landed),
                Effect::Made(is_made) => {
                    hub::quick_event(move |quick: Pin<&mut QuickEvent>| quick.made(is_made));
                }
                Effect::NotMade(why) => {
                    hub::quick_event(move |quick: Pin<&mut QuickEvent>| quick.not_made(why));
                }
                Effect::FormStays(form, why) => {
                    event_forms::run(|desk| desk.stays(form, why));
                }
                Effect::WindowStays(look) => {
                    hub::event_details(move |details| details.stays(look));
                }
                Effect::Show(Some(key), day) => show_event(key, Some(day)),
                Effect::Show(None, day) => {
                    hub::calendar_view(move |view| view.show_day(day));
                }
                Effect::LookOver(after) => {
                    let calendar = Calendar::system(Timestamp::now());
                    let seen = CalendarCommand::SeenCut { id: after.id };
                    let notice = calendar_since::unsure(&after, &calendar);
                    hub::tell_in_turn(notice, Some(Command::Calendar(seen)));
                }
                Effect::Checking(checks) => {
                    hub::status(move |status| status.show_checking(checks));
                }
                Effect::Propose(about) => {
                    hub::meeting_proposal(move |proposal| proposal.open_event(*about));
                }
                Effect::ProposalStays(key) => {
                    hub::meeting_proposal(move |proposal| proposal.stays(&key));
                }
            }
        }
        let counts = self.logic.is_counting();
        self.counts.store(counts, Ordering::Relaxed);
    }

    /// Something counts from now on. One thread calls the seconds of all that count after each other.
    fn call_the_seconds(self: Pin<&mut Self>) {
        if self.counts.swap(true, Ordering::Relaxed) {
            return;
        }
        let (thread, counts) = (self.qt_thread(), Arc::clone(&self.counts));
        let started = clock::every_second(move || {
            counts.load(Ordering::Relaxed)
                && thread
                    .queue(|question| question.with(|logic| logic.tick(Timestamp::now())))
                    .is_ok()
        });
        if let Err(error) = started {
            tracing::warn!(%error, "the seconds of a change in the calendar are not counted");
        }
    }

    /// Copies the question into the properties, and tells last that there is another one.
    fn show(mut self: Pin<&mut Self>) {
        let next = self
            .logic
            .face(&Calendar::system(Timestamp::now()))
            .or_fading(&self.face);
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before != next {
            show!(self, before, next, {
                owner of owner => owner_changed = QString::from(&next.owner),
                row of row => row_changed = next.row,
                size of size => size_changed = QString::from(next.size),
                dragged of dragged => dragged_changed = next.dragged,
                notice of notice => notice_changed = QString::from(next.notice),
                title of title => title_changed = QString::from(&next.title),
                words of words => words_changed = words_value(&next.words),
                choices of choices => choices_changed = choices_value(&next.choices),
                lines of lines => lines_changed = lines_value(&next.lines),
                cards of cards => cards_changed = cards_value(&next.cards),
                card of card => card_changed = QString::from(next.card),
                remark of remark => remark_changed = QString::from(next.remark),
                remember of remember => remember_changed = QString::from(&next.remember),
                remembered of remembered => remembered_changed = next.remembered,
                message_label of message_label => message_label_changed = QString::from(next.message_label),
                message of message => message_changed = QString::from(&next.message),
                act_text of act => act_text_changed = QString::from(next.act),
                act_tone of tone => act_tone_changed = QString::from(next.tone),
                can_act of can_act => can_act_changed = next.can_act,
                act_note of act_note => act_note_changed = QString::from(next.act_note),
                other_text of other => other_text_changed = QString::from(next.other),
                back_text of back => back_text_changed = QString::from(next.back),
                focused of focused => focused_changed = QString::from(next.focused),
                kind of kind => kind_changed = QString::from(next.kind),
            });
        }
        let serial = self.logic.serial;
        if self.serial != serial {
            self.as_mut().rust_mut().serial = serial;
            self.serial_changed();
        }
    }

    /// Something is done with an event.
    pub(crate) fn ask(self: Pin<&mut Self>, act: Act, about: About) {
        self.with(|logic| logic.act(act, about));
    }

    /// What stands in a form is to be sent.
    pub(crate) fn send_form(self: Pin<&mut Self>, form: FormId, about: About) {
        self.with(|logic| logic.send_form(form, about));
    }

    /// This is to be done with the event of a form.
    pub(crate) fn act_of_form(self: Pin<&mut Self>, form: FormId, act: Act, about: About) {
        self.with(|logic| logic.act_of_form(form, act, about));
    }

    fn choose(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|logic| logic.choose(&id));
    }

    fn set_card(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|logic| logic.set_card(&id));
    }

    fn set_remembered(self: Pin<&mut Self>, on: bool) {
        self.with(|logic| logic.set_remembered(on));
    }

    fn open_day(self: Pin<&mut Self>, line: i32, day: i32) {
        self.with(|logic| logic.open_day(line, day));
    }

    fn act_line(self: Pin<&mut Self>, line: i32) {
        self.with(|logic| logic.act_line(line));
    }

    fn act(self: Pin<&mut Self>, message: &QString) {
        let message = message.to_string();
        self.with(|logic| logic.act_on(&message));
    }

    fn other(self: Pin<&mut Self>) {
        self.with(ChangeLogic::other);
    }

    fn back(self: Pin<&mut Self>) {
        self.with(ChangeLogic::back);
    }
}
