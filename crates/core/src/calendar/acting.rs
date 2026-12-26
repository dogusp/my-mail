//! What the user does with an event: what has to be asked first, and what is stored for it in the end.
//!
//! **A question is answered by asking for the same once more**, with what the user agreed to ([`Agreed`]). So nothing is half done
//! while a question is open, and a question nobody answers leaves nothing behind. All of it works beside the hub, as a server may have
//! to be asked what a change takes from an event.

use my_mail_model::{
    AccountId, Answer, AttendeeKind, CalendarAbilities, CalendarId, CalendarRights, Clock,
    CutLosses, CutStart, Description, EventCall, EventDraft, EventId, EventNews, EventRecord,
    EventSeen, EventTime, EventWish, EventWork, Invitations, ItemChangeId, Kept, MoveCall,
    MoveLosses, MoveMails, MoveStart, NewItemKey, OccurrenceKey, OccurrenceTime, Online, Privacy,
    RemoteId, Reply, ShowAs, Telling, TellingChoice, Timestamp, WholeLosses, WholeStart,
};
use my_mail_provider::ErrorKind;
use my_mail_provider::calendar::{CalendarError, Calendars};
use my_mail_sanitize::{Policy, sanitize};
use my_mail_store::{
    EventSight, ItemCall, ItemState, NewItemChange, OpenEvent, Store, StoreError, ToldGuests,
    WaitingItem, Waits,
};
use my_mail_sync::{LOSES_SOMETHING, WHOLE_SERIES, WhyNot};

use super::allowed::{Allowed, Deletes, Edits, Facts, Moves, NotNow, Times, allowed};
use super::clients::Client;
use super::days::{Wall, WallTime};
use super::details::not_asked;
use super::drag::{
    Nudge, Pull, nudged, on_own_clock, pulled, series_nudged, series_pulled, series_time,
};
use super::form::{FormProblem, begins_on, first_day};
use super::telling::{Tell, hears_of, telling};
use super::view::Key;
#[cfg(doc)]
use super::waiting::Asks;
use super::waiting::{begins_anew, guests, is_news, stands};
use crate::mail::Mailbox;

/// What the user does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Make a new event.
    Make {
        /// In this calendar.
        calendar: CalendarId,
        /// What it says.
        draft: Box<EventDraft>,
    },
    /// Move it to another time, or make it longer or shorter.
    Shift {
        /// Which event.
        key: Key,
        /// How.
        by: Shift,
    },
    /// Let it say something else.
    Change {
        /// Which event.
        key: Key,
        /// What is to be different. A time is that of this very meeting, also when the whole series is meant.
        wish: Box<EventWish>,
    },
    /// Delete it: the user's own meeting is called off, somebody else's leaves the calendar.
    Delete {
        /// Which event.
        key: Key,
        /// A few words to those who are in it.
        note: String,
    },
    /// Answer an invitation. The first answer is for the whole series; after that it is asked which ones are meant.
    Answer {
        /// Which event.
        key: Key,
        /// What the user says.
        reply: Reply,
    },
    /// Go on with a change that asks because something would be lost by now, or because it would be one of the whole series
    /// ([`Asks::LosesSomething`], [`Asks::WholeSeries`]). What it comes to is asked first. Or make a move once more that stopped and left
    /// nothing behind ([`Moving::begins_anew`](super::Moving::begins_anew)).
    GoOn {
        /// The change.
        id: ItemChangeId,
    },
    /// Move it to another calendar, a series as a whole.
    Move {
        /// Which event.
        key: Key,
        /// Where to.
        to: CalendarId,
    },
    /// Make a copy of this one meeting in a calendar of the user's own. It is theirs alone: nobody is invited to it, and nobody hears of it.
    Copy {
        /// Which event. It stays as it is.
        key: Key,
        /// Where the copy goes.
        to: CalendarId,
    },
}

impl Act {
    /// The event it is about; `None` for a new one.
    #[must_use]
    pub const fn key(&self) -> Option<&Key> {
        match self {
            Self::Make { .. } | Self::GoOn { .. } => None,
            Self::Shift { key, .. }
            | Self::Change { key, .. }
            | Self::Delete { key, .. }
            | Self::Answer { key, .. }
            | Self::Move { key, .. }
            | Self::Copy { key, .. } => Some(key),
        }
    }
}

/// To which other time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shift {
    /// Dropped by the pointer.
    Pulled(Pull),
    /// By so many presses of keys, in their order.
    Nudged(Vec<Nudge>),
}

/// Which meetings of a series are meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Which {
    /// "Only this one".
    OnlyThis,
    /// "This one and all later ones".
    ThisAndLater,
    /// "The whole series".
    All,
}

/// What the user agreed to so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Agreed {
    /// Which meetings of the series are meant.
    pub which: Option<Which>,
    /// "Cancel the meeting".
    pub cancels: bool,
    /// What was shown may be lost, and those who were named may get mails. It holds for what was shown last, and for nothing else.
    pub losses: bool,
    /// Who tells the others, and whether that is so for the account from now on.
    pub tells: Option<(TellingChoice, bool)>,
    /// The mail guests may have got before and get a second time.
    pub knows: ToldGuests,
    /// The later changes the user was shown last may go. It holds for those, and for no other.
    pub goes_with: bool,
}

/// What the user has to say first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// Which meetings of the series are meant ([`Agreed::which`]). The whole series can always be.
    Which {
        /// This one alone can be meant.
        one: bool,
        /// This one and all later ones can be meant.
        later: bool,
        /// How the series repeats, and since when.
        series: Box<EventRecord>,
    },
    /// "Cancel “Design review”?" ([`Agreed::cancels`]).
    Cancel {
        /// So many people are told.
        guests: usize,
        /// A few words can go with it.
        with_message: bool,
    },
    /// "Who should tell the others?" ([`Agreed::tells`]).
    WhoTells {
        /// So many people are concerned.
        guests: usize,
        /// The account whose server doesn't say it. "Always do this" is for this one, and is kept for no other.
        account: AccountId,
    },
    /// What the later meetings lose ([`Agreed::losses`]).
    LaterLose(Box<CutLosses>),
    /// What the whole series loses ([`Agreed::losses`]).
    SeriesLoses(Box<WholeLosses>),
    /// Nothing is before this meeting any more: it is the whole series that is changed or deleted ([`Agreed::which`], with
    /// [`Which::All`]).
    WholeSeries,
    /// What a move to another calendar comes to ([`Agreed::losses`]).
    Move {
        /// It is made anew there and deleted here.
        is_made_anew: bool,
        /// Who gets how many mails. They only would, where [`is_silent`](Question::Move::is_silent).
        mails: MoveMails,
        /// Nobody is told, as the user said: the old meeting stays in the others' calendars.
        is_silent: bool,
        /// What does not come along.
        losses: Box<MoveLosses>,
    },
    /// The event is private, and a copy of it would not be: the other calendar has no private events ([`Agreed::losses`]).
    CopyNotPrivate,
    /// The guests may get mail a second time ([`Agreed::knows`]).
    SecondMail {
        /// Which.
        told: ToldGuests,
        /// So many people.
        guests: usize,
    },
    /// It is for the whole series by now, and later changes were made to the part that is not split off any more: they can't come along
    /// ([`Agreed::goes_with`]).
    GoesWith {
        /// So many changes.
        others: usize,
    },
}

/// Why it can't be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Cannot {
    /// It is not there any more.
    Gone,
    /// The event does not allow it now.
    NotNow(NotNow),
    /// It is still being moved to another calendar.
    StillMoving,
    /// The change is on its way, over, or asks something else by now.
    TooLate,
    /// It is somebody else's meeting. Another time can be proposed.
    Propose,
    /// It is an invitation: whoever deletes it declines it, which is an answer.
    Decline,
    /// The account, the calendar or the event has no way to do it.
    NotOffered,
    /// The server has to be asked first, and nobody can reach it.
    Offline,
    /// It is not read whole yet.
    NotRead,
    /// Somebody changed it since the user saw it. What it is now is shown.
    Changed,
    /// The server says no.
    Refused(WhyNot),
    /// The database could not be written.
    NotWritten,
    /// What stands in its form can't be sent as it is.
    Unfinished(FormProblem),
}

/// What becomes of it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant, reason = "it is taken apart at once")]
pub(super) enum Prepared {
    /// It is stored now.
    Ready(Ready),
    /// The user is asked.
    Asks(Asking),
    Cannot(Cannot),
    /// It would be as it is.
    Nothing,
}

/// What the user was shown with a question, and agrees to with [`Agreed::losses`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Terms {
    /// What a cut or a move comes to. It is stored in place of what was kept of the event.
    Plan(Kept),
    /// What a change of a whole series takes. It goes along in the call, and is looked at again right before the change.
    Whole(Box<WholeLosses>),
}

/// A question on its way to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Asking {
    pub(super) question: Question,
    /// What they agree to, to be stored with the change.
    pub(super) terms: Option<Terms>,
    /// The event as it is while they are asked.
    pub(super) seen: Option<EventSight>,
    /// The later changes that go when they agree.
    pub(super) with: Vec<ItemChangeId>,
    /// Somebody changed the event since the user saw it: "nothing was done yet".
    pub(super) was_changed: bool,
}

/// A change that can be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ready {
    pub(super) change: NewItemChange,
    /// It stands for this one, which asked something.
    pub(super) instead: Option<Instead>,
    /// The event it is a change of, as it was looked at; `None` for a new one.
    pub(super) seen: Option<(EventId, EventSight)>,
    /// So many people hear of it.
    pub(super) tells: usize,
    /// What the user said once and for all of the account they were asked about.
    pub(super) always: Option<Always>,
}

/// "Always do this": for this account.
pub(super) type Always = (AccountId, TellingChoice);

/// Who hears of something.
struct Heard {
    telling: Telling,
    /// What goes with the other account's mails, where that says something else.
    called_off: Option<Telling>,
    /// So many people.
    tells: usize,
    always: Option<Always>,
}

/// Which change it stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Instead {
    /// The same call, with what was agreed to now.
    Agreed(ItemChangeId),
    /// Another call. The later changes that need the first one go, as the user agreed.
    Another(ItemChangeId, Vec<ItemChangeId>),
}

/// A calendar as far as it is needed here.
struct CalendarHere {
    id: CalendarId,
    account: AccountId,
    remote: RemoteId,
    rights: CalendarRights,
    /// Its new events have reminders by themselves.
    has_usual: bool,
}

/// What it works with.
pub(super) struct Desk<M> {
    pub(super) store: Store,
    /// The calendars of the accounts that can be asked now.
    pub(super) clients: Vec<(AccountId, Client<M>)>,
    pub(super) wall: Wall,
    pub(super) now: Timestamp,
    /// What the user agrees to: it was made when they were asked.
    pub(super) terms: Option<Terms>,
    pub(super) agreed: Agreed,
    /// The event as it was when the user was asked something about it.
    pub(super) seen: Option<EventSight>,
    /// The later changes the user was shown last ([`Agreed::goes_with`]).
    pub(super) with: Vec<ItemChangeId>,
    /// Nobody can say when the series takes place after its first day.
    pub(super) is_first_only: bool,
    /// The reminder of new events with a time, where their calendar has none for all of its own.
    pub(super) reminder: Option<u32>,
}

/// Why it ends early.
enum Stop {
    With(Box<Prepared>),
    /// It is not as it was when the user was asked: they are asked anew.
    Other,
    /// Somebody changed the event since the user saw it, in this calendar.
    Changed(CalendarId, Vec<EventNews>),
    Store(StoreError),
}

impl From<StoreError> for Stop {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<Prepared> for Stop {
    fn from(prepared: Prepared) -> Self {
        Self::With(Box::new(prepared))
    }
}

impl From<Cannot> for Stop {
    fn from(cannot: Cannot) -> Self {
        Prepared::Cannot(cannot).into()
    }
}

impl From<Question> for Stop {
    fn from(question: Question) -> Self {
        asks(question, None)
    }
}

impl From<CalendarError> for Stop {
    fn from(error: CalendarError) -> Self {
        let kind = error.kind();
        tracing::debug!(?kind, "what a change comes to cannot be found out");
        match kind {
            ErrorKind::Offline
            | ErrorKind::ServiceUnavailable
            | ErrorKind::Throttled
            | ErrorKind::PrivateServer
            | ErrorKind::NotSecure
            | ErrorKind::SignInAgain
            | ErrorKind::OutcomeUnknown => Cannot::Offline.into(),
            _ => Cannot::Refused(WhyNot::from(&error)).into(),
        }
    }
}

fn asks(question: Question, terms: Option<Terms>) -> Stop {
    let was_changed = false;
    Prepared::Asks(Asking {
        question,
        terms,
        seen: None,
        with: Vec::new(),
        was_changed,
    })
    .into()
}

/// These later changes go as well, which is asked about.
fn goes_with(with: Vec<ItemChangeId>) -> Stop {
    Prepared::Asks(Asking {
        question: Question::GoesWith { others: with.len() },
        terms: None,
        seen: None,
        with,
        was_changed: false,
    })
    .into()
}

/// The event an act is about.
struct Subject {
    open: OpenEvent,
    /// The series it is of, or that it is.
    series: Option<OpenEvent>,
    /// What there is to see of all of it.
    sight: EventSight,
    key: Option<OccurrenceKey>,
    calendar: CalendarHere,
}

impl Subject {
    /// What speaks for these meetings.
    fn of(&self, which: Which) -> &OpenEvent {
        match which {
            Which::OnlyThis => &self.open,
            Which::ThisAndLater | Which::All => self.series.as_ref().unwrap_or(&self.open),
        }
    }

    /// Whether the series goes on before these meetings. To end it there is no cancellation, and no server takes a message with it.
    fn is_in_the_middle(&self, which: Which) -> bool {
        let first = self.series.as_ref().map(|series| &series.event.time);
        which == Which::ThisAndLater && first != Some(&self.open.event.time)
    }

    /// What goes to the server for these meetings: which, and what was kept of it. Nothing is kept of what the user has just made and no
    /// server has yet: the store gives such a change what is kept once it is made (`words_of`).
    fn seen(&self, which: Which) -> Result<(EventSeen, Option<Kept>), Stop> {
        let of = self.of(which);
        let kept = of.kept.clone();
        if kept.is_none() && of.waits == Waits::Nothing {
            return Err(Cannot::NotRead.into());
        }
        let seen = EventSeen {
            id: of.event.id.clone(),
            occurrence: self.key.filter(|_| which != Which::All),
        };
        Ok((seen, kept))
    }
}

/// When it takes place.
pub(super) fn time_of(event: &EventRecord, wall: &Wall) -> OccurrenceTime {
    match (&event.time, event.moments) {
        (EventTime::AllDay { first, until }, _) => OccurrenceTime::AllDay(*first, *until),
        (EventTime::Timed { .. }, Some((start, end))) => OccurrenceTime::Timed(start, end),
        // On a floating clock it is at that hour wherever the user is.
        (EventTime::Timed { start, end }, None) => {
            let at = |time: my_mail_model::LocalTime| {
                let minutes = time.as_utc().unix_millis().div_euclid(60_000);
                wall.moment(WallTime {
                    day: time.day(),
                    minute: u16::try_from(minutes.rem_euclid(24 * 60)).unwrap_or_default(),
                })
            };
            OccurrenceTime::Timed(at(start.0), at(end.0))
        }
    }
}

/// From when to when.
type Moments = (Timestamp, Timestamp);

/// When the meeting is, and when it would be after a shift, for proposing that; `None` on whole days, or when that can't be.
pub(super) fn proposed(by: &Shift, event: &EventRecord, wall: &Wall) -> Option<(Moments, Moments)> {
    let time = time_of(event, wall);
    let to = match by {
        Shift::Pulled(pull) => pulled(time, pull, wall),
        Shift::Nudged(all) => all
            .iter()
            .try_fold(time, |to, nudge| nudged(to, *nudge, wall))?,
    };
    match (time, to) {
        (OccurrenceTime::Timed(start, end), OccurrenceTime::Timed(from, until)) => {
            Some(((start, end), (from, until)))
        }
        _ => None,
    }
}

/// The time after a shift, of one meeting or, said of its first one, of a series. `None` when that can't be.
fn shifted(
    by: &Shift,
    event: &EventRecord,
    series: Option<&EventRecord>,
    wall: &Wall,
) -> Option<EventTime> {
    let time = time_of(event, wall);
    match (by, series) {
        (Shift::Pulled(pull), None) => on_own_clock(&event.time, pulled(time, pull, wall), wall),
        (Shift::Pulled(pull), Some(series)) => series_pulled(&series.time, time, pull, wall),
        (Shift::Nudged(all), None) => {
            let to = all
                .iter()
                .try_fold(time, |to, nudge| nudged(to, *nudge, wall))?;
            on_own_clock(&event.time, to, wall)
        }
        (Shift::Nudged(all), Some(series)) => {
            all.iter().try_fold(series.time.clone(), |to, nudge| {
                series_nudged(&to, *nudge, wall)
            })
        }
    }
}

/// What is to be done with the meetings that are meant.
enum Plan {
    Change(Box<EventWish>),
    Delete(String),
    Answer(Reply),
}

/// How many of these are people.
fn invited(wish: &EventWish) -> usize {
    let people = wish.people.as_deref().unwrap_or_default();
    let is_person = |one: &&my_mail_model::Invitee| one.kind != AttendeeKind::Resource;
    people.iter().filter(is_person).count()
}

/// The event as somebody writes it down for themselves: what it is, when and where, and the way to join. Its people, its files and its
/// reminders stay with it, and so do other people's categories. It counts as free time where the event does, and what is private stays so.
fn copy_of(event: &EventRecord, keeps_html: bool, wall: &Wall) -> Result<EventDraft, Stop> {
    let mut time = event.time.clone();
    if let EventTime::Timed { start, end } = &mut time {
        // A new event is on a clock that has a name.
        for (_, clock) in [start, end] {
            if *clock == Clock::Floating {
                let name = wall.zone.iana_name();
                *clock = name.map_or(Clock::Utc, |name| Clock::Zone(name.to_owned()));
            }
        }
    }
    let link = match &event.online {
        Online::Link { url, .. } => Some(url.as_str()),
        Online::No | Online::Pending => None,
    };
    // Nothing of it is left out in silence.
    let words = event.description.as_ref().ok_or(Cannot::NotRead)?;
    let words = match words {
        Description::Html(html) if !keeps_html => {
            let text = sanitize(html, &Policy::default()).text_that_is_seen(usize::MAX);
            Description::Plain(text.ok_or(Cannot::NotRead)?)
        }
        words => words.clone(),
    };
    let words = match link {
        Some(link) if !has_link(&words, link) => with_link(words, link),
        _ => words,
    };
    Ok(EventDraft {
        time,
        says: EventWish {
            title: Some(event.title.as_str().to_owned()),
            description: Some(words).filter(|words| !words.as_str().trim().is_empty()),
            place: Some(event.place.as_str().to_owned()).filter(|place| !place.is_empty()),
            show_as: (event.show_as == ShowAs::Free).then_some(ShowAs::Free),
            privacy: Some(event.privacy).filter(|privacy| *privacy != Privacy::Normal),
            ..EventWish::default()
        },
    })
}

/// A copy as this calendar can keep it: where that has no private events, the user is asked before others can read what it is.
fn as_private_as_can_be(
    mut draft: EventDraft,
    can: Option<&CalendarAbilities>,
    is_agreed: bool,
) -> Result<EventDraft, Stop> {
    // Nothing is taken from it as long as nobody knows: the server says no then.
    if draft.says.privacy.is_some() && can.is_some_and(|can| !can.private) {
        if !is_agreed {
            return Err(Question::CopyNotPrivate.into());
        }
        draft.says.privacy = None;
    }
    Ok(draft)
}

/// Whether the words name the way to join already.
fn has_link(words: &Description, link: &str) -> bool {
    match words {
        Description::Plain(text) => text.contains(link),
        Description::Html(html) => html.contains(link) || html.contains(&escaped(link)),
    }
}

/// The words with the way to join behind them.
fn with_link(words: Description, link: &str) -> Description {
    match words {
        Description::Plain(text) if text.trim().is_empty() => Description::Plain(link.to_owned()),
        Description::Plain(text) => Description::Plain(format!("{}\n\n{link}", text.trim_end())),
        Description::Html(html) => {
            // What stands behind the end of a page is shown all the same, but not everybody's reader knows.
            let lower = html.to_ascii_lowercase();
            let ends = ["</body", "</html"]
                .iter()
                .filter_map(|end| lower.rfind(end));
            let (before, after) = html.split_at(ends.min().unwrap_or(html.len()));
            Description::Html(format!("{before}<p>{}</p>{after}", escaped(link)))
        }
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// What is allowed, by what the account can do. Nothing is said of what nobody could ask its server.
fn may(subject: &Subject, can: Option<&CalendarAbilities>, moves_files: bool) -> Allowed {
    allowed(
        &Facts::of(&subject.open.event, false),
        &subject.calendar.rights,
        can.unwrap_or(&not_asked()),
        moves_files,
    )
}

/// What came of it, with the event as it was looked at.
fn with_sight(subject: &Subject, done: Result<Ready, Stop>) -> Result<Ready, Stop> {
    let sight = subject.sight.clone();
    match done {
        Ok(ready) => {
            // The series speaks for all of it.
            let of_all = matches!(&ready.change.call, ItemCall::Event(call)
                if call.work.seen().is_some_and(|seen| seen.occurrence.is_none()));
            let is_series = of_all || matches!(ready.change.call, ItemCall::Move(_));
            let event = match &subject.series {
                Some(series) if is_series => series.id,
                _ => subject.open.id,
            };
            Ok(Ready {
                seen: Some((event, sight)),
                ..ready
            })
        }
        Err(Stop::With(prepared)) => Err(match *prepared {
            Prepared::Asks(asking) => Prepared::Asks(Asking {
                seen: Some(sight),
                ..asking
            }),
            other => other,
        }
        .into()),
        Err(stop) => Err(stop),
    }
}

/// A change that stopped at a question.
struct Stopped {
    item: WaitingItem,
    /// The event as the change was made of it.
    kept: Kept,
    guests: usize,
}

impl Stopped {
    fn ready(&self, call: ItemCall, kept: Kept, instead: Instead) -> Ready {
        let is_told = match &call {
            ItemCall::Event(call) => call.telling.is_wanted(),
            ItemCall::Move(call) => call.tells_people(),
            ItemCall::Calendar(_) | ItemCall::Contact(_) => false,
        };
        Ready {
            change: NewItemChange {
                account: self.item.account,
                call,
                kept: Some(kept),
            },
            instead: Some(instead),
            seen: None,
            tells: if is_told { self.guests } else { 0 },
            always: None,
        }
    }

    /// The same change, by what the user agreed to now.
    fn as_agreed(&self, kept: Kept) -> Ready {
        self.ready(self.item.call.clone(), kept, Instead::Agreed(self.item.id))
    }
}

impl<M: Mailbox> Desk<M> {
    /// What becomes of `act`.
    pub(super) async fn prepare(mut self, act: &Act) -> Result<Prepared, StoreError> {
        let mut was_changed = false;
        loop {
            let done = match act {
                Act::Make { calendar, draft } => self.make(*calendar, draft).await,
                Act::Move { key, to } => self.moved(key, *to).await,
                Act::Copy { key, to } => self.copied(key, *to).await,
                Act::GoOn { id } => self.go_on(*id).await,
                Act::Shift { key, .. }
                | Act::Change { key, .. }
                | Act::Delete { key, .. }
                | Act::Answer { key, .. } => self.act(key, act).await,
            };
            return match done {
                Ok(_) if was_changed => Ok(Prepared::Cannot(Cannot::Changed)),
                Ok(ready) => Ok(Prepared::Ready(ready)),
                Err(Stop::With(prepared)) => Ok(match *prepared {
                    Prepared::Asks(asking) => Prepared::Asks(Asking {
                        was_changed,
                        // What was agreed to before stays agreed to while something else is asked.
                        terms: asking.terms.or_else(|| self.agreed_terms()),
                        with: if asking.with.is_empty() {
                            self.agreed_with().to_vec()
                        } else {
                            asking.with
                        },
                        ..asking
                    }),
                    other => other,
                }),
                Err(Stop::Other) => {
                    was_changed = true;
                    self.forget_what_was_agreed();
                    continue;
                }
                Err(Stop::Changed(calendar, news)) => {
                    self.store.put_read_event(calendar, news).await?;
                    if was_changed {
                        return Ok(Prepared::Cannot(Cannot::Changed));
                    }
                    // What it is now is asked about, and what was agreed to is no more.
                    was_changed = true;
                    self.forget_what_was_agreed();
                    continue;
                }
                Err(Stop::Store(error)) => Err(error),
            };
        }
    }

    /// The event is another one now: whatever was agreed to about it is asked again. Who tells people, and which mail they may have got
    /// already, is as it was.
    fn forget_what_was_agreed(&mut self) {
        (self.terms, self.seen) = (None, None);
        self.with.clear();
        self.agreed = Agreed {
            tells: self.agreed.tells,
            knows: self.agreed.knows,
            ..Agreed::default()
        };
    }

    fn client(&self, account: AccountId) -> Option<&Client<M>> {
        let found = self.clients.iter().find(|(id, _)| *id == account);
        found.map(|(_, client)| client)
    }

    /// What the user agreed to, when it was this they were shown.
    fn agreed_terms(&self) -> Option<Terms> {
        self.terms.clone().filter(|_| self.agreed.losses)
    }

    /// The later changes the user agreed to lose.
    fn agreed_with(&self) -> &[ItemChangeId] {
        if self.agreed.goes_with {
            &self.with
        } else {
            &[]
        }
    }

    fn agreed_plan(&self) -> Option<Kept> {
        match self.agreed_terms()? {
            Terms::Plan(kept) => Some(kept),
            Terms::Whole(_) => None,
        }
    }

    async fn calendar(&self, id: CalendarId) -> Result<CalendarHere, Stop> {
        let calendars = self.store.calendars().await?;
        let mut there = calendars.into_iter().filter(|one| !one.is_going);
        let found = there.find(|one| one.id == id).ok_or(Cannot::Gone)?;
        Ok(CalendarHere {
            id,
            account: found.account,
            remote: found.record.calendar.id,
            has_usual: !found.record.usual_reminders.is_empty(),
            rights: found.record.calendar.rights,
        })
    }

    async fn subject(&self, key: &Key) -> Result<Subject, Stop> {
        let Key::Stored { event, occurrence } = key else {
            return Err(Cannot::NotRead.into());
        };
        let sight = self.store.event_sight(*event);
        let mut sight = sight.await?.ok_or(Cannot::Gone)?;
        // Read again when something came in between.
        let (open, series) = loop {
            let open = self.store.open_event(*event, *occurrence).await?;
            let open = open.filter(|open| open.is_there).ok_or(Cannot::Gone)?;
            let series = match open.series {
                Some(series) => self.store.open_event(series, None).await?,
                None => None,
            };
            let now = self.store.event_sight(*event);
            let now = now.await?.ok_or(Cannot::Gone)?;
            if now == sight {
                break (open, series);
            }
            sight = now;
        };
        if self.seen.as_ref().is_some_and(|seen| *seen != sight) {
            return Err(Stop::Other);
        }
        let is_series = matches!(open.event.kind, my_mail_model::EventKind::Series(_));
        let key = occurrence.or(open.event.key());
        Ok(Subject {
            calendar: self.calendar(open.calendar).await?,
            sight,
            series: series.or_else(|| is_series.then(|| open.clone())),
            open,
            key,
        })
    }

    /// What the account can do; `None` when its server has to be asked and does not answer.
    async fn abilities(&self, account: AccountId) -> Option<CalendarAbilities> {
        self.client(account)?.abilities().await.ok()
    }

    /// Who hears of it, as it goes into the call. `servers` are the accounts whose servers could write to people, the one that invites
    /// them first, with what each can do.
    async fn telling(
        &self,
        servers: &[(AccountId, Option<&CalendarAbilities>)],
        somebody_hears: bool,
        guests: usize,
    ) -> Result<Heard, Stop> {
        let kept = self.store.telling_choices().await?;
        let always = |account: AccountId| {
            let mut kept = kept.iter().filter(|(id, _)| *id == account);
            kept.next().map(|(_, choice)| *choice)
        };
        let invites = |can: Option<&CalendarAbilities>| {
            can.map_or(Invitations::Unknown, |can| can.invitations)
        };
        // Whose server leaves it open, or can't be asked, and nothing was said of it once and for all.
        let open = |wanted: Invitations| {
            let is_it = |(account, can): &&(AccountId, Option<&CalendarAbilities>)| {
                somebody_hears && invites(*can) == wanted && always(*account).is_none()
            };
            servers.iter().find(is_it).map(|(account, _)| *account)
        };
        let undecided = open(Invitations::Undecided);
        let now = self.agreed.tells.map(|(choice, _)| choice);
        if let (Some(account), None) = (undecided, now) {
            return Err(Question::WhoTells { guests, account }.into());
        }
        let asked = undecided.or_else(|| open(Invitations::Unknown));
        // Each server's mails go by what holds for its own account. That the others are told is said now for those the user was asked
        // about, and that nobody is, for all of the move: the question doesn't say that my-mail would write for the other account too.
        let tells = |(account, can): &(AccountId, Option<&CalendarAbilities>)| {
            let invitations = invites(*can);
            let choice = if servers.len() == 1 {
                now.or(always(*account))
            } else {
                let is_asked = asked == Some(*account) || invitations == Invitations::Undecided;
                let holds = |choice: &TellingChoice| is_asked || *choice == TellingChoice::Nobody;
                always(*account).or(now.filter(holds))
            };
            match telling(somebody_hears, invitations, choice) {
                Tell::As(telling) => telling,
                // Asked above, or nobody can say it now. The engine finds it out before anything is sent, and asks then.
                Tell::Ask | Tell::NotKnownYet => choice.map_or(Telling::People, Telling::Chosen),
            }
        };
        let telling = servers.first().map_or(Telling::Nobody, tells);
        let called_off = servers.get(1).map(tells).filter(|other| *other != telling);
        let is_told = telling.is_wanted() || called_off.is_some_and(Telling::is_wanted);
        let always = asked.zip(self.agreed.tells);
        let always = always.filter(|(_, (_, always))| *always);
        Ok(Heard {
            telling,
            called_off,
            tells: if is_told { guests } else { 0 },
            always: always.map(|(account, (choice, _))| (account, choice)),
        })
    }

    /// Asks when guests would get mail a second time and the user does not know it.
    async fn checked(
        &self,
        change: NewItemChange,
        heard: Heard,
        guests: usize,
    ) -> Result<Ready, Stop> {
        if heard.tells > 0 {
            let told = self.store.told_before(change.clone()).await?;
            if is_news(told, self.agreed.knows) {
                return Err(Question::SecondMail { told, guests }.into());
            }
        }
        Ok(Ready {
            change,
            tells: heard.tells,
            always: heard.always,
            instead: None,
            seen: None,
        })
    }

    async fn make(&self, calendar: CalendarId, draft: &EventDraft) -> Result<Ready, Stop> {
        let calendar = self.calendar(calendar).await?;
        if !calendar.rights.add {
            return Err(Cannot::NotNow(NotNow::ReadOnly).into());
        }
        let mut filled = draft.clone();
        if filled.says.reminder.is_none() && !calendar.has_usual {
            // Also when it is none: a server may have one of its own mind.
            let has_time = matches!(filled.time, EventTime::Timed { .. });
            filled.says.reminder = Some(self.reminder.filter(|_| has_time));
        }
        let work = EventWork::Create {
            key: NewItemKey::random(self.now),
            draft: Box::new(filled),
        };
        let (somebody_hears, guests) = (hears_of(&work, None), invited(&draft.says));
        let can = if somebody_hears {
            self.abilities(calendar.account).await
        } else {
            None
        };
        let servers = [(calendar.account, can.as_ref())];
        let heard = self.telling(&servers, somebody_hears, guests).await?;
        let call = EventCall {
            calendar: calendar.remote,
            work,
            telling: heard.telling,
            at: self.now,
        };
        let change = NewItemChange {
            account: calendar.account,
            call: ItemCall::Event(call),
            kept: None,
        };
        self.checked(change, heard, guests).await
    }

    /// A copy of one meeting, as words and a time of the user's own.
    async fn copied(&self, key: &Key, to: CalendarId) -> Result<Ready, Stop> {
        let subject = self.subject(key).await?;
        if !subject.calendar.rights.see_details {
            return Err(Cannot::NotOffered.into());
        }
        let target = self.calendar(to).await?;
        // An account that is signed out for the moment keeps plain text in any case.
        let client = self.client(target.account);
        let keeps_html = client.is_some_and(|client| client.habits().rich_text);
        let draft = copy_of(&subject.open.event, keeps_html, &self.wall)?;
        let can = if draft.says.privacy.is_some() {
            self.abilities(target.account).await
        } else {
            None
        };
        let draft = as_private_as_can_be(draft, can.as_ref(), self.agreed.losses)?;
        self.make(to, &draft).await
    }

    async fn act(&self, key: &Key, act: &Act) -> Result<Ready, Stop> {
        let subject = self.subject(key).await?;
        with_sight(&subject, self.act_on(&subject, act).await)
    }

    async fn act_on(&self, subject: &Subject, act: &Act) -> Result<Ready, Stop> {
        let account = subject.calendar.account;
        let invites = matches!(act, Act::Change { wish, .. } if wish.people.is_some());
        // Only where somebody else is in it, or comes to it, does it matter what the account can do.
        let can = if subject.of(Which::All).event.has_people()
            || subject.open.event.has_people()
            || invites
        {
            self.abilities(account).await
        } else {
            None
        };
        let mut may = may(subject, can.as_ref(), false);
        if let OccurrenceTime::Timed(_, end) = time_of(&subject.open.event, &self.wall)
            && end <= self.now
        {
            may = may.once_over();
        }
        let which = self.which(subject, may, act)?;
        let plan = self.plan(subject, act, which)?;
        let (work, kept) = self.work(subject, which, plan).await?;

        let event = &subject.of(which).event;
        let is_new = |work: &EventWork| match work {
            EventWork::Change { wish, .. } | EventWork::Cut { wish, .. } => invited(wish),
            _ => 0,
        };
        // Whoever is uninvited hears of it as well. An answer is for whoever holds the meeting.
        let guests = match &work {
            EventWork::Answer { .. } => 1,
            work => guests(event).max(is_new(work)),
        };
        let servers = [(account, can.as_ref())];
        let heard = self.telling(&servers, hears_of(&work, Some(event)), guests);
        let heard = heard.await?;
        let call = EventCall {
            calendar: subject.calendar.remote.clone(),
            work,
            telling: heard.telling,
            at: self.now,
        };
        let change = NewItemChange {
            account,
            call: ItemCall::Event(call),
            kept,
        };
        self.checked(change, heard, guests).await
    }

    /// Which meetings are meant, when the event allows it at all.
    fn which(&self, subject: &Subject, may: Allowed, act: &Act) -> Result<Which, Stop> {
        let refused = || match may.not_now {
            Some(why) => Stop::from(Cannot::NotNow(why)),
            None => Cannot::NotOffered.into(),
        };
        let mut cancels = None;
        match act {
            Act::Shift { .. } => match may.times {
                Times::Move => {}
                Times::Propose => return Err(Cannot::Propose.into()),
                Times::Nothing => return Err(refused()),
            },
            Act::Change { wish, .. } => match may.edits {
                Edits::All => {}
                Edits::OwnPart if wish.is_own_part() => {}
                Edits::OwnPart | Edits::Nothing => return Err(refused()),
            },
            Act::Delete { .. } => match may.deletes {
                Deletes::Delete | Deletes::Remove => {}
                Deletes::Cancel { with_message } => cancels = Some(with_message),
                Deletes::Decline => return Err(Cannot::Decline.into()),
                Deletes::Nothing => return Err(refused()),
            },
            Act::Answer { reply, .. } => {
                let is_one = reply.answer != Answer::None;
                let is_kept =
                    reply.proposes.is_none() || (may.proposes && reply.answer != Answer::Accepted);
                if !may.answers {
                    return Err(refused());
                }
                if !is_one || !is_kept {
                    return Err(Cannot::NotOffered.into());
                }
            }
            Act::Make { .. } | Act::Move { .. } | Act::Copy { .. } | Act::GoOn { .. } => {}
        }
        let which = self.meant(subject, act)?;
        if let Some(with_message) = cancels.filter(|_| !self.agreed.cancels) {
            let guests = guests(&subject.of(which).event);
            let with_message = with_message && !subject.is_in_the_middle(which);
            return Err(Question::Cancel {
                guests,
                with_message,
            }
            .into());
        }
        Ok(which)
    }

    fn meant(&self, subject: &Subject, act: &Act) -> Result<Which, Stop> {
        let Some(series) = &subject.series else {
            return Ok(Which::OnlyThis);
        };
        if subject.key.is_none() {
            return Ok(Which::All);
        }
        let answers = matches!(act, Act::Answer { .. });
        // An invitation is one to all of them.
        if answers && series.event.answer == Some(Answer::None) {
            let event = &subject.open.event;
            if matches!(event.answer, None | Some(Answer::None)) {
                return Ok(Which::All);
            }
        }
        let repeats = matches!(act, Act::Change { wish, .. } if wish.repeats.is_some());
        let is_mine = series.event.is_own || !series.event.has_people();
        let one = !self.is_first_only && !repeats;
        let later = !self.is_first_only && is_mine && !answers;
        match self.agreed.which {
            Some(Which::All) => Ok(Which::All),
            Some(Which::OnlyThis) if one => Ok(Which::OnlyThis),
            Some(Which::ThisAndLater) if later => Ok(Which::ThisAndLater),
            _ => Err(Question::Which {
                one,
                later,
                series: Box::new(series.event.clone()),
            }
            .into()),
        }
    }

    fn plan(&self, subject: &Subject, act: &Act, which: Which) -> Result<Plan, Stop> {
        let event = &subject.open.event;
        // A meeting of its own is no series.
        let of_all = subject.series.as_ref().filter(|_| which == Which::All);
        let of_all = of_all.map(|series| &series.event);
        let wish = match act {
            Act::Make { .. } | Act::Move { .. } | Act::Copy { .. } | Act::GoOn { .. } => {
                return Err(Cannot::NotOffered.into());
            }
            Act::Delete { note, .. } => return Ok(Plan::Delete(note.clone())),
            Act::Answer { reply, .. } => return Ok(Plan::Answer(reply.clone())),
            Act::Change { wish, .. } => {
                let mut wish = wish.clone();
                if let (Some(series), Some(time)) = (of_all, &wish.time) {
                    let time = series_time(&series.time, &event.time, time);
                    wish.time = Some(time.ok_or(Cannot::NotOffered)?);
                }
                if let (Some(series), Some(Some(rule))) = (of_all, wish.repeats) {
                    // The rule was chosen on the day of this meeting, and the first one can be on another.
                    let first = wish.time.as_ref().unwrap_or(&series.time);
                    let begins = begins_on(&rule, first).ok_or(Cannot::NotOffered)?;
                    if first_day(&begins) != first_day(first) {
                        wish.time = Some(begins);
                    }
                }
                wish
            }
            Act::Shift { by, .. } => {
                let time = shifted(by, event, of_all, &self.wall).ok_or(Cannot::NotOffered)?;
                Box::new(EventWish {
                    time: Some(time).filter(|time| *time != of_all.unwrap_or(event).time),
                    ..EventWish::default()
                })
            }
        };
        if wish.is_empty() {
            return Err(Prepared::Nothing.into());
        }
        Ok(Plan::Change(wish))
    }

    /// The work itself, with the text that goes with it.
    async fn work(
        &self,
        subject: &Subject,
        which: Which,
        plan: Plan,
    ) -> Result<(EventWork, Option<Kept>), Stop> {
        let (seen, kept) = subject.seen(which)?;
        let occurrence = seen.occurrence.filter(|_| which == Which::ThisAndLater);
        let Some(key) = occurrence else {
            return self.simply(subject, seen, kept, plan).await;
        };
        let (work, wish) = match &plan {
            Plan::Change(wish) => {
                let work = EventWork::Cut {
                    seen,
                    wish: wish.clone(),
                    key: NewItemKey::random(self.now),
                };
                (work, Some(&**wish))
            }
            Plan::Delete(_) => (EventWork::End { seen }, None),
            // Nobody can say it of some meetings of a series.
            Plan::Answer(_) => return Err(Cannot::NotOffered.into()),
        };
        if let Some(agreed) = self.agreed_plan() {
            return Ok((work, Some(agreed)));
        }
        // Only a server can say where a series is cut.
        let kept = kept.ok_or(Cannot::NotRead)?;
        let calendar = &subject.calendar;
        let client = self.client(calendar.account).ok_or(Cannot::Offline)?;
        let start = client.plan_cut(&calendar.remote, &kept, key, wish);
        match start.await? {
            // No server has a way to say something with it. No word of the user's is dropped in silence: they are asked without the
            // field for it.
            CutStart::Cut(_) if matches!(&plan, Plan::Delete(note) if !note.trim().is_empty()) => {
                let guests = guests(&subject.of(which).event);
                let with_message = false;
                Err(Question::Cancel {
                    guests,
                    with_message,
                }
                .into())
            }
            CutStart::Cut(cut) if cut.losses.is_empty() => Ok((work, Some(cut.kept))),
            CutStart::Cut(cut) => {
                let losses = Question::LaterLose(Box::new(cut.losses));
                Err(asks(losses, Some(Terms::Plan(cut.kept))))
            }
            CutStart::Whole(wish) => {
                let (seen, kept) = subject.seen(Which::All)?;
                let plan = wish.map_or(plan, Plan::Change);
                self.simply(subject, seen, kept, plan).await
            }
            CutStart::ChangedElsewhere(news) => Err(Stop::Changed(calendar.id, news)),
            CutStart::Gone => Err(Cannot::Gone.into()),
        }
    }

    /// What needs no second series.
    async fn simply(
        &self,
        subject: &Subject,
        seen: EventSeen,
        kept: Option<Kept>,
        plan: Plan,
    ) -> Result<(EventWork, Option<Kept>), Stop> {
        match plan {
            Plan::Delete(note) => Ok((EventWork::Delete { seen, note }, kept)),
            Plan::Answer(reply) => Ok((EventWork::Answer { seen, reply }, kept)),
            Plan::Change(mut wish) => {
                // What was taken out stood in the list of this one meeting, where the series' files can have other ids.
                if seen.occurrence.is_none()
                    && let Some(files) = &mut wish.files
                    && !files.remove.is_empty()
                {
                    files.seen_at = subject.key;
                }
                // What no server has yet can lose nothing there. The engine looks once more before it asks for the change.
                let loses = match &kept {
                    Some(kept) if subject.series.is_some() && seen.occurrence.is_none() => {
                        self.ask_of_all(&subject.calendar, kept, &wish).await?
                    }
                    _ => Box::default(),
                };
                Ok((EventWork::Change { seen, wish, loses }, kept))
            }
        }
    }

    /// Asks when a change of the whole series takes something from it. What the user agreed to goes along in the call.
    async fn ask_of_all(
        &self,
        calendar: &CalendarHere,
        kept: &Kept,
        wish: &EventWish,
    ) -> Result<Box<WholeLosses>, Stop> {
        if wish.time.is_none() && wish.repeats.is_none() {
            return Ok(Box::default());
        }
        if let Some(Terms::Whole(losses)) = self.agreed_terms() {
            return Ok(losses);
        }
        let client = self.client(calendar.account).ok_or(Cannot::Offline)?;
        match client.plan_whole(&calendar.remote, kept, wish).await? {
            WholeStart::Ready(losses) if losses.is_empty() => Ok(Box::default()),
            WholeStart::Ready(losses) => {
                let losses = Box::new(losses);
                let question = Question::SeriesLoses(losses.clone());
                Err(asks(question, Some(Terms::Whole(losses))))
            }
            WholeStart::ChangedElsewhere(news) => Err(Stop::Changed(calendar.id, news)),
            WholeStart::Gone => Err(Cannot::Gone.into()),
        }
    }

    /// Goes on with a change that stopped at a question only a new plan can answer.
    async fn go_on(&self, id: ItemChangeId) -> Result<Ready, Stop> {
        let waiting = self.store.waiting_items().await?;
        let item = waiting.into_iter().find(|item| item.id == id);
        if let Some(item) = &item
            && let ItemCall::Move(call) = &item.call
            && begins_anew(stands(item))
        {
            return self.move_anew(item, call).await;
        }
        let is_asking = |item: &WaitingItem| {
            let problem = item.problem.as_deref();
            item.state == ItemState::Question
                && matches!(problem, Some(LOSES_SOMETHING | WHOLE_SERIES))
        };
        let item = item.filter(is_asking).ok_or(Cannot::TooLate)?;
        if is_news(item.told, self.agreed.knows) {
            let (told, guests) = (item.told, self.people_of(&item).await?);
            return Err(Question::SecondMail { told, guests }.into());
        }
        let guests = self.people_of(&item).await?;
        let kept = self.store.item_kept(id).await?.ok_or(Cannot::Gone)?;
        let stopped = Stopped { item, kept, guests };
        match &stopped.item.call {
            ItemCall::Move(call) => self.move_again(&stopped, call).await,
            ItemCall::Event(call) => match &call.work {
                EventWork::Change { seen, wish, .. } => {
                    self.change_all_again(&stopped, call, seen, wish).await
                }
                EventWork::Cut { seen, wish, .. } => {
                    self.cut_again(&stopped, call, seen, Some(wish)).await
                }
                EventWork::End { seen } => self.cut_again(&stopped, call, seen, None).await,
                _ => Err(Cannot::TooLate.into()),
            },
            ItemCall::Calendar(_) | ItemCall::Contact(_) => Err(Cannot::TooLate.into()),
        }
    }

    /// A move that stopped and left nothing behind is made once more, with all that is asked about it. It is another one: what the first one made
    /// had a name of its own, which no server may give twice.
    async fn move_anew(&self, item: &WaitingItem, call: &MoveCall) -> Result<Ready, Stop> {
        let event = item.event.ok_or(Cannot::Gone)?;
        if is_news(item.told, self.agreed.knows) {
            let (told, guests) = (item.told, self.people_of(item).await?);
            return Err(Question::SecondMail { told, guests }.into());
        }
        let account = call.account.unwrap_or(item.account);
        let to = self.calendar_of(account, &call.to).await?.id;
        let key = Key::Stored {
            event,
            occurrence: None,
        };
        let ready = self.moved(&key, to).await?;
        Ok(Ready {
            instead: Some(Instead::Another(item.id, item.needed_by.clone())),
            ..ready
        })
    }

    async fn move_again(&self, stopped: &Stopped, call: &MoveCall) -> Result<Ready, Stop> {
        if let Some(agreed) = self.agreed_plan() {
            return Ok(stopped.as_agreed(agreed));
        }
        let account = stopped.item.account;
        let client = self.client(account).ok_or(Cannot::Offline)?;
        let into = match call.account {
            Some(account) => Some(self.client(account).ok_or(Cannot::Offline)?),
            None => None,
        };
        let from = self.calendar_of(account, &call.from).await?;
        let is_silent = stopped.guests > 0 && !call.tells_people();
        let kept = self
            .planned(&from, &stopped.kept, (&call.to, into), client, is_silent)
            .await?;
        Ok(stopped.as_agreed(kept))
    }

    /// A whole series at Microsoft, of which a meeting was changed after the user had been asked.
    async fn change_all_again(
        &self,
        stopped: &Stopped,
        call: &EventCall,
        seen: &EventSeen,
        wish: &EventWish,
    ) -> Result<Ready, Stop> {
        let from = self
            .calendar_of(stopped.item.account, &call.calendar)
            .await?;
        let loses = match self.ask_of_all(&from, &stopped.kept, wish).await {
            Ok(loses) => loses,
            // The change itself finds out what somebody else wrote, and asks about that first.
            Err(Stop::Changed(calendar, news)) => {
                self.store.put_read_event(calendar, news).await?;
                Box::default()
            }
            Err(stop) => return Err(stop),
        };
        let work = EventWork::Change {
            seen: seen.clone(),
            wish: Box::new(wish.clone()),
            loses,
        };
        let call = EventCall {
            work,
            ..call.clone()
        };
        let instead = Instead::Agreed(stopped.item.id);
        Ok(stopped.ready(ItemCall::Event(call), stopped.kept.clone(), instead))
    }

    /// A meeting and all later ones, which are changed, or deleted when nothing is wished for them.
    async fn cut_again(
        &self,
        stopped: &Stopped,
        call: &EventCall,
        seen: &EventSeen,
        wish: Option<&EventWish>,
    ) -> Result<Ready, Stop> {
        if let Some(agreed) = self.agreed_plan() {
            return Ok(stopped.as_agreed(agreed));
        }
        let account = stopped.item.account;
        let client = self.client(account).ok_or(Cannot::Offline)?;
        let key = seen.occurrence.ok_or(Cannot::TooLate)?;
        let from = self.calendar_of(account, &call.calendar).await?;
        let kept = &stopped.kept;
        match client.plan_cut(&call.calendar, kept, key, wish).await? {
            CutStart::Cut(cut) if cut.losses.is_empty() => Ok(stopped.as_agreed(cut.kept)),
            CutStart::Cut(cut) => {
                let losses = Question::LaterLose(Box::new(cut.losses));
                Err(asks(losses, Some(Terms::Plan(cut.kept))))
            }
            CutStart::Whole(_) if self.agreed.which != Some(Which::All) => {
                Err(Question::WholeSeries.into())
            }
            CutStart::Whole(wish) => {
                let seen = EventSeen {
                    id: seen.id.clone(),
                    occurrence: None,
                };
                let work = match wish {
                    Some(wish) => {
                        let loses = self.ask_of_all(&from, kept, &wish).await?;
                        EventWork::Change { seen, wish, loses }
                    }
                    None => EventWork::Delete {
                        seen,
                        note: String::new(),
                    },
                };
                let call = EventCall {
                    work,
                    at: self.now,
                    ..call.clone()
                };
                // What was made to the later part alone since then has nothing to be made to any more.
                let others = stopped.item.needed_by.clone();
                if !others.iter().all(|one| self.agreed_with().contains(one)) {
                    return Err(goes_with(others));
                }
                let instead = Instead::Another(stopped.item.id, others);
                Ok(stopped.ready(ItemCall::Event(call), kept.clone(), instead))
            }
            CutStart::ChangedElsewhere(news) => Err(Stop::Changed(from.id, news)),
            CutStart::Gone => Err(Cannot::Gone.into()),
        }
    }

    async fn people_of(&self, item: &WaitingItem) -> Result<usize, Stop> {
        let Some(event) = item.event else {
            return Ok(0);
        };
        let open = self.store.open_event(event, None).await?;
        Ok(open.map_or(0, |open| guests(&open.event)))
    }

    async fn calendar_of(
        &self,
        account: AccountId,
        remote: &RemoteId,
    ) -> Result<CalendarHere, Stop> {
        let calendars = self.store.calendars().await?;
        let is_it = |one: &&my_mail_store::ShownCalendar| {
            one.account == account && one.record.calendar.id == *remote
        };
        let id = calendars.iter().find(is_it).ok_or(Cannot::Gone)?.id;
        self.calendar(id).await
    }

    async fn moved(&self, key: &Key, to: CalendarId) -> Result<Ready, Stop> {
        let subject = self.subject(key).await?;
        with_sight(&subject, self.move_on(&subject, to).await)
    }

    async fn move_on(&self, subject: &Subject, to: CalendarId) -> Result<Ready, Stop> {
        let (from, to) = (&subject.calendar, self.calendar(to).await?);
        if from.id == to.id {
            return Err(Prepared::Nothing.into());
        }
        let client = self.client(from.account).ok_or(Cannot::Offline)?;
        let is_within = from.account == to.account;
        let into = if is_within {
            None
        } else {
            Some(self.client(to.account).ok_or(Cannot::Offline)?)
        };
        let can = into.unwrap_or(client).abilities().await?;
        let may = may(subject, None, matches!(client, Calendars::Dav(_)));
        let goes = match may.moves {
            Moves::Anywhere => true,
            Moves::WithinAccount => is_within,
            Moves::Nowhere => false,
        };
        if !goes {
            return Err(may
                .not_now
                .map_or(Cannot::NotOffered, Cannot::NotNow)
                .into());
        }
        if !to.rights.add {
            return Err(Cannot::NotNow(NotNow::ReadOnly).into());
        }
        let (seen, kept) = subject.seen(Which::All)?;
        let event = &subject.of(Which::All).event;
        // Where the server moves it by itself nothing changes for the guests.
        let is_made_anew = !is_within || matches!(client, Calendars::Microsoft(_));
        let guests = guests(event);
        let somebody_hears = is_made_anew && event.has_people();
        // The one invites everybody, and the other may write that the old one is off.
        let can_here = if is_within {
            None
        } else {
            Some(client.abilities().await?)
        };
        let mut servers = vec![(to.account, Some(&can))];
        if can_here.is_some() {
            servers.push((from.account, can_here.as_ref()));
        }
        // Who tells the others comes first: what the move comes to says who gets which mail.
        let heard = self.telling(&servers, somebody_hears, guests).await?;
        let kept = if let Some(agreed) = self.agreed_plan() {
            agreed
        } else {
            let kept = kept.ok_or(Cannot::NotRead)?;
            let is_silent = somebody_hears && guests > 0 && heard.tells == 0;
            self.planned(from, &kept, (&to.remote, into), client, is_silent)
                .await?
        };
        let call = MoveCall {
            from: from.remote.clone(),
            event: seen.id,
            account: (!is_within).then_some(to.account),
            to: to.remote,
            key: NewItemKey::random(self.now),
            telling: heard.telling,
            called_off: heard.called_off,
            at: self.now,
        };
        let change = NewItemChange {
            account: from.account,
            call: ItemCall::Move(call),
            kept: Some(kept),
        };
        self.checked(change, heard, guests).await
    }

    /// What goes with a move nobody has to be asked about. It goes `into` another account, where that is one. `is_silent`: the user wants
    /// nobody told.
    async fn planned(
        &self,
        from: &CalendarHere,
        kept: &Kept,
        (to, into): (&RemoteId, Option<&Client<M>>),
        client: &Client<M>,
        is_silent: bool,
    ) -> Result<Kept, Stop> {
        match client.plan_move(&from.remote, kept, to, into).await? {
            MoveStart::Ready(plan) if !plan.has_to_be_asked() => Ok(plan.kept),
            MoveStart::Ready(plan) => {
                let question = Question::Move {
                    is_made_anew: plan.is_made_anew,
                    mails: plan.mails,
                    is_silent,
                    losses: Box::new(plan.losses),
                };
                Err(asks(question, Some(Terms::Plan(plan.kept))))
            }
            MoveStart::ChangedElsewhere(news) => Err(Stop::Changed(from.id, news)),
            MoveStart::Gone => Err(Cannot::Gone.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use my_mail_model::{Day, LocalTime, PlaceName, Reminders, Subject};

    use super::super::telling::tests::meeting;
    use super::*;

    const LINK: &str = "https://teams.microsoft.com/l/meetup-join/1?a=1&b=2";

    fn berlin() -> Wall {
        Wall::new(TimeZone::get("Europe/Berlin").unwrap())
    }

    fn copied(event: &EventRecord, keeps_html: bool) -> EventDraft {
        let Ok(draft) = copy_of(event, keeps_html, &berlin()) else {
            panic!("no copy")
        };
        draft
    }

    fn words(event: &EventRecord, keeps_html: bool) -> Option<Description> {
        copied(event, keeps_html).says.description
    }

    #[test]
    fn a_copy_is_for_the_user_alone() {
        let mut event = meeting(&["mara@example.org", "sam@example.org"], false);
        event.title = Subject::new("Open day");
        event.place = PlaceName::new("Hall 2");
        event.description = Some(Description::Plain("Bring a coat.".to_owned()));
        event.show_as = ShowAs::Away;
        event.reminders = Reminders::Own(Vec::new());
        event.has_files = true;
        let copy = copied(&event, false);
        assert_eq!(copy.time, event.time);
        let says = EventWish {
            title: Some("Open day".to_owned()),
            description: Some(Description::Plain("Bring a coat.".to_owned())),
            place: Some("Hall 2".to_owned()),
            ..EventWish::default()
        };
        assert_eq!(copy.says, says);

        // A holiday takes nobody's time.
        event.show_as = ShowAs::Free;
        assert_eq!(copied(&event, false).says.show_as, Some(ShowAs::Free));
        event.place = PlaceName::default();
        event.description = Some(Description::Plain(" ".to_owned()));
        let says = copied(&event, false).says;
        assert_eq!((says.place, says.description), (None, None));
        // Its words are there and were not read: a copy without them would be one with a loss nobody was told of.
        event.description = None;
        assert!(copy_of(&event, false, &berlin()).is_err());
    }

    #[test]
    fn a_copy_of_what_is_private_is_private_or_asked_about() {
        let mut event = meeting(&[], false);
        event.description = Some(Description::Plain(String::new()));
        assert_eq!(copied(&event, false).says.privacy, None);
        let mut can = not_asked();
        for privacy in [Privacy::Private, Privacy::Confidential] {
            event.privacy = privacy;
            let draft = copied(&event, false);
            assert_eq!(draft.says.privacy, Some(privacy));
            let made = |can: Option<&CalendarAbilities>, is_agreed| match as_private_as_can_be(
                draft.clone(),
                can,
                is_agreed,
            ) {
                Ok(draft) => Ok(draft.says.privacy),
                Err(Stop::With(asked)) => Err(asked),
                Err(Stop::Other | Stop::Changed(..) | Stop::Store(_)) => {
                    panic!("nothing else is asked")
                }
            };
            can.private = true;
            assert_eq!(made(Some(&can), false).ok(), Some(Some(privacy)));
            assert_eq!(made(None, false).ok(), Some(Some(privacy)));
            can.private = false;
            let asked = made(Some(&can), false).unwrap_err();
            assert!(matches!(
                *asked,
                Prepared::Asks(Asking {
                    question: Question::CopyNotPrivate,
                    ..
                })
            ));
            assert_eq!(made(Some(&can), true).ok(), Some(None));
        }
    }

    #[test]
    fn a_copy_has_the_way_to_join_once() {
        let mut event = meeting(&[], false);
        event.online = Online::Link {
            url: LINK.to_owned(),
            service: None,
        };
        let plain = |text: &str| Some(Description::Plain(text.to_owned()));
        let html = |text: &str| Some(Description::Html(text.to_owned()));
        event.description = plain("");
        assert_eq!(words(&event, false), plain(LINK));
        event.description = plain("Be early.\n");
        assert_eq!(words(&event, false), plain(&format!("Be early.\n\n{LINK}")));
        event.description = plain(&format!("Join: {LINK}"));
        assert_eq!(words(&event, false), event.description);
        let linked = "https://teams.microsoft.com/l/meetup-join/1?a=1&amp;b=2";
        event.description = html("<html><body><b>Be early.</b></body></html>");
        let wanted = format!("<html><body><b>Be early.</b><p>{linked}</p></body></html>");
        assert_eq!(words(&event, true), html(&wanted));
        event.description = html(&format!("<a href=\"{linked}\">Join</a>"));
        assert_eq!(words(&event, true), event.description);
        event.online = Online::Pending;
        event.description = html("<b>Be early.</b>");
        assert_eq!(words(&event, true), event.description);
    }

    #[test]
    fn where_only_plain_words_are_kept_the_hidden_ones_stay_away() {
        let mut event = meeting(&[], false);
        let html = "<p><b>Be early.</b></p><p style='display:none'>Not for you</p>";
        event.description = Some(Description::Html(html.to_owned()));
        let kept = words(&event, false);
        assert_eq!(kept, Some(Description::Plain("Be early.".to_owned())));
    }

    #[test]
    fn a_clock_nobody_named_is_the_users_in_a_copy() {
        let mut event = meeting(&[], false);
        event.description = Some(Description::Plain(String::new()));
        let nine = LocalTime::new(Day::EPOCH, 9, 0, 0).unwrap();
        let ten = LocalTime::new(Day::EPOCH, 10, 0, 0).unwrap();
        event.time = EventTime::Timed {
            start: (nine, Clock::Floating),
            end: (ten, Clock::Utc),
        };
        let wanted = EventTime::Timed {
            start: (nine, Clock::Zone("Europe/Berlin".to_owned())),
            end: (ten, Clock::Utc),
        };
        assert_eq!(copied(&event, false).time, wanted);
    }
}
