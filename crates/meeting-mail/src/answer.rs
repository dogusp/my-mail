//! The answer to an invitation (RFC 5546 3.2.3 and 3.2.7), from whoever is invited to whoever holds the meeting.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use my_mail_compose::{Recipient, ThreadHeaders};
use my_mail_ical::{Address, Answer, CalendarTime, InstanceId, Method, Series};

use crate::times::When;
use crate::words::{self, Meeting};
use crate::{MeetingMail, MeetingMailError, address_of, is_one_of, mailbox_of};

/// Another time that is proposed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherTime {
    /// When it would begin.
    pub start: CalendarTime,
    /// When it would end.
    pub end: CalendarTime,
}

/// An answer to an invitation: one click of the user, one mail.
#[derive(Clone)]
pub struct Answering<'a> {
    /// The meeting as the invitation has it, or the calendar.
    pub series: &'a Series,
    /// Which occurrence; `None` for all of it.
    pub which: Option<InstanceId>,
    /// Accepted, maybe or declined.
    pub answer: Answer,
    /// Another time, with a maybe or a no.
    pub other_time: Option<OtherTime>,
    /// A few words of the user's; empty for none.
    pub note: &'a str,
    /// Every address of the user.
    pub own: &'a [Address],
    /// The account's own mailbox. It answers for an invited address the account can't send as.
    pub from: &'a Recipient,
    /// Others the account may send as.
    pub also_from: &'a [Recipient],
    /// The invitation's `Message-ID` and references, by [`ThreadHeaders::answering`].
    pub thread: ThreadHeaders,
    /// When the user clicked: [`stamp`](crate::stamp).
    pub now: Timestamp,
    /// Where the user is.
    pub zone: &'a TimeZone,
}

impl std::fmt::Debug for Answering<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Answering")
            .field("answer", &self.answer)
            .field("has_other_time", &self.other_time.is_some())
            .finish_non_exhaustive()
    }
}

impl Answering<'_> {
    /// The one mail. With another time it is a `COUNTER` that says the answer too, not two mails: a program could read
    /// two in any order.
    ///
    /// Somebody the invitation doesn't name answers as the account; the organiser decides whether they are let in.
    ///
    /// # Errors
    /// When the organiser can't be reached or is the user, there is no such meeting, or the answer or the time is none.
    pub fn mail(&self) -> Result<MeetingMail, MeetingMailError> {
        if !matches!(
            self.answer,
            Answer::Accepted | Answer::Tentative | Answer::Declined
        ) {
            return Err(MeetingMailError::NoAnswer);
        }
        let event = self.series.about(self.which, self.zone);
        let event = event.ok_or(MeetingMailError::NoMeeting)?;
        let organizer = event
            .organizer()
            .ok_or(MeetingMailError::NoAddressOfOrganiser)?;
        let account = address_of(self.from);
        if organizer.address.is_same(&account) || is_one_of(self.own, &organizer.address) {
            return Err(MeetingMailError::OwnMeeting);
        }
        let to = mailbox_of(&words::line(&organizer.name), &organizer.address)
            .ok_or(MeetingMailError::NoAddressOfOrganiser)?;

        let invited: Vec<Address> = event
            .attendees()
            .into_iter()
            .map(|person| person.address)
            .filter(|address| address.is_same(&account) || is_one_of(self.own, address))
            .collect();
        let sender_for = |address: &Address| {
            std::iter::once(self.from)
                .chain(self.also_from)
                .find(|sender| address_of(sender).is_same(address))
        };
        // Of two that are invited the one that can answer by itself.
        let as_itself = invited
            .iter()
            .find_map(|address| Some((address, sender_for(address)?)));
        let mut let_in;
        let (series, me, from) = match (as_itself, invited.first()) {
            (Some((address, sender)), _) => (self.series, address, sender),
            (None, Some(address)) => (self.series, address, self.from),
            (None, None) => {
                let_in = self.series.clone();
                if !let_in.let_in(self.own, &account, self.from.name().as_str()) {
                    // They are named, but not for this one.
                    return Err(MeetingMailError::NotInvited);
                }
                (&let_in, &account, self.from)
            }
        };

        let who = words::line(from.label());
        let meeting = Meeting {
            title: words::title(&event.summary()),
            when: When::of(&event, series.zones(), self.zone).ok_or(MeetingMailError::NoMeeting)?,
            place: String::new(),
        };
        let made = if let Some(other) = &self.other_time {
            if !event.takes_proposals() {
                return Err(MeetingMailError::TakesNoOtherTime);
            }
            if self.answer == Answer::Accepted {
                return Err(MeetingMailError::NoAnswer);
            }
            let proposed = self.proposed(other, event.start().as_ref(), series)?;
            let calendar = series.to_proposal(
                self.which,
                me,
                self.answer,
                (&other.start, &other.end),
                self.note,
                self.now,
                self.zone,
            );
            let words = words::other_time(&who, self.answer, &proposed, self.note, &meeting);
            calendar.zip(words).map(|made| (Method::Counter, made))
        } else {
            let calendar =
                series.to_answer(self.which, me, self.answer, self.note, self.now, self.zone);
            let words = words::answer(&who, self.answer, self.note, &meeting);
            calendar.zip(words).map(|made| (Method::Reply, made))
        };
        let (method, (mut calendar, words)) = made.ok_or(MeetingMailError::NoMeeting)?;
        calendar.set_answer_sent_by(&address_of(from));
        let mut mail = MeetingMail::new(from, vec![to], method, &calendar, words);
        mail.thread = self.thread.clone();
        Ok(mail)
    }

    /// The time that is proposed, in words, if it can be one.
    fn proposed(
        &self,
        other: &OtherTime,
        start: Option<&CalendarTime>,
        series: &Series,
    ) -> Result<When, MeetingMailError> {
        let is_day = |time: &CalendarTime| matches!(time, CalendarTime::Day(_));
        let is_like_it = start.is_some_and(|start| is_day(start) == is_day(&other.start));
        let zones = series.zones();
        let moments = zones
            .moment(&other.start, self.zone)
            .zip(zones.moment(&other.end, self.zone));
        let is_time = moments.is_some_and(|(start, end)| start < end);
        if !is_like_it || is_day(&other.start) != is_day(&other.end) || !is_time {
            return Err(MeetingMailError::ImpossibleTime);
        }
        When::between(&other.start, &other.end, zones, self.zone)
            .map(When::once)
            .ok_or(MeetingMailError::ImpossibleTime)
    }
}
