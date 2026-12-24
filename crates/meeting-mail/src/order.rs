//! What has to be true before a mail about a meeting goes, and what a calendar's outcome means for it.

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use my_mail_ical::{InstanceId, Series, Status};
use my_mail_model::{EmailAddress, Told};

/// When an answer was given, as its text says it (`DTSTAMP`). `previous` is that of the last one for the same meeting.
///
/// The organiser takes the later of two answers, and the text has whole seconds only: of two clicks in one second, or after the
/// computer's clock was put back, the second still has to be the later one.
#[must_use]
pub fn stamp(now: Timestamp, previous: Option<Timestamp>) -> Timestamp {
    let whole = |at: Timestamp| Timestamp::from_second(at.as_second()).unwrap_or(at);
    let now = whole(now);
    let next = previous.map(|previous| {
        let previous = whole(previous);
        previous
            .checked_add(SignedDuration::from_secs(1))
            .unwrap_or(previous)
    });
    next.map_or(now, |next| next.max(now))
}

/// Whether the meeting `there` is still at the time the user answered to, or takes place at all. Otherwise nothing is
/// answered: it is shown and the user asked again. Anything that can't be compared is another time.
#[must_use]
pub fn is_as_agreed(
    agreed: &Series,
    there: &Series,
    which: Option<InstanceId>,
    own: &TimeZone,
) -> bool {
    let (Some(before), Some(after)) = (agreed.about(which, own), there.about(which, own)) else {
        return false;
    };
    let is_off = |status: Status| status == Status::Cancelled;
    let whole_is_off = there.master().is_some_and(|master| is_off(master.status()));
    if is_off(after.status()) || whole_is_off {
        return false;
    }
    let time = |series: &Series, event: &my_mail_ical::Event| {
        let start = event.start()?;
        let end = event.end().unwrap_or_else(|| start.clone());
        let moment = |time| series.zones().moment(time, own);
        Some((start.is_day(), moment(&start)?, moment(&end)?))
    };
    let (Some(old), Some(new)) = (time(agreed, &before), time(there, &after)) else {
        return false;
    };
    // A series on another clock is at another time from the next change of the clocks on.
    let zone = |series: &Series, event: &my_mail_ical::Event| {
        let start = event.start()?;
        Some(series.zones().zone_of(&start, own))
    };
    let is_same_clock =
        !before.repeats().is_series() || zone(agreed, &before) == zone(there, &after);
    old == new && before.repeats() == after.repeats() && is_same_clock
}

/// How writing to the calendar ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Written {
    /// It is there, and this is who was told.
    Done(Told),
    /// It was refused for good: no right to it, or no room there.
    Refused,
    /// Nobody can say.
    Unknown,
}

/// What follows from it for the mail. `Debug` shows no address.
#[derive(Clone, PartialEq, Eq)]
pub enum AfterCalendar {
    /// No mail: nobody has to be told, or the server does it.
    Nothing,
    /// The mail goes to everybody it is for.
    MailAll,
    /// Only to these, whom the server could not reach ([`Mails::only_to`](crate::Mails::only_to)).
    MailOnly(Vec<EmailAddress>),
    /// The mail goes, and the user is told that the calendar doesn't have it: people matter more than the entry.
    MailWithoutEntry,
    /// No mail goes by itself, as they could be told twice. The user is asked.
    Ask,
    /// First it has to be found out whether it is there.
    LookAgain,
}

impl std::fmt::Debug for AfterCalendar {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Nothing => "Nothing",
            Self::MailAll => "MailAll",
            Self::MailOnly(_) => "MailOnly",
            Self::MailWithoutEntry => "MailWithoutEntry",
            Self::Ask => "Ask",
            Self::LookAgain => "LookAgain",
        })
    }
}

/// What follows for the mail when an answer or a change was written to the calendar.
#[must_use]
pub fn after_calendar(written: Written) -> AfterCalendar {
    match written {
        Written::Done(Told::Nobody) => AfterCalendar::Nothing,
        Written::Done(Told::ByServer { not_reached }) if not_reached.is_empty() => {
            AfterCalendar::Nothing
        }
        Written::Done(Told::ByServer { not_reached }) => AfterCalendar::MailOnly(not_reached),
        Written::Done(Told::ByMail) => AfterCalendar::MailAll,
        Written::Done(Told::Unknown) => AfterCalendar::Ask,
        Written::Refused => AfterCalendar::MailWithoutEntry,
        Written::Unknown => AfterCalendar::LookAgain,
    }
}
