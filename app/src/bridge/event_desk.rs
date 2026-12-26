//! The forms of events that are open (ARCHITECTURE §9.14, DESIGN §3.29): what the core said of each, and what the user changed here, which
//! counts at once. Plain Rust, tested without Qt; the objects show it, and change it only through `event_forms.rs::run`.
//!
//! A form is held from the moment Send is pressed until the core has sent it or says why not: what is being asked is about what stands in it
//! then.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use my_mail_core::calendar::{
    Act, AttendeeKind, CalendarCommand, CalendarEvent, Cannot, Edits, EventTime, FormAct, FormEnd,
    FormFields, FormProblem, FormValue, Invitee, Key, ListedCalendar, OccurrenceKey, Privacy,
    RepeatDay, RepeatRule, Repeats, ShownForm, ShownWords, Wall, WordsStand, moments,
};
use my_mail_core::writing::{RecipientEntry, RecipientList, WritingEvent, split_recipients};
use my_mail_core::{
    AccountId, CalendarId, CategoryName, Command, Day, EmailAddress, Event, OccurrenceTime,
    ParentWindow, Recipient, SignInAttempt, Weekday, address_key,
};

use super::calendar_change::About;
use super::calendar_change_text::{self as sentences, Doing, What, quoted};
use super::calendar_text::{Names, Words, shape};
use super::calendar_view::editing::when;
use super::echo::Echo;
use super::event_form_text::{self as words, Choices, Over, Said, Warnings, Wrong};
use super::event_repeat_view::{Face as RepeatFace, RepeatView};
use super::event_time::{self as time, End, HourMinute};
use super::mail_data::MailData;
use super::reading_view::{Notice, Offer};
use super::when::Calendar;
use super::writing_text::entry_text;

#[path = "event_desk_files.rs"]
mod files;
#[path = "event_desk_free.rs"]
mod free;

use files::Leaving;
pub(crate) use free::{Columns, FreeFace, SuggestedTimes};
use free::{Inviting, Panel};

/// The number of a form; the interface gives it.
pub(crate) type FormId = u64;

/// How a form is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Opening {
    New {
        /// `None` for the first one that takes events.
        calendar: Option<CalendarId>,
        time: OccurrenceTime,
        title: String,
        /// It begins in People: "New meeting".
        with_people: bool,
    },
    Edit {
        key: Key,
        /// For the toast, when it can't be opened.
        title: String,
    },
    /// What was written before and not sent.
    Resume(i64),
    /// What was thrown away last.
    BringBack,
    /// What was written before is thrown away without being shown; this is its title.
    Drop(i64, String),
}

/// Which row of people.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Row {
    People,
    Optional,
}

/// What the objects do after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(CalendarCommand),
    /// It is to be sent: the questions about it are `CalendarQuestion`'s.
    Ask(FormId, About),
    /// This is to be done with its event at once; what is asked about it is asked in its window.
    Do(FormId, Act, About),
    /// Its window comes to the front.
    Raise(FormId),
    /// What has to be put right gets the keyboard.
    Problem(FormId),
    Announce(FormId, String),
    /// Files to attach are to be chosen, by the number of the question.
    Choose(u64, ParentWindow),
    /// Its files are attached: what it waited for them with goes on, which is to be sent or to be closed.
    GoOn(FormId, bool),
    /// What is said over the rows is new.
    Notice(FormId),
    /// There are other words for the editor.
    Load(FormId),
    /// Whom to invite is asked for, with those who are invited.
    Find {
        request: u64,
        text: String,
        there: Vec<EmailAddress>,
    },
    /// About a directory: a question, or an end to asking for its permission.
    Core(Command),
    /// Asks in the browser whether the directory of this account's organisation may be searched.
    Allow(SignInAttempt, AccountId),
    Tell(Notice),
}

/// One of the calendars it can go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) text: String,
    pub(crate) shape: &'static str,
    pub(crate) colour: &'static str,
    pub(crate) chosen: bool,
}

/// Those it can go to.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Places(pub(crate) Vec<Place>);

/// What `EventDraft` shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // The QML properties.
pub(crate) struct Face {
    pub(crate) window_title: String,
    pub(crate) title: String,
    pub(crate) sends: bool,
    pub(crate) act_text: String,
    pub(crate) held: bool,
    pub(crate) can_send: bool,
    pub(crate) can_discard: bool,
    pub(crate) is_private: bool,
    pub(crate) can_be_private: bool,
    pub(crate) kept_text: String,
    /// It waits for its files, to be sent or closed.
    pub(crate) waits: bool,
    /// Files can be attached to it.
    pub(crate) attaches: bool,
    pub(crate) own_part: bool,
    pub(crate) starts_at: &'static str,
    pub(crate) calendars: Places,
    pub(crate) calendar_text: String,
    pub(crate) calendar_note: String,
    pub(crate) shape: &'static str,
    pub(crate) colour: &'static str,
    pub(crate) optional_shown: bool,
    /// More are in it than my-mail can read: nobody can be added or taken out, as those would be uninvited.
    pub(crate) people_fixed: bool,
    /// Why that is so.
    pub(crate) people_note: String,
    pub(crate) date_text: String,
    pub(crate) until_date_text: String,
    pub(crate) all_day: bool,
    pub(crate) from_text: String,
    pub(crate) until_text: String,
    pub(crate) length_text: String,
    pub(crate) times: Vec<String>,
    pub(crate) until_times: Vec<String>,
    pub(crate) until_notes: Vec<String>,
    pub(crate) repeat_text: String,
    pub(crate) repeats: Choices,
    pub(crate) zone_text: String,
    pub(crate) place: String,
    pub(crate) places: Vec<String>,
    pub(crate) place_note: String,
    pub(crate) place_good: bool,
    pub(crate) online_text: &'static str,
    pub(crate) online: bool,
    pub(crate) shows_as_text: String,
    pub(crate) shows_as: Choices,
    pub(crate) reminder_text: String,
    pub(crate) reminders: Choices,
    pub(crate) category_text: String,
    pub(crate) category_colour: &'static str,
    pub(crate) categories: Choices,
    pub(crate) warnings: Warnings,
    pub(crate) problem_field: &'static str,
    pub(crate) problem_text: &'static str,
    pub(crate) notice: Over,
}

/// What the words of a form are for the editor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct WordsFace {
    pub(crate) html: String,
    /// They can't be written to now.
    pub(crate) held: bool,
}

/// What the faces need beside the form.
pub(crate) struct Around<'a> {
    pub(crate) calendar: &'a Calendar,
    pub(crate) wall: &'a Wall,
    /// The categories of an account, with the names of their colours.
    pub(crate) categories: &'a dyn Fn(AccountId) -> Vec<(CategoryName, &'static str)>,
}

/// What the user changed here and the core keeps.
#[derive(Debug, Clone)]
struct Own {
    title: Echo<String>,
    place: Echo<String>,
    time: Echo<EventTime>,
    people: Echo<Vec<Invitee>>,
}

/// One form.
#[allow(clippy::struct_excessive_bools)] // Each is a fact of its own.
struct Sheet {
    with_people: bool,
    /// What it was called where it was opened, until the core has said more of it.
    title: String,
    panel: Panel,
    /// Whom to invite.
    inviting: Inviting,
    shown: Option<Box<ShownForm>>,
    own: Option<Own>,
    /// The chips of the two rows, those that are no address among them, which only this computer knows.
    rows: [RecipientList; 2],
    optional_shown: bool,
    /// The time in this field can't be read.
    unread: Option<End>,
    /// Send was pressed, and the core has not said what came of it.
    is_sending: bool,
    /// Another calendar was chosen for its event, and the core has not said what comes of it.
    is_moving: bool,
    /// People was left with something that is no address when Send was pressed.
    names_missing: bool,
    /// "Go on" was pressed about what was written before.
    is_known: bool,
    /// "Save as a new event" was pressed, and waits for a yes.
    asks_new: bool,
    /// The hours it had before it was made one of whole days.
    hours: Option<EventTime>,
    /// The event as it was when the form opened, and nothing had been written to it before.
    was: Option<FormFields>,
    html: String,
    is_edited: bool,
    /// Something was changed here, whatever the core has heard of it.
    is_touched: bool,
    repeat: Option<RepeatView>,
    /// What it does once its files are attached.
    after_files: Option<Leaving>,
}

impl Sheet {
    fn new(with_people: bool, title: String) -> Self {
        Self {
            with_people,
            title,
            panel: Panel::default(),
            inviting: Inviting::default(),
            shown: None,
            own: None,
            rows: [RecipientList::new(), RecipientList::new()],
            optional_shown: false,
            unread: None,
            is_sending: false,
            is_moving: false,
            names_missing: false,
            is_known: false,
            asks_new: false,
            hours: None,
            was: None,
            html: String::new(),
            is_edited: false,
            is_touched: false,
            repeat: None,
            after_files: None,
        }
    }

    fn is_held(&self) -> bool {
        self.is_sending
            || self.is_moving
            || self
                .shown
                .as_ref()
                .is_none_or(|form| form.is_held || form.edits == Edits::Nothing)
    }

    /// It is being sent, or is asked about first: what stands in it is what goes out.
    fn is_leaving(&self) -> bool {
        self.is_sending || self.is_moving || self.shown.as_ref().is_some_and(|form| form.is_held)
    }

    /// Something in it isn't saved, whether the core has heard of it or not.
    fn has_changes(&self) -> bool {
        let is_heard = |own: &Own| {
            own.title.is_heard()
                && own.place.is_heard()
                && own.time.is_heard()
                && own.people.is_heard()
        };
        self.shown.as_ref().is_some_and(|form| form.is_changed)
            || self.is_edited
            || self.unread.is_some()
            || !self.own.as_ref().is_none_or(is_heard)
    }

    /// Its event is saved already and can go to another calendar, which it does at once: not while something else in it would be left behind.
    fn waits_to_move(&self) -> bool {
        let can_move = |form: &ShownForm| form.is_change && form.calendars.len() > 1;
        self.shown.as_deref().is_some_and(can_move) && self.has_changes()
    }

    /// Nothing is sent of an event that isn't here whole.
    fn can_send(&self) -> bool {
        let is_read = |form: &ShownForm| form.words != WordsStand::CannotBeRead;
        !self.is_held() && self.shown.as_deref().is_some_and(is_read)
    }

    /// What was written is the user's to throw away, also when the event itself can't be changed any more.
    fn can_discard(&self) -> bool {
        self.shown.is_some() && !self.is_leaving()
    }

    /// Everybody who gets mail when it is sent: those who are in it now, and those who were and are taken out. A room gets none.
    fn hear_of_it(&self) -> usize {
        let (Some(shown), Some(own)) = (&self.shown, &self.own) else {
            return 0;
        };
        let now = own.people.shown.iter();
        let now = now.filter(|one| one.kind != AttendeeKind::Resource);
        let now = now.map(|one| &one.address);
        let all: BTreeSet<String> = now
            .chain(&shown.were_in)
            .map(|one| address_key(one.as_str()))
            .collect();
        all.len() + shown.unread_people
    }

    /// What stands under When.
    fn warnings(&self, shown: &ShownForm, wrong: &Wrong, around: &Around<'_>) -> Warnings {
        let mut warnings = words::warnings(shown, wrong, around.calendar);
        // Who can't come stands under what it overlaps with, and over what is only to be known.
        let below = warnings.iter().position(|one| one.tone == "muted");
        let below = below.unwrap_or(warnings.len());
        warnings.splice(below..below, self.who_cannot_come(around));
        Warnings(warnings)
    }

    /// Whether everything in it can be changed, and not only what is the user's own of somebody else's meeting.
    fn is_open(&self) -> bool {
        !self.is_held()
            && self
                .shown
                .as_ref()
                .is_some_and(|form| form.edits == Edits::All)
    }

    /// What the notice over the rows is about.
    fn said(&self) -> Option<Said> {
        words::said(self.shown.as_ref()?, self.is_known, self.asks_new)
    }

    /// Whether the row has something that is no address.
    fn has_invalid(&self) -> bool {
        self.rows.iter().any(|row| row.invalid().next().is_some())
    }

    /// Takes in what the core says of it.
    fn hear(&mut self, form: Box<ShownForm>) {
        match &mut self.own {
            None => {
                if form.is_change && form.written_at.is_none() {
                    self.was = Some(form.says.clone());
                }
                self.own = Some(Own {
                    title: Echo::new(form.says.title.clone()),
                    place: Echo::new(form.says.place.clone()),
                    time: Echo::new(form.says.time.clone()),
                    people: Echo::new(form.says.people.clone()),
                });
                self.fill_rows();
            }
            Some(own) => {
                own.title.hear(&form.says.title);
                own.place.hear(&form.says.place);
                let is_other_time = own.time.hear(&form.says.time);
                let mut is_others = own.people.hear(&form.says.people);
                // What is on its way is what the core has; nothing that comes later is taken.
                if form.is_held {
                    own.title.settle();
                    own.place.settle();
                    own.time.settle();
                    is_others |= own.people.settle();
                }
                if is_other_time {
                    self.unread = None;
                    self.panel.day = None;
                }
                if is_others {
                    self.fill_rows();
                }
            }
        }
        self.shown = Some(form);
    }

    /// The chips anew from the people the core has; what is no address stays where it was typed.
    fn fill_rows(&mut self) {
        let Some(own) = &self.own else {
            return;
        };
        let people = own.people.shown.clone();
        for (row, is_optional) in [(0, false), (1, true)] {
            let mut list = RecipientList::new();
            for one in &people {
                if (one.kind == AttendeeKind::Optional) == is_optional {
                    list.push(Recipient::new(&one.name, one.address.clone()));
                }
            }
            for invalid in self.rows[row].invalid() {
                list.push(RecipientEntry::Invalid(invalid.clone()));
            }
            self.rows[row] = list;
        }
        self.optional_shown |= !self.rows[1].is_empty();
    }

    /// What keeps it from being sent, the first of it.
    fn wrong(&self, wall: &Wall) -> Wrong {
        match self.unread {
            Some(End::Start) => {
                return Wrong {
                    field: "when",
                    text: words::NO_TIME,
                };
            }
            Some(End::Finish) => {
                return Wrong {
                    field: "until",
                    text: words::NO_TIME,
                };
            }
            None => {}
        }
        let problems = self.shown.iter().flat_map(|form| form.problems.iter());
        // Whether it ends too early follows from the time that stands here, which the core may not have heard of yet.
        let mut problems = problems.filter(|one| **one != FormProblem::EndBeforeStart);
        let ends_early = self
            .own
            .as_ref()
            .is_some_and(|own| time::ends_early(&own.time.shown, wall));
        if ends_early {
            return words::wrong(FormProblem::EndBeforeStart);
        }
        let of_field = |problem: &FormProblem| {
            Some(words::wrong(*problem)).filter(|wrong| !wrong.field.is_empty())
        };
        if let Some(wrong) = problems.find_map(of_field) {
            return wrong;
        }
        if self.names_missing && self.has_invalid() {
            return Wrong {
                field: "people",
                text: words::NO_ADDRESS,
            };
        }
        Wrong::default()
    }
}

/// The people of the two rows, as the core takes them. Whoever was a room among those `known` stays one.
fn invitees(rows: &[RecipientList; 2], known: &[Invitee]) -> Vec<Invitee> {
    let is_room = |one: &Recipient| {
        let mut rooms = known
            .iter()
            .filter(|one| one.kind == AttendeeKind::Resource);
        rooms.any(|room| room.address == *one.address())
    };
    let of = |row: usize, kind: AttendeeKind| {
        rows[row].recipients().map(move |one| Invitee {
            address: one.address().clone(),
            name: one.name().as_str().to_owned(),
            kind: if is_room(one) {
                AttendeeKind::Resource
            } else {
                kind
            },
        })
    };
    of(0, AttendeeKind::Required)
        .chain(of(1, AttendeeKind::Optional))
        .collect()
}

/// All of them.
#[derive(Default)]
pub(crate) struct EventDesk {
    data: MailData,
    calendars: Vec<ListedCalendar>,
    /// The day the user's week begins with; `None`: the desktop's.
    week_starts: Option<RepeatDay>,
    last: FormId,
    /// The number of the last question for people.
    asked: u64,
    /// The forms files are being chosen for, by the number of the question.
    choosing: BTreeMap<u64, FormId>,
    sheets: BTreeMap<FormId, Sheet>,
    /// The titles of what was written and not sent, by its number, and of what was thrown away last.
    written: BTreeMap<i64, String>,
    discarded: String,
    effects: Vec<Effect>,
}

thread_local! {
    static DESK: RefCell<EventDesk> = RefCell::new(EventDesk::default());
}

/// Reads or changes the desk. `f` must not call back into the bridge.
pub(crate) fn with<R>(f: impl FnOnce(&mut EventDesk) -> R) -> R {
    DESK.with(|desk| f(&mut desk.borrow_mut()))
}

/// The day of the one meeting of a series that is meant.
fn meeting_day(key: Option<&Key>) -> Option<Day> {
    match key {
        Some(Key::Stored {
            occurrence: Some(occurrence),
            ..
        }) => Some(match occurrence {
            OccurrenceKey::Day(day) => *day,
            OccurrenceKey::Floating(time) | OccurrenceKey::Utc(time) => time.day(),
        }),
        _ => None,
    }
}

/// The first day of the desktop's week.
fn desktop_starts(calendar: &Calendar) -> RepeatDay {
    day_of_week(calendar.week_start())
}

/// The same day of the week, as the calendar names it.
pub(crate) fn day_of_week(day: Weekday) -> RepeatDay {
    let day = usize::try_from(day.to_monday_zero_offset()).ok();
    day.and_then(|day| RepeatDay::ALL.get(day).copied())
        .unwrap_or(RepeatDay::Monday)
}

impl EventDesk {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    /// The forms that have a window: those the core has opened.
    pub(crate) fn windows(&self) -> Vec<FormId> {
        let open = self.sheets.iter().filter(|(_, one)| one.shown.is_some());
        open.map(|(id, _)| *id).collect()
    }

    fn act(&mut self, form: FormId, act: FormAct) {
        self.effects
            .push(Effect::Send(CalendarCommand::Form { form, act }));
    }

    fn set(&mut self, form: FormId, value: FormValue) {
        if let Some(sheet) = self.sheets.get_mut(&form) {
            sheet.is_touched = true;
        }
        self.act(form, FormAct::Set(value));
    }

    // ----- Opening and ending -----

    pub(crate) fn open(&mut self, how: Opening) -> FormId {
        self.last += 1;
        let form = self.last;
        let (act, with_people, title) = match how {
            Opening::New {
                calendar,
                time,
                title,
                with_people,
            } => (
                FormAct::New {
                    calendar,
                    time,
                    title: title.clone(),
                },
                with_people,
                title,
            ),
            Opening::Edit { key, title } => (FormAct::Edit { key }, false, title),
            Opening::Resume(draft) => {
                let title = self.written.get(&draft).cloned();
                (FormAct::Resume { draft }, false, title.unwrap_or_default())
            }
            Opening::BringBack => (FormAct::BringBack, false, self.discarded.clone()),
            Opening::Drop(draft, title) => (FormAct::Drop { draft }, false, title),
        };
        self.sheets.insert(form, Sheet::new(with_people, title));
        self.act(form, act);
        form
    }

    /// The day the user set for their week, at the start. The core tells what counts only once the calendar was on screen, and an event can be
    /// written before.
    pub(crate) fn begin_week_with(&mut self, day: Option<RepeatDay>) {
        self.week_starts = day;
    }

    /// Takes in an event; false when it says nothing of this.
    pub(crate) fn apply(&mut self, event: &Event) -> bool {
        let event = match event {
            Event::Calendar(event) => event,
            Event::Writing(WritingEvent::PeopleFound { request, whom }) => {
                self.found_people(*request, whom);
                return true;
            }
            Event::Contacts(_) | Event::Permissions(_) | Event::SignIn { .. } => {
                return self.directory_told(event);
            }
            Event::FileChosen { request, chosen } => return self.files_chosen(*request, chosen),
            _ => return self.data.apply(event),
        };
        match event {
            CalendarEvent::Calendars(listed) => self.calendars.clone_from(listed),
            CalendarEvent::Preferences(told) => self.week_starts = Some(told.week_starts),
            CalendarEvent::Form { form, shown } => {
                if let Some(sheet) = self.sheets.get_mut(form) {
                    let before = sheet.said();
                    let is_long =
                        |form: &ShownForm| form.problems.contains(&FormProblem::WordsTooLong);
                    let was_long = sheet.shown.as_deref().is_none_or(is_long);
                    // Whoever is sending it hears it as the answer to that.
                    let is_new = is_long(shown) && !was_long && !sheet.is_sending;
                    sheet.hear(shown.clone());
                    // The first one is told by the notice itself, which comes; another one in its place is not.
                    let now = sheet.said();
                    if before.is_some() && now.is_some() && now != before {
                        self.effects.push(Effect::Notice(*form));
                    }
                    if is_new {
                        let why = Cannot::Unfinished(FormProblem::WordsTooLong);
                        self.tell_error(why, &shown.says.title, "", What::Single);
                    }
                }
                self.goes_on(*form);
            }
            CalendarEvent::FormWords { form, words } => {
                if let Some(sheet) = self.sheets.get_mut(form) {
                    sheet.html = match words {
                        ShownWords::NotRead => String::new(),
                        ShownWords::InPart(html) | ShownWords::Whole(html) => html.clone(),
                    };
                    sheet.is_edited = false;
                    self.effects.push(Effect::Load(*form));
                }
            }
            CalendarEvent::Written(all) => {
                self.written = all.iter().map(|one| (one.id, one.title.clone())).collect();
            }
            CalendarEvent::FreeTimes { form, times } => {
                if let Some(sheet) = self.sheets.get_mut(form) {
                    sheet.panel.hear_times(times.clone());
                }
            }
            CalendarEvent::Places { form, places } => {
                if let Some(sheet) = self.sheets.get_mut(form) {
                    sheet.panel.hear_places(places.clone());
                }
            }
            CalendarEvent::FormEnded { form, end } => self.ended(*form, *end),
            // What was sent was taken back: it is there to be written on.
            CalendarEvent::CameBack { draft, .. } => {
                self.open(Opening::Resume(*draft));
            }
            _ => return false,
        }
        true
    }

    fn ended(&mut self, form: FormId, end: FormEnd) {
        // Nobody waits for the browser any more.
        self.no_people(form);
        let Some(sheet) = self.sheets.remove(&form) else {
            return;
        };
        let title = sheet
            .own
            .as_ref()
            .map_or_else(|| sheet.title.clone(), |own| own.title.shown.clone());
        let calendar = sheet.shown.as_ref().and_then(|form| form.calendar);
        let notice = |text, offer, undoable| Notice {
            text,
            offer: Some(offer),
            error: false,
            undoable,
        };
        match end {
            FormEnd::Kept { draft } => {
                self.effects.push(Effect::Tell(notice(
                    "Not sent yet. Kept as a draft.".to_owned(),
                    ("Open", Offer::EventForm(Opening::Resume(draft))),
                    false,
                )));
                self.written.insert(draft, title);
            }
            FormEnd::Discarded => {
                self.effects.push(Effect::Tell(notice(
                    format!("Discarded {}", quoted(&title)),
                    ("Undo", Offer::EventForm(Opening::BringBack)),
                    true,
                )));
                self.discarded = title;
            }
            FormEnd::IsOpen { form } => self.effects.push(Effect::Raise(form)),
            FormEnd::Cannot(why) => {
                let calendar = self.name_of(calendar);
                self.tell_error(why, &title, &calendar, What::Open);
            }
            // What was sent has a toast of its own, and nothing was written in the other.
            _ => {}
        }
    }

    fn tell_error(&mut self, why: Cannot, title: &str, calendar: &str, what: What) {
        let text = sentences::cannot(why, title, calendar, what);
        self.effects.push(Effect::Tell(Notice::error(text)));
    }

    fn name_of(&self, calendar: Option<CalendarId>) -> String {
        let listed = calendar.and_then(|id| self.listed(id));
        listed.map_or_else(String::new, |one| self.name(one))
    }

    fn listed(&self, id: CalendarId) -> Option<&ListedCalendar> {
        self.calendars.iter().find(|one| one.id == id)
    }

    /// "Work · Calendar".
    fn name(&self, one: &ListedCalendar) -> String {
        format!("{} · {}", self.data.name(one.account), one.name)
    }

    /// The calendars the form can go to.
    fn places(&self, shown: &ShownForm) -> Places {
        let places = shown.calendars.iter().map(|one| Place {
            text: self.name(one),
            shape: shape(one.look.shape),
            colour: one.look.colour(),
            chosen: Some(one.id) == shown.calendar,
        });
        Places(places.collect())
    }

    // ----- What is written -----

    /// Changes one of the values that are shown before the core has answered; nothing where the form takes nothing.
    fn write(
        &mut self,
        form: FormId,
        call: impl FnOnce(&mut Sheet, &mut Own) -> Option<FormValue>,
    ) {
        let Some(sheet) = self.sheets.get_mut(&form).filter(|sheet| sheet.is_open()) else {
            return;
        };
        let Some(mut own) = sheet.own.take() else {
            return;
        };
        let value = call(sheet, &mut own);
        sheet.own = Some(own);
        if let Some(value) = value {
            self.set(form, value);
        }
    }

    pub(crate) fn set_title(&mut self, form: FormId, title: &str) {
        self.write(form, |_, own| {
            own.title.change(title.to_owned());
            Some(FormValue::Title(title.to_owned()))
        });
    }

    pub(crate) fn set_place(&mut self, form: FormId, place: &str) {
        self.write(form, |_, own| {
            own.place.change(place.to_owned());
            Some(FormValue::Place(place.to_owned()))
        });
    }

    fn set_time(
        &mut self,
        form: FormId,
        make: impl FnOnce(&mut Sheet, &EventTime) -> Option<EventTime>,
    ) {
        self.write(form, |sheet, own| {
            let time = make(sheet, &own.time.shown).filter(|time| *time != own.time.shown)?;
            own.time.change(time.clone());
            sheet.panel.day = None;
            Some(FormValue::Time(time))
        });
    }

    /// What was typed for the start or the end.
    pub(crate) fn type_time(&mut self, form: FormId, which: End, text: &str) {
        self.set_time(form, |sheet, now| {
            let Some((at, is_whole)) = time::read(text) else {
                sheet.unread = Some(which);
                return None;
            };
            if sheet.unread == Some(which) {
                sheet.unread = None;
            }
            change_time(now, which, at, is_whole)
        });
    }

    /// The day of the start, or of the end, was chosen in the month.
    pub(crate) fn set_day(&mut self, form: FormId, which: End, day: Day) {
        self.set_time(form, |_, now| time::on_day(now, which, day));
    }

    pub(crate) fn set_all_day(&mut self, form: FormId, on: bool, wall: &Wall) {
        self.set_time(form, |sheet, now| {
            sheet.unread = None;
            if on {
                sheet.hours = Some(now.clone());
                Some(time::all_day(now))
            } else {
                time::with_hours(now, sheet.hours.as_ref(), wall)
            }
        });
    }

    pub(crate) fn set_zone(&mut self, form: FormId, zone: &str) {
        self.set_time(form, |_, now| time::in_zone(now, zone));
    }

    /// The day the month opens on: that of the start, that of the end, or `None` for a form that is gone.
    pub(crate) fn day(&self, form: FormId, which: End) -> Option<Day> {
        let own = self.sheets.get(&form)?.own.as_ref()?;
        Some(match which {
            End::Start => time::first_day(&own.time.shown),
            End::Finish => time::last_day(&own.time.shown),
        })
    }

    // ----- People -----

    /// The chips of a row; `None` for a form that is gone.
    pub(crate) fn entries(&self, form: FormId, row: Row) -> Option<Vec<RecipientEntry>> {
        let sheet = self.sheets.get(&form)?;
        Some(sheet.rows[row as usize].entries().to_vec())
    }

    fn change_people(&mut self, form: FormId, call: impl FnOnce(&mut [RecipientList; 2])) {
        self.write(form, |sheet, own| {
            // Whoever can't be read would be uninvited.
            if sheet
                .shown
                .as_ref()
                .is_some_and(|form| form.unread_people > 0)
            {
                return None;
            }
            call(&mut sheet.rows);
            sheet.names_missing = false;
            let people = invitees(&sheet.rows, &own.people.shown);
            if people == own.people.shown {
                return None;
            }
            own.people.change(people.clone());
            Some(FormValue::People(people))
        });
    }

    /// Takes the whole entries out of what is typed, and gives back the rest.
    pub(crate) fn typed(&mut self, form: FormId, row: Row, text: &str) -> String {
        let (ended, rest) = split_recipients(text);
        if ended.is_empty() {
            return text.to_owned();
        }
        self.add(form, row, &ended);
        rest
    }

    /// Somebody who is added to one row leaves the other one.
    pub(crate) fn add(&mut self, form: FormId, row: Row, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.change_people(form, |rows| {
            let mut new = RecipientList::new();
            new.add_text(text);
            let keys: Vec<_> = new.recipients().map(Recipient::key).collect();
            let other = &mut rows[1 - row as usize];
            let is_moved = |entry: &RecipientEntry| {
                entry
                    .recipient()
                    .is_some_and(|one| keys.contains(&one.key()))
            };
            while let Some(at) = other.entries().iter().position(is_moved) {
                other.remove(at);
            }
            rows[row as usize].extend(new.entries().iter().cloned());
        });
    }

    /// Takes somebody out; who it was, as text.
    pub(crate) fn remove(&mut self, form: FormId, row: Row, index: usize) -> String {
        let mut text = String::new();
        self.change_people(form, |rows| {
            if let Some(entry) = rows[row as usize].remove(index) {
                text = entry_text(&entry);
            }
        });
        text
    }

    pub(crate) fn show_optional(&mut self, form: FormId) {
        if let Some(sheet) = self.sheets.get_mut(&form) {
            sheet.optional_shown = true;
        }
    }

    // ----- What is chosen -----

    /// Whether what is one's own can be changed: also in somebody else's meeting.
    fn takes(&self, form: FormId) -> Option<&ShownForm> {
        let sheet = self.sheets.get(&form).filter(|sheet| !sheet.is_held())?;
        sheet.shown.as_deref()
    }

    pub(crate) fn set_private(&mut self, form: FormId, on: bool) {
        if self.takes(form).is_some() {
            let privacy = if on {
                Privacy::Private
            } else {
                Privacy::Normal
            };
            self.set(form, FormValue::Privacy(privacy));
        }
    }

    pub(crate) fn choose_calendar(&mut self, form: FormId, index: usize) {
        let Some(shown) = self.takes(form) else {
            return;
        };
        let Some(chosen) = shown.calendars.get(index) else {
            return;
        };
        let (to, name) = (chosen.id, self.name(chosen));
        if shown.is_change {
            self.move_event(form, to, name);
        } else {
            self.set(form, FormValue::Calendar(to));
        }
    }

    /// The event of a form goes to another calendar at once, with its whole series.
    fn move_event(&mut self, form: FormId, to: CalendarId, name: String) {
        let Some(sheet) = self.sheets.get_mut(&form) else {
            return;
        };
        if sheet.has_changes() {
            return;
        }
        let Some(shown) = sheet.shown.as_deref() else {
            return;
        };
        let Some(key) = shown
            .key
            .clone()
            .filter(|_| shown.calendar.is_some_and(|here| here != to))
        else {
            return;
        };
        let is_one_of_many = matches!(
            key,
            Key::Stored {
                occurrence: Some(_),
                ..
            }
        );
        let about = About {
            title: shown.says.title.clone(),
            calendar: shown.calendar,
            doing: Doing::Move {
                to: name,
                series: is_one_of_many || shown.says.repeats.is_some(),
            },
            day: None,
            dropped: None,
            row: -1,
        };
        sheet.is_moving = true;
        self.effects
            .push(Effect::Do(form, Act::Move { key, to }, about));
    }

    pub(crate) fn set_online(&mut self, form: FormId, on: bool) {
        if self
            .takes(form)
            .is_some_and(|form| form.edits == Edits::All)
        {
            self.set(form, FormValue::Online(on));
        }
    }

    pub(crate) fn choose_shows_as(&mut self, form: FormId, index: usize) {
        let chosen = self
            .takes(form)
            .and_then(|form| form.offers.show_as.get(index).copied());
        if let Some(show_as) = chosen {
            self.set(form, FormValue::ShowAs(show_as));
        }
    }

    pub(crate) fn choose_reminder(&mut self, form: FormId, index: usize) {
        let chosen = self
            .takes(form)
            .and_then(|form| words::reminder_values(form).get(index).copied());
        if let Some(reminder) = chosen {
            self.set(form, FormValue::Reminder(reminder));
        }
    }

    pub(crate) fn choose_category(&mut self, form: FormId, index: usize, around: &Around<'_>) {
        let known = self.known_categories(form, around);
        let names: Vec<CategoryName> = known.into_iter().map(|(name, _)| name).collect();
        let value = self
            .takes(form)
            .and_then(|form| words::toggled(form, &names, index));
        if let Some(value) = value {
            self.set(form, value);
        }
    }

    fn known_categories(
        &self,
        form: FormId,
        around: &Around<'_>,
    ) -> Vec<(CategoryName, &'static str)> {
        let shown = self.sheets.get(&form).and_then(|one| one.shown.as_ref());
        let account = shown.and_then(|form| self.account_of(form));
        account.map_or_else(Vec::new, around.categories)
    }

    /// The account of the calendar it is in.
    fn account_of(&self, form: &ShownForm) -> Option<AccountId> {
        let calendar = form.calendar?;
        let own = form.calendars.iter().find(|one| one.id == calendar);
        own.or_else(|| self.listed(calendar)).map(|one| one.account)
    }

    // ----- Repeating -----

    /// A line of the menu; "else" opens the panel.
    pub(crate) fn choose_repeat(&mut self, form: FormId, id: &str, calendar: &Calendar) {
        let Some(sheet) = self.sheets.get_mut(&form).filter(|sheet| sheet.is_open()) else {
            return;
        };
        let (Some(own), Some(shown)) = (&sheet.own, &sheet.shown) else {
            return;
        };
        let first = time::first_day(&own.time.shown);
        let starts = self.week_starts.unwrap_or_else(|| desktop_starts(calendar));
        if id == "else" {
            let rule = match &shown.says.repeats {
                Some(Repeats::By(rule)) => Some(rule),
                _ => None,
            };
            sheet.repeat = Some(RepeatView::new(rule, first, starts));
            return;
        }
        let rule = words::rule_of(id, first, starts);
        if rule.is_some() || id == "none" {
            self.repeat(form, rule);
        }
    }

    pub(crate) fn repeat(&mut self, form: FormId, rule: Option<RepeatRule>) {
        if self
            .takes(form)
            .is_some_and(|form| form.edits == Edits::All)
        {
            self.set(form, FormValue::Repeats(rule));
        }
    }

    pub(crate) fn repeat_view(&mut self, form: FormId) -> Option<&mut RepeatView> {
        self.sheets.get_mut(&form)?.repeat.as_mut()
    }

    pub(crate) fn repeat_face(&self, form: FormId, calendar: &Calendar) -> Option<RepeatFace> {
        let view = self.sheets.get(&form)?.repeat.as_ref()?;
        Some(view.face(calendar))
    }

    // ----- The words -----

    pub(crate) fn words(&self, form: FormId) -> Option<WordsFace> {
        let sheet = self.sheets.get(&form)?;
        let is_whole = sheet
            .shown
            .as_ref()
            .is_some_and(|form| form.words == WordsStand::Whole);
        Some(WordsFace {
            html: sheet.html.clone(),
            held: !is_whole || !sheet.is_open(),
        })
    }

    /// Something was typed: the text is asked for a little later. False when nothing of it is taken.
    pub(crate) fn edited(&mut self, form: FormId) -> bool {
        let is_taken = self.words(form).is_some_and(|words| !words.held);
        if let Some(sheet) = self.sheets.get_mut(&form).filter(|_| is_taken) {
            sheet.is_edited = true;
        }
        is_taken
    }

    pub(crate) fn is_edited(&self, form: FormId) -> bool {
        self.sheets.get(&form).is_some_and(|sheet| sheet.is_edited)
    }

    /// The text of the editor. It goes to the core only when somebody typed in it: read back untouched it is not always the same.
    pub(crate) fn content(&mut self, form: FormId, html: &str) {
        let is_open = self.words(form).is_some_and(|words| !words.held);
        let Some(sheet) = self.sheets.get_mut(&form) else {
            return;
        };
        if !std::mem::take(&mut sheet.is_edited) || !is_open {
            return;
        }
        html.clone_into(&mut sheet.html);
        self.set(form, FormValue::Words(html.to_owned()));
    }

    // ----- What becomes of it -----

    /// Sends it, or says what is missing.
    pub(crate) fn send(&mut self, form: FormId, around: &Around<'_>) {
        let Some(sheet) = self.sheets.get_mut(&form).filter(|sheet| !sheet.is_held()) else {
            return;
        };
        if !sheet.can_send() {
            // The notice over the rows says why.
            self.effects.push(Effect::Notice(form));
            return;
        }
        sheet.names_missing = true;
        sheet.after_files = None;
        let wrong = sheet.wrong(around.wall);
        if !wrong.field.is_empty() {
            self.point_at(form, &wrong);
            return;
        }
        let (Some(shown), Some(own)) = (&sheet.shown, &sheet.own) else {
            return;
        };
        let title = own.title.shown.clone();
        let mut problems = shown.problems.iter();
        if let Some(problem) = problems.find(|one| **one != FormProblem::EndBeforeStart) {
            if *problem == FormProblem::FilesComing {
                self.waits(form, Leaving::Sent);
                return;
            }
            // It has no field: the notice over the rows says it, or the toast does.
            let (calendar, why) = (shown.calendar, Cannot::Unfinished(*problem));
            if matches!(
                sheet.said(),
                Some(Said::Gone | Said::AsNew | Said::Elsewhere)
            ) {
                self.effects.push(Effect::Notice(form));
                return;
            }
            let calendar = self.name_of(calendar);
            self.tell_error(why, &title, &calendar, What::Single);
            return;
        }
        let names = Names::default();
        let in_words = Words {
            calendar: around.calendar,
            wall: around.wall,
            names: &names,
        };
        let when = when(moments(&own.time.shown, around.wall), &in_words);
        let doing = if !shown.is_change {
            Doing::Make(when)
        } else if sheet
            .was
            .as_ref()
            .is_some_and(|was| was.time != own.time.shown)
        {
            Doing::Time(when)
        } else {
            Doing::Change
        };
        let about = About {
            title,
            calendar: shown.calendar,
            doing,
            day: meeting_day(shown.key.as_ref()),
            dropped: None,
            row: -1,
        };
        sheet.is_sending = true;
        self.effects.push(Effect::Ask(form, about));
    }

    /// Nothing came of sending it: it can be written on, and what has to be put right first gets the keyboard.
    pub(crate) fn stays(&mut self, form: FormId, why: Option<Cannot>) {
        let Some(sheet) = self.sheets.get_mut(&form) else {
            return;
        };
        (sheet.is_sending, sheet.is_moving) = (false, false);
        let Some(Cannot::Unfinished(problem)) = why else {
            return;
        };
        let wrong = words::wrong(problem);
        if problem == FormProblem::FilesComing {
            // It was attached while the question was open.
            self.waits(form, Leaving::Sent);
        } else if !wrong.field.is_empty() {
            self.point_at(form, &wrong);
        } else if sheet.said().is_some() {
            self.effects.push(Effect::Notice(form));
        } else {
            let title = sheet.own.as_ref().map(|own| own.title.shown.clone());
            let calendar = sheet.shown.as_ref().and_then(|form| form.calendar);
            let calendar = self.name_of(calendar);
            self.tell_error(
                Cannot::Unfinished(problem),
                &title.unwrap_or_default(),
                &calendar,
                What::Single,
            );
        }
    }

    /// A button of the notice.
    pub(crate) fn notice(&mut self, form: FormId, id: &str) {
        let facts = self.takes(form);
        let Some((is_change, asks)) =
            facts.map(|form| (form.is_change, words::asks_before_new(form)))
        else {
            return;
        };
        match id {
            "take-over" => self.act(form, FormAct::TakeTheirs),
            "keep-mine" => self.act(form, FormAct::KeepMine),
            "go-on" => {
                if let Some(sheet) = self.sheets.get_mut(&form) {
                    sheet.is_known = true;
                }
            }
            "as-new" if asks => {
                if let Some(sheet) = self.sheets.get_mut(&form) {
                    sheet.asks_new = true;
                }
                self.effects.push(Effect::Notice(form));
            }
            "as-new" | "go-on-new" => {
                if let Some(sheet) = self.sheets.get_mut(&form) {
                    (sheet.asks_new, sheet.was) = (false, None);
                }
                self.act(form, FormAct::AsNew);
            }
            "go-back" => {
                if let Some(sheet) = self.sheets.get_mut(&form) {
                    sheet.asks_new = false;
                }
            }
            // An event is shown as it is; of a new one nothing is left.
            "start-over" if is_change => {
                if let Some(sheet) = self.sheets.get_mut(&form) {
                    let (with_people, title) = (sheet.with_people, sheet.title.clone());
                    let shown = sheet.shown.take();
                    let panel = std::mem::take(&mut sheet.panel).begun_anew();
                    *sheet = Sheet::new(with_people, title);
                    // The window stays: the core says next what is in it, and not once more when everybody can.
                    (sheet.shown, sheet.panel) = (shown, panel);
                }
                self.act(form, FormAct::StartOver);
            }
            "discard" | "start-over" => self.act(form, FormAct::Discard),
            _ => {}
        }
    }

    /// The window closes; what was written is kept.
    pub(crate) fn close(&mut self, form: FormId) {
        let Some(sheet) = self.sheets.get_mut(&form) else {
            return;
        };
        sheet.after_files = None;
        if sheet.is_copying() {
            // Closed now, what is not copied yet would be missing in what is kept.
            self.waits(form, Leaving::Closed);
        } else {
            self.act(form, FormAct::Close);
        }
    }

    pub(crate) fn discard(&mut self, form: FormId) {
        let sheet = self.sheets.get(&form);
        let Some(sheet) = sheet.filter(|sheet| sheet.can_discard()) else {
            return;
        };
        let is_changed = sheet.shown.as_ref().is_some_and(|form| form.is_changed);
        // Nothing was written: there is nothing to throw away, and nothing to say.
        let act = if is_changed || sheet.is_touched {
            FormAct::Discard
        } else {
            FormAct::Close
        };
        self.act(form, act);
    }

    // ----- What is drawn -----

    /// The notice over the rows, for whoever can't see it come.
    pub(crate) fn notice_text(&self, form: FormId, calendar: &Calendar) -> String {
        self.sheets
            .get(&form)
            .and_then(|sheet| Some(words::notice(sheet.shown.as_ref()?, sheet.said(), calendar)))
            .map_or_else(String::new, |notice| notice.text)
    }

    /// What `EventDraft` shows; `None` for a form that is gone, which stays as it was until its window closes.
    pub(crate) fn face(&self, form: FormId, around: &Around<'_>) -> Option<Face> {
        let sheet = self.sheets.get(&form)?;
        let (own, calendar) = (sheet.own.as_ref()?, around.calendar);
        // What the user changed here counts already, also for what follows from it.
        let mut shown = sheet.shown.as_deref()?.clone();
        shown.says.title.clone_from(&own.title.shown);
        shown.says.place.clone_from(&own.place.shown);
        shown.says.time.clone_from(&own.time.shown);
        let shown = &shown;
        let known = self.known_categories(form, around);
        let names: Vec<CategoryName> = known.iter().map(|(name, _)| name.clone()).collect();
        let when = &shown.says.time;
        let hours = time::hours(when);
        let hour = |(hour, minute): HourMinute| calendar.hour(hour, minute);
        let (first, last) = (time::first_day(when), time::last_day(when));
        let (until_times, until_notes) = time::ends(when, calendar);
        let wrong = sheet.wrong(around.wall);
        let places = sheet.place_face(around);
        let own_calendar = shown.calendar.and_then(|id| {
            let of_form = shown.calendars.iter().find(|one| one.id == id);
            of_form.or_else(|| self.listed(id))
        });
        let colour = |name: &CategoryName| {
            let one = known.iter().find(|(one, _)| one.key() == name.key());
            one.map_or("", |(_, colour)| *colour)
        };
        Some(Face {
            window_title: words::window_title(&shown.says.title, shown.is_change),
            title: shown.says.title.clone(),
            sends: shown.sends,
            act_text: words::act(shown, sheet.hear_of_it()),
            held: sheet.is_held(),
            can_send: sheet.can_send(),
            can_discard: sheet.can_discard(),
            is_private: words::is_private(shown.says.privacy),
            // What can't be private there can always be made open.
            can_be_private: shown.offers.private || words::is_private(shown.says.privacy),
            kept_text: sheet.kept_text(shown),
            waits: sheet.after_files.is_some(),
            attaches: shown.offers.files && shown.edits == Edits::All,
            own_part: shown.edits != Edits::All,
            starts_at: if sheet.with_people { "people" } else { "title" },
            calendars: self.places(shown),
            calendar_text: own_calendar.map_or_else(String::new, |one| self.name(one)),
            calendar_note: if shown.is_moving {
                words::STILL_MOVING.to_owned()
            } else if sheet.waits_to_move() {
                words::SAVE_FIRST.to_owned()
            } else {
                String::new()
            },
            shape: own_calendar.map_or("", |one| shape(one.look.shape)),
            colour: own_calendar.map_or("", |one| one.look.colour()),
            optional_shown: sheet.optional_shown,
            people_fixed: shown.unread_people > 0,
            people_note: words::people_note(shown),
            date_text: sentences::short_day(first, calendar),
            until_date_text: if hours.is_none() || first != last {
                sentences::short_day(last, calendar)
            } else {
                String::new()
            },
            all_day: hours.is_none(),
            from_text: hours.map_or_else(String::new, |(from, _)| hour(from)),
            until_text: hours.map_or_else(String::new, |(_, until)| hour(until)),
            length_text: time::length(when, around.wall)
                .map_or_else(String::new, time::length_words),
            times: time::half_hours(calendar),
            until_times,
            until_notes,
            repeat_text: words::repeat_text(shown, calendar),
            repeats: Choices(words::repeats(shown, calendar)),
            zone_text: time::zone(when, around.wall).map_or_else(String::new, |(city, minutes)| {
                super::replies_text::clock(&city, minutes)
            }),
            place: shown.says.place.clone(),
            places: places.names,
            place_note: places.note,
            place_good: places.is_good,
            online_text: words::online(shown.offers.online),
            online: shown.says.online,
            shows_as_text: words::shows_as_text(shown),
            shows_as: Choices(words::shows_as(shown)),
            reminder_text: words::reminder_text(shown.says.reminder),
            reminders: Choices(words::reminders(shown)),
            category_text: words::category_text(shown),
            category_colour: shown.says.categories.first().map_or("", colour),
            categories: Choices(words::categories(shown, &names)),
            warnings: sheet.warnings(shown, &wrong, around),
            problem_field: wrong.field,
            problem_text: wrong.text,
            notice: words::notice(shown, sheet.said(), calendar),
        })
    }
}

fn change_time(now: &EventTime, which: End, at: HourMinute, is_whole: bool) -> Option<EventTime> {
    match which {
        End::Start => time::starting(now, at),
        End::Finish => time::ending(now, at, is_whole),
    }
}

#[cfg(test)]
#[path = "event_desk_tests.rs"]
mod tests;
