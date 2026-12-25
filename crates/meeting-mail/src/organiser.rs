//! What whoever holds a meeting tells the people in it (RFC 5546 3.2.2, 3.2.5 and 3.2.8).
//!
//! **Everybody hears what is theirs and no more.** Who is invited to one occurrence gets that one, not the series; who is not
//! invited to every occurrence gets a series without the others, in a mail of their own; who is uninvited is told alone; who gets nothing new gets no mail. A mail that says a time is new asks for the answer again, also in its
//! calendar text.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use my_mail_compose::{Recipient, RecipientList, ThreadHeaders};
use my_mail_ical::{
    Address, Answer, Attendee, AttendeeKind, Calendar, Differences, Event, InstanceId, Method,
    Role, Series, Status, Zones,
};
use my_mail_model::EmailAddress;

use crate::times::When;
use crate::words::{self, Before, Meeting, Words};
use crate::{MeetingMail, MeetingMailError, address_of, is_one_of, mailbox_of};

/// The user as whoever holds a meeting.
#[derive(Clone, Copy)]
pub struct Organiser<'a> {
    /// The mailbox it is sent from. When it is not the one that holds the meeting, the mail says that it was sent for that one.
    pub from: &'a Recipient,
    /// Every address of the user.
    pub own: &'a [Address],
    /// When it was done: [`stamp`](crate::stamp).
    pub now: Timestamp,
    /// Where the user is.
    pub zone: &'a TimeZone,
}

impl std::fmt::Debug for Organiser<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Organiser")
    }
}

/// The mails about one thing the organiser did, in the order they should go.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mails {
    /// The mails; none when nobody has to hear of it.
    pub mails: Vec<MeetingMail>,
    /// Who should hear of it and has no mail address, each once: to be said, they don't know.
    pub unreachable: Vec<Attendee>,
}

impl Mails {
    /// Only what goes to `people`: the server told the others.
    #[must_use]
    pub fn only_to(mut self, people: &[EmailAddress]) -> Self {
        let people: Vec<Address> = people
            .iter()
            .map(|address| Address::mailbox(address.as_str()))
            .collect();
        for mail in &mut self.mails {
            mail.to
                .retain(|person| is_one_of(&people, &address_of(person)));
        }
        self.mails.retain(|mail| !mail.to.is_empty());
        self
    }
}

impl Organiser<'_> {
    /// The mails after a meeting was made (`before` is `None`) or changed. `message` is what the user adds; empty for none.
    ///
    /// Who is new gets an invitation, who is gone hears that alone, and the others get a mail only when something else than the
    /// people is different. A meeting that `after` calls off is [called off](Self::called_off).
    ///
    /// Without an organiser an event is nobody's meeting: when `before` was one, everybody is new, and when `after` is one, everybody who
    /// was invited is uninvited.
    ///
    /// `after` is what is saved, with a new version ([`Event::touch`]) and, for a new time, everybody asked again
    /// ([`Event::ask_again`]). Uninviting somebody needs a new version too: they get one, and could not be invited again with an
    /// older one.
    ///
    /// # Errors
    /// When the user doesn't hold it, it has no time, or something is said of all later meetings at once; and when a time is new
    /// and the version is not.
    pub fn changed(
        &self,
        before: Option<&Series>,
        after: &Series,
        message: &str,
    ) -> Result<Mails, MeetingMailError> {
        let before = before.filter(|series| {
            series
                .master()
                .is_none_or(|master| master.organizer().is_some())
        });
        if let Some(before) = before
            && after
                .master()
                .is_some_and(|master| master.organizer().is_none())
        {
            return self.nobody_any_more(before, message);
        }
        let master = self.master(after)?;
        let mut mails = Mails::default();
        let Some(before) = before else {
            let people = self.guests(master);
            self.invite(&mut mails, after, None, message, people)?;
            for id in self.changes(after)? {
                let there = self.occurrence(after, id)?;
                let people = without(self.guests(&there), &self.guests(master));
                self.invite(&mut mails, after, Some(id), message, people)?;
            }
            return Ok(mails);
        };
        let old = self.master(before)?;
        if master.status() == Status::Cancelled && old.status() != Status::Cancelled {
            return self.called_off(before, None, message);
        }
        let (were, are) = (self.guests(old), self.guests(master));
        let gone = without(were.clone(), &are);
        self.uninvite(&mut mails, before, None, message, gone.clone())?;
        let differences = Differences::of(old, master);
        let whole_is_news = is_news(differences);
        let new = without(are.clone(), &were);
        let stayed = without(are.clone(), &new);
        if whole_is_news {
            self.tell_change(&mut mails, (before, after), None, message, stayed)?;
        }
        self.invite(&mut mails, after, None, message, new.clone())?;

        // What is different about single ones.
        let mut ids = self.changes(before)?;
        ids.extend(self.changes(after)?);
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let was = before.about(Some(id), self.zone);
            let there = after.about(Some(id), self.zone);
            // Who was uninvited from everything knows nothing any more.
            let knew = was.as_ref().map(|was| self.guests(was));
            let knew = without(knew.unwrap_or_default(), &gone);
            let Some(there) = there else {
                // It doesn't take place any more. Who has the new version of the series sees that.
                let left = if whole_is_news {
                    without(knew, &are)
                } else {
                    knew
                };
                self.cancel(&mut mails, before, Some(id), message, left)?;
                continue;
            };
            let invited = self.guests(&there);
            let not_any_more = without(knew.clone(), &invited);
            self.uninvite(&mut mails, before, Some(id), message, not_any_more)?;
            // The mail about the whole has this one in it.
            let told: &[Attendee] = if whole_is_news { &are } else { &new };
            let left = without(invited, told);
            let first = without(left.clone(), &knew);
            let stayed = without(left, &first);
            if was.is_some_and(|was| is_news(Differences::of(&was, &there))) {
                self.tell_change(&mut mails, (before, after), Some(id), message, stayed)?;
            }
            self.invite(&mut mails, after, Some(id), message, first)?;
        }
        Ok(mails)
    }

    /// The mails after everybody was taken out of the meeting `before`, which the user keeps for themselves.
    fn nobody_any_more(&self, before: &Series, message: &str) -> Result<Mails, MeetingMailError> {
        let mut mails = Mails::default();
        let of_all = self.guests(self.master(before)?);
        self.uninvite(&mut mails, before, None, message, of_all.clone())?;
        for id in self.changes(before)? {
            let people = without(self.guests(&self.occurrence(before, id)?), &of_all);
            self.uninvite(&mut mails, before, Some(id), message, people)?;
        }
        Ok(mails)
    }

    /// The mails that a meeting doesn't take place: all of it, or one occurrence. `series` is as it was before that.
    ///
    /// # Errors
    /// When the user doesn't hold it, or there is no such meeting.
    pub fn called_off(
        &self,
        series: &Series,
        which: Option<InstanceId>,
        message: &str,
    ) -> Result<Mails, MeetingMailError> {
        let master = self.master(series)?;
        let mut mails = Mails::default();
        if let Some(id) = which {
            let people = self.guests(&self.occurrence(series, id)?);
            self.cancel(&mut mails, series, which, message, people)?;
            return Ok(mails);
        }
        let of_all = self.guests(master);
        self.cancel(&mut mails, series, None, message, of_all.clone())?;
        for id in self.changes(series)? {
            let people = self.guests(&self.occurrence(series, id)?);
            self.cancel(
                &mut mails,
                series,
                Some(id),
                message,
                without(people, &of_all),
            )?;
        }
        Ok(mails)
    }

    /// The mails to those who have not answered. The meeting is the one they have (RFC 5546 3.2.2.7), and rooms and those who are
    /// only kept informed are left alone. Who is invited to single ones is reminded of these with `which`.
    ///
    /// # Errors
    /// As for [`Organiser::called_off`], and when somebody is left out of all later ones at once.
    pub fn reminder(
        &self,
        series: &Series,
        which: Option<InstanceId>,
        message: &str,
    ) -> Result<Mails, MeetingMailError> {
        self.master(series)?;
        let event = self.about(series, which)?;
        let mut people = self.guests(&event);
        people.retain(|person| {
            person.answer == Answer::NeedsAction
                && person.role != Role::Informed
                && !matches!(person.kind, AttendeeKind::Room | AttendeeKind::Resource)
        });
        let mut mails = Mails::default();
        let words = words::reminder(
            &self.name(),
            message,
            &self.meeting(&event, series.zones())?,
            &event.description(),
        );
        for (people, calendar) in self.requests(series, which, people)? {
            self.push(&mut mails, people, Method::Request, calendar, words.clone());
        }
        Ok(mails)
    }

    /// The mail to `who` proposed another time that the present one stays. `thread` is that of their proposal.
    ///
    /// # Errors
    /// When the user doesn't hold it, there is no such meeting, or `who` is not in it or has no mail address.
    pub fn keeps_time(
        &self,
        series: &Series,
        which: Option<InstanceId>,
        who: &Address,
        message: &str,
        thread: ThreadHeaders,
    ) -> Result<MeetingMail, MeetingMailError> {
        self.master(series)?;
        let event = self.about(series, which)?;
        let calendar = series
            .to_declined_proposal(which, who, message, self.now, self.zone)
            .ok_or(MeetingMailError::NotInvited)?;
        let mut people = self.guests(&event);
        people.retain(|person| person.address.is_same(who));
        let words = words::keeps_time(
            &self.name(),
            message,
            &self.meeting(&event, series.zones())?,
        );
        let mut mails = Mails::default();
        self.push(&mut mails, people, Method::DeclineCounter, calendar, words);
        let mut mail = mails.mails.pop().ok_or(MeetingMailError::NotInvited)?;
        mail.thread = thread;
        Ok(mail)
    }

    fn invite(
        &self,
        mails: &mut Mails,
        series: &Series,
        which: Option<InstanceId>,
        message: &str,
        people: Vec<Attendee>,
    ) -> Result<(), MeetingMailError> {
        if people.is_empty() {
            return Ok(());
        }
        let event = self.about(series, which)?;
        let words = words::invitation(
            &self.name(),
            message,
            &self.meeting(&event, series.zones())?,
            &event.description(),
        );
        for (people, calendar) in self.requests(series, which, people)? {
            self.push(mails, people, Method::Request, calendar, words.clone());
        }
        Ok(())
    }

    fn tell_change(
        &self,
        mails: &mut Mails,
        (before, after): (&Series, &Series),
        which: Option<InstanceId>,
        message: &str,
        people: Vec<Attendee>,
    ) -> Result<(), MeetingMailError> {
        if people.is_empty() {
            return Ok(());
        }
        let (old, new) = (self.about(before, which)?, self.about(after, which)?);
        let differences = Differences::of(&old, &new);
        if differences.time && new.sequence() <= old.sequence() {
            return Err(MeetingMailError::SameVersion);
        }
        let was = self.meeting(&old, before.zones())?;
        let meeting = self.meeting(&new, after.zones())?;
        // Only what reads differently is worth a line.
        let mut said = Before::default();
        if differences.summary && was.title != meeting.title {
            said.title = Some(was.title);
        }
        if differences.time && was.when != meeting.when {
            said.when = Some(was.when);
        }
        if differences.place && was.place != meeting.place && !was.place.is_empty() {
            said.place = Some(was.place);
        }
        let words = words::changed(&self.name(), message, &meeting, &said, differences.time);
        for (people, mut calendar) in self.requests(after, which, people)? {
            if differences.time {
                for event in calendar.series.iter_mut().flat_map(Series::events_mut) {
                    event.ask_again();
                }
            }
            self.push(mails, people, Method::Request, calendar, words.clone());
        }
        Ok(())
    }

    /// "It doesn't take place", to `people`.
    fn cancel(
        &self,
        mails: &mut Mails,
        series: &Series,
        which: Option<InstanceId>,
        message: &str,
        people: Vec<Attendee>,
    ) -> Result<(), MeetingMailError> {
        if people.is_empty() {
            return Ok(());
        }
        let event = self.about(series, which)?;
        let calendar = series
            .to_cancellation(which, &[], message, self.now, self.zone)
            .ok_or(MeetingMailError::NoMeeting)?;
        let of_all = self.guests(self.master(series)?);
        let meeting = self.meeting(&event, series.zones())?;
        // Who knows of this one alone has no other days.
        let (of_many, of_one): (Vec<_>, Vec<_>) = people
            .into_iter()
            .partition(|person| which.is_some() && is_among(&of_all, person));
        for (people, is_one_of_many) in [(of_many, true), (of_one, false)] {
            let words = words::called_off(&self.name(), message, &meeting, is_one_of_many);
            self.push(mails, people, Method::Cancel, calendar.clone(), words);
        }
        Ok(())
    }

    /// "Without you", to `people` alone. Each gets a mail of their own: they need not know who else is gone.
    fn uninvite(
        &self,
        mails: &mut Mails,
        series: &Series,
        which: Option<InstanceId>,
        message: &str,
        people: Vec<Attendee>,
    ) -> Result<(), MeetingMailError> {
        if people.is_empty() {
            return Ok(());
        }
        let event = self.about(series, which)?;
        let meeting = self.meeting(&event, series.zones())?;
        for person in people {
            let gone = std::slice::from_ref(&person.address);
            let calendar = series
                .to_cancellation(which, gone, message, self.now, self.zone)
                .ok_or(MeetingMailError::NoMeeting)?;
            let words = words::uninvited(&self.name(), message, &meeting);
            self.push(mails, vec![person], Method::Cancel, calendar, words);
        }
        Ok(())
    }

    /// One mail to all of `people` who can be reached.
    fn push(
        &self,
        mails: &mut Mails,
        people: Vec<Attendee>,
        method: Method,
        mut calendar: Calendar,
        words: Words,
    ) {
        let mut to = RecipientList::default();
        for person in people {
            if let Some(mailbox) = mailbox_of(&words::line(&person.name), &person.address) {
                to.push(mailbox);
            } else if !is_among(&mails.unreachable, &person) {
                mails.unreachable.push(person);
            }
        }
        if to.is_empty() {
            return;
        }
        let sender = address_of(self.from);
        for event in calendar.series.iter_mut().flat_map(Series::events_mut) {
            if let Some(mut organizer) = event.organizer() {
                let is_sender = organizer.address.is_same(&sender);
                organizer.sent_by = (!is_sender).then(|| sender.clone());
                event.set_organizer(Some(&organizer));
            }
        }
        let to = to.recipients().cloned().collect();
        mails
            .mails
            .push(MeetingMail::new(self.from, to, method, &calendar, words));
    }

    fn name(&self) -> String {
        words::line(self.from.label())
    }

    /// The series itself, when the user holds it.
    fn master<'s>(&self, series: &'s Series) -> Result<&'s Event, MeetingMailError> {
        let master = series.master().ok_or(MeetingMailError::NoMeeting)?;
        let holds = master.organizer().is_some_and(|organizer| {
            organizer.address.is_same(&address_of(self.from))
                || is_one_of(self.own, &organizer.address)
        });
        if holds {
            Ok(master)
        } else {
            Err(MeetingMailError::NotTheOrganiser)
        }
    }

    fn about(&self, series: &Series, which: Option<InstanceId>) -> Result<Event, MeetingMailError> {
        series
            .about(which, self.zone)
            .ok_or(MeetingMailError::NoMeeting)
    }

    fn occurrence(&self, series: &Series, id: InstanceId) -> Result<Event, MeetingMailError> {
        self.about(series, Some(id))
    }

    /// Which single ones have something of their own.
    fn changes(&self, series: &Series) -> Result<Vec<InstanceId>, MeetingMailError> {
        let mut ids = Vec::new();
        for event in series.changed() {
            let Some(which) = event.occurrence() else {
                continue;
            };
            if which.and_later {
                return Err(MeetingMailError::LaterOnes);
            }
            // One that is not planned any more is nobody's.
            let id = series.id_of(&which.original, self.zone);
            ids.extend(id.filter(|id| series.instance(*id, self.zone).is_some()));
        }
        Ok(ids)
    }

    /// Everybody invited but the user, each once.
    fn guests(&self, event: &Event) -> Vec<Attendee> {
        let organizer = event.organizer().map(|organizer| organizer.address);
        let sender = address_of(self.from);
        let mut guests: Vec<Attendee> = Vec::new();
        for person in event.attendees() {
            let is_user = is_one_of(self.own, &person.address)
                || person.address.is_same(&sender)
                || organizer
                    .as_ref()
                    .is_some_and(|organizer| organizer.is_same(&person.address));
            if !is_user && !is_among(&guests, &person) {
                guests.push(person);
            }
        }
        guests
    }

    /// The calendar text for each of `people`: of one occurrence the same for all, of the whole one for those who are invited to the
    /// same occurrences.
    fn requests(
        &self,
        series: &Series,
        which: Option<InstanceId>,
        people: Vec<Attendee>,
    ) -> Result<Vec<(Vec<Attendee>, Calendar)>, MeetingMailError> {
        if let Some(id) = which {
            let calendar = series.to_request_for(id, self.now, self.zone);
            let calendar = calendar.ok_or(MeetingMailError::NoMeeting)?;
            return Ok(vec![(people, calendar)]);
        }
        let changed: Vec<_> = series.changed().iter().map(Event::attendees).collect();
        let mut groups: Vec<(Vec<bool>, Vec<Attendee>)> = Vec::new();
        for person in people {
            let days = changed.iter().map(|there| is_among(there, &person));
            let days: Vec<bool> = days.collect();
            match groups.iter_mut().find(|(known, _)| *known == days) {
                Some((_, group)) => group.push(person),
                None => groups.push((days, vec![person])),
            }
        }
        let of_group = |(_, people): (Vec<bool>, Vec<Attendee>)| {
            let one = people.first().ok_or(MeetingMailError::NotInvited)?;
            let seen = series.seen_by(&one.address, self.zone);
            let calendar = seen
                .ok_or(MeetingMailError::LaterOnes)?
                .to_request(self.now);
            Ok((people, calendar))
        };
        groups.into_iter().map(of_group).collect()
    }

    fn meeting(&self, event: &Event, zones: &Zones) -> Result<Meeting, MeetingMailError> {
        Ok(Meeting {
            title: words::title(&event.summary()),
            when: When::of(event, zones, self.zone).ok_or(MeetingMailError::NoMeeting)?,
            place: words::line(&event.location()),
        })
    }
}

/// Whether those who stay have to hear of it. That others came or went is not told them.
fn is_news(differences: Differences) -> bool {
    Differences {
        people: false,
        ..differences
    }
    .is_any()
}

fn is_among(people: &[Attendee], one: &Attendee) -> bool {
    people
        .iter()
        .any(|other| other.address.is_same(&one.address))
}

fn without(mut people: Vec<Attendee>, others: &[Attendee]) -> Vec<Attendee> {
    people.retain(|person| !is_among(others, person));
    people
}
