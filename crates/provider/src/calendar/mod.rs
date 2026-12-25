//! The calendars of one account, whoever keeps them: Microsoft Graph, Google, or a `CalDAV` server.
//!
//! Above this nobody knows which it is. What is read comes as [`EventNews`], what is written goes as an [`EventCall`], and
//! both mean the same for all three:
//!
//! - **Nothing is written over.** A change names only what is to be different and is made against what the user saw. What
//!   somebody else changed since comes back as [`EventOutcome::ChangedElsewhere`].
//! - **Nothing is done twice.** After an error whose kind is [`ErrorKind::OutcomeUnknown`](crate::ErrorKind::OutcomeUnknown),
//!   or after my-mail was closed in the middle, the same call is made again as [`Attempt::Again`] and finds out first.
//! - **Nobody hears of anything unasked.** Where [`Telling::Nobody`](my_mail_model::Telling::Nobody) cannot be kept, nothing
//!   is done ([`Refusal::WouldTell`]).
//! - **What cannot be done is said** ([`Refusal::Unsupported`]), never replaced by something near it.
//!
//! What only one of them does is in its own file and in [`CalendarHabits`].

mod busy;
mod copying;
mod counting;
mod cut;
mod dav;
mod error;
mod google;
mod graph;
mod managing;
mod moving;
mod occurrences;
mod reading;
mod reminding;
mod rules;
mod shared;
mod times;
mod words;
mod zones;

use jiff::tz::TimeZone;
use my_mail_dav::Dav;
use my_mail_gmail::sign_in::scope::GrantedScopes;
use my_mail_google::CalendarClient;
use my_mail_graph::GraphClient;
use my_mail_model::{
    AccountKind, Answer, CalendarAbilities, CalendarHabits, CalendarRecord, CutStart, EmailAddress,
    EventCall, EventNews, EventOutcome, EventTime, EventWish, EventWork, Kept, OccurrenceKey,
    RemoteId, RepeatRule, StoredEvent, Timestamp, stored,
};
use serde::{Deserialize, Serialize};

pub use busy::{BusyTime, PersonsTime};
pub use error::{CalendarError, Refusal};
pub use graph::colleague;
pub use occurrences::Occurrences;
pub use reminding::{DueReminder, DueReminders};
pub use shared::Opened;
pub use zones::zone_rules;

/// The calendars of one account. Cheap to clone. `M` gives Microsoft's tokens and `G` Google's.
///
/// A closed list, as [`Client`](crate::Client) is one.
#[derive(Debug)]
pub enum Calendars<M, G> {
    /// Microsoft 365 and Outlook.com.
    Microsoft(graph::Microsoft<M>),
    /// Google.
    Google(google::Google<G>),
    /// Any other server.
    Dav(dav::CalDav),
}

impl<M, G> Clone for Calendars<M, G> {
    fn clone(&self) -> Self {
        match self {
            Self::Microsoft(client) => Self::Microsoft(client.clone()),
            Self::Google(client) => Self::Google(client.clone()),
            Self::Dav(client) => Self::Dav(client.clone()),
        }
    }
}

/// The time a calendar is followed in. Where the server counts out series it is how far they are counted; Google forgets what
/// ended before it; a `CalDAV` server gives everything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    /// From here on.
    pub from: Timestamp,
    /// Up to here.
    pub until: Timestamp,
}

/// Where a round ended: opaque text, stored with what the round brought. `Debug` does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct Cursor(String);

impl Cursor {
    /// One that was stored. A text that is none only means that the next round begins anew.
    #[must_use]
    pub const fn from_stored(text: String) -> Self {
        Self(text)
    }

    /// As it is stored.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn write<T: Serialize>(what: &T) -> Result<Self, CalendarError> {
        let text = stored::write(CURSOR, FORM, what);
        text.map(Self)
            .map_err(|_| Refusal::Invalid("a cursor that cannot be stored").into())
    }

    fn read<T: serde::de::DeserializeOwned>(&self) -> Option<T> {
        stored::read(CURSOR, FORM, &self.0).ok()
    }
}

const CURSOR: &str = "calendar cursor";
/// The form of cursors and of what a file's event is kept as.
const FORM: u32 = 1;

impl std::fmt::Debug for Cursor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Cursor({} bytes)", self.0.len())
    }
}

/// What a round of changes brought.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarRound {
    /// What is new, in the order it is stored.
    pub news: Vec<EventNews>,
    /// Where the next one begins. It is stored together with the news, never before them.
    pub cursor: Cursor,
    /// This is a reading from the start, or a part of one: once it is through (no [`Self::has_more`]), what is stored and was
    /// named in none of its rounds is gone, **unless** any of them had something [`Self::unnamed`]. An
    /// [`EventNews::Unreadable`] names what it is about.
    pub is_full: bool,
    /// Such a reading begins with this round. What an earlier one named, that never came to its end, counts for nothing.
    pub begins: bool,
    /// So many entries did not say which event they are about.
    pub unnamed: usize,
    /// There is more now: ask again at once, with the cursor.
    pub has_more: bool,
    /// These did not come for so long that the user should hear of it: what is stored of them is old, or nothing is.
    pub stuck: Vec<RemoteId>,
}

/// The calendars of an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarList {
    /// Those there are.
    pub calendars: Vec<CalendarRecord>,
    /// So many more are there and could not be read. Unless this is zero, one that is missing is not known to be gone.
    pub unreadable: usize,
}

/// Whether a call was made before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Attempt {
    /// It never was.
    First,
    /// It was, and may have arrived: it ended in an error, or my-mail did not live to see its end.
    Again,
}

impl<M, G> Calendars<M, G> {
    /// Those of a Microsoft account of this kind.
    #[must_use]
    pub fn microsoft(client: GraphClient<M>, account: AccountKind) -> Self {
        Self::Microsoft(graph::Microsoft::new(client, account, TimeZone::system()))
    }

    /// Those of a Google account that granted this; `None` when calendars are not among it.
    #[must_use]
    pub fn google(client: CalendarClient<G>, granted: &GrantedScopes) -> Option<Self> {
        let can = my_mail_google::CalendarAbilities::of(granted)?;
        Some(Self::Google(google::Google::new(
            client,
            can,
            TimeZone::system(),
        )))
    }

    /// Those at a server. `address` is the account's own.
    #[must_use]
    pub fn dav(client: Dav, address: EmailAddress) -> Self {
        Self::Dav(dav::CalDav::new(client, address, TimeZone::system()))
    }

    /// The same for somebody in the zone IANA calls `name`, instead of the computer's: times without a zone are read there.
    /// `None` when there is no such zone.
    #[must_use]
    pub fn in_zone(mut self, name: &str) -> Option<Self> {
        let zone = my_mail_ical::zone_named(name)?;
        *self.zone_mut() = zone;
        Some(self)
    }

    const fn zone_mut(&mut self) -> &mut TimeZone {
        match self {
            Self::Microsoft(client) => &mut client.own,
            Self::Google(client) => &mut client.own,
            Self::Dav(client) => &mut client.own,
        }
    }

    const fn zone(&self) -> &TimeZone {
        match self {
            Self::Microsoft(client) => &client.own,
            Self::Google(client) => &client.own,
            Self::Dav(client) => &client.own,
        }
    }

    /// What they do in their own way.
    #[must_use]
    pub const fn habits(&self) -> CalendarHabits {
        match self {
            Self::Microsoft(_) => graph::HABITS,
            Self::Google(_) => google::HABITS,
            Self::Dav(_) => dav::HABITS,
        }
    }

    /// When a stored event takes place within `span`: one time for a single one, all of a series that my-mail counts out
    /// ([`CountedBy::Us`](my_mail_model::CountedBy::Us)). Nothing for a series the server counts out, whose occurrences are
    /// stored as events, and for an occurrence its series speaks for.
    ///
    /// [`OccurrenceRow::said_by`](my_mail_model::OccurrenceRow::said_by) names the occurrence whose record says what this one
    /// is. Where it is `None`, the series does, **unless** that occurrence has a record or an [`EventNews::LeftOut`] of its
    /// own: then the row is not to be taken, as Google's say it all themselves. (In a file the series knows of both.)
    ///
    /// It counts, which takes long for some: not on a thread that answers others.
    ///
    /// # Errors
    ///
    /// [`Refusal::Kept`] when what was kept of the event cannot be read.
    pub fn occurrences(&self, event: &StoredEvent, span: Span) -> Result<Occurrences, Refusal> {
        occurrences::of(self, event, span)
    }

    /// When something takes place within `span` while changes to it wait: as [`Self::occurrences`], with what the user wishes
    /// laid over it. An occurrence keeps the name it has at the server until that has said another one.
    ///
    /// It counts, which takes long for some: not on a thread that answers others.
    ///
    /// # Errors
    ///
    /// [`Refusal::Kept`] when what was kept of the event cannot be read, and [`Refusal::Invalid`] or [`Refusal::Repeats`] for a
    /// time or a rule that is none.
    pub fn counted(
        &self,
        counting: &my_mail_model::Counting,
        span: Span,
    ) -> Result<Occurrences, Refusal> {
        counting::of(self, counting, span)
    }
}

impl<M, G> Calendars<M, G>
where
    M: my_mail_graph::AccessTokens,
    G: my_mail_gmail::AccessTokens,
{
    /// What can be done with them.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]: a server of one's own is asked.
    pub async fn abilities(&self) -> Result<CalendarAbilities, CalendarError> {
        match self {
            Self::Microsoft(client) => Ok(client.abilities()),
            Self::Google(client) => Ok(client.abilities()),
            Self::Dav(client) => client.abilities().await,
        }
    }

    /// Every calendar. `known` are those stored: a server that leaves one out of its list is asked for it by name.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`].
    pub async fn calendars(&self, known: &[RemoteId]) -> Result<CalendarList, CalendarError> {
        match self {
            Self::Microsoft(client) => client.calendars().await,
            Self::Google(client) => client.calendars().await,
            Self::Dav(client) => client.calendars(known).await,
        }
    }

    /// What changed in a calendar since `cursor`; everything when there is none, when it is for another time or another
    /// provider, and when the server knows it no more.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]; the cursor stays good. [`ErrorKind::NotFound`](crate::ErrorKind::NotFound): the calendar is
    /// gone, which [`Self::calendars`] confirms.
    pub async fn round(
        &self,
        calendar: &RemoteId,
        cursor: Option<&Cursor>,
        span: Span,
    ) -> Result<CalendarRound, CalendarError> {
        if span.until <= span.from {
            return Err(Refusal::Invalid("a time that ends before it begins").into());
        }
        match self {
            Self::Microsoft(client) => client.round(calendar, cursor, span).await,
            Self::Google(client) => client.round(calendar, cursor, span).await,
            Self::Dav(client) => client.round(calendar, cursor).await,
        }
    }

    /// What it comes to when the occurrence `key` of a series and all later ones are changed to `wish`, or deleted when there
    /// is none. Nothing is written. `kept` is what was kept of the series as the user saw it.
    ///
    /// The user is asked about the losses when there are some; then the kept text of the plan is stored with the
    /// [`EventWork::Cut`] or [`EventWork::End`], in place of the event's. What cannot be done is refused here already.
    ///
    /// **A cut that began has to come to an outcome**: until then the later meetings can be there twice.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`].
    pub async fn plan_cut(
        &self,
        calendar: &RemoteId,
        kept: &Kept,
        key: OccurrenceKey,
        wish: Option<&EventWish>,
    ) -> Result<CutStart, CalendarError> {
        if let Some(wish) = wish {
            self.check_wish(wish, wish.time.as_ref(), false)?;
        }
        match self {
            Self::Microsoft(client) => Box::pin(client.plan_cut(calendar, kept, key, wish)).await,
            Self::Google(client) => Box::pin(client.plan_cut(calendar, kept, key, wish)).await,
            Self::Dav(client) => client.plan_cut(kept, key, wish).await,
        }
    }

    /// Makes a call. `from` is what was kept of the event as the user saw it (see
    /// [`EventCall`](my_mail_model::EventCall)); for a new one there is none.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]. After every one that is no [`Refusal`] the same call may be made again, as
    /// [`Attempt::Again`].
    pub async fn write(
        &self,
        call: &EventCall,
        from: Option<&Kept>,
        attempt: Attempt,
    ) -> Result<EventOutcome, CalendarError> {
        self.check(call)?;
        let from = match (&call.work, from) {
            (EventWork::Create { .. }, None) => None,
            (EventWork::Create { .. }, Some(_)) => {
                return Err(Refusal::Invalid("a new event that was there before").into());
            }
            (_, Some(kept)) => Some(kept),
            (_, None) => return Err(Refusal::Kept.into()),
        };
        match self {
            Self::Microsoft(client) => client.write(call, from, attempt).await,
            Self::Google(client) => client.write(call, from, attempt).await,
            Self::Dav(client) => client.write(call, from, attempt).await,
        }
    }

    fn check_wish(
        &self,
        wish: &EventWish,
        time: Option<&EventTime>,
        is_new: bool,
    ) -> Result<(), Refusal> {
        if let Some(time) = time {
            times::check(time, is_new, self.zone())?;
            if let Some(Some(rule)) = &wish.repeats {
                rule.check(times::first_day(time))?;
            }
        }
        if matches!(wish.description, Some(my_mail_model::Description::Html(_)))
            && !self.habits().rich_text
        {
            return Err(Refusal::Unsupported(my_mail_model::EventField::Description));
        }
        Ok(())
    }

    /// What makes no sense anywhere.
    fn check(&self, call: &EventCall) -> Result<(), Refusal> {
        match &call.work {
            EventWork::Create { draft, .. } => {
                self.check_wish(&draft.says, Some(&draft.time), true)
            }
            EventWork::Change { wish, .. } if wish.is_empty() => {
                Err(Refusal::Invalid("a change that changes nothing"))
            }
            EventWork::Change { seen, wish } => {
                if seen.occurrence.is_some() && wish.repeats.is_some() {
                    return Err(Refusal::Invalid("one occurrence does not repeat"));
                }
                self.check_wish(wish, wish.time.as_ref(), false)
            }
            EventWork::Answer { reply, .. } if reply.answer == Answer::None => {
                Err(Refusal::Invalid("an answer that is none"))
            }
            EventWork::Answer { reply, .. } => match reply.proposes {
                Some(_) if reply.answer == Answer::Accepted => {
                    Err(Refusal::Invalid("a yes to one time that proposes another"))
                }
                Some((from, until)) if until <= from => {
                    Err(Refusal::Invalid("a time that ends before it begins"))
                }
                _ => Ok(()),
            },
            EventWork::Cut { seen, wish, .. } => {
                if seen.occurrence.is_none() {
                    return Err(Refusal::Invalid("a cut at no occurrence"));
                }
                self.check_wish(wish, wish.time.as_ref(), false)
            }
            EventWork::End { seen } if seen.occurrence.is_none() => {
                Err(Refusal::Invalid("an end at no occurrence"))
            }
            EventWork::Delete { .. } | EventWork::End { .. } => Ok(()),
        }
    }
}

/// Reads what a round brought, thousands of events at times, where nobody waits for the thread.
async fn aside<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, CalendarError> {
    let done = tokio::task::spawn_blocking(work).await;
    // Only when the program ends meanwhile.
    done.map_err(|_| Refusal::Invalid("a reading that was given up").into())
}

/// Whether a series that begins at `time` can repeat by the rule that is wished, when one is.
fn check_rule(rule: Option<&RepeatRule>, time: &EventTime) -> Result<(), Refusal> {
    rule.map_or(Ok(()), |rule| {
        rule.check(times::first_day(time)).map_err(Refusal::from)
    })
}

fn remote_id(id: &str) -> Option<RemoteId> {
    id.parse().ok()
}
