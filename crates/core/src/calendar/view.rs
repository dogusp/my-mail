//! What the interface sends to and hears from the calendar.
//!
//! A view is one value: the days, what stands where, and the events once each. The interface keeps nothing of it and works
//! nothing out; it draws, and it writes days and times as the desktop does.
//!
//! Titles, places and names come from whoever wrote the event: untrusted, cleaned for one line. `Debug` shows none of them.

use std::fmt;

use my_mail_model::{
    AccountId, Answer, CalendarId, CalendarRights, Day, EventFile, EventId, Invitations,
    ItemChangeId, Mailbox, OccurrenceKey, OccurrenceTime, RemoteId, ShowAs, TellingChoice,
    Timestamp, Weekday,
};
use my_mail_provider::calendar::Colleague;
use my_mail_store::{SeriesInPart, ToldGuests, UsedPlace};

use super::acting::{Act, Agreed, Cannot, Question};
use super::ahead::{Card, MissedReminder, RemindAct, Reminder};
use super::days::{Direction, View, Wall, WallTime, WorkHours};
use super::details::{After, Looked};
use super::drag::Overlapped;
use super::files::FileAct;
use super::form::{FormAct, FormEnd, ShownForm, ShownWords, WrittenEvent};
use super::free::FreeTimes;
use super::keys::{Cursor, Press};
use super::layout::{Grid, MonthGrid, Room};
use super::look::Look;
use super::pane::{ListAct, ListAnswer, Offers};
use super::preferences::Preferences;
use super::search::{EventSearch, EventsFound, RecentsAct};
use super::shared::{SharedAct, SharedAnswer};
use super::waiting::{Decision, WaitingChange};
use crate::ParentWindow;
use crate::agenda::{AccountTrouble, EventKey, Known, LinkText, Phase, Place, Trouble};
use crate::protection::Marked;
use crate::reading::{BusyTime, FileState};
use crate::replies::Zone;

/// Which event, and which occurrence of a series.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    /// One of a calendar.
    Stored {
        /// The event, or the series.
        event: EventId,
        /// Which occurrence; `None` for a single event.
        occurrence: Option<OccurrenceKey>,
    },
    /// One of the agenda as it was kept before, until its calendar is read through. It can be looked at and not changed.
    Old(EventKey),
    /// One being written, which only this computer has, by its number.
    Draft(i64),
}

/// What the interface asks of the calendar's views.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CalendarCommand {
    /// The calendar is on the screen, or shows something else now. Answered with [`CalendarEvent::Shown`], and again whenever
    /// something in it changes.
    Show {
        /// The number of this request, higher each time. What comes for an older one is dropped.
        request: u64,
        /// Which view.
        view: View,
        /// What it shows.
        goal: Goal,
        /// What has room.
        fits: Fits,
    },
    /// The calendar left the screen.
    Hide,
    /// The list of one day, over the month or at "+2". Answered with [`CalendarEvent::DayList`], and again whenever something
    /// in it changes. `None` closes it.
    ListDay {
        /// Which day.
        day: Option<Day>,
    },
    /// A key that goes to another event, time or day. Answered with [`CalendarEvent::Chosen`]; where the view has to go on for
    /// it, with [`CalendarEvent::Shown`] first.
    Press {
        /// Which.
        press: Press,
        /// How many minutes of the day are on the screen.
        screen: u16,
    },
    /// The free time that is chosen gets half an hour longer or shorter. Answered with [`CalendarEvent::Chosen`].
    Stretch {
        /// Which of both.
        longer: bool,
    },
    /// The pointer chose something. Answered with [`CalendarEvent::Chosen`], unless it went meanwhile.
    Point(Pointed),
    /// Read every calendar again now.
    Refresh,
    /// The user does something with the calendars themselves. Answered with [`CalendarEvent::ListAnswer`].
    List {
        /// The number of this request.
        request: u64,
        /// What.
        act: ListAct,
    },
    /// The user does something about colleagues' calendars. Answered with [`CalendarEvent::Shared`].
    Shared {
        /// The number of this request.
        request: u64,
        /// What.
        act: SharedAct,
    },
    /// The user does something with an event. Answered with [`CalendarEvent::Done`], [`CalendarEvent::Asks`],
    /// [`CalendarEvent::CannotBeDone`], [`CalendarEvent::OnlyTheirs`], [`CalendarEvent::CanPropose`] or [`CalendarEvent::NothingToDo`];
    /// one after the other, in the order they were asked for.
    Act {
        /// The number of this request.
        request: u64,
        /// What.
        act: Act,
        /// What they agreed to so far. A question is answered by asking for the same again.
        agreed: Agreed,
    },
    /// Something with the form in which an event is written. Several can be open, each in a window. Answered with
    /// [`CalendarEvent::Form`], [`CalendarEvent::FormWords`] and [`CalendarEvent::FormEnded`].
    Form {
        /// The form's number, which the interface gives it.
        form: u64,
        /// What.
        act: FormAct,
    },
    /// Look at an event until told otherwise: [`CalendarEvent::Looked`] comes now, and again whenever it changes. Several can be
    /// looked at, one in every window.
    LookAt {
        /// The number of this look; another event takes its place.
        look: u64,
        /// Which event; `None` ends the look.
        key: Option<Key>,
    },
    /// What else takes the user's time then, by the calendars that are shown: for proposing another time for a meeting. Answered with
    /// [`CalendarEvent::Busy`].
    QueryBusy {
        /// The number of this request.
        request: u64,
        /// The meeting itself, which doesn't count.
        key: Key,
        /// From this moment.
        from: Timestamp,
        /// To this one.
        until: Timestamp,
    },
    /// Something with the files of an event that is looked at. Answered with [`CalendarEvent::Files`] and [`CalendarEvent::File`].
    Files {
        /// The number of the look.
        look: u64,
        /// What.
        act: FileAct,
    },
    /// The settings' page of the calendar opened, or was closed. Answered with [`CalendarEvent::Preferences`] and
    /// [`CalendarEvent::Calendars`], and again whenever something in them changes.
    Preferences {
        /// It is open.
        is_shown: bool,
    },
    /// What the desktop says of the calendar, at the start and whenever it changes.
    Desktop {
        /// The day its weeks begin with.
        week_starts: Weekday,
    },
    /// Find a zone for the second column of hours, by its city. Answered with [`CalendarEvent::Zones`].
    FindZone {
        /// What was typed.
        text: String,
    },
    /// Look for events. Answered with [`CalendarEvent::Found`], and again whenever something in it changes, until another search or
    /// [`Self::EndSearch`].
    Search {
        /// The number of this request, higher each time.
        request: u64,
        /// What for.
        search: EventSearch,
    },
    /// The search is over. One that found something is kept for the next time.
    EndSearch,
    /// Something with the last searches. Answered with [`CalendarEvent::Recents`].
    Recents(RecentsAct),
    /// Say what is ahead once more: [`CalendarEvent::Card`], [`CalendarEvent::Reminder`], [`CalendarEvent::Missed`] and
    /// [`CalendarEvent::MoreReminders`].
    TellAhead,
    /// Say once more what was said when it changed, for whoever wasn't there then: [`CalendarEvent::Changes`], [`CalendarEvent::After`] and
    /// [`CalendarEvent::Written`], each when there is anything. Every object that needs one of them asks when it is made.
    TellAfter,
    /// Join a meeting: its link is opened in the browser, which hands it to the meeting's application if there is one. That is the end of its
    /// reminder too. Answered with [`CalendarEvent::LinkFailed`] when it can't be opened.
    Join {
        /// Which.
        key: Key,
        /// The window it is opened for.
        window: ParentWindow,
    },
    /// The user did something with a reminder: the one on the card, or one of the list.
    Remind {
        /// Of which event.
        key: Key,
        /// What.
        act: RemindAct,
    },
    /// The user has seen the reminders that came while my-mail was closed.
    GotIt,
    /// The user wants to see the reminders that are left when more came at once than the desktop was told of. They leave the card and come with
    /// [`CalendarEvent::MoreReminders`].
    OpenMore,
    /// The user has seen those.
    GotMore,
    /// Nobody knows whether people were told of the last change of this event, nor what that change was, and the user leaves it at that.
    LeaveUntold {
        /// Which event.
        event: EventId,
    },
    /// What was left to say or do after a change is said or done. Where nobody knows whether people were told, it is left at that. What
    /// happened to a series while it was cut is still said ([`Self::SeenCut`]).
    Seen {
        /// [`After`]'s.
        id: i64,
    },
    /// The user has seen what happened to a series while it was cut ([`After::since`]). What else is left of the change stays.
    SeenCut {
        /// [`After`]'s.
        id: i64,
    },
    /// It was said in passing that a move goes on for a day and isn't over ([`Moving::is_late`](super::Moving::is_late)): that is said once,
    /// also over a restart. The event says it until [`Self::SeenLate`].
    SaidLate {
        /// Which one.
        id: ItemChangeId,
    },
    /// The user read that, and knows: it is said no more. Answered with [`CalendarEvent::NotWritten`] when it can't be stored.
    SeenLate {
        /// Which one.
        id: ItemChangeId,
    },
    /// The page of an account is open, and shows who sends its invitations: answered with [`CalendarEvent::Telling`], and again whenever
    /// that is something else. `None`: it is closed.
    Telling {
        /// Whose.
        account: Option<AccountId>,
    },
    /// Who tells people for this account where its server leaves it open; with `None` the user is asked each time.
    SetTelling {
        /// Whose.
        account: AccountId,
        /// Who does.
        choice: Option<TellingChoice>,
    },
    /// Nobody knows whether the server told people of a change, and my-mail tells them now, by mail: they may hear of it twice. It can be
    /// taken back as long as the mails wait in the outbox. Answered with [`CalendarEvent::NotMailed`] when it can't be done, and with
    /// [`CalendarEvent::TellingAsks`] when it would go readable to somebody the user always encrypts to: nothing went then.
    TellByMail {
        /// [`After`]'s.
        id: i64,
    },
    /// The same, after the user said that it may go to these readable. Of those a mail was [held back](After::held) from it tells them alone.
    /// It is asked again when somebody else is marked by now.
    TellReadably {
        /// [`After`]'s.
        id: i64,
        /// Whom the user was told of.
        agreed: Marked,
    },
    /// Take back what was done as this step.
    Undo {
        /// [`CalendarEvent::Done`]'s.
        step: i64,
    },
    /// Try a change that failed once more.
    TryAgain {
        /// Which one.
        id: ItemChangeId,
    },
    /// Give up a change that failed or asks something. When guests may have got more mail of it than the user knows of, nothing is
    /// done and [`CalendarEvent::MayHaveHeard`] says so; when more changes would go with it, [`CalendarEvent::MoreGoes`].
    LetGo {
        /// Which one.
        id: ItemChangeId,
        /// The mail the user was told of.
        knows: ToldGuests,
        /// The changes the user was told of that go with it ([`WaitingChange::needed_by`]).
        with: Vec<ItemChangeId>,
    },
    /// The user decided about a change that asks something. As with [`Self::LetGo`] it may be answered with
    /// [`CalendarEvent::MayHaveHeard`]: the guests would get a second mail.
    Decide {
        /// Which one.
        id: ItemChangeId,
        /// How.
        decision: Decision,
        /// The mail the user was told of.
        knows: ToldGuests,
    },
}

/// Which days are asked for. What that means for a view, and for the room there is, is worked out here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    /// The day it is.
    Today,
    /// This day.
    Day(Day),
    /// What one is looking at: in another view, or because the room changed. Today when nothing was shown yet.
    Here,
    /// What comes before or after.
    Go {
        /// Which way.
        direction: Direction,
        /// How far.
        by: By,
    },
}

/// How far the calendar goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    /// As many days as are shown.
    View,
    /// A week, in any view.
    Week,
    /// A month, in any view.
    Month,
}

/// What the pointer chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pointed {
    /// An event, on one of the days it is on.
    Event {
        /// Which.
        key: Key,
        /// Where it was clicked.
        day: Day,
    },
    /// Free time among the hours, as the pointer goes over it. The core makes whole half hours of it.
    Free {
        /// On which day.
        day: Day,
        /// The minute where the pointer was pressed.
        from: u16,
        /// The minute where it is now; before the other when it goes up.
        until: u16,
    },
    /// A day of a month.
    Day(Day),
    /// "+2", or "+3 more" in a month.
    More {
        /// On which day.
        day: Day,
        /// Its place in [`GridDay::more`](super::GridDay::more); 0 in a month.
        place: usize,
    },
    /// "2 more" over the hours.
    MoreBars(Day),
}

/// A calendar in the list of them.
#[derive(Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct ListedCalendar {
    /// Which.
    pub id: CalendarId,
    /// The account it is in.
    pub account: AccountId,
    /// Its name.
    pub name: String,
    /// How it looks.
    pub look: Look,
    /// Its events are not shown.
    pub is_hidden: bool,
    /// It is the account's main one.
    pub is_main: bool,
    /// It is a colleague's that was opened here.
    pub is_opened: bool,
    /// Whose it is, when it was opened by an address: for "Write to Mara", and for "Ask Mara for more…" where they share only when they are
    /// busy.
    pub colleague: Option<Colleague>,
    /// It can't be read any more, as whose it is no longer shares it, or the account no longer has the permission. What was read of it stays
    /// as it was then.
    pub is_closed: bool,
    /// Something about it is not at the server yet.
    pub waits: bool,
    /// It is just being deleted.
    pub is_going: bool,
    /// What the user may do in it.
    pub rights: CalendarRights,
    /// What is offered in its menu.
    pub offers: Offers,
}

impl fmt::Debug for ListedCalendar {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ListedCalendar")
            .field("id", &self.id)
            .field("look", &self.look)
            .field("is_hidden", &self.is_hidden)
            .finish_non_exhaustive()
    }
}

/// What has room on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fits {
    /// So many days beside each other.
    pub days: usize,
    /// So many events beside each other in a day.
    pub columns: u8,
    /// What a day of a month has room for.
    pub month: Room,
}

/// What the calendar tells.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CalendarEvent {
    /// What the view shows.
    Shown(Box<ShownView>),
    /// What a day has.
    DayList(Box<DayList>),
    /// Something else is chosen in the view that was shown last, by the user. What is chosen when a view comes is in the view.
    Chosen(Cursor),
    /// The calendars of all accounts, in the order of their list: with the first view that is shown, and whenever something
    /// about them changed.
    Calendars(Vec<ListedCalendar>),
    /// What counts for the user's week, their hours and new events: while the calendar or its settings' page is on the screen.
    Preferences(Box<Preferences>),
    /// The zones that were found, those of this computer and of the mailbox first.
    Zones(Vec<Zone>),
    /// What a search found.
    Found(Box<EventsFound>),
    /// The last searches among the events, the newest first.
    Recents(Vec<String>),
    /// What came of something the user did with the calendars themselves.
    ListAnswer {
        /// The [`CalendarCommand::List`] it answers.
        request: u64,
        /// What.
        answer: ListAnswer,
    },
    /// What came of something the user did about colleagues' calendars.
    Shared {
        /// The [`CalendarCommand::Shared`] it answers.
        request: u64,
        /// What.
        answer: SharedAnswer,
    },
    /// Who sends the invitations of the account whose page is open ([`CalendarCommand::Telling`]).
    Telling {
        /// Whose.
        account: AccountId,
        /// What its server says; `None` as long as it hasn't been asked, or can't be.
        server: Option<Invitations>,
        /// What the user said once and for all.
        choice: Option<TellingChoice>,
    },
    /// It is done, and on its way to the server.
    Done {
        /// The [`CalendarCommand::Act`] it answers.
        request: u64,
        /// What [`CalendarCommand::Undo`] takes back.
        step: i64,
        /// Until then it can be taken back, and nothing is sent; `None` when it goes at once.
        undo_until: Option<Timestamp>,
        /// So many people hear of it.
        tells: usize,
        /// Who hears that a meeting takes place at another time, so that one can write to them beside it. Empty for everything else.
        whom: Vec<Mailbox>,
    },
    /// The user has to say something first. Nothing was done.
    Asks {
        /// The [`CalendarCommand::Act`] it answers.
        request: u64,
        /// What.
        question: Box<Question>,
        /// Somebody changed the event since the user saw it, and this is how it is now.
        was_changed: bool,
    },
    /// It can't be done, and nothing was.
    CannotBeDone {
        /// The [`CalendarCommand::Act`] it answers.
        request: u64,
        /// Why.
        why: Cannot,
    },
    /// It was to be at another time, and that is only for whoever holds the meeting. Nothing was done.
    OnlyTheirs {
        /// The [`CalendarCommand::Act`] it answers.
        request: u64,
        /// Whose meeting it is.
        organiser: Mailbox,
    },
    /// It was to be at another time, and the organiser takes proposals: the user can propose it. Nothing was done.
    CanPropose {
        /// The [`CalendarCommand::Act`] it answers.
        request: u64,
        /// From when to when the meeting is.
        now: (Timestamp, Timestamp),
        /// From when to when it was to be.
        wanted: (Timestamp, Timestamp),
        /// Whose meeting it is, where that is known.
        organiser: Option<Mailbox>,
    },
    /// What else takes the user's time.
    Busy {
        /// The [`CalendarCommand::QueryBusy`] it answers.
        request: u64,
        /// What there is then; `None` when nobody can say.
        busy: Option<Vec<BusyTime>>,
    },
    /// Nothing would be otherwise than it is.
    NothingToDo {
        /// The [`CalendarCommand::Act`] it answers.
        request: u64,
    },
    /// An answer to [`CalendarCommand::Undo`].
    Undone {
        /// The step.
        step: i64,
        /// `false` when it was too late: something of it was sent, or a later change goes by it.
        is_done: bool,
    },
    /// How a form stands, whenever something about it is different. What the user typed comes back as it was taken.
    Form {
        /// Which.
        form: u64,
        /// What it shows.
        shown: Box<ShownForm>,
    },
    /// The words of a form, when they are not what the user typed: once it opens, when they were read, and when somebody else's
    /// were taken over. They are put into the editor.
    FormWords {
        /// Which.
        form: u64,
        /// The words.
        words: ShownWords,
    },
    /// A form is over, or could not be opened.
    FormEnded {
        /// Which.
        form: u64,
        /// How.
        end: FormEnd,
    },
    /// When the people of a form are free, and the user: once the form opens, and whenever something about it is different.
    FreeTimes {
        /// Which.
        form: u64,
        /// What is known.
        times: Box<FreeTimes>,
    },
    /// The places the form's account was at before, the last one first: once the form opens, and when it goes to another account.
    Places {
        /// Which.
        form: u64,
        /// The places.
        places: Vec<UsedPlace>,
    },
    /// What was sent from a form was taken back, and is there to be written on: after [`Self::Undone`] of the same step.
    CameBack {
        /// The step.
        step: i64,
        /// The number of what was written, for [`FormAct::Resume`].
        draft: i64,
    },
    /// Everything that was written and not sent, whenever it changes; whether the calendar is on the screen or not. Nothing is told as long as
    /// there never was any.
    Written(Vec<WrittenEvent>),
    /// The card under the folders, whenever it says something else; whether the calendar is on the screen or not.
    Card(Card),
    /// The reminder that takes the card's place, whenever it says something else; `None` when there is none any more.
    Reminder(Option<Box<Reminder>>),
    /// The reminders that came while my-mail was closed, whenever they change. What is over goes by itself.
    Missed(Vec<MissedReminder>),
    /// The reminders the user asked for with [`CalendarCommand::OpenMore`], whenever they change. What is over goes by itself.
    MoreReminders(Vec<MissedReminder>),
    /// A meeting could not be joined.
    LinkFailed {
        /// Which.
        key: Key,
        /// The link, so that it can be copied: the browser could not be opened. `None`: there is no link of a service that is known.
        link: Option<LinkText>,
    },
    /// An event that is looked at, as it is now.
    Looked {
        /// The [`CalendarCommand::LookAt`] it answers.
        look: u64,
        /// The event.
        looked: Looked,
    },
    /// The files of an event that is looked at, where somebody asked for them ([`FileAct::List`]): nothing is said as long as they are not
    /// known. **Their names are strangers'.**
    Files {
        /// The [`CalendarCommand::LookAt`] it is about.
        look: u64,
        /// All of them.
        files: Vec<EventFile>,
    },
    /// How it goes with a file that is opened or saved. It is said to its end, also when something else is looked at by then.
    File {
        /// The number of the look.
        look: u64,
        /// Which.
        file: RemoteId,
        /// How.
        state: FileState,
    },
    /// What is still to be said or done after changes, all of it, the oldest first. It stays until [`CalendarCommand::Seen`],
    /// also after a new start.
    After(Vec<After>),
    /// The mails [`CalendarCommand::TellByMail`] or [`CalendarCommand::TellReadably`] asked for could not be made or stored: none went, and
    /// the question stays.
    NotMailed {
        /// The number of the notice.
        id: i64,
    },
    /// Nothing went, as the user always encrypts to `marked` and mails about meetings can't be encrypted. With
    /// [`CalendarCommand::TellReadably`] they go all the same.
    TellingAsks {
        /// The number of the notice.
        id: i64,
        /// Who they are.
        marked: Marked,
    },
    /// How it stands with the calendars of all accounts: with the first view that is shown, and whenever something about it changed.
    Status(CalendarsStatus),
    /// All changes that wait, failed or ask something, whether the calendar is on the screen or not: whenever one comes, goes or
    /// stands otherwise. Nothing is told as long as there never was one.
    Changes(Vec<WaitingChange>),
    /// This change has just failed or asks something now. Those of earlier runs are only in [`Self::Changes`].
    Stopped(Box<WaitingChange>),
    /// Nothing was done yet, as guests may have got mail the user was not told of. The same command with
    /// [`knows`](CalendarCommand::LetGo::knows) does it.
    MayHaveHeard(Box<WaitingChange>),
    /// Nothing was done yet, as more changes would go with this one than the user was told of. This is how it is now; the same command with
    /// [`with`](CalendarCommand::LetGo::with) does it.
    MoreGoes(Box<WaitingChange>),
    /// It is on its way, or was decided otherwise meanwhile: nothing was done.
    TooLate {
        /// Which change.
        id: ItemChangeId,
    },
    /// The database could not be written: nothing was done.
    NotWritten {
        /// Which change.
        id: ItemChangeId,
    },
}

impl CalendarEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Shown(_) => "Calendar.Shown",
            Self::DayList(_) => "Calendar.DayList",
            Self::Chosen(_) => "Calendar.Chosen",
            Self::Calendars(_) => "Calendar.Calendars",
            Self::Preferences(_) => "Calendar.Preferences",
            Self::Zones(_) => "Calendar.Zones",
            Self::Found(_) => "Calendar.Found",
            Self::Recents(_) => "Calendar.Recents",
            Self::ListAnswer { .. } => "Calendar.ListAnswer",
            Self::Shared { .. } => "Calendar.Shared",
            Self::Card(_) => "Calendar.Card",
            Self::Reminder(_) => "Calendar.Reminder",
            Self::Missed(_) => "Calendar.Missed",
            Self::MoreReminders(_) => "Calendar.MoreReminders",
            Self::LinkFailed { .. } => "Calendar.LinkFailed",
            Self::Telling { .. } => "Calendar.Telling",
            Self::Done { .. } => "Calendar.Done",
            Self::Asks { .. } => "Calendar.Asks",
            Self::CannotBeDone { .. } => "Calendar.CannotBeDone",
            Self::OnlyTheirs { .. } => "Calendar.OnlyTheirs",
            Self::CanPropose { .. } => "Calendar.CanPropose",
            Self::Busy { .. } => "Calendar.Busy",
            Self::NothingToDo { .. } => "Calendar.NothingToDo",
            Self::Undone { .. } => "Calendar.Undone",
            Self::Form { .. } => "Calendar.Form",
            Self::FormWords { .. } => "Calendar.FormWords",
            Self::FormEnded { .. } => "Calendar.FormEnded",
            Self::FreeTimes { .. } => "Calendar.FreeTimes",
            Self::Places { .. } => "Calendar.Places",
            Self::CameBack { .. } => "Calendar.CameBack",
            Self::Written(_) => "Calendar.Written",
            Self::Looked { .. } => "Calendar.Looked",
            Self::Files { .. } => "Calendar.Files",
            Self::File { .. } => "Calendar.File",
            Self::After(_) => "Calendar.After",
            Self::NotMailed { .. } => "Calendar.NotMailed",
            Self::TellingAsks { .. } => "Calendar.TellingAsks",
            Self::Status(_) => "Calendar.Status",
            Self::Changes(_) => "Calendar.Changes",
            Self::Stopped(_) => "Calendar.Stopped",
            Self::MayHaveHeard(_) => "Calendar.MayHaveHeard",
            Self::MoreGoes(_) => "Calendar.MoreGoes",
            Self::TooLate { .. } => "Calendar.TooLate",
            Self::NotWritten { .. } => "Calendar.NotWritten",
        }
    }
}

/// How it stands with the calendars of all accounts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CalendarsStatus {
    /// Each account that has calendars, in the user's order.
    pub accounts: Vec<AccountStatus>,
    /// The series on the screen that are not shown in full, as they repeat too often.
    pub in_part: Vec<SeriesInPart>,
}

/// How it stands with the calendars of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountStatus {
    /// Which.
    pub account: AccountId,
    /// What keeps them from being as they are at the server.
    pub trouble: Option<Trouble>,
    /// They are being read.
    pub is_reading: bool,
    /// They are read for the first time, and not all is here.
    pub is_first_load: bool,
    /// When everything that is shown was last found up to date.
    pub synced_at: Option<Timestamp>,
    /// So many changes of the user's go to the server by themselves. Those that failed or ask something are not counted.
    pub waiting: usize,
}

/// What a view shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownView {
    /// The [`CalendarCommand::Show`] it answers.
    pub request: u64,
    /// Which view.
    pub view: View,
    /// What stands in the view bar.
    pub title: Title,
    /// The number of the week, where the title has room for one, all days are of it and numbers are shown.
    pub week: Option<u8>,
    /// The numbers of the weeks are shown: in a month, each before its week.
    pub week_numbers: bool,
    /// The day to show for "Earlier".
    pub earlier: Day,
    /// The day to show for "Later".
    pub later: Day,
    /// The days, in order.
    pub days: Vec<ShownDay>,
    /// Every event of these days once: whole days first, then by the time they begin. The rest of this value names them by
    /// their place here.
    pub rows: Vec<Row>,
    /// Where they stand.
    pub body: ViewBody,
    /// What is chosen, for the keys. An event stays chosen by its [`Key`]. `None` in the agenda, which has a choice of its own.
    pub chosen: Option<Cursor>,
    /// When one works, on the days of work.
    pub work: WorkHours,
    /// The present, when it is on one of the days.
    pub now: Option<NowLine>,
    /// The second column of hours.
    pub second_clock: Option<SecondClock>,
    /// What the view is based on.
    pub known: Known,
    /// The accounts whose calendars are not as they are now.
    pub troubles: Vec<AccountTrouble>,
    /// Calendars of which these days are not on this computer yet, or not all of them. Nobody may say "Nothing this week"
    /// then.
    pub not_here: Vec<CalendarId>,
    /// A series has more occurrences than are shown.
    pub is_cut_off: bool,
}

/// The title of a view, without the words for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Title {
    /// "Tuesday 15 December 2026".
    Day(Day),
    /// "14–18 December 2026", its first and its last day.
    Days(Day, Day),
    /// "December 2026", by its first day.
    Month(Day),
    /// "Agenda", "From Tuesday 15 December".
    AgendaFrom(Day),
}

/// A day on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShownDay {
    /// Which.
    pub day: Day,
    /// It is today.
    pub is_today: bool,
    /// One works on it.
    pub is_work_day: bool,
    /// It is of the month the view is about. Days of others stand in a month too.
    pub is_of_month: bool,
    /// The number of its week.
    pub week: u8,
    /// How many events it has, those among them that found no room.
    pub events: usize,
    /// How many of these last all day. In a month, how many of those that are named there.
    pub all_day: usize,
}

/// Where the events of a view stand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewBody {
    /// Among the hours: a day, a work week or a week.
    Hours(Grid),
    /// In a month.
    Month(MonthGrid),
    /// In a list.
    Agenda(AgendaDays),
}

/// The days of the agenda. Today is always there, and the others when they have something.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AgendaDays {
    /// The days, in order.
    pub days: Vec<ListedDay>,
    /// How many of today's events with a time have begun: the line of the present is under them.
    pub begun: usize,
}

/// A day of a list, with its events as places in the rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedDay {
    /// Which.
    pub day: Day,
    /// What lasts all of it.
    pub all_day: Vec<usize>,
    /// The rest, in the order they begin.
    pub timed: Vec<usize>,
}

/// One day with everything it has, for "+3 more".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayList {
    /// The day.
    pub list: ListedDay,
    /// Its events.
    pub rows: Vec<Row>,
}

/// The line of the present.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NowLine {
    /// The day it is on, as a place in [`ShownView::days`].
    pub day: usize,
    /// Its minute since midnight.
    pub minute: u16,
    /// The present itself, to be written.
    pub at: Timestamp,
}

impl NowLine {
    /// The line of `now` among `days`; `None` when it is on none of them.
    #[must_use]
    pub fn on(days: &[Day], now: Timestamp, wall: &Wall) -> Option<Self> {
        let WallTime { day, minute } = wall.at(now);
        Some(Self {
            day: days.iter().position(|shown| *shown == day)?,
            minute,
            at: now,
        })
    }
}

/// A second column of hours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecondClock {
    /// The zone of the first column, by its IANA name.
    pub here: String,
    /// The other one.
    pub there: String,
    /// What the clock there shows at each full hour here, on the first of the days.
    pub hours: Vec<WallTime>,
}

/// An event in a view.
#[derive(Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a sign of its own")]
pub struct Row {
    /// Which.
    pub key: Key,
    /// The account it is in.
    pub account: AccountId,
    /// The calendar it is in; `None` for one of the agenda as it was kept before.
    pub calendar: Option<CalendarId>,
    /// How that calendar looks.
    pub look: Look,
    /// The title; may be empty.
    pub title: String,
    /// Where it is.
    pub place: Place,
    /// It is held online, also where [`Place::online`] doesn't say by which service.
    pub is_online: bool,
    /// When it is.
    pub time: OccurrenceTime,
    /// How the time is meant.
    pub meaning: Meaning,
    /// Whether it is over, going on or to come.
    pub phase: Phase,
    /// Whether the server has it as it is shown.
    pub saving: Saving,
    /// It is saved, and nobody knows whether the others were told.
    pub is_untold: bool,
    /// Only the user sees what it is.
    pub is_private: bool,
    /// It is one of a series.
    pub repeats: bool,
    /// Somebody else is in it.
    pub has_people: bool,
    /// "Join" is offered now.
    pub joins: bool,
    /// Nobody can say when it takes place after this day.
    pub is_first_only: bool,
    /// What it overlaps with.
    pub overlaps: Option<Overlapped>,
}

impl fmt::Debug for Row {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Row")
            .field("key", &self.key)
            .field("time", &self.time)
            .field("meaning", &self.meaning)
            .field("phase", &self.phase)
            .field("saving", &self.saving)
            .finish_non_exhaustive()
    }
}

/// Whether the server has an event as it is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Saving {
    /// It has.
    Saved,
    /// A change is on its way: "Waiting to be saved."
    Waiting,
    /// The user has to decide something first.
    Asks,
    /// "Not saved."
    Failed,
    /// It is on its way to another calendar: "Still being moved."
    Moving,
    /// It didn't get there, and is where it was, or nobody can say: "Wasn't moved."
    NotMoved,
}

/// How the time of an event is meant, which its form shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Meaning {
    /// Filled.
    Busy,
    /// Working somewhere else, and free to meet.
    Elsewhere,
    /// Stripes.
    Maybe,
    /// A dashed outline.
    NotAnswered,
    /// An outline.
    Free,
    /// Filled, with a sign.
    Away,
    /// Struck through.
    Cancelled,
    /// Dashed and grey: it is only on this computer.
    Draft,
}

impl Meaning {
    /// What an event of a calendar means. `answer` is the user's, `None` when they were not asked.
    #[must_use]
    pub const fn of(
        show_as: ShowAs,
        answer: Option<Answer>,
        is_tentative: bool,
        is_cancelled: bool,
    ) -> Self {
        if is_cancelled {
            return Self::Cancelled;
        }
        match (answer, show_as) {
            (Some(Answer::None), _) => Self::NotAnswered,
            (Some(Answer::Tentative), _) | (_, ShowAs::Tentative) => Self::Maybe,
            _ if is_tentative => Self::Maybe,
            (_, ShowAs::Free) => Self::Free,
            (_, ShowAs::Away) => Self::Away,
            (_, ShowAs::Elsewhere) => Self::Elsewhere,
            (_, ShowAs::Busy) => Self::Busy,
        }
    }

    /// Whether it takes the user's time, so that another event at the same time overlaps with it.
    #[must_use]
    pub const fn takes_time(self) -> bool {
        matches!(
            self,
            Self::Busy | Self::Maybe | Self::NotAnswered | Self::Away | Self::Draft
        )
    }
}

#[cfg(test)]
mod tests {
    use super::super::days::tests::{day, time, wall};
    use super::*;

    #[test]
    fn the_present_is_on_its_day() {
        let (berlin, tuesday) = (wall("Europe/Berlin"), day(2026, 12, 15));
        let at = berlin.moment(time(tuesday, 9, 48));
        let line = NowLine {
            day: 1,
            minute: 588,
            at,
        };
        let days = [tuesday.plus(-1), tuesday];
        assert_eq!(NowLine::on(&days, at, &berlin), Some(line));
        assert_eq!(NowLine::on(&days[..1], at, &berlin), None);
    }

    #[test]
    fn the_form_says_the_most_important_thing() {
        use Answer::{Accepted, Declined, None as Nothing, Tentative};
        for (show_as, answer, is_tentative, is_cancelled, meaning) in [
            (ShowAs::Busy, None, false, false, Meaning::Busy),
            (ShowAs::Busy, Some(Accepted), false, false, Meaning::Busy),
            (ShowAs::Free, None, false, false, Meaning::Free),
            (ShowAs::Away, None, false, false, Meaning::Away),
            (ShowAs::Elsewhere, None, false, false, Meaning::Elsewhere),
            (ShowAs::Tentative, None, false, false, Meaning::Maybe),
            (ShowAs::Free, Some(Tentative), false, false, Meaning::Maybe),
            (ShowAs::Busy, None, true, false, Meaning::Maybe),
            // Microsoft shows an invitation without an answer as "tentative".
            (
                ShowAs::Tentative,
                Some(Nothing),
                true,
                false,
                Meaning::NotAnswered,
            ),
            (ShowAs::Busy, Some(Nothing), false, true, Meaning::Cancelled),
            (ShowAs::Busy, Some(Declined), false, false, Meaning::Busy),
        ] {
            assert_eq!(
                Meaning::of(show_as, answer, is_tentative, is_cancelled),
                meaning
            );
        }
        assert!(Meaning::NotAnswered.takes_time() && Meaning::Draft.takes_time());
        assert!(!Meaning::Free.takes_time() && !Meaning::Elsewhere.takes_time());
        assert!(!Meaning::Cancelled.takes_time());
    }

    #[test]
    fn a_log_shows_no_words() {
        let row = Row {
            key: Key::Draft(1),
            account: AccountId::random(),
            calendar: None,
            look: Look {
                swatch: 0,
                shape: super::super::look::Shape::Square,
            },
            title: "Dinner with Ben".to_owned(),
            place: Place {
                room: "Ben's house".to_owned(),
                online: None,
            },
            is_online: false,
            time: OccurrenceTime::AllDay(Day::EPOCH, Day::EPOCH.plus(1)),
            meaning: Meaning::Draft,
            phase: Phase::Ahead,
            saving: Saving::Saved,
            is_private: false,
            repeats: false,
            has_people: false,
            joins: false,
            is_untold: false,
            is_first_only: false,
            overlaps: None,
        };
        let shown = format!("{row:?}");
        assert!(!shown.contains("Ben"), "{shown}");
        let list = CalendarEvent::DayList(Box::new(DayList {
            list: ListedDay {
                day: Day::EPOCH,
                all_day: vec![0],
                timed: Vec::new(),
            },
            rows: vec![row],
        }));
        assert_eq!(list.kind(), "Calendar.DayList");
        assert!(!format!("{list:?}").contains("Ben"));
    }
}
