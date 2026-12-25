//! What the cards of invitations that my-mail judges itself say of the user's calendar, and what their buttons do there.
//!
//! What is stored says how it goes on ([`Store::meeting_takes`](my_mail_store::Store::meeting_takes)), so a card says the same after a
//! restart. When a calendar changed, the mails that are open are judged once more against it: a change that came by itself, or by the
//! user's press, shows as done.

use std::sync::Arc;

use my_mail_model::{AccountId, MessageId, Timestamp};
use my_mail_store::{InvitationAnswer, MeetingReply, MeetingTake};
use my_mail_sync::Connectivity;
use tokio::time::Instant;

use super::calendars::{
    Calendars, Judged, Pressed, Side, answer_on_its_way, answer_progress, is_stopped,
};
use super::hub::{Card, Hub, Report, SOON};
use super::load::Told;
use super::mailed::Mailed;
use super::meeting::Meeting;
use super::meeting::by_mail::{Found, MeetingKey, Reading};
use super::view::{
    AnswerProgress, CalendarOffer, CalendarTrouble, Invitation, InvitationState, Problem,
    ReadingEvent,
};
use super::{Desktop, log};
use crate::mail::Mailbox;

/// What a user gave as an answer, and the time proposed with it.
pub(super) type Gave = (InvitationAnswer, Option<(Timestamp, Timestamp)>);

/// The calendar's side of a card in this showing.
pub(super) struct ToCalendar {
    pub(super) side: Side,
    /// What is on its way there from mails about the same meeting, the newest first.
    pub(super) takes: Vec<MeetingTake>,
    /// The card's own button was pressed.
    pressed: Option<Pressed>,
}

impl ToCalendar {
    /// `before` is the card that showed the same mail until now.
    pub(super) fn new(side: Side, before: Option<&Card>) -> Self {
        let before = before.and_then(|card| card.calendar.as_ref());
        Self {
            side,
            takes: before.map_or_else(Vec::new, |before| before.takes.clone()),
            pressed: before.and_then(|before| before.pressed.clone()),
        }
    }

    /// How an answer does on its way there.
    pub(super) fn answer(
        &self,
        key: &MeetingKey,
        is_offline: bool,
    ) -> (AnswerProgress, Option<CalendarTrouble>) {
        answer_on_its_way(&self.takes, key).map_or((AnswerProgress::None, None), |take| {
            answer_progress(take, is_offline)
        })
    }

    /// Which answer the card shows: the one on its way, else what the calendar has, else the last one that was mailed.
    pub(super) fn given(
        &self,
        key: &MeetingKey,
        latest: Option<&MeetingReply>,
        there: Option<InvitationAnswer>,
    ) -> Option<Gave> {
        let gave = |reply: &MeetingReply| (reply.answer, reply.propose);
        let latest_given = latest.map(gave);
        if let Some(take) = answer_on_its_way(&self.takes, key) {
            let (progress, trouble) = answer_progress(take, false);
            match (progress, trouble) {
                (AnswerProgress::Waiting { .. } | AnswerProgress::Sending, _) => {
                    return take.reply.as_ref().map(gave);
                }
                // The calendar does not say it, but it was given.
                (_, Some(CalendarTrouble::NotTaken | CalendarTrouble::NotTakenForGood)) => {
                    return take.reply.as_ref().map(gave);
                }
                _ => {}
            }
        }
        if latest.is_some_and(|reply| reply.on_its_way.is_some()) {
            return latest_given;
        }
        let Some(there) = there else {
            return latest_given;
        };
        // The calendar has no place for the time that was proposed with it.
        let proposed = latest_given.filter(|(answer, _)| *answer == there);
        Some((there, proposed.and_then(|(_, propose)| propose)))
    }

    /// Adds what is said of the calendar to a card that says the rest.
    pub(super) fn complete(&self, invitation: &mut Invitation, key: &MeetingKey) {
        let mut calendar = self.side.shown(&self.takes, key, self.pressed.as_ref());
        if let InvitationState::Cancelled { in_calendar } = &mut invitation.state {
            *in_calendar = calendar.offer == Some(CalendarOffer::Remove);
        }
        let asks_again = matches!(
            calendar.trouble,
            Some(CalendarTrouble::OtherTime | CalendarTrouble::Gone)
        );
        if asks_again && !invitation.can_answer {
            // Nothing can be answered any more, and the card says why.
            calendar.trouble = None;
        }
        invitation.calendar = Some(calendar);
    }
}

impl<M: Mailbox, D: Desktop> Hub<M, D> {
    pub(super) fn is_offline(&self) -> bool {
        *self.network.borrow() == Connectivity::Offline
    }

    /// A mail in view was judged: its card is told once what was answered is read.
    pub(super) fn judged_by_mail(
        &mut self,
        (account, message): (AccountId, MessageId),
        meeting: Meeting,
        key: Option<MeetingKey>,
        side: Side,
    ) {
        let availability = side.availability.clone();
        // Without calendars nobody looked.
        let is_looked_up = self.calendars.is_some();
        let calendar = is_looked_up.then(|| ToCalendar::new(side, self.cards.get(&message)));
        let card = Card {
            meeting,
            availability,
            mailed: key.map(|key| Mailed::new(account, key)),
            calendar,
        };
        self.cards.insert(message, card);
        self.judged.push(message);
    }

    /// Something in a calendar changed.
    pub(super) fn calendars_changed(&mut self) {
        if self.calendars.is_some() && !self.showings.is_empty() && self.judge_at.is_none() {
            // It comes in bursts.
            self.judge_at = Some(Instant::now() + SOON);
        }
    }

    /// Judges the invitations in view once more, and says how the answers to them do.
    pub(super) async fn judge_again(&mut self) {
        let Some(calendars) = self.calendars.clone() else {
            return;
        };
        let entries = self.showings.iter().flat_map(|showing| &showing.entries);
        let mails = entries.filter_map(|entry| {
            let body = &entry.known.as_ref()?.body;
            body.meeting.as_ref()?;
            let message = &entry.read.message;
            let mailbox = self.accounts.get(&message.account)?.clone();
            let reading = Reading::of(&entry.read);
            Some((
                (message.account, message.id),
                entry.number,
                reading,
                Arc::clone(body),
                mailbox,
            ))
        });
        let mails: Vec<_> = mails.collect();
        for (about, number, reading, body, mailbox) in mails {
            let (calendars, told) = (calendars.clone(), self.told.clone());
            self.tasks.spawn(async move {
                let judged = calendars.judge(about, reading, body, Some(&mailbox)).await;
                if let Some(Judged {
                    found: Found::Card(card),
                    key,
                    side,
                }) = judged
                {
                    let _ = told.send((about.1, number, Told::ByMail(card, key, Box::new(side))));
                }
            });
        }
    }

    /// Reads what is on its way into the calendar for the card of `message`. An answer that got there, and is no mail, is told.
    pub(super) async fn renew_takes(&mut self, message: MessageId) {
        let Some((account, key)) = self.meeting_of(message) else {
            return;
        };
        let takes = match self.store.meeting_takes(account, key.uid.clone()).await {
            Ok(mut takes) => {
                takes.retain(|take| take.occurrence == key.occurrence);
                takes
            }
            Err(error) => {
                log(&error, "what goes into a calendar could not be read");
                return;
            }
        };
        let card = self.cards.get_mut(&message);
        let Some(calendar) = card.and_then(|card| card.calendar.as_mut()) else {
            return;
        };
        let before = std::mem::replace(&mut calendar.takes, takes);
        let ended = answer_on_its_way(&before, &key).filter(|take| !calendar.takes.contains(take));
        let is_over = answer_on_its_way(&calendar.takes, &key).is_none();
        let Some(ended) = ended.filter(|_| is_over).cloned() else {
            return;
        };
        let Some(reply) = ended.reply.clone() else {
            return;
        };
        // One that is mailed is told when the mail is out. One that had stopped, or was overtaken by a later one, never got there.
        let card = self.cards.get(&message);
        let mailed = card.and_then(|card| card.mailed.as_ref());
        let is_mails = mailed.is_some_and(|mailed| mailed.has_given_since(reply.stamped_at));
        if !is_mails && !is_stopped(&ended) {
            self.emit(ReadingEvent::AnswerSent {
                message,
                answer: reply.answer,
            });
        }
    }

    /// The meeting that the card of `message` is about, where it is judged against a calendar.
    fn meeting_of(&self, message: MessageId) -> Option<(AccountId, MeetingKey)> {
        let card = self.cards.get(&message)?;
        card.calendar.as_ref()?;
        card.mailed.as_ref().map(Mailed::meeting)
    }

    /// The card's own button was pressed: what the mail says goes into the calendar.
    pub(super) fn take_into_calendar(&mut self, message: MessageId) {
        let meeting = self.meeting_of(message);
        let card = self.cards.get_mut(&message);
        let calendar = card.and_then(|card| card.calendar.as_mut());
        let (Some(calendars), Some(calendar), Some((_, key))) =
            (self.calendars.clone(), calendar, meeting)
        else {
            self.tell_card(message);
            return;
        };
        if calendar.pressed == Some(Pressed::Asks) {
            return;
        }
        calendar.pressed = Some(Pressed::Asks);
        let (side, report) = (calendar.side.clone(), self.report.clone());
        self.tasks.spawn(async move {
            let stored = calendars.offered(&side, &key).await;
            let _ = report.send(Report::ToCalendar(message, stored));
        });
        self.tell_card(message);
    }

    /// What the button did is stored, or could not be.
    pub(super) async fn stored_for_calendar(
        &mut self,
        message: MessageId,
        stored: Result<(), Problem>,
    ) {
        let card = self.cards.get_mut(&message);
        if let Some(calendar) = card.and_then(|card| card.calendar.as_mut()) {
            calendar.pressed = Some(match stored {
                Ok(()) => Pressed::Stored,
                Err(problem) => Pressed::Failed(problem),
            });
        }
        self.renew_takes(message).await;
        self.tell_card(message);
    }

    /// Takes back what waits to go into the calendar from the card of `message`; `false` when nothing does.
    pub(super) async fn undo_take(&mut self, message: MessageId) -> bool {
        let Some((account, key)) = self.meeting_of(message) else {
            return false;
        };
        let card = self.cards.get(&message);
        let calendar = card.and_then(|card| card.calendar.as_ref());
        let mut takes = calendar.iter().flat_map(|calendar| &calendar.takes);
        let waiting = takes
            .find(|take| take.about == key.about && !take.is_by_itself && take.due_at.is_some());
        let (Some(step), Some(calendars)) = (waiting.map(|take| take.step), self.calendars.clone())
        else {
            return false;
        };
        calendars.undo(account, step).await;
        let card = self.cards.get_mut(&message);
        if let Some(calendar) = card.and_then(|card| card.calendar.as_mut()) {
            calendar.pressed = None;
            // It never got there, which is nothing to tell.
            calendar.takes.clear();
        }
        self.renew_takes(message).await;
        self.tell_card(message);
        true
    }

    /// Tries once more to write the answer into the calendar.
    pub(super) async fn try_calendar_again(&mut self, message: MessageId) {
        let Some((account, key)) = self.meeting_of(message) else {
            return;
        };
        let card = self.cards.get(&message);
        let calendar = card.and_then(|card| card.calendar.as_ref());
        let take = calendar.and_then(|calendar| answer_on_its_way(&calendar.takes, &key));
        let failed =
            take.filter(|take| answer_progress(take, false).1 == Some(CalendarTrouble::NotTaken));
        if let (Some(id), Some(calendars)) = (failed.map(|take| take.id), self.calendars.clone()) {
            calendars.try_again(account, id).await;
        }
        self.renew_takes(message).await;
        self.tell_card(message);
    }

    /// Takes a cancelled meeting out of the calendar that my-mail judged itself; `false` when the card is no such one.
    pub(super) fn remove_from_own_calendar(&mut self, message: MessageId) -> bool {
        let Some((account, key)) = self.meeting_of(message) else {
            return false;
        };
        let card = self.cards.get(&message);
        let side = card.and_then(|card| Some(card.calendar.as_ref()?.side.clone()));
        let (Some(calendars), Some(side)) = (self.calendars.clone(), side) else {
            return false;
        };
        let report = self.report.clone();
        self.tasks.spawn(async move {
            let removed = calendars.remove(account, &side, &key).await;
            let _ = report.send(Report::Removed(message, removed));
        });
        true
    }

    /// The calendars that say what else is during another time, and the meeting they leave out; `None` where a server is asked.
    pub(super) fn calendars_for(
        &self,
        message: MessageId,
    ) -> Option<(Calendars<M>, Option<my_mail_model::EventId>)> {
        self.meeting_of(message)?;
        let calendar = self.cards.get(&message)?.calendar.as_ref()?;
        Some((self.calendars.clone()?, calendar.side.event()))
    }
}

#[cfg(test)]
mod tests {
    use my_mail_model::ItemChangeId;
    use my_mail_store::{CHANGED_ELSEWHERE, FATE_UNKNOWN, GONE, ItemState};

    use super::*;
    use crate::reading::view::CalendarProgress;

    use InvitationAnswer::{Accepted, Declined, Tentative};

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    fn key() -> MeetingKey {
        MeetingKey {
            uid: "m1".to_owned(),
            occurrence: String::new(),
            about: "thursday".to_owned(),
        }
    }

    fn reply(answer: InvitationAnswer) -> MeetingReply {
        MeetingReply {
            occurrence: String::new(),
            about: "thursday".to_owned(),
            answer,
            propose: Some((at(7), at(8))),
            stamped_at: at(1000),
            on_its_way: None,
        }
    }

    fn take(state: ItemState, answer: Option<InvitationAnswer>) -> MeetingTake {
        MeetingTake {
            id: ItemChangeId::from_raw(1).unwrap(),
            step: 4,
            occurrence: String::new(),
            about: "thursday".to_owned(),
            reply: answer.map(reply),
            is_by_itself: false,
            state,
            due_at: None,
            problem: None,
            is_mail_queued: false,
            can_try_again: false,
        }
    }

    fn beside(takes: Vec<MeetingTake>, pressed: Option<Pressed>) -> ToCalendar {
        ToCalendar {
            side: Side::without(),
            takes,
            pressed,
        }
    }

    #[test]
    fn an_answer_says_how_it_does_on_its_way_there() {
        let of =
            |take: MeetingTake, is_offline| beside(vec![take], None).answer(&key(), is_offline);
        let waits = |until, delayed| AnswerProgress::Waiting {
            until: at(until),
            delayed,
        };
        let held = MeetingTake {
            due_at: Some(at(5000)),
            ..take(ItemState::Held, Some(Accepted))
        };
        assert_eq!(of(held.clone(), true), (waits(5000, false), None));
        let ready = take(ItemState::Ready, Some(Accepted));
        assert_eq!(of(ready.clone(), false), (waits(1000, false), None));
        assert_eq!(of(ready.clone(), true), (waits(1000, true), None));
        let tried = MeetingTake {
            problem: Some("no answer".to_owned()),
            ..ready.clone()
        };
        assert_eq!(of(tried, false), (waits(1000, true), None));
        let asked = take(ItemState::Asked, Some(Accepted));
        assert_eq!(of(asked, false), (AnswerProgress::Sending, None));
        // Whoever looked at another time is asked again; anything else is the calendar's question.
        for (state, why, trouble) in [
            (
                ItemState::Question,
                CHANGED_ELSEWHERE,
                CalendarTrouble::OtherTime,
            ),
            (ItemState::Failed, GONE, CalendarTrouble::Gone),
        ] {
            let other = MeetingTake {
                problem: Some(why.to_owned()),
                ..take(state, Some(Accepted))
            };
            let expected = (AnswerProgress::None, Some(trouble));
            assert_eq!(of(other, false), expected);
        }
        // The server may have told the organiser.
        let unsure = MeetingTake {
            problem: Some(FATE_UNKNOWN.to_owned()),
            ..take(ItemState::Question, Some(Accepted))
        };
        assert_eq!(of(unsure, false), (AnswerProgress::Unknown, None));
        let question = take(ItemState::Question, Some(Accepted));
        assert_eq!(of(question, false), (waits(1000, false), None));
        let failed = take(ItemState::Failed, Some(Accepted));
        let not_saved = AnswerProgress::Failed(Problem::not_saved());
        assert_eq!(of(failed.clone(), false), (not_saved, None));
        // The mail is out whatever the calendar said, also that the meeting is gone.
        for (can_try_again, trouble) in [
            (true, CalendarTrouble::NotTaken),
            (false, CalendarTrouble::NotTakenForGood),
        ] {
            for problem in [None, Some(GONE.to_owned())] {
                let mailed = MeetingTake {
                    is_mail_queued: true,
                    can_try_again,
                    problem,
                    ..failed.clone()
                };
                let expected = (AnswerProgress::None, Some(trouble));
                assert_eq!(of(mailed, false), expected);
            }
        }
        // Another time was answered, or nothing was.
        let nothing = (AnswerProgress::None, None);
        let friday = MeetingTake {
            about: "friday".to_owned(),
            ..held
        };
        assert_eq!(of(friday, false), nothing);
        assert_eq!(of(take(ItemState::Ready, None), false), nothing);
    }

    #[test]
    fn the_card_shows_the_answer_that_was_given_last() {
        let proposed = Some((at(7), at(8)));
        let given = |takes, latest: Option<&MeetingReply>, there| {
            beside(takes, None).given(&key(), latest, there)
        };
        let sent = reply(Accepted);
        // On its way it is the newest of all.
        let on_its_way = || vec![take(ItemState::Ready, Some(Declined))];
        assert_eq!(
            given(on_its_way(), Some(&sent), Some(Accepted)),
            Some((Declined, proposed))
        );
        let refused = MeetingTake {
            is_mail_queued: true,
            ..take(ItemState::Failed, Some(Declined))
        };
        assert_eq!(
            given(vec![refused], None, Some(Accepted)),
            Some((Declined, proposed)),
            "the organiser gets it"
        );
        // Nobody got it.
        let failed = vec![take(ItemState::Failed, Some(Declined))];
        assert_eq!(given(failed, None, Some(Accepted)), Some((Accepted, None)));
        // Then what is in the outbox, then what the calendar has, with the time that was proposed with just that.
        let mut waiting = reply(Tentative);
        waiting.on_its_way = my_mail_model::DraftId::from_raw(5);
        assert_eq!(
            given(Vec::new(), Some(&waiting), Some(Accepted)),
            Some((Tentative, proposed))
        );
        assert_eq!(
            given(Vec::new(), Some(&sent), Some(Accepted)),
            Some((Accepted, proposed))
        );
        assert_eq!(
            given(Vec::new(), Some(&sent), Some(Declined)),
            Some((Declined, None)),
            "it was changed in the calendar"
        );
        assert_eq!(
            given(Vec::new(), Some(&sent), None),
            Some((Accepted, proposed))
        );
        assert_eq!(given(Vec::new(), None, None), None);
    }

    #[test]
    fn a_button_says_how_it_does() {
        let shown = |takes: Vec<MeetingTake>, pressed: Option<Pressed>| {
            let shown = Side::without().shown(&takes, &key(), pressed.as_ref());
            (shown.progress, shown.can_undo)
        };
        let not_saved = || CalendarProgress::Failed(Problem::not_saved());
        for (state, progress) in [
            (ItemState::Held, CalendarProgress::Waiting),
            (ItemState::Ready, CalendarProgress::Waiting),
            (ItemState::Asked, CalendarProgress::Saving),
            (ItemState::Question, not_saved()),
            (ItemState::Failed, not_saved()),
        ] {
            let taken = take(state, None);
            assert_eq!(shown(vec![taken], None), (progress, false));
        }
        for (pressed, progress) in [
            (Pressed::Asks, CalendarProgress::Saving),
            (Pressed::Stored, CalendarProgress::None),
            (Pressed::Failed(Problem::not_saved()), not_saved()),
        ] {
            assert_eq!(shown(Vec::new(), Some(pressed)), (progress, false));
        }
        // What nobody pressed for says nothing, and can't be undone; an answer can.
        let held = |is_by_itself, answer| MeetingTake {
            due_at: Some(at(5000)),
            is_by_itself,
            ..take(ItemState::Held, answer)
        };
        let none = CalendarProgress::None;
        assert_eq!(shown(vec![held(true, None)], None), (none.clone(), false));
        assert_eq!(shown(vec![held(false, Some(Accepted))], None), (none, true));
        let waiting = (CalendarProgress::Waiting, true);
        assert_eq!(shown(vec![held(false, None)], None), waiting);
    }
}
