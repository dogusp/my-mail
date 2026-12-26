//! One event as my-mail shows it, whoever keeps it, and what the user wishes to be different about it.
//!
//! There are two layers. [`EventRecord`] is what is shown, the same for every provider. [`Kept`] is what the provider's
//! own side needs to change the event without losing what my-mail does not know; nobody else reads it. Both are stored
//! together ([`StoredEvent`]), and **nothing is ever written from the shown layer alone**: a change is an
//! [`EventWish`], which names only what is to be different.
//!
//! What cannot be done is said, never replaced by something near it: [`EventField`] names what a server refuses.

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::text::clean_line;
use crate::{
    Answer, AttendeeKind, CategoryName, Day, EmailAddress, EventTime, FilesWish, ItemVersion,
    Mailbox, MeetingService, OccurrenceKey, Privacy, RemoteCalendar, RemoteId, RepeatRule, Repeats,
    ShortMonths, ShowAs, Subject, Timestamp,
};

/// The most characters of a place shown.
pub const MAX_PLACE_CHARS: usize = 1024;

/// What the provider's side keeps of an item, to change it later: stored beside what is shown and handed back as it is.
/// It can hold everything the item says, so `Debug` shows nothing of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Kept(String);

impl Kept {
    /// From the provider's side, or from the store.
    #[must_use]
    pub const fn new(text: String) -> Self {
        Self(text)
    }

    /// As it is stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Kept {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Kept({} bytes)", self.0.len())
    }
}

/// Where an event is, in the words of whoever wrote it: cleaned for one line and cut to [`MAX_PLACE_CHARS`].
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct PlaceName(String);

impl PlaceName {
    /// Cleans `text`.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self(clean_line(text, MAX_PLACE_CHARS))
    }

    /// The words; empty when nobody said where.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for PlaceName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PlaceName(<redacted>)")
    }
}

/// What an event is among others.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    /// It takes place once.
    Single,
    /// A series: what is said here is said of every occurrence that says nothing else, and its time is that of the
    /// first one.
    Series(Repeats),
    /// One occurrence of a series.
    Occurrence {
        /// The series, by its [`EventRecord::id`].
        series: RemoteId,
        /// Which one.
        key: OccurrenceKey,
        /// It says something else than its series. Where the server counts out series ([`CountedBy::Server`]) every
        /// occurrence is an event; elsewhere only those that differ are.
        differs: bool,
    },
}

/// The words about an event. **A stranger's**: `crates/sanitize` cleans them before they are shown.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Description {
    /// Plain text.
    Plain(String),
    /// HTML.
    Html(String),
}

impl Description {
    /// The text as it is written, whichever kind it is.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Plain(text) | Self::Html(text) => text,
        }
    }
}

impl fmt::Debug for Description {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Plain(_) => "Plain(<redacted>)",
            Self::Html(_) => "Html(<redacted>)",
        })
    }
}

/// Somebody invited, or a room. `Debug` shows no name, no address and no words.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invited {
    /// Who.
    pub who: Mailbox,
    /// What they are to the meeting.
    pub kind: AttendeeKind,
    /// What they said. "Somebody else goes in my place", which only `CalDAV` knows, is no answer.
    pub answer: Answer,
    /// Their words with it; empty for none.
    pub note: String,
    /// Another time they propose.
    pub proposes: Option<(Timestamp, Timestamp)>,
}

impl fmt::Debug for Invited {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Invited")
            .field("kind", &self.kind)
            .field("answer", &self.answer)
            .finish_non_exhaustive()
    }
}

/// When the user is reminded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReminderAt {
    /// So many minutes before the start; after it when negative.
    BeforeStart(i32),
    /// So many minutes before the end; after it when negative.
    BeforeEnd(i32),
    /// At this moment.
    At(Timestamp),
}

/// One reminder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Reminder {
    /// When.
    pub at: ReminderAt,
    /// By a mail the server sends, not on the screen.
    pub by_mail: bool,
}

/// The reminders of an event.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reminders {
    /// Those its calendar has for every event ([`CalendarRecord::usual_reminders`]); they change with it. Only Google has
    /// this.
    Usual,
    /// Its own.
    Own(Vec<Reminder>),
}

impl Reminders {
    /// All there are, in a calendar with these usual ones.
    #[must_use]
    pub fn all<'a>(&'a self, usual: &'a [Reminder]) -> &'a [Reminder] {
        match self {
            Self::Usual => usual,
            Self::Own(own) => own,
        }
    }

    /// The one that is shown and changed: of those on the screen before the start, or at it, the earliest. In minutes.
    #[must_use]
    pub fn shown(&self, usual: &[Reminder]) -> Option<u32> {
        self.on_screen(usual).max()
    }

    /// Each of those on the screen before the start, or at it, in minutes: the user is reminded that often.
    pub fn on_screen<'a>(&'a self, usual: &'a [Reminder]) -> impl Iterator<Item = u32> + 'a {
        self.all(usual).iter().filter_map(|reminder| {
            let ReminderAt::BeforeStart(minutes) = reminder.at else {
                return None;
            };
            u32::try_from(minutes).ok().filter(|_| !reminder.by_mail)
        })
    }
}

/// How an event is held online. `Debug` does not show the link.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Online {
    /// It is not, as far as is known.
    No,
    /// Whoever has the link can join.
    Link {
        /// The link, `https` or `tel`.
        url: String,
        /// Whose service it is.
        service: Option<MeetingService>,
    },
    /// It is, and the link is still to come.
    Pending,
}

impl Online {
    /// The link "Join" opens: only that of a meeting service that is known ([`meeting_service`](crate::meeting_service)). Any other is
    /// a link like those in a mail, which nobody opens without seeing where it leads.
    #[must_use]
    pub fn join_link(&self) -> Option<(url::Url, MeetingService)> {
        let Self::Link { url, .. } = self else {
            return None;
        };
        let url = url::Url::parse(url).ok()?;
        let service = crate::meeting_service(&url)?;
        Some((url, service))
    }
}

impl fmt::Debug for Online {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::No => formatter.write_str("No"),
            Self::Link { service, .. } => write!(formatter, "Link({service:?})"),
            Self::Pending => formatter.write_str("Pending"),
        }
    }
}

/// How much of an event the user can change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Changeable {
    /// Everything the account's abilities allow.
    All,
    /// What is their own on somebody else's meeting: reminder, category, "shows as" and privacy, as far as the account
    /// lets each be changed.
    OwnPart,
    /// Nothing: it was not read whole, or the server keeps it so. What the calendar allows is beside it
    /// ([`CalendarRights`](crate::CalendarRights)).
    Nothing,
}

/// An event as it is shown. What it says is a stranger's; names and the title are cleaned for one line.
///
/// `Debug` shows times and states, never words, names or addresses.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a fact of its own, as the servers say it"
)]
pub struct EventRecord {
    /// The server's id. Those occurrences of a `CalDAV` series that differ have the id of the file they stand in, which is
    /// that of the series.
    pub id: RemoteId,
    /// Which version was read.
    pub version: Option<ItemVersion>,
    /// What it is known by in everybody's calendar (`UID`); empty when the server does not say.
    pub uid: String,
    /// Single, a series, or one occurrence.
    pub kind: EventKind,
    /// The title.
    pub title: Subject,
    /// The words about it. `None`: they were not read, and have to be before they are changed.
    pub description: Option<Description>,
    /// Where it is.
    pub place: PlaceName,
    /// When it is, on its own clocks; for a series the first occurrence.
    pub time: EventTime,
    /// The same as moments; `None` for whole days, which are none, and for a time on a floating clock.
    pub moments: Option<(Timestamp, Timestamp)>,
    /// Its time names a zone nobody knows, or none, and the user's own stands in its place. A change of its time has to name
    /// a zone.
    pub zone_is_guessed: bool,
    /// Who holds it, when somebody else is in it.
    pub organizer: Option<Mailbox>,
    /// The user holds it: a change is for everybody, deleting it cancels it.
    pub is_own: bool,
    /// Everybody invited, rooms included. Whether the organiser is among them differs.
    pub people: Vec<Invited>,
    /// How many more are invited who cannot be read. The people cannot be changed then, or these would be uninvited.
    pub unread_people: usize,
    /// What the user said; `None` when they were not asked.
    pub answer: Option<Answer>,
    /// The organiser wants an answer.
    pub wants_answer: bool,
    /// Another time may be proposed.
    pub takes_proposals: bool,
    /// How it shows the user to others.
    pub show_as: ShowAs,
    /// Who may see what it is.
    pub privacy: Privacy,
    /// Its categories.
    pub categories: Vec<CategoryName>,
    /// When the user is reminded.
    pub reminders: Reminders,
    /// How it is held online.
    pub online: Online,
    /// Files belong to it.
    pub has_files: bool,
    /// The organiser called it off.
    pub is_cancelled: bool,
    /// It is not certain yet that it takes place.
    pub is_tentative: bool,
    /// How much of it can be changed.
    pub changeable: Changeable,
}

impl EventRecord {
    /// Whether anybody but the user is in it, or a room: whether somebody would have to hear of a change.
    #[must_use]
    pub fn has_people(&self) -> bool {
        let organizer = self.organizer.as_ref().map(|who| who.address.key());
        self.unread_people > 0
            || self
                .people
                .iter()
                .any(|person| Some(person.who.address.key()) != organizer)
    }

    /// Which occurrence it is; `None` for a single event and a series.
    #[must_use]
    pub const fn key(&self) -> Option<OccurrenceKey> {
        match &self.kind {
            EventKind::Occurrence { key, .. } => Some(*key),
            EventKind::Single | EventKind::Series(_) => None,
        }
    }
}

impl fmt::Debug for EventRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EventRecord")
            .field("kind", &self.kind)
            .field("time", &self.time)
            .field("is_own", &self.is_own)
            .field("people", &self.people.len())
            .field("answer", &self.answer)
            .field("show_as", &self.show_as)
            .field("changeable", &self.changeable)
            .finish_non_exhaustive()
    }
}

/// An event as it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEvent {
    /// What is shown.
    pub event: EventRecord,
    /// What a change needs. `None` when another event of the same file has it: [`StoredEvent::kept_with`].
    pub kept: Option<Kept>,
    /// The stored event whose kept text is this one's too: its series, or, in a file without one, the first of it. That text
    /// goes with a call about this event, whose own id stays in [`EventSeen`](crate::EventSeen).
    pub kept_with: Option<RemoteId>,
}

/// One thing a round of changes says, or what a change that was made comes to. They are stored in the order they come, all of
/// them and what goes with them (the cursor, the change that was waiting) in one transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventNews {
    /// Everything stored under this id goes, occurrences and left-out days of the series included; what is there now
    /// follows. (A file at a `CalDAV` server, which holds all of it.)
    Replaced(RemoteId),
    /// It is new or different, and this is the whole of it. It replaces what is stored under the same id and occurrence.
    Event(Box<StoredEvent>),
    /// This occurrence does not take place. It is no deleted event: the series goes on, and says it itself where its kept
    /// text does ([`EventNews::Replaced`]).
    LeftOut {
        /// The series.
        series: RemoteId,
        /// Which one.
        key: OccurrenceKey,
    },
    /// It is gone, a series with everything of it. The id can be that of one occurrence.
    Removed(RemoteId),
    /// It is there and could not be read. What is stored of it is old and stays.
    Unreadable(RemoteId),
}

/// Who counts out when a series takes place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CountedBy {
    /// The server: it gives every occurrence within a span as an event.
    Server,
    /// my-mail, from the rule.
    Us,
}

/// A calendar with what its events need to be shown and made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarRecord {
    /// The calendar.
    #[serde(with = "crate::stored::RemoteCalendarForm")]
    pub calendar: RemoteCalendar,
    /// The server takes another colour for it. Without this a colour stays on this computer.
    pub keeps_colour: bool,
    /// The reminders of its events that have none of their own ([`Reminders::Usual`]).
    pub usual_reminders: Vec<Reminder>,
    /// Whose online meetings its events can be given; `None` where no link can be made.
    pub makes_links: Option<MeetingService>,
}

/// What the calendars of an account do in their own way, beside what they can
/// ([`CalendarAbilities`](crate::CalendarAbilities)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CalendarHabits {
    /// Who counts out series.
    pub counted_by: CountedBy,
    /// What becomes of the 31st in a shorter month.
    pub short_months: ShortMonths,
    /// Changing the time or the rule of a series puts back every occurrence that differed (Microsoft).
    pub series_change_resets: bool,
    /// The words about an event can be HTML. Without it only [`Description::Plain`] is taken.
    pub rich_text: bool,
    /// An event moves to another calendar of the account as it is, somebody else's meeting too: it is a file (`CalDAV`).
    pub moves_files: bool,
}

/// Something about an event that can be refused by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(missing_docs, reason = "the names say it")]
pub enum EventField {
    Title,
    Description,
    Place,
    Time,
    Repeats,
    People,
    ShowAs,
    Privacy,
    Categories,
    Reminder,
    Online,
    Files,
    /// The words with an answer or a cancellation.
    Note,
    /// Another time proposed with an answer.
    Proposal,
}

/// Somebody to be invited. `Debug` shows no name and no address.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invitee {
    /// Their address.
    pub address: EmailAddress,
    /// Their name; empty when it is not known.
    pub name: String,
    /// What they are to the meeting.
    pub kind: AttendeeKind,
}

impl fmt::Debug for Invitee {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Invitee({:?})", self.kind)
    }
}

/// What is to be different about an event. What is `None` stays as it is, whatever it is by then. `Debug` shows what
/// changes and not to what.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventWish {
    /// The title.
    pub title: Option<String>,
    /// The words about it.
    pub description: Option<Description>,
    /// Where it is; empty for nowhere.
    pub place: Option<String>,
    /// When it is. For a series this is the first occurrence, and the others move with it. A new event never has a
    /// floating clock.
    pub time: Option<EventTime>,
    /// How it repeats; `Some(None)` for once.
    #[allow(clippy::option_option, reason = "nothing to change, or to once")]
    #[serde(with = "crate::stored::twice")]
    pub repeats: Option<Option<RepeatRule>>,
    /// **Everybody** who is invited from now on, rooms included, without the user: who is not here is uninvited.
    pub people: Option<Vec<Invitee>>,
    /// How it shows the user to others.
    pub show_as: Option<ShowAs>,
    /// Who may see what it is.
    pub privacy: Option<Privacy>,
    /// Its categories, all of them.
    pub categories: Option<Vec<CategoryName>>,
    /// The reminder that is [shown](Reminders::shown), in minutes before the start: it takes that one's place, and the others
    /// stay. `Some(None)`: nothing comes on the screen any more. Mails stay in any case.
    #[allow(clippy::option_option, reason = "nothing to change, or to none")]
    #[serde(with = "crate::stored::twice")]
    pub reminder: Option<Option<u32>>,
    /// Whether it is held online at the calendar's own service ([`CalendarRecord::makes_links`]).
    pub online: Option<bool>,
    /// Files that come to it or go. Only where [`CalendarAbilities::files`](crate::CalendarAbilities::files) says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<FilesWish>,
}

impl EventWish {
    /// Whether nothing would change.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether it is only about what is the user's own on somebody else's meeting: reminder, category, "shows as" and
    /// privacy.
    #[must_use]
    pub fn is_own_part(&self) -> bool {
        self.fields().iter().all(|field| {
            matches!(
                field,
                EventField::ShowAs
                    | EventField::Privacy
                    | EventField::Categories
                    | EventField::Reminder
            )
        })
    }

    /// What it is about.
    #[must_use]
    pub fn fields(&self) -> Vec<EventField> {
        [
            (self.title.is_some(), EventField::Title),
            (self.description.is_some(), EventField::Description),
            (self.place.is_some(), EventField::Place),
            (self.time.is_some(), EventField::Time),
            (self.repeats.is_some(), EventField::Repeats),
            (self.people.is_some(), EventField::People),
            (self.show_as.is_some(), EventField::ShowAs),
            (self.privacy.is_some(), EventField::Privacy),
            (self.categories.is_some(), EventField::Categories),
            (self.reminder.is_some(), EventField::Reminder),
            (self.online.is_some(), EventField::Online),
            (self.files.is_some(), EventField::Files),
        ]
        .into_iter()
        .filter_map(|(is_there, field)| is_there.then_some(field))
        .collect()
    }
}

impl fmt::Debug for EventWish {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("EventWish")
            .field(&self.fields())
            .finish()
    }
}

/// What a new event or contact is made under, so that it is never made twice: a random id and the moment the user pressed
/// the button. **It is stored before the first call**, and stays that item's until it is known to be there, or certainly deleted again
/// ([`EventOutcome::TakenBack`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NewItemKey {
    id: Uuid,
    at: Timestamp,
}

impl NewItemKey {
    /// A new one, unlike any other.
    #[must_use]
    pub fn random(now: Timestamp) -> Self {
        Self {
            id: Uuid::new_v4(),
            at: now,
        }
    }

    /// One that was stored: its [id](Self::id) and its [moment](Self::at). `None` when that is no such id.
    #[must_use]
    pub fn from_stored(id: &str, at: Timestamp) -> Option<Self> {
        let id = Uuid::try_parse(id).ok()?;
        Some(Self { id, at })
    }

    /// The id, as 32 letters `0` to `9` and `a` to `f`, which every server takes.
    #[must_use]
    pub fn id(&self) -> String {
        self.id.simple().to_string()
    }

    /// When the user made it.
    #[must_use]
    pub const fn at(&self) -> Timestamp {
        self.at
    }
}

/// A new event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventDraft {
    /// When it is; for a series the first occurrence.
    pub time: EventTime,
    /// Everything else it says. What is `None` is as the calendar has it for a new event: busy, open to those who see the
    /// calendar, with its usual reminders or none. Its `time` is not looked at.
    pub says: EventWish,
}

/// Whether people hear of what is done. **There is no default**: whoever writes says it, so that nobody is invited unasked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Telling {
    /// The user pressed "Send", or answered: those in the meeting hear of it.
    People,
    /// Nobody may hear of it. Where the server would tell somebody all the same, nothing is done.
    Nobody,
    /// What the user chose when the server did not say who sends the invitations. It says whether people hear of it, and
    /// is `People` or `Nobody` as soon as the server does say it.
    Chosen(TellingChoice),
    /// Nobody may hear of it in this account, but the user is fine with a server that can't keep quiet. The provider's side makes it `People`
    /// at such a server, and "nobody" at every other one, so that my-mail itself writes to nobody.
    ByServerOnly,
}

/// The user's choice where the server does not say who tells people.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TellingChoice {
    /// my-mail tells them by mail.
    ByMail,
    /// Nobody does.
    Nobody,
}

impl Telling {
    /// Whether people are to hear of it, or may.
    #[must_use]
    pub const fn is_wanted(self) -> bool {
        matches!(
            self,
            Self::People | Self::Chosen(TellingChoice::ByMail) | Self::ByServerOnly
        )
    }
}

/// Who was told. `Debug` shows no address.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Told {
    /// Nobody, and nobody has to be.
    Nobody,
    /// The server told them, or is about to.
    ByServer {
        /// It could not reach these: a mail does, or nothing.
        not_reached: Vec<EmailAddress>,
    },
    /// The server told nobody: my-mail has to do it by mail.
    ByMail,
    /// Nobody can say whether the server told them. **No mail goes by itself**: the user is asked.
    Unknown,
}

impl fmt::Debug for Told {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nobody => formatter.write_str("Nobody"),
            Self::ByServer { not_reached } => {
                write!(formatter, "ByServer(without {})", not_reached.len())
            }
            Self::ByMail => formatter.write_str("ByMail"),
            Self::Unknown => formatter.write_str("Unknown"),
        }
    }
}

/// What the user says to an invitation. `Debug` does not show the words.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    /// The answer; [`Answer::None`] cannot be given.
    pub answer: Answer,
    /// A few words to the organiser; empty for none.
    pub note: String,
    /// Another time, with a maybe or a no.
    pub proposes: Option<(Timestamp, Timestamp)>,
}

impl Reply {
    /// The answer alone.
    #[must_use]
    pub const fn new(answer: Answer) -> Self {
        Self {
            answer,
            note: String::new(),
            proposes: None,
        }
    }
}

impl fmt::Debug for Reply {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Reply")
            .field("answer", &self.answer)
            .field("has_note", &!self.note.is_empty())
            .field("proposes", &self.proposes)
            .finish()
    }
}

/// How writing an event ended. When nobody knows how it ended, that is an error and not one of these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventOutcome {
    /// It is done.
    Done(EventSaved),
    /// Nothing was written: somebody changed it since the user saw it, and this is what it is now.
    ChangedElsewhere(Vec<EventNews>),
    /// Nothing was written: it is not there any more.
    Gone,
    /// A series was cut in two. Also when all later ones were deleted, where the server changed something in the earlier ones
    /// by that.
    Cut {
        /// Both of them; or the one that is left.
        saved: EventSaved,
        /// What happened meanwhile and is not in the new one.
        since: crate::CutSince,
    },
    /// Nothing is changed: these later occurrences were called off, and the server would bring them back in a new series.
    WouldComeBack(Vec<OccurrenceKey>),
    /// Nothing was written: the change would take something from the series the user was not shown. These are the occurrences that
    /// differ, as they are now.
    WouldLose(Vec<EventNews>),
    /// The new series of a cut was made and **is certainly deleted again**, by this call or an earlier one, and then it came to this. What was
    /// made under its key may never be made under it again: Google takes no id twice, and guests' programs may take a second invitation with
    /// the name of a meeting that was called off for an old one. So the next try needs another [`NewItemKey`].
    TakenBack(Box<Self>),
}

impl EventOutcome {
    /// This, after the new series of a cut was deleted again.
    #[must_use]
    pub fn after_taking_back(self) -> Self {
        Self::TakenBack(Box::new(self))
    }
}

/// Something that was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventSaved {
    /// What the server has now, to be stored as after a round.
    pub news: Vec<EventNews>,
    /// Who was told.
    pub told: Told,
    /// Everything that was wished is there. A server that keeps less than it is given makes it `false`. Of the guests it says nothing where
    /// [`Told::Unknown`] does.
    pub is_as_wished: bool,
}

/// When one occurrence of a series is, for the views of the calendar. It is counted out again whenever the series changes
/// and is no source of anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OccurrenceRow {
    /// Which one.
    pub key: OccurrenceKey,
    /// When it is.
    pub time: OccurrenceTime,
    /// The occurrence whose record says what it is: mostly itself, when it differs. `None`: what the series says.
    pub said_by: Option<OccurrenceKey>,
}

/// When an occurrence is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OccurrenceTime {
    /// From one moment to another.
    Timed(Timestamp, Timestamp),
    /// On whole days: the first one, and the day after the last.
    AllDay(Day, Day),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClaimedAddress, Clock, DisplayName, LocalTime};

    /// Whatever stands in an event, only a meeting of a known service is one press away.
    #[test]
    fn only_a_known_service_is_joined() {
        let link = |url: &str| Online::Link {
            url: url.to_owned(),
            service: None,
        };
        let zoom = link("https://zoom.us/j/123456789");
        let (url, service) = zoom.join_link().unwrap();
        assert_eq!(url.as_str(), "https://zoom.us/j/123456789");
        assert_eq!(service, MeetingService::Zoom);
        // What the event says of the service is somebody else's word.
        let false_name = Online::Link {
            url: "https://example.com/j/123456789".to_owned(),
            service: Some(MeetingService::Zoom),
        };
        for online in [
            false_name,
            link("http://zoom.us/j/123456789"),
            link("tel:+4930123456"),
            link("no link"),
            Online::No,
            Online::Pending,
        ] {
            assert_eq!(online.join_link(), None, "{online:?}");
        }
    }

    fn record() -> EventRecord {
        let day = Day::new(2026, 12, 15).unwrap();
        let at = |hour| {
            let time = LocalTime::new(day, hour, 0, 0).unwrap();
            (time, Clock::Zone("Europe/Berlin".to_owned()))
        };
        EventRecord {
            id: "event-of-ann@example.com".parse().unwrap(),
            version: None,
            uid: "uid-1".to_owned(),
            kind: EventKind::Single,
            title: Subject::new("Dinner with Ben"),
            description: Some(Description::Plain("Bring the ring".to_owned())),
            place: PlaceName::new("Ben's\nhouse"),
            time: EventTime::Timed {
                start: at(9),
                end: at(10),
            },
            moments: None,
            zone_is_guessed: false,
            organizer: None,
            is_own: true,
            people: Vec::new(),
            unread_people: 0,
            answer: None,
            wants_answer: false,
            takes_proposals: false,
            show_as: ShowAs::Busy,
            privacy: Privacy::Normal,
            categories: vec![CategoryName::new("Ben").unwrap()],
            reminders: Reminders::Own(Vec::new()),
            online: Online::Link {
                url: "https://meet.example.com/ben".to_owned(),
                service: Some(MeetingService::Zoom),
            },
            has_files: false,
            is_cancelled: false,
            is_tentative: false,
            changeable: Changeable::All,
        }
    }

    fn who(address: &str) -> Mailbox {
        Mailbox {
            name: DisplayName::new("Ben Example"),
            address: ClaimedAddress::new(address),
        }
    }

    fn invited(address: &str) -> Invited {
        Invited {
            who: who(address),
            kind: AttendeeKind::Required,
            answer: Answer::None,
            note: "Ben is late".to_owned(),
            proposes: None,
        }
    }

    #[test]
    fn debug_shows_no_words_and_no_people() {
        let ben: EmailAddress = "ben@example.com".parse().unwrap();
        let mut event = record();
        event.people = vec![invited("ben@example.com")];
        event.organizer = Some(who("ben@example.com"));
        let stored = StoredEvent {
            event,
            kept: Some(Kept::new("Ben".to_owned())),
            kept_with: None,
        };
        let invitee = Invitee {
            address: ben.clone(),
            name: "Ben".to_owned(),
            kind: AttendeeKind::Optional,
        };
        let wish = EventWish {
            title: Some("Ben".to_owned()),
            people: Some(vec![invitee.clone()]),
            ..EventWish::default()
        };
        let reply = Reply {
            note: "Ben".to_owned(),
            ..Reply::new(Answer::Declined)
        };
        let told = Told::ByServer {
            not_reached: vec![ben],
        };
        let place = PlaceName::new("Ben");
        let shown = format!(
            "{stored:?} {:?} {:?} {:?} {invitee:?} {wish:?} {reply:?} {told:?} {place:?}",
            stored.event.people, stored.event.online, stored.event.description,
        );
        assert!(!shown.to_lowercase().contains("ben"), "{shown}");
        assert!(shown.contains("EventWish([Title, People])"), "{shown}");
        assert!(shown.contains("Kept(3 bytes)"), "{shown}");
        assert_eq!(stored.event.place.as_str(), "Ben's house");
    }

    #[test]
    fn the_organiser_alone_is_nobody_to_tell() {
        let mut event = record();
        assert!(!event.has_people());
        event.organizer = Some(who("ann@example.com"));
        event.people = vec![invited("ANN@example.com")];
        assert!(!event.has_people());
        event.people.push(invited("ben@example.com"));
        assert!(event.has_people());
        event.people.clear();
        event.unread_people = 1;
        assert!(event.has_people());
    }

    #[test]
    fn the_shown_reminder_is_the_earliest_one_on_the_screen_before_the_start() {
        let own = |at, by_mail| Reminder { at, by_mail };
        let before = ReminderAt::BeforeStart;
        let usual = [own(before(10), false)];
        assert_eq!(Reminders::Usual.shown(&usual), Some(10));
        assert_eq!(Reminders::Usual.shown(&[]), None);
        let mixed = Reminders::Own(vec![
            own(before(60), true),
            own(before(15), false),
            own(before(30), false),
            own(before(-5), false),
            own(ReminderAt::BeforeEnd(90), false),
            own(ReminderAt::At(Timestamp::from_unix_millis(0)), false),
        ]);
        assert_eq!(mixed.shown(&usual), Some(30));
        assert_eq!(mixed.all(&usual).len(), 6);
        assert_eq!(mixed.on_screen(&usual).collect::<Vec<_>>(), [15, 30]);
        assert_eq!(
            Reminders::Own(vec![own(before(-5), false)]).shown(&usual),
            None
        );
        assert_eq!(
            Reminders::Own(vec![own(before(0), false)]).shown(&usual),
            Some(0)
        );
    }

    #[test]
    fn a_wish_knows_what_it_is_about() {
        let nothing = EventWish::default();
        assert!(nothing.is_empty() && nothing.is_own_part());
        let own = EventWish {
            show_as: Some(ShowAs::Free),
            privacy: Some(Privacy::Private),
            categories: Some(Vec::new()),
            reminder: Some(None),
            ..EventWish::default()
        };
        assert!(!own.is_empty() && own.is_own_part());
        let time = record().time;
        let others = [
            EventWish {
                title: Some(String::new()),
                ..own.clone()
            },
            EventWish {
                description: Some(Description::Html(String::new())),
                ..own.clone()
            },
            EventWish {
                place: Some(String::new()),
                ..own.clone()
            },
            EventWish {
                time: Some(time),
                ..own.clone()
            },
            EventWish {
                repeats: Some(None),
                ..own.clone()
            },
            EventWish {
                people: Some(Vec::new()),
                ..own.clone()
            },
            EventWish {
                online: Some(false),
                ..own.clone()
            },
            EventWish {
                files: Some(crate::FilesWish::default()),
                ..own.clone()
            },
        ];
        for wish in others {
            assert!(!wish.is_own_part(), "{wish:?}");
            assert_eq!(wish.fields().len(), 5, "{wish:?}");
        }
    }

    #[test]
    fn a_new_item_comes_back_from_the_store_as_it_was() {
        let now = Timestamp::from_unix_millis(1_797_000_000_000);
        let key = NewItemKey::random(now);
        let id = key.id();
        assert_eq!(id.len(), 32);
        assert!(
            id.bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        );
        assert_eq!(NewItemKey::from_stored(&id, key.at()), Some(key));
        assert_ne!(NewItemKey::random(now), key);
        assert_eq!(NewItemKey::from_stored("nothing", now), None);
    }

    #[test]
    fn only_a_choice_to_tell_tells() {
        assert!(Telling::People.is_wanted());
        assert!(Telling::Chosen(TellingChoice::ByMail).is_wanted());
        assert!(Telling::ByServerOnly.is_wanted());
        assert!(!Telling::Nobody.is_wanted());
        assert!(!Telling::Chosen(TellingChoice::Nobody).is_wanted());
    }
}
