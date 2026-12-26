//! An event while it is written: what its form holds, what is different from the event it was opened with, and what keeps it from
//! being sent (`docs/DESIGN.md` §3.29). Nothing here reads or writes anything.
//!
//! **Only what differs is sent.** The form keeps the event as the user was shown it beside what they made of it. When somebody
//! else changes the event meanwhile, the form says so and waits for the user: nothing is taken over and nothing is overwritten
//! without their word.

use std::fmt;
use std::path::PathBuf;

use jiff::tz::TimeZone;
use my_mail_compose::{Fragment, MAX_EDITOR_BYTES};
use my_mail_model::{
    Answer, AttendeeKind, CalendarId, CategoryName, Clock, Day, Description, EmailAddress,
    EventDraft, EventField, EventRecord, EventTime, EventWish, Invitee, LocalTime, MeetingService,
    OccurrenceKey, OccurrenceTime, Online, Privacy, RepeatOn, RepeatProblem, RepeatRule, Repeats,
    ShowAs, StoredError, Timestamp, Weekday, WhichWeek, stored,
};
use serde::{Deserialize, Serialize};

use super::allowed::Edits;
use super::days::{Wall, WallTime, WorkHours, WorkWeek};
use super::details::Overlap;
use super::files::{FileWork, FormFile};
use super::view::{Key, ListedCalendar};

/// What the forms are called where they are stored, and the number of their form.
const STORED_AS: &str = "event being written";
const FORM: u32 = 1;
/// The longest a rule can wait for one of its days: from one 29 February to the next, over a year 1900.
const LONGEST_WAIT: i32 = 8 * 366;

/// What an event says while it is written, without the words about it. `Debug` shows none of it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormFields {
    /// The title.
    pub title: String,
    /// Where it is.
    pub place: String,
    /// When it is, on its own clocks.
    pub time: EventTime,
    /// How it repeats; `None` for once.
    pub repeats: Option<Repeats>,
    /// Everybody invited, rooms included, without the user.
    pub people: Vec<Invitee>,
    /// How it shows the user to others.
    pub show_as: ShowAs,
    /// Who may see what it is.
    pub privacy: Privacy,
    /// Its categories.
    pub categories: Vec<CategoryName>,
    /// So many minutes before it the user is reminded; `None` for not at all.
    pub reminder: Option<u32>,
    /// It is held online at the calendar's own service.
    pub online: bool,
}

impl fmt::Debug for FormFields {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FormFields")
            .field("time", &self.time)
            .field("people", &self.people.len())
            .finish_non_exhaustive()
    }
}

/// One thing the user sets in the form.
#[derive(Clone, PartialEq, Eq)]
pub enum FormValue {
    /// The title.
    Title(String),
    /// The words, as `QTextDocument::toHtml()` gives them.
    Words(String),
    /// Where it is.
    Place(String),
    /// It is in a room that can be booked: that is its place, and the room is invited. The one it was in is let go.
    Room {
        /// What it is called.
        name: String,
        /// Where it is booked.
        address: EmailAddress,
    },
    /// When it is. The clocks go with it: those of the time that is shown, or the ones the user chose.
    Time(EventTime),
    /// How it repeats; `None` for once. A start that is none of its days is moved to the next one that is.
    Repeats(Option<RepeatRule>),
    /// Everybody invited, rooms included, without the user.
    People(Vec<Invitee>),
    /// How it shows the user to others.
    ShowAs(ShowAs),
    /// Who may see what it is.
    Privacy(Privacy),
    /// All its categories.
    Categories(Vec<CategoryName>),
    /// The reminder, in minutes before the start.
    Reminder(Option<u32>),
    /// Whether it is held online.
    Online(bool),
    /// The calendar of a new event. That of another one is changed by moving it.
    Calendar(CalendarId),
}

impl fmt::Debug for FormValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Title(_) => "Title",
            Self::Words(_) => "Words",
            Self::Place(_) => "Place",
            Self::Room { .. } => "Room",
            Self::Time(_) => "Time",
            Self::Repeats(_) => "Repeats",
            Self::People(_) => "People",
            Self::ShowAs(_) => "ShowAs",
            Self::Privacy(_) => "Privacy",
            Self::Categories(_) => "Categories",
            Self::Reminder(_) => "Reminder",
            Self::Online(_) => "Online",
            Self::Calendar(_) => "Calendar",
        })
    }
}

/// The words about the event, as the form has them.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Words {
    /// They were not read yet, and can't be changed until they are.
    NotRead,
    /// Too long to be read to their end: changing them would lose the rest.
    InPart(String),
    /// All of them, as [`Fragment::html`].
    Whole(String),
}

impl Words {
    /// Those of an event. It takes as long as they are long.
    pub(super) fn of(description: Option<&Description>) -> Self {
        match description {
            None => Self::NotRead,
            Some(Description::Plain(text)) => {
                let text = Fragment::from_text(text);
                match settled(&text) {
                    Some(html) => Self::Whole(html),
                    None => Self::InPart(text.html().to_owned()),
                }
            }
            Some(Description::Html(html)) => {
                let read = Fragment::from_mail(html);
                match settled(&read.fragment) {
                    Some(html) if !read.is_cut => Self::Whole(html),
                    _ => Self::InPart(read.fragment.html().to_owned()),
                }
            }
        }
    }

    /// What the user wrote. `None` when that is longer than anything is kept.
    pub(super) fn typed(html: &str) -> Option<Self> {
        let read = Fragment::from_editor_to_keep(html, |_| None).ok()?;
        Some(Self::Whole(read.fragment.html().to_owned()))
    }

    const fn is_read(&self) -> bool {
        !matches!(self, Self::NotRead)
    }

    const fn is_whole(&self) -> bool {
        matches!(self, Self::Whole(_))
    }

    /// As the event is to have them.
    fn description(&self, rich_text: bool) -> Option<Description> {
        let Self::Whole(html) = self else {
            return None;
        };
        Some(if rich_text {
            Description::Html(html.clone())
        } else {
            Description::Plain(Fragment::from_mail(html).fragment.text().to_owned())
        })
    }

    /// For the editor, and whether all of them are there.
    pub(super) fn shown(&self) -> ShownWords {
        let for_editor = |html: &str| {
            let read = Fragment::from_mail(html);
            read.fragment.for_editor(|_| String::new())
        };
        match self {
            Self::NotRead => ShownWords::NotRead,
            Self::InPart(html) => ShownWords::InPart(for_editor(html)),
            Self::Whole(html) => ShownWords::Whole(for_editor(html)),
        }
    }
}

/// A text as the editor gives it back when nobody touched it. `None` when it is too long for the editor.
fn settled(text: &Fragment) -> Option<String> {
    let shown = text.for_editor(|_| String::new());
    let back = Fragment::from_editor(&shown, |_| None).ok()?;
    Some(back.fragment.html().to_owned())
}

/// Whether the words can be written to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WordsStand {
    /// All of them are here.
    Whole,
    /// Only their beginning: they are too long, and changing them would lose the rest.
    InPart,
    /// They are being read.
    Reading,
    /// They are not here, and nobody can say them now. Everything else can be changed.
    CannotBeRead,
}

/// The words as the editor gets them.
#[derive(Clone, PartialEq, Eq)]
pub enum ShownWords {
    /// They are not here yet; the editor is locked.
    NotRead,
    /// The beginning of them, as HTML for the editor, which is locked: changing it would lose the rest.
    InPart(String),
    /// All of them, as HTML for the editor.
    Whole(String),
}

impl fmt::Debug for ShownWords {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::NotRead => "NotRead",
            Self::InPart(_) => "InPart",
            Self::Whole(_) => "Whole",
        })
    }
}

/// What the calendar of a form can have. What it can't isn't offered.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct FormOffers {
    /// The account's server was asked. Until then nothing is offered that may not be there.
    pub is_known: bool,
    /// The online meetings its events can be given.
    pub online: Option<MeetingService>,
    /// Private events.
    pub private: bool,
    /// Categories.
    pub categories: bool,
    /// How an event can show its owner to others; empty when nothing can be chosen.
    pub show_as: Vec<ShowAs>,
    /// Files of this computer.
    pub files: bool,
    /// Formatted text. Without it only the plain words are kept.
    pub rich_text: bool,
    /// When others are free.
    pub free_busy: bool,
}

/// What keeps a form from being sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormProblem {
    /// "Give the event a calendar."
    NoCalendar,
    /// "The end is before the start."
    EndBeforeStart,
    /// The rule can't be; its panel says why.
    Repeats(RepeatProblem),
    /// Somebody else changed the event, and the user has not said what is to become of that ([`ShownForm::elsewhere`]).
    ChangedElsewhere,
    /// The event is not there any more. The user is asked before anybody is invited anew ([`FormAct::AsNew`](super::FormAct::AsNew)).
    Gone,
    /// It is private, and this calendar has no private events: everybody who sees the calendar would read it.
    NotPrivateThere,
    /// The words are longer than an event can have.
    WordsTooLong,
    /// A file that was attached is not there ([`ShownForm::files`] says why): it has to be tried again, or taken out.
    File,
    /// A file is still being copied: sent now, the event would go without it.
    FilesComing,
}

/// What somebody else did with the event while the form was open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Elsewhere {
    /// What is different.
    pub fields: Vec<EventField>,
    /// What the event says now.
    pub now: FormFields,
    /// When my-mail saw it.
    pub at: Timestamp,
}

/// Whether what was written is on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeping {
    /// Nothing was written yet, or not that which is there now.
    NotYet,
    /// Since then.
    Kept(Timestamp),
    /// It could not be written. The form must not be closed over that.
    Failed,
}

/// Everything a form shows, except its words ([`CalendarEvent::FormWords`](super::CalendarEvent::FormWords)).
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct ShownForm {
    /// The event it changes; `None` for a new one, and when that event is gone.
    pub key: Option<Key>,
    /// It changes an event.
    pub is_change: bool,
    /// Its calendar.
    pub calendar: Option<CalendarId>,
    /// Those a new event can be in; of another event its own, and those it can be moved to. It is moved with [`Act::Move`](super::Act::Move),
    /// not by what stands in the form.
    pub calendars: Vec<ListedCalendar>,
    /// The event is on its way to another calendar, and can go to no other until that is over.
    pub is_moving: bool,
    /// What it says.
    pub says: FormFields,
    /// How it stands with the words; what they are is in [`CalendarEvent::FormWords`](super::CalendarEvent::FormWords).
    pub words: WordsStand,
    /// Its files: those the event has, where some can be taken out of it, and those that were attached.
    pub files: Vec<FormFile>,
    /// How much of it can be changed.
    pub edits: Edits,
    /// The calendar can have this.
    pub offers: FormOffers,
    /// So many more are invited who can't be read. The people can't be changed then: these would be uninvited.
    pub unread_people: usize,
    /// Those who are in the event as the user was shown it, rooms left out: they hear of it, too, when they are taken out.
    pub were_in: Vec<EmailAddress>,
    /// "Send", as somebody hears of it; otherwise "Save".
    pub sends: bool,
    /// Something was written that is not in the event.
    pub is_changed: bool,
    /// It is being sent: nothing can be changed.
    pub is_held: bool,
    /// Changing the words would take the pictures out of them.
    pub loses_pictures: bool,
    /// What keeps it from being sent, the first one first.
    pub problems: Vec<FormProblem>,
    /// What this calendar can't keep of what was set. It is left out.
    pub not_kept: Vec<EventField>,
    /// What is at the same time.
    pub overlaps: Vec<Overlap>,
    /// Some of it is outside the working hours.
    pub is_outside_work: bool,
    /// What somebody else did with it meanwhile.
    pub elsewhere: Option<Elsewhere>,
    /// Whether it is on the disk.
    pub keeping: Keeping,
    /// It was written before and opened again: "Your changes from 09:41 aren't sent yet."
    pub written_at: Option<Timestamp>,
}

/// What the user does with a form.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FormAct {
    /// Open it for a new event.
    New {
        /// In this calendar; `None` for the first one events can be added to.
        calendar: Option<CalendarId>,
        /// At this time, here.
        time: OccurrenceTime,
        /// What was typed already.
        title: String,
    },
    /// Open it for an event. What was written to it before and not sent is there again.
    Edit {
        /// Which event.
        key: Key,
    },
    /// Open it for something that was written before and not sent.
    Resume {
        /// Its number, that of [`WrittenEvent::id`] and [`Key::Draft`].
        draft: i64,
    },
    /// Throw away something that was written before and not sent, without showing it. It ends as [`Self::Discard`] does.
    Drop {
        /// Its number.
        draft: i64,
    },
    /// Look at this day of "When everybody can". Answered with [`CalendarEvent::FreeTimes`](super::CalendarEvent::FreeTimes) where that day was not
    /// told of yet.
    LookAtDay(Day),
    /// Set one thing.
    Set(FormValue),
    /// Attach these files of this computer. They are copied at once, and the event is not sent before that is done.
    Attach(Paths),
    /// Take a file out, whether the event has it or it was attached here. One that is being copied stops.
    Detach {
        /// Its number, that of [`FormFile::id`].
        file: i64,
    },
    /// Copy a file once more that could not be copied.
    TryFileAgain {
        /// Its number.
        file: i64,
    },
    /// Send it, or save it when nobody hears of it. Answered as a [`CalendarCommand::Act`](super::CalendarCommand::Act) with this number, and a
    /// question likewise: by sending once more.
    Send {
        /// The number of this request.
        request: u64,
        /// What the user agreed to so far.
        agreed: super::Agreed,
    },
    /// Take over what somebody else changed.
    TakeTheirs,
    /// Leave what stands in the form, whatever somebody else wrote.
    KeepMine,
    /// Go on with a new event in place of one that is gone. Its people are invited anew.
    AsNew,
    /// Forget what was written to an event, and show it as it is. Not for a new one.
    StartOver,
    /// Close it. What was written stays on this computer.
    Close,
    /// Close it and throw away what was written.
    Discard,
    /// Bring back what was thrown away last, under this number.
    BringBack,
}

/// Files the user chose. `Debug` shows how many.
#[derive(Clone, PartialEq, Eq)]
pub struct Paths(pub Vec<PathBuf>);

impl fmt::Debug for Paths {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Paths({})", self.0.len())
    }
}

/// How a form ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FormEnd {
    /// What was written is kept on this computer: "Not sent yet. Kept as a draft."
    Kept {
        /// Its number.
        draft: i64,
    },
    /// Nothing was written.
    Unchanged,
    /// It was thrown away. [`FormAct::BringBack`] brings it back until the next one is.
    Discarded,
    /// It was sent or saved, as this step.
    Sent {
        /// That of [`CalendarEvent::Done`](super::CalendarEvent::Done).
        step: i64,
    },
    /// The same is open in this form already.
    IsOpen {
        /// Which.
        form: u64,
    },
    /// It can't be opened.
    Cannot(super::Cannot),
}

/// An event that was written and not sent, which only this computer has.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Clone, PartialEq, Eq)]
pub struct WrittenEvent {
    /// Its number, for [`FormAct::Resume`].
    pub id: i64,
    /// The account it is for.
    pub account: my_mail_model::AccountId,
    /// The calendar; `None` when that is gone.
    pub calendar: Option<CalendarId>,
    /// The event it changes; `None` for a new one, and when that is not there any more.
    pub key: Option<Key>,
    /// It changes an event.
    pub is_change: bool,
    /// Its title; may be empty.
    pub title: String,
    /// When it is; of a series the first time.
    pub time: OccurrenceTime,
    /// Where it is; may be empty.
    pub place: String,
    /// It is held online.
    pub is_online: bool,
    /// It repeats.
    pub repeats: bool,
    /// Somebody else is in it.
    pub has_people: bool,
    /// Only the user sees what it is.
    pub is_private: bool,
    /// When it was written.
    pub at: Timestamp,
}

impl fmt::Debug for WrittenEvent {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WrittenEvent")
            .field("id", &self.id)
            .field("key", &self.key)
            .field("time", &self.time)
            .finish_non_exhaustive()
    }
}

/// Which event a form changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Of {
    pub(super) occurrence: Option<OccurrenceKey>,
}

/// Whose doing it is that a new event is held online.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OnlineBy {
    /// Nobody's yet.
    #[default]
    Nobody,
    /// It came with the first person who was invited, and goes with the last.
    Guests,
    /// The user's, who touched the switch.
    User,
}

/// The event and what was made of it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Writing {
    /// The event it changes; `None` for a new one.
    pub(super) of: Option<Of>,
    /// As it was shown to the user, or what a new one has by itself.
    pub(super) was: FormFields,
    pub(super) words_were: Words,
    /// What was made of it.
    pub(super) now: FormFields,
    pub(super) words: Words,
    /// Changing the words takes pictures out of them.
    pub(super) loses_pictures: bool,
    #[serde(default)]
    online_by: OnlineBy,
    /// What was done to its files. What was written before there were any has none.
    #[serde(default)]
    pub(super) files: FileWork,
}

impl fmt::Debug for Writing {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Writing")
            .field("of", &self.of)
            .field("now", &self.now)
            .finish_non_exhaustive()
    }
}

/// The event as its calendar has it now.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Fresh {
    pub(super) fields: FormFields,
    pub(super) words: Words,
    pub(super) loses_pictures: bool,
    /// How many people can't be read.
    pub(super) unread_people: usize,
    /// What everybody else in it said to it.
    pub(super) answers: Vec<(EmailAddress, Answer)>,
}

impl Fresh {
    /// What `event` says; how it repeats is said by its series. `usual` is the reminder its calendar has for every event.
    pub(super) fn of(
        event: &EventRecord,
        series: Option<&EventRecord>,
        usual: &[my_mail_model::Reminder],
    ) -> Self {
        let organizer = event.organizer.as_ref().map(|who| who.address.key());
        let others = event
            .people
            .iter()
            .filter(|person| Some(person.who.address.key()) != organizer);
        let (mut people, mut unread_people) = (Vec::new(), event.unread_people);
        let mut answers = Vec::new();
        for person in others {
            match person.who.address.as_str().parse::<EmailAddress>() {
                Ok(address) => {
                    answers.push((address.clone(), person.answer));
                    people.push(Invitee {
                        address,
                        name: person.who.name.as_str().to_owned(),
                        kind: person.kind,
                    });
                }
                Err(_) => unread_people += 1,
            }
        }
        let repeats = match &series.unwrap_or(event).kind {
            my_mail_model::EventKind::Series(repeats) => Some(repeats.clone()),
            _ => None,
        };
        let words = event.description.as_ref();
        Self {
            fields: FormFields {
                title: event.title.as_str().to_owned(),
                place: event.place.as_str().to_owned(),
                time: event.time.clone(),
                repeats,
                people,
                show_as: event.show_as,
                privacy: event.privacy,
                categories: event.categories.clone(),
                reminder: event.reminders.shown(usual),
                online: event.online != Online::No,
            },
            loses_pictures: words.is_some_and(has_pictures),
            words: Words::of(words),
            unread_people,
            answers,
        }
    }
}

fn has_pictures(description: &Description) -> bool {
    let Description::Html(html) = description else {
        return false;
    };
    let read = Fragment::from_mail(html);
    !read.fragment.pictures().is_empty() || read.pictures_left_out > 0
}

/// Goes through what a form holds, field by field.
macro_rules! each_field {
    ($run:ident) => {
        $run!(title, Title);
        $run!(place, Place);
        $run!(time, Time);
        $run!(repeats, Repeats);
        $run!(people, People);
        $run!(show_as, ShowAs);
        $run!(privacy, Privacy);
        $run!(categories, Categories);
        $run!(reminder, Reminder);
        $run!(online, Online);
    };
}

impl FormFields {
    /// What a new event has by itself.
    pub(super) const fn new(time: EventTime, reminder: Option<u32>) -> Self {
        Self {
            title: String::new(),
            place: String::new(),
            time,
            repeats: None,
            people: Vec::new(),
            show_as: ShowAs::Busy,
            privacy: Privacy::Normal,
            categories: Vec::new(),
            reminder,
            online: false,
        }
    }

    /// In what it differs from `other`.
    fn differences(&self, other: &Self) -> Vec<EventField> {
        let mut found = Vec::new();
        macro_rules! compare {
            ($field:ident, $name:ident) => {
                if self.$field != other.$field {
                    found.push(EventField::$name);
                }
            };
        }
        each_field!(compare);
        found
    }

    /// Takes these fields of `other`.
    fn take(&mut self, other: &Self, fields: &[EventField]) {
        macro_rules! take {
            ($field:ident, $name:ident) => {
                if fields.contains(&EventField::$name) {
                    self.$field.clone_from(&other.$field);
                }
            };
        }
        each_field!(take);
    }

    /// Everything that is different from `was`. A rule nobody has a form for can only stay.
    fn wish(&self, was: &Self) -> EventWish {
        let differs = self.differences(was);
        let is = |field| differs.contains(&field);
        let repeats = match &self.repeats {
            _ if !is(EventField::Repeats) => None,
            None => Some(None),
            Some(Repeats::By(rule)) => Some(Some(*rule)),
            Some(Repeats::OwnWay(_)) => None,
        };
        EventWish {
            title: is(EventField::Title).then(|| self.title.clone()),
            description: None,
            place: is(EventField::Place).then(|| self.place.clone()),
            time: is(EventField::Time).then(|| self.time.clone()),
            repeats,
            people: is(EventField::People).then(|| self.people.clone()),
            show_as: is(EventField::ShowAs).then_some(self.show_as),
            privacy: is(EventField::Privacy).then_some(self.privacy),
            categories: is(EventField::Categories).then(|| self.categories.clone()),
            reminder: is(EventField::Reminder).then_some(self.reminder),
            online: is(EventField::Online).then_some(self.online),
            files: None,
        }
    }

    /// Whether anybody but the user would hear of it.
    pub(super) fn has_people(&self) -> bool {
        !self.people.is_empty()
    }
}

impl Writing {
    /// A new event.
    pub(super) fn new(time: EventTime, reminder: Option<u32>, title: String) -> Self {
        let was = FormFields::new(time, reminder);
        let now = FormFields {
            title,
            ..was.clone()
        };
        let nothing = Words::Whole(String::new());
        Self {
            of: None,
            was,
            words_were: nothing.clone(),
            now,
            words: nothing,
            loses_pictures: false,
            online_by: OnlineBy::Nobody,
            files: FileWork::default(),
        }
    }

    /// An event to be changed.
    pub(super) fn of(fresh: &Fresh, occurrence: Option<OccurrenceKey>) -> Self {
        Self {
            of: Some(Of { occurrence }),
            was: fresh.fields.clone(),
            words_were: fresh.words.clone(),
            now: fresh.fields.clone(),
            words: fresh.words.clone(),
            loses_pictures: fresh.loses_pictures,
            online_by: OnlineBy::User,
            files: FileWork::default(),
        }
    }

    /// As text, to be stored.
    pub(super) fn to_stored(&self) -> Result<String, StoredError> {
        stored::write(STORED_AS, FORM, self)
    }

    /// What [`Self::to_stored`] wrote.
    pub(super) fn from_stored(text: &str) -> Result<Self, StoredError> {
        stored::read(STORED_AS, FORM, text)
    }

    /// Something was written that is not in the event.
    pub(super) fn is_changed(&self) -> bool {
        self.now != self.was || self.words != self.words_were || !self.files.is_empty()
    }

    /// Whether these words can be changed.
    pub(super) const fn words_are_open(&self) -> bool {
        self.words.is_whole()
    }

    /// Sets one thing; the words and the calendar are set elsewhere.
    pub(super) fn set(&mut self, value: FormValue) {
        let now = &mut self.now;
        match value {
            FormValue::Title(title) => now.title = title,
            FormValue::Place(place) => {
                if place != now.place {
                    self.leaves_room(false);
                    self.now.place = place;
                }
            }
            FormValue::Room { name, address } => {
                self.leaves_room(true);
                let now = &mut self.now;
                now.place.clone_from(&name);
                if now.people.iter().all(|one| one.address != address) {
                    now.people.push(Invitee {
                        address,
                        name,
                        kind: AttendeeKind::Resource,
                    });
                }
            }
            FormValue::Time(time) => {
                let (from, to) = (first_day(&now.time), first_day(&time));
                // The rule of a series that is there goes by itself with what is moved. One that was chosen just now is on
                // the day the event was on.
                if now.repeats != self.was.repeats
                    && let Some(Repeats::By(rule)) = &mut now.repeats
                {
                    *rule = rule_moved(*rule, from, to);
                }
                now.time = time;
            }
            FormValue::Repeats(None) => now.repeats = None,
            FormValue::Repeats(Some(rule)) => {
                let first = first_day(&now.time);
                if rule.check(first) == Err(RepeatProblem::StartsElsewhere)
                    && let Some(time) = begins_on(&rule, &now.time)
                {
                    now.time = time;
                }
                now.repeats = Some(Repeats::By(rule));
            }
            FormValue::People(people) => {
                now.people.clear();
                // Nobody is invited twice.
                for one in people {
                    let is_new = |known: &Invitee| known.address != one.address;
                    if now.people.iter().all(is_new) {
                        now.people.push(one);
                    }
                }
            }
            FormValue::ShowAs(show_as) => now.show_as = show_as,
            FormValue::Privacy(privacy) => now.privacy = privacy,
            FormValue::Categories(categories) => now.categories = categories,
            FormValue::Reminder(reminder) => now.reminder = reminder,
            FormValue::Online(online) => {
                now.online = online;
                self.online_by = OnlineBy::User;
            }
            FormValue::Words(_) | FormValue::Calendar(_) => {}
        }
    }

    /// It is somewhere else than in the room it was in, which is booked no more. When other words were typed, only one that was chosen here
    /// is let go: the words may be about the same room.
    fn leaves_room(&mut self, for_another: bool) {
        let (now, was) = (&mut self.now, &self.was);
        let place = now.place.clone();
        now.people.retain(|one| {
            let is_it = one.kind == AttendeeKind::Resource && one.name == place;
            let was_there = || was.people.iter().any(|old| old.address == one.address);
            !is_it || (!for_another && was_there())
        });
    }

    /// The guests or the calendar are others now: a new event gets its link with the first person who is invited, and loses it with
    /// the last, or where the calendar `gives_links` no more. `is_wanted` is the user's setting; the switch goes before it.
    pub(super) fn follows_guests(&mut self, gives_links: bool, is_wanted: bool) {
        let is_somebody = |one: &Invitee| one.kind != AttendeeKind::Resource;
        let fits = gives_links && self.now.people.iter().any(is_somebody);
        match self.online_by {
            OnlineBy::Nobody if fits && is_wanted => {
                (self.now.online, self.online_by) = (true, OnlineBy::Guests);
            }
            OnlineBy::Guests if !fits => {
                (self.now.online, self.online_by) = (false, OnlineBy::Nobody);
            }
            _ => {}
        }
    }

    /// The calendar, or a whole day in place of a time, brings another reminder. One the user chose stays.
    pub(super) fn has_usual_reminder(&mut self, reminder: Option<u32>) {
        if self.of.is_none() {
            if self.now.reminder == self.was.reminder {
                self.now.reminder = reminder;
            }
            self.was.reminder = reminder;
        }
    }

    /// The event is as `fresh` now. What nobody but the user touched stays theirs, and what is the same in both is no news: what is
    /// left is what somebody else changed, to be decided by the user.
    pub(super) fn meets(&mut self, fresh: &Fresh) -> Vec<EventField> {
        // Words that came late were never different.
        if fresh.words.is_read() && !self.words_were.is_read() {
            self.words_were = fresh.words.clone();
            self.loses_pictures = fresh.loses_pictures;
            if !self.words.is_read() {
                self.words = fresh.words.clone();
            }
        }
        let same = |field: &EventField, one: &FormFields, other: &FormFields| {
            !one.differences(other).contains(field)
        };
        let all = fresh.fields.differences(&self.was);
        let (agreed, mut others): (Vec<_>, Vec<_>) = all
            .into_iter()
            .partition(|field| same(field, &self.now, &fresh.fields));
        self.was.take(&fresh.fields, &agreed);
        if fresh.words.is_read() && fresh.words != self.words_were {
            if fresh.words == self.words {
                self.words_were = fresh.words.clone();
                self.loses_pictures = fresh.loses_pictures;
            } else {
                others.push(EventField::Description);
            }
        }
        others
    }

    /// "Take that over": what somebody else changed is as they made it, and the rest as it was written.
    pub(super) fn takes_theirs(&mut self, fresh: &Fresh, fields: &[EventField]) {
        self.now.take(&fresh.fields, fields);
        if fields.contains(&EventField::Description) {
            self.words = fresh.words.clone();
        }
        self.keeps_mine(fresh);
    }

    /// "Keep mine": it stays as it stands in the form, and so it is sent, over what somebody else wrote.
    pub(super) fn keeps_mine(&mut self, fresh: &Fresh) {
        self.was = fresh.fields.clone();
        if fresh.words.is_read() {
            self.words_were = fresh.words.clone();
            self.loses_pictures = fresh.loses_pictures;
            if !self.words.is_whole() {
                self.words = fresh.words.clone();
            }
        }
        if matches!(self.now.repeats, Some(Repeats::OwnWay(_))) {
            // Nobody can write it again.
            self.now.repeats.clone_from(&self.was.repeats);
        }
    }

    /// The user changed the event in another place, the grid for one: it is taken over where the form was not touched.
    pub(super) fn follows(&mut self, fresh: &Fresh) {
        let touched = self.now.differences(&self.was);
        let mut now = fresh.fields.clone();
        now.take(&self.now, &touched);
        let words = if self.words == self.words_were && fresh.words.is_read() {
            fresh.words.clone()
        } else {
            self.words.clone()
        };
        (self.now, self.words) = (now, words);
        self.keeps_mine(fresh);
    }

    /// The event is gone, and the user wants it as a new one with all that stands here.
    pub(super) fn becomes_new(&mut self, reminder: Option<u32>) {
        // One meeting of a series says how the series repeats; by itself it is one meeting, unless the user wrote a rule.
        let is_one = self.of.as_ref().is_some_and(|of| of.occurrence.is_some());
        if is_one && self.now.repeats == self.was.repeats {
            self.now.repeats = None;
        }
        // It is as it was, and that is what the user saw.
        (self.of, self.online_by) = (None, OnlineBy::User);
        self.was = FormFields::new(self.now.time.clone(), reminder);
        self.words_were = Words::Whole(String::new());
        if let Words::NotRead | Words::InPart(_) = self.words {
            // What is not here can't be written anew.
            self.words = self.words_were.clone();
        }
        if matches!(self.now.repeats, Some(Repeats::OwnWay(_))) {
            self.now.repeats = None;
        }
    }

    /// What is asked of the event's server, without what the calendar can't have.
    pub(super) fn wish(&self, offers: &FormOffers) -> EventWish {
        let mut wish = EventWish {
            files: self.files.wish(),
            ..self.now.wish(&self.was)
        };
        for field in self.not_kept(offers) {
            match field {
                EventField::Categories => wish.categories = None,
                EventField::Online => wish.online = None,
                EventField::ShowAs => wish.show_as = None,
                EventField::Files => wish.files = None,
                _ => {}
            }
        }
        if self.words != self.words_were {
            wish.description = self.words.description(offers.rich_text);
        }
        wish
    }

    /// The new event.
    pub(super) fn draft(&self, offers: &FormOffers) -> EventDraft {
        EventDraft {
            time: self.now.time.clone(),
            says: EventWish {
                time: None,
                ..self.wish(offers)
            },
        }
    }

    /// What was set and can't be kept in this calendar.
    pub(super) fn not_kept(&self, offers: &FormOffers) -> Vec<EventField> {
        if !offers.is_known {
            return Vec::new();
        }
        let set = self.now.differences(&self.was);
        let (now, is_set) = (&self.now, |field| set.contains(&field));
        let categories =
            is_set(EventField::Categories) && !now.categories.is_empty() && !offers.categories;
        let online = is_set(EventField::Online) && now.online && offers.online.is_none();
        let show_as = is_set(EventField::ShowAs)
            && !offers.show_as.is_empty()
            && !offers.show_as.contains(&now.show_as);
        [
            (show_as, EventField::ShowAs),
            (categories, EventField::Categories),
            (online, EventField::Online),
            (!self.files.is_empty() && !offers.files, EventField::Files),
        ]
        .into_iter()
        .filter_map(|(is_lost, field)| is_lost.then_some(field))
        .collect()
    }

    /// Those who were in it, rooms left out.
    pub(super) fn were_in(&self) -> Vec<EmailAddress> {
        let people = self.was.people.iter();
        people
            .filter(|one| one.kind != AttendeeKind::Resource)
            .map(|one| one.address.clone())
            .collect()
    }

    /// Whether anybody hears of it when it is sent.
    pub(super) fn sends(&self, edits: Edits, unread_people: usize) -> bool {
        edits == Edits::All && (self.now.has_people() || self.was.has_people() || unread_people > 0)
    }

    /// What is wrong with what stands in the form.
    pub(super) fn problems(&self, offers: &FormOffers, wall: &Wall) -> Vec<FormProblem> {
        let mut found = Vec::new();
        let is_new = self.of.is_none();
        let sets = |field| is_new || self.now.differences(&self.was).contains(&field);
        if ends_early(&self.now.time, wall) && sets(EventField::Time) {
            found.push(FormProblem::EndBeforeStart);
        }
        if let Some(Repeats::By(rule)) = &self.now.repeats
            && sets(EventField::Repeats)
            && let Err(problem) = rule.check(first_day(&self.now.time))
        {
            found.push(FormProblem::Repeats(problem));
        }
        let is_private = self.now.privacy != Privacy::Normal && sets(EventField::Privacy);
        if is_private && offers.is_known && !offers.private {
            found.push(FormProblem::NotPrivateThere);
        }
        let is_too_long = |html: &String| html.len() > MAX_EDITOR_BYTES;
        if matches!(&self.words, Words::Whole(html) if is_too_long(html))
            && self.words != self.words_were
        {
            found.push(FormProblem::WordsTooLong);
        }
        found
    }
}

/// The day it begins on, on its own clock.
pub(super) const fn first_day(time: &EventTime) -> Day {
    match time {
        EventTime::AllDay { first, .. } => *first,
        EventTime::Timed { start, .. } => start.0.day(),
    }
}

/// When it takes place, by the clocks it is kept on. A zone nobody knows here is the user's.
#[must_use]
pub fn moments(time: &EventTime, wall: &Wall) -> OccurrenceTime {
    let at = |(time, clock): &(LocalTime, Clock)| {
        let seconds = time.second_of_day();
        let shown = WallTime {
            day: time.day(),
            minute: u16::try_from(seconds / 60).unwrap_or_default(),
        };
        match clock {
            Clock::Utc => time.as_utc(),
            Clock::Floating => wall.moment(shown),
            Clock::Zone(name) => match TimeZone::get(name) {
                Ok(zone) => Wall::new(zone).moment(shown),
                Err(_) => wall.moment(shown),
            },
        }
    };
    match time {
        EventTime::AllDay { first, until } => OccurrenceTime::AllDay(*first, *until),
        EventTime::Timed { start, end } => OccurrenceTime::Timed(at(start), at(end)),
    }
}

fn ends_early(time: &EventTime, wall: &Wall) -> bool {
    match moments(time, wall) {
        OccurrenceTime::Timed(start, end) => end < start,
        // The last day is the one before `until`.
        OccurrenceTime::AllDay(first, until) => until <= first,
    }
}

/// Some of it is outside the hours one works. Whole days are no meeting.
pub(super) fn is_outside_work(
    time: &EventTime,
    wall: &Wall,
    week: WorkWeek,
    hours: WorkHours,
) -> bool {
    let OccurrenceTime::Timed(from, until) = moments(time, wall) else {
        return false;
    };
    if until < from {
        return false;
    }
    let (starts, ends) = (wall.at(from), wall.at_end(until.max(from)));
    !week.is_work_day(starts.day)
        || starts.minute < hours.from
        || ends.minute > hours.until
        || (ends.day != starts.day && until > from)
}

/// The same time so many days later, on its own clocks.
fn days_later(time: &EventTime, days: i32) -> Option<EventTime> {
    let later = |(time, clock): &(LocalTime, Clock)| {
        let millis = time.as_utc().unix_millis() + i64::from(days) * 86_400_000;
        let there = LocalTime::in_utc(Timestamp::from_unix_millis(millis))?;
        Some((there, clock.clone()))
    };
    Some(match time {
        EventTime::AllDay { first, until } => EventTime::AllDay {
            first: first.plus(days),
            until: until.plus(days),
        },
        EventTime::Timed { start, end } => EventTime::Timed {
            start: later(start)?,
            end: later(end)?,
        },
    })
}

/// `time` on the first day from its own on that `rule` has. `None` when the rule has none.
pub(super) fn begins_on(rule: &RepeatRule, time: &EventTime) -> Option<EventTime> {
    let first = first_day(time);
    let is_one = |days: &i32| {
        !matches!(
            rule.check(first.plus(*days)),
            Err(RepeatProblem::StartsElsewhere)
        )
    };
    let days = (0..=LONGEST_WAIT).find(is_one)?;
    days_later(time, days)
}

/// The rule of an event that goes from one day to another, as people mean it: "every Wednesday" is every Thursday then.
fn rule_moved(rule: RepeatRule, from: Day, to: Day) -> RepeatRule {
    if from == to || rule.check(from).is_err() {
        return rule;
    }
    let ((_, _, _), (_, month, date)) = (from.date(), to.date());
    let weekday = Weekday::of(to);
    let on = match rule.on {
        RepeatOn::Days => RepeatOn::Days,
        RepeatOn::Weeks { days, starts } => RepeatOn::Weeks {
            days: days
                .iter()
                .filter(|day| *day != Weekday::of(from))
                .chain([weekday])
                .collect(),
            starts,
        },
        RepeatOn::MonthDay(_) => RepeatOn::MonthDay(date),
        RepeatOn::MonthWeekday(which, _) => RepeatOn::MonthWeekday(which_week(to, which), weekday),
        RepeatOn::YearDay(..) => RepeatOn::YearDay(month, date),
        RepeatOn::YearWeekday(_, which, _) => {
            RepeatOn::YearWeekday(month, which_week(to, which), weekday)
        }
    };
    let ends = match rule.ends {
        my_mail_model::RepeatEnd::On(last) => my_mail_model::RepeatEnd::On(last.max(to)),
        ends => ends,
    };
    RepeatRule { on, ends, ..rule }
}

/// Which one of its month `day` is among those like it. The last one stays the last where it is that as well.
fn which_week(day: Day, was: WhichWeek) -> WhichWeek {
    let (_, month, date) = day.date();
    let is_last = day.plus(7).date().1 != month;
    match (date - 1) / 7 {
        _ if is_last && was == WhichWeek::Last => WhichWeek::Last,
        0 => WhichWeek::First,
        1 => WhichWeek::Second,
        2 => WhichWeek::Third,
        3 => WhichWeek::Fourth,
        _ => WhichWeek::Last,
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::{RepeatEnd, Weekdays};
    use proptest::collection::vec;
    use proptest::prelude::*;

    use super::super::days::tests::day;
    use super::*;

    fn berlin() -> Clock {
        Clock::Zone("Europe/Berlin".to_owned())
    }

    fn wall() -> Wall {
        Wall::new(TimeZone::get("Europe/Berlin").unwrap())
    }

    fn at(day: Day, hour: u8) -> LocalTime {
        LocalTime::new(day, hour, 0, 0).unwrap()
    }

    /// From one full hour to another on this day, in Berlin.
    fn hours(day: Day, from: u8, until: u8) -> EventTime {
        EventTime::Timed {
            start: (at(day, from), berlin()),
            end: (at(day, until), berlin()),
        }
    }

    /// Wednesday.
    fn wednesday() -> Day {
        day(2026, 12, 16)
    }

    fn rule(on: RepeatOn) -> RepeatRule {
        RepeatRule {
            every: 1,
            on,
            ends: RepeatEnd::Never,
        }
    }

    fn weekly(days: &[Weekday]) -> RepeatRule {
        rule(RepeatOn::Weeks {
            days: days.iter().copied().collect(),
            starts: Weekday::Monday,
        })
    }

    const fn everything() -> FormOffers {
        FormOffers {
            is_known: true,
            online: Some(MeetingService::Teams),
            private: true,
            categories: true,
            show_as: Vec::new(),
            files: true,
            rich_text: true,
            free_busy: true,
        }
    }

    fn fresh(fields: FormFields, words: &str) -> Fresh {
        Fresh {
            fields,
            words: Words::Whole(words.to_owned()),
            loses_pictures: false,
            unread_people: 0,
            answers: Vec::new(),
        }
    }

    fn lunch() -> FormFields {
        FormFields {
            title: "Lunch".to_owned(),
            place: "Room 4".to_owned(),
            ..FormFields::new(hours(wednesday(), 12, 13), Some(15))
        }
    }

    #[test]
    fn a_rule_that_was_chosen_goes_with_the_day() {
        let friday = wednesday().plus(2);
        for (before, after) in [
            (rule(RepeatOn::Days), rule(RepeatOn::Days)),
            (weekly(&[Weekday::Wednesday]), weekly(&[Weekday::Friday])),
            (
                weekly(&[Weekday::Monday, Weekday::Wednesday]),
                weekly(&[Weekday::Monday, Weekday::Friday]),
            ),
            (rule(RepeatOn::MonthDay(16)), rule(RepeatOn::MonthDay(18))),
            (
                rule(RepeatOn::MonthWeekday(WhichWeek::Third, Weekday::Wednesday)),
                rule(RepeatOn::MonthWeekday(WhichWeek::Third, Weekday::Friday)),
            ),
            (
                rule(RepeatOn::YearDay(12, 16)),
                rule(RepeatOn::YearDay(12, 18)),
            ),
        ] {
            let mut writing = Writing::new(hours(wednesday(), 12, 13), None, "Lunch".to_owned());
            writing.set(FormValue::Repeats(Some(before)));
            writing.set(FormValue::Time(hours(friday, 12, 13)));
            assert_eq!(writing.now.repeats, Some(Repeats::By(after)));
            assert_eq!(writing.problems(&everything(), &wall()), []);
        }
    }

    /// The server moves the rule of a series that is there: here it would be another wish.
    #[test]
    fn the_rule_of_a_series_that_is_there_is_not_touched_by_its_time() {
        let was = FormFields {
            repeats: Some(Repeats::By(weekly(&[Weekday::Wednesday]))),
            ..lunch()
        };
        let mut writing = Writing::of(&fresh(was, ""), None);
        writing.set(FormValue::Time(hours(wednesday().plus(1), 12, 13)));
        let wish = writing.wish(&everything());
        assert_eq!(wish.fields(), [EventField::Time]);
        assert_eq!(writing.problems(&everything(), &wall()), []);
    }

    #[test]
    fn a_new_event_is_online_with_its_first_guest_until_the_user_says_otherwise() {
        let guest = |kind| Invitee {
            address: "mara@example.com".parse().unwrap(),
            name: String::new(),
            kind,
        };
        let person = || FormValue::People(vec![guest(AttendeeKind::Required)]);
        let nobody = || FormValue::People(Vec::new());
        let new = || Writing::new(hours(wednesday(), 12, 13), None, String::new());

        let mut writing = new();
        writing.set(FormValue::People(vec![guest(AttendeeKind::Resource)]));
        writing.follows_guests(true, true);
        assert!(!writing.now.online, "a room meets nobody");
        writing.set(person());
        writing.follows_guests(false, true);
        assert!(!writing.now.online, "the calendar has no links");
        writing.follows_guests(true, false);
        assert!(!writing.now.online, "the user wants none");
        writing.follows_guests(true, true);
        assert!(writing.now.online);
        // It stays so when it is written on later, and when the setting changes meanwhile.
        let mut writing = Writing::from_stored(&writing.to_stored().unwrap()).unwrap();
        writing.follows_guests(true, false);
        assert!(writing.now.online);
        writing.follows_guests(false, true);
        assert!(!writing.now.online);
        writing.follows_guests(true, true);
        writing.set(nobody());
        writing.follows_guests(true, true);
        assert!(!writing.now.online);

        writing.set(FormValue::Online(true));
        writing.follows_guests(true, true);
        assert!(writing.now.online, "the switch is the user's");
        let mut writing = new();
        writing.set(FormValue::Online(false));
        writing.set(person());
        writing.follows_guests(true, true);
        assert!(!writing.now.online);
        // An event that is there is as it is.
        let mut writing = Writing::of(&fresh(lunch(), ""), None);
        writing.set(person());
        writing.follows_guests(true, true);
        assert!(!writing.now.online);
        writing.becomes_new(None);
        writing.follows_guests(true, true);
        assert!(!writing.now.online);
    }

    #[test]
    fn what_was_written_before_there_was_a_setting_can_be_read() {
        let writing = Writing::new(hours(wednesday(), 12, 13), None, "Lunch".to_owned());
        let text = writing.to_stored().unwrap();
        let older = text.replace(",\"online_by\":\"nobody\"", "");
        assert_ne!(text, older);
        let files = ",\"files\":{\"added\":[],\"removed\":[],\"known\":[],\"unfinished\":[]}";
        assert!(older.contains(files), "{older}");
        let older = older.replace(files, "");
        assert_eq!(Writing::from_stored(&older).unwrap(), writing);
    }

    #[test]
    fn a_rule_begins_on_the_next_of_its_days_or_is_a_problem() {
        let mut writing = Writing::new(hours(wednesday(), 12, 13), None, String::new());
        writing.set(FormValue::Repeats(Some(rule(RepeatOn::YearDay(2, 29)))));
        assert_eq!(first_day(&writing.now.time), day(2028, 2, 29));
        for (wrong, problem) in [
            (weekly(&[]), RepeatProblem::NoDay),
            (rule(RepeatOn::MonthDay(32)), RepeatProblem::NoSuchDay),
            (
                RepeatRule {
                    every: 0,
                    ..rule(RepeatOn::Days)
                },
                RepeatProblem::Never,
            ),
            (
                RepeatRule {
                    ends: RepeatEnd::On(wednesday()),
                    ..rule(RepeatOn::Days)
                },
                RepeatProblem::EndsBefore,
            ),
        ] {
            writing.set(FormValue::Repeats(Some(wrong)));
            let problems = writing.problems(&everything(), &wall());
            assert_eq!(problems, [FormProblem::Repeats(problem)]);
        }
        writing.set(FormValue::Repeats(None));
        assert_eq!(writing.problems(&everything(), &wall()), []);
    }

    #[test]
    fn what_a_calendar_does_not_have_is_named_and_left_out() {
        let mut writing = Writing::new(hours(wednesday(), 12, 13), None, "Lunch".to_owned());
        let travel = CategoryName::new("Travel").unwrap();
        writing.set(FormValue::Categories(vec![travel]));
        writing.set(FormValue::Online(true));
        writing.set(FormValue::ShowAs(ShowAs::Elsewhere));
        writing.words = Words::typed("<p>Bring <b>cake</b></p>").unwrap();
        writing.files.removed = vec!["old".parse().unwrap()];
        let nothing = FormOffers {
            online: None,
            private: false,
            categories: false,
            files: false,
            show_as: vec![ShowAs::Busy, ShowAs::Free],
            rich_text: false,
            ..everything()
        };
        let lost = [
            EventField::ShowAs,
            EventField::Categories,
            EventField::Online,
            EventField::Files,
        ];
        assert_eq!(writing.not_kept(&nothing), lost);
        let draft = writing.draft(&nothing);
        assert_eq!(
            draft.says.fields(),
            [EventField::Title, EventField::Description]
        );
        let plain = Description::Plain("Bring cake".to_owned());
        assert_eq!(draft.says.description, Some(plain));
        let all = writing.draft(&everything()).says;
        assert!(matches!(all.description, Some(Description::Html(html)) if html.contains("<b>")));
        assert_eq!(writing.not_kept(&everything()), []);
        // Nothing is said before the server was asked.
        let unknown = FormOffers {
            is_known: false,
            ..nothing.clone()
        };
        assert_eq!(writing.not_kept(&unknown), []);
        // What is private is never sent to a calendar that shows it to everybody.
        writing.set(FormValue::Privacy(Privacy::Private));
        let problems = writing.problems(&nothing, &wall());
        assert_eq!(problems, [FormProblem::NotPrivateThere]);
    }

    #[test]
    fn the_end_is_not_before_the_start_on_any_clock() {
        let is_early = |time| ends_early(&time, &wall());
        assert!(!is_early(hours(wednesday(), 12, 12)));
        assert!(is_early(hours(wednesday(), 12, 11)));
        // It lands at eleven in New York, six hours behind.
        let flight = |hour| EventTime::Timed {
            start: (at(wednesday(), 12), berlin()),
            end: (
                at(wednesday(), hour),
                Clock::Zone("America/New_York".to_owned()),
            ),
        };
        assert!(!is_early(flight(11)) && is_early(flight(5)));
        let days = |until| EventTime::AllDay {
            first: wednesday(),
            until,
        };
        assert!(is_early(days(wednesday())) && !is_early(days(wednesday().plus(1))));
    }

    #[test]
    fn outside_the_working_hours() {
        let (week, work) = (WorkWeek::default(), WorkHours::default());
        let is_out = |time| is_outside_work(&time, &wall(), week, work);
        assert!(!is_out(hours(wednesday(), 8, 17)));
        assert!(is_out(hours(wednesday(), 7, 9)));
        assert!(is_out(hours(wednesday(), 16, 18)));
        assert!(is_out(hours(day(2026, 12, 19), 10, 11)), "a Saturday");
        let night = EventTime::Timed {
            start: (at(wednesday(), 16), berlin()),
            end: (at(wednesday().plus(1), 9), berlin()),
        };
        assert!(is_out(night));
        let whole = EventTime::AllDay {
            first: day(2026, 12, 19),
            until: day(2026, 12, 20),
        };
        assert!(!is_out(whole));
    }

    #[test]
    fn words_nobody_touched_are_the_same_and_those_not_read_stay_away() {
        for text in [
            Description::Plain("Two\nlines & <b>".to_owned()),
            Description::Html("<div>Some <b>bold</b><ul><li>one</li></ul></div>".to_owned()),
        ] {
            let words = Words::of(Some(&text));
            let ShownWords::Whole(shown) = words.shown() else {
                panic!("they are short")
            };
            assert!(Words::typed(&shown) == Some(words), "{text:?}");
        }
        let mut writing = Writing::of(
            &Fresh {
                words: Words::of(None),
                ..fresh(lunch(), "")
            },
            None,
        );
        assert!(!writing.words_are_open());
        writing.set(FormValue::Title("Dinner".to_owned()));
        assert_eq!(writing.wish(&everything()).fields(), [EventField::Title]);
        assert_eq!(writing.meets(&fresh(lunch(), "late")), []);
        assert!(writing.words == Words::Whole("late".to_owned()));
        assert_eq!(writing.wish(&everything()).fields(), [EventField::Title]);
    }

    #[test]
    fn it_comes_back_from_the_disk_as_it_was() {
        let mut writing = Writing::of(&fresh(lunch(), "<p>a</p>"), None);
        writing.set(FormValue::Reminder(None));
        writing.set(FormValue::Repeats(Some(weekly(&[Weekday::Wednesday]))));
        let text = writing.to_stored().unwrap();
        assert_eq!(Writing::from_stored(&text), Ok(writing.clone()));
        assert!(Writing::from_stored("{}").is_err());
        let said = format!("{writing:?} {:?} {:?}", writing.now, writing.words.shown());
        assert!(!said.contains("Lunch") && !said.contains("Room"), "{said}");
    }

    fn some_days() -> impl Strategy<Value = Weekdays> {
        vec(0_usize..7, 1..4)
            .prop_map(|days| days.into_iter().map(|day| Weekday::ALL[day]).collect())
    }

    fn some_rule() -> impl Strategy<Value = RepeatRule> {
        let which = prop_oneof![
            Just(WhichWeek::First),
            Just(WhichWeek::Second),
            Just(WhichWeek::Third),
            Just(WhichWeek::Fourth),
            Just(WhichWeek::Last),
        ];
        let on = prop_oneof![
            Just(RepeatOn::Days),
            some_days().prop_map(|days| RepeatOn::Weeks {
                days,
                starts: Weekday::Sunday
            }),
            (1_u8..=31).prop_map(RepeatOn::MonthDay),
            (which.clone(), 0_usize..7)
                .prop_map(|(which, day)| RepeatOn::MonthWeekday(which, Weekday::ALL[day])),
            (1_u8..=12, 1_u8..=28).prop_map(|(month, day)| RepeatOn::YearDay(month, day)),
            (1_u8..=12, which, 0_usize..7).prop_map(|(month, which, day)| {
                RepeatOn::YearWeekday(month, which, Weekday::ALL[day])
            }),
        ];
        on.prop_map(rule)
    }

    /// Of three titles, places and reminders each, so that they meet often.
    fn some_fields() -> impl Strategy<Value = (FormFields, String)> {
        (0_u8..3, 0_u8..3, 0_u32..3, 0_u8..3).prop_map(|(title, place, reminder, words)| {
            let fields = FormFields {
                title: title.to_string(),
                place: place.to_string(),
                reminder: Some(reminder),
                ..lunch()
            };
            (fields, words.to_string())
        })
    }

    proptest! {
        /// Whatever rule is chosen on whatever day, and wherever it goes then: it can be sent.
        #[test]
        fn a_rule_always_begins_on_one_of_its_days(
            rule in some_rule(), first in 0_i32..1500, moved in -400_i32..400,
        ) {
            let from = day(2026, 1, 1).plus(first);
            let mut writing = Writing::new(hours(from, 9, 10), None, String::new());
            writing.set(FormValue::Repeats(Some(rule)));
            prop_assert_eq!(writing.problems(&everything(), &wall()), []);
            let there = first_day(&writing.now.time);
            prop_assert!(there >= from);
            writing.set(FormValue::Time(hours(there.plus(moved), 9, 10)));
            prop_assert_eq!(first_day(&writing.now.time), there.plus(moved));
            prop_assert_eq!(writing.problems(&everything(), &wall()), []);
        }

        /// The event, what the user made of it and what somebody else made of it: nothing of theirs is overwritten unless it was
        /// told, and what is sent makes the event what stands in the form.
        #[test]
        fn three_that_meet(was in some_fields(), mine in some_fields(), theirs in some_fields(), keeps in any::<bool>()) {
            let mut writing = Writing::of(&fresh(was.0.clone(), &was.1), None);
            (writing.now, writing.words) = (mine.0.clone(), Words::Whole(mine.1.clone()));
            let now = fresh(theirs.0.clone(), &theirs.1);
            let told = writing.meets(&now);
            prop_assert_eq!(&writing.now, &mine.0, "nothing changes by itself");
            let mut differs = theirs.0.differences(&was.0);
            if theirs.1 != was.1 {
                differs.push(EventField::Description);
            }
            let mut other = mine.0.differences(&theirs.0);
            if mine.1 != theirs.1 {
                other.push(EventField::Description);
            }
            differs.retain(|field| other.contains(field));
            prop_assert_eq!(&told, &differs);
            if keeps {
                writing.keeps_mine(&now);
                prop_assert_eq!(&writing.now, &mine.0);
            } else {
                writing.takes_theirs(&now, &told);
                for field in &told {
                    prop_assert!(!writing.wish(&everything()).fields().contains(field));
                }
            }
            // Where the event says the same, nothing is sent; everything else is.
            let mut sent = writing.now.differences(&theirs.0);
            if writing.words != now.words {
                sent.push(EventField::Description);
            }
            let mut wished = writing.wish(&everything()).fields();
            for all in [&mut sent, &mut wished] {
                all.sort_by_key(|field| format!("{field:?}"));
            }
            prop_assert_eq!(wished, sent);
        }

        /// The user moved it in the grid: what they typed in the form stays, and nothing is asked.
        #[test]
        fn ones_own_change_is_followed(was in some_fields(), mine in some_fields(), after in some_fields()) {
            let mut writing = Writing::of(&fresh(was.0.clone(), &was.1), None);
            writing.now = mine.0.clone();
            let touched = mine.0.differences(&was.0);
            let now = fresh(after.0.clone(), &after.1);
            writing.follows(&now);
            prop_assert_eq!(&writing.was, &after.0);
            let mut expected = after.0.clone();
            expected.take(&mine.0, &touched);
            prop_assert_eq!(&writing.now, &expected);
            prop_assert_eq!(writing.meets(&now), []);
        }
    }
}
