//! The mail that answers an invitation which came by mail.
//!
//! **There is none without a press**: it is made of one ([`Press`]) and of nothing else, only for a card that offers an
//! answer, and only for the organiser the invitation names. Sending it belongs to the outbox, as for any other mail.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the outbox takes mails about meetings from the parcels' migration on, which is merged after this"
    )
)]

use jiff::tz::TimeZone;
use my_mail_compose::{Recipient, ThreadHeaders};
use my_mail_ical::{Answer, CalendarTime, InMail};
use my_mail_meeting_mail::{Answering, MeetingMail, MeetingMailError, OtherTime};
use my_mail_model::Timestamp;
use my_mail_store::InvitationAnswer;

use super::by_mail::{ByMail, Found, Held, Reading};

/// The user pressed Accept, Maybe or Decline.
pub(in crate::reading) struct Press<'a> {
    pub(in crate::reading) answer: InvitationAnswer,
    /// Another time that was proposed with it.
    pub(in crate::reading) propose: Option<(Timestamp, Timestamp)>,
    /// What the user wrote with it.
    pub(in crate::reading) note: &'a str,
    /// When, later than any earlier answer to the same meeting ([`my_mail_meeting_mail::stamp`]).
    pub(in crate::reading) at: Timestamp,
}

/// Why there is no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(in crate::reading) enum CannotAnswer {
    /// The card offers none, whatever was pressed.
    #[error("this mail is nothing to answer")]
    NotOffered,
    #[error(transparent)]
    Mail(#[from] MeetingMailError),
}

/// The answer to `mail` that the user pressed. `from` is the account's own mailbox, `also_from` others it may send as.
pub(in crate::reading) fn answer(
    mail: &ByMail,
    reading: &Reading,
    held: Held<'_>,
    press: &Press<'_>,
    (from, also_from): (&Recipient, &[Recipient]),
) -> Result<MeetingMail, CannotAnswer> {
    let Found::Card(card) = mail.judge(reading, held) else {
        return Err(CannotAnswer::NotOffered);
    };
    let is_offered = card.asks_answer && (press.propose.is_none() || card.takes_proposals);
    let InMail::One(message) = mail.message() else {
        return Err(CannotAnswer::NotOffered);
    };
    let series = message.calendar.series.first().filter(|_| is_offered);
    let (id, references) = mail.names();
    let moment = |at: Timestamp| {
        jiff::Timestamp::from_millisecond(at.unix_millis())
            .map_err(|_| CannotAnswer::Mail(MeetingMailError::ImpossibleTime))
    };
    let other_time = match press.propose {
        Some((start, end)) => Some(OtherTime {
            start: CalendarTime::from_moment(moment(start)?),
            end: CalendarTime::from_moment(moment(end)?),
        }),
        None => None,
    };
    let zone: &TimeZone = reading.zone();
    let answering = Answering {
        series: series.ok_or(CannotAnswer::NotOffered)?,
        which: None,
        answer: match press.answer {
            InvitationAnswer::Accepted => Answer::Accepted,
            InvitationAnswer::Tentative => Answer::Tentative,
            InvitationAnswer::Declined => Answer::Declined,
        },
        other_time,
        note: press.note,
        own: reading.own(),
        from,
        also_from,
        thread: ThreadHeaders::answering(id.as_ref(), &references),
        now: moment(press.at)?,
        zone,
    };
    Ok(answering.mail()?)
}
