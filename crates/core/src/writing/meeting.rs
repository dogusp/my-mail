//! Mails about meetings that nobody writes in a window (`docs/ARCHITECTURE.md` §9.2, "Mails about meetings"): the user's answer to an
//! invitation, and what an organiser tells the guests.
//!
//! - **An order** is such a mail in the outbox from the moment it exists. It goes the way of every parcel: the time to undo, the sealed
//!   bytes, the mark, the looking in Sent. So it is never sent twice, and never blindly again.
//! - **What was agreed to** is all of it, the text for the calendars too: its hash is stored beside it, and an order that does not have
//!   it any more is not sealed.
//! - **Nobody writes it**, so it never gets a window. Drafts does not list it, and the Outbox only when it needs the user.
//! - **Whoever asked for it is told** how it goes ([`OrderNews`]), by its number: the reading hub, for the card of the invitation.

use my_mail_compose::{FailureReason, OutboxItem, Recipient, State, UndoWindow};
use my_mail_ical::Method;
use my_mail_meeting_mail::MeetingMail;
use my_mail_model::{AccountId, ClaimedAddress, DisplayName, DraftId, Subject, Timestamp};
use my_mail_store::{InvitationAnswer, NewMeetingOrder, NewMeetingReply, StoreError};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use super::hub::{Hub, stopped_problem};
use super::parcels::Parcel;
use super::record::{Fields, Thread, write_outbox};
use super::server_draft::new_key;
use super::view::{AboutMeeting, MeetingMailKind, Notice, OutboxState, OutboxTask, WritingEvent};
use crate::calendar;
use crate::mail::Mailbox;
use crate::protection::{Marked, not_agreed};
use crate::reading::{self, Problem};

/// Somebody a mail is from or goes to.
#[derive(Clone, Serialize, Deserialize)]
struct Person {
    name: String,
    address: String,
}

impl Person {
    fn of(person: &Recipient) -> Self {
        Self {
            name: person.name().as_str().to_owned(),
            address: person.address().as_str().to_owned(),
        }
    }

    fn read(&self) -> Option<Recipient> {
        Some(Recipient::new(&self.name, self.address.parse().ok()?))
    }
}

/// [`MeetingMailKind`], as it is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Accepted,
    Tentative,
    Declined,
    Invitation,
    Change,
    Cancellation,
}

impl From<MeetingMailKind> for Kind {
    fn from(kind: MeetingMailKind) -> Self {
        match kind {
            MeetingMailKind::Answer(InvitationAnswer::Accepted) => Self::Accepted,
            MeetingMailKind::Answer(InvitationAnswer::Tentative) => Self::Tentative,
            MeetingMailKind::Answer(InvitationAnswer::Declined) => Self::Declined,
            MeetingMailKind::Invitation => Self::Invitation,
            MeetingMailKind::Change => Self::Change,
            MeetingMailKind::Cancellation => Self::Cancellation,
        }
    }
}

impl From<Kind> for MeetingMailKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Accepted => Self::Answer(InvitationAnswer::Accepted),
            Kind::Tentative => Self::Answer(InvitationAnswer::Tentative),
            Kind::Declined => Self::Answer(InvitationAnswer::Declined),
            Kind::Invitation => Self::Invitation,
            Kind::Change => Self::Change,
            Kind::Cancellation => Self::Cancellation,
        }
    }
}

/// A mail about a meeting, as it is stored.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Order {
    kind: Kind,
    /// The title of the meeting, for what is said of the mail.
    title: String,
    from: Person,
    to: Vec<Person>,
    subject: String,
    text: String,
    method: String,
    calendar: String,
    #[serde(default)]
    thread: Thread,
    /// [`MeetingMail::digest`], in hexadecimal.
    digest: String,
}

impl std::fmt::Debug for Order {
    /// Without anything it says.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Order")
            .field("kind", &self.kind)
            .field("to", &self.to.len())
            .finish_non_exhaustive()
    }
}

fn method_of(name: &str) -> Option<Method> {
    use Method::{Add, Cancel, Counter, DeclineCounter, Publish, Refresh, Reply, Request};
    [
        Publish,
        Request,
        Reply,
        Add,
        Cancel,
        Refresh,
        Counter,
        DeclineCounter,
    ]
    .into_iter()
    .find(|method| method.name() == name)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a text cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

impl Order {
    fn of(mail: &MeetingMail, kind: MeetingMailKind, title: String) -> Option<Self> {
        let mut order = Self {
            kind: kind.into(),
            title,
            from: Person::of(&mail.from),
            to: mail.to.iter().map(Person::of).collect(),
            subject: mail.subject.to_string(),
            text: mail.text.clone(),
            method: mail.method.name().to_owned(),
            calendar: mail.calendar.clone(),
            thread: Thread::from(&mail.thread),
            digest: String::new(),
        };
        // Of what will be read again, which is what goes.
        order.digest = hex(&order.whole()?.digest());
        Some(order)
    }

    pub(super) fn read(stored: &str) -> Option<Self> {
        serde_json::from_str(stored)
            .inspect_err(|error| {
                tracing::error!(line = error.line(), "a mail about a meeting cannot be read");
            })
            .ok()
    }

    /// The mail in it, whatever it was meant to be.
    fn whole(&self) -> Option<MeetingMail> {
        let to: Option<Vec<_>> = self.to.iter().map(Person::read).collect();
        Some(MeetingMail {
            from: self.from.read()?,
            to: to.filter(|to| !to.is_empty())?,
            subject: Subject::new(&self.subject),
            text: self.text.clone(),
            method: method_of(&self.method)?,
            calendar: self.calendar.clone(),
            thread: (&self.thread).into(),
        })
    }

    /// The mail, when it is what the user agreed to.
    pub(super) fn mail(&self) -> Option<MeetingMail> {
        self.whole()
            .filter(|mail| hex(&mail.digest()) == self.digest)
    }

    /// What is said of it.
    pub(super) fn about(&self) -> AboutMeeting {
        AboutMeeting {
            kind: self.kind.into(),
            title: self.title.clone(),
            to: self
                .to
                .iter()
                .map(|person| my_mail_model::Mailbox {
                    name: DisplayName::new(&person.name),
                    address: ClaimedAddress::new(&person.address),
                })
                .collect(),
        }
    }

    /// What the lists of the outbox show of it.
    fn fields(&self) -> Fields {
        let to = self.to.iter().filter_map(Person::read);
        Fields {
            subject: self.subject.clone(),
            to: to.map(|person| person.to_string()).collect(),
            ..Fields::default()
        }
    }
}

/// A mail about a meeting that is to go.
#[derive(Clone)]
pub(crate) struct MeetingLetter {
    /// The account it goes from.
    pub(crate) account: AccountId,
    pub(crate) mail: MeetingMail,
    pub(crate) kind: MeetingMailKind,
    /// The title of the meeting.
    pub(crate) title: String,
    /// The answer it gives, if it is one.
    pub(crate) reply: Option<NewMeetingReply>,
}

impl std::fmt::Debug for MeetingLetter {
    /// Without anything it says.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MeetingLetter")
            .field("kind", &self.kind)
            .field("to", &self.mail.to.len())
            .finish_non_exhaustive()
    }
}

/// `letter` as the store takes it, and how it waits in the outbox; `None` when it could not be read again.
pub(crate) fn order_of(
    letter: MeetingLetter,
    item: &OutboxItem,
    now: Timestamp,
) -> Option<NewMeetingOrder> {
    let MeetingLetter {
        account,
        mail,
        kind,
        title,
        reply,
    } = letter;
    let order = Order::of(&mail, kind, title)?;
    let agreed = my_mail_store::Agreed {
        version: 1,
        account,
        files: Vec::new(),
        protection: my_mail_store::Protection::None,
    };
    Some(NewMeetingOrder {
        account,
        key: new_key(),
        fields: order.fields().write(),
        // Only texts and numbers: this cannot fail, and an empty one is never sealed.
        order: serde_json::to_string(&order).unwrap_or_default(),
        reply,
        state: write_outbox(item, now, agreed).state,
        queued_at: now,
    })
}

/// How an order goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OrderState {
    /// It waits out its time to undo.
    Held {
        /// When that is over.
        until: Timestamp,
    },
    /// It goes by itself, and can still be taken back.
    Waits {
        /// It would be out by now: there is no connection, or the server or the user has to do something first.
        delayed: bool,
    },
    /// It is on its way, or it is being found out whether it was sent.
    Sending,
    /// Nobody knows whether it was sent. The Outbox asks the user.
    Unsure,
    /// It was not sent, and waits for the user.
    Failed(FailureReason),
    /// It is out, or was taken back or thrown away: the store says which.
    Over,
}

/// How an order goes, for whoever asked for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OrderNews {
    pub(crate) draft: DraftId,
    pub(crate) state: OrderState,
}

/// Why mails about a meeting were not put into the outbox. Nothing went then, and nothing will.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotQueued {
    Problem(Problem),
    /// They would go readable to people the user always encrypts to, and the user did not agree to that.
    Marked(Marked),
}

impl From<Problem> for NotQueued {
    fn from(problem: Problem) -> Self {
        Self::Problem(problem)
    }
}

/// What another hub asks for.
#[derive(Debug)]
pub(crate) enum MeetingTask {
    /// The user answered an invitation. An earlier answer to the same meeting that can still be taken back does not go.
    Answer {
        account: AccountId,
        mail: Box<MeetingMail>,
        /// The title of the meeting.
        title: String,
        reply: NewMeetingReply,
        /// Those the user agreed to have it go to readable, though they are marked "Always encrypt".
        agreed: Option<Marked>,
        done: oneshot::Sender<Result<DraftId, NotQueued>>,
    },
    /// Mails about meetings may have been put into the outbox with what a calendar's server said.
    Queued,
    /// These went into the outbox together with a change of the calendar. The user's time to undo was over before that.
    Stored(Vec<DraftId>),
    /// The user has my-mail tell the people the server may not have told: "Send it by mail". They can be taken back, all together, and
    /// then the user is asked again.
    Tell {
        letters: Vec<MeetingLetter>,
        /// The questions that are answered by it ([`Store::queue_for_notices`](my_mail_store::Store::queue_for_notices)).
        notices: Vec<i64>,
        /// As for an answer.
        agreed: Option<Marked>,
        /// Whether they are in the outbox now.
        done: oneshot::Sender<Result<(), NotQueued>>,
    },
    /// The calendar's hub hears here when such mails were sent or taken back.
    Calendar(mpsc::UnboundedSender<calendar::Input>),
}

impl<M> Parcel<M> {
    pub(super) const fn is_order(&self) -> bool {
        self.row.meeting.is_some()
    }

    /// What is said of it. An order that cannot be read has no words, and fails when it is sealed.
    pub(super) fn about_meeting(&self) -> AboutMeeting {
        self.about.clone().unwrap_or_else(|| AboutMeeting {
            kind: MeetingMailKind::Invitation,
            title: String::new(),
            to: Vec::new(),
        })
    }

    fn order_state(&self, offline: bool) -> OrderState {
        let state = self.item.map(|item| item.state());
        match self.outbox_state(offline) {
            Some(OutboxState::Held) if let Some(State::Held { until }) = state => {
                OrderState::Held { until }
            }
            None | Some(OutboxState::CopyMissing) => OrderState::Over,
            Some(OutboxState::Sending | OutboxState::Checking) => OrderState::Sending,
            Some(OutboxState::Unsure | OutboxState::NotSentAgain { .. }) => OrderState::Unsure,
            Some(OutboxState::Failed { reason, .. } | OutboxState::PartlySent { reason, .. }) => {
                OrderState::Failed(reason)
            }
            Some(OutboxState::AlreadySent) => OrderState::Failed(FailureReason::SentElsewhere),
            Some(OutboxState::DeletedElsewhere) => {
                OrderState::Failed(FailureReason::DeletedElsewhere)
            }
            Some(OutboxState::GoneFromServer) => OrderState::Failed(FailureReason::GoneFromServer),
            Some(OutboxState::Offline | OutboxState::SignIn | OutboxState::Later { .. }) => {
                OrderState::Waits { delayed: true }
            }
            Some(OutboxState::Held | OutboxState::Waiting | OutboxState::Files { .. }) => {
                OrderState::Waits { delayed: false }
            }
        }
    }
}

impl<M: Mailbox> Hub<M> {
    pub(super) async fn meeting(&mut self, task: MeetingTask) {
        // Whoever asked may be gone: what was done stays done.
        match task {
            MeetingTask::Answer {
                account,
                mail,
                title,
                reply,
                agreed,
                done,
            } => {
                let letter = MeetingLetter {
                    account,
                    mail: *mail,
                    kind: MeetingMailKind::Answer(reply.answer),
                    title,
                    reply: Some(reply.clone()),
                };
                let queued = self.queue_answer(letter, &reply, agreed.as_ref()).await;
                let _ = done.send(queued);
            }
            MeetingTask::Queued => self.follow_queued().await,
            MeetingTask::Stored(ids) => {
                let item = OutboxItem::new(Timestamp::now(), UndoWindow::Off, false);
                for id in ids {
                    // One that was read from the store meanwhile is on its way as it is: it never begins anew.
                    if !self.parcels.contains_key(&id) {
                        self.follow_order(id, item).await;
                    }
                }
            }
            MeetingTask::Tell {
                letters,
                notices,
                agreed,
                done,
            } => {
                let told = self.tell_people(letters, notices, agreed.as_ref()).await;
                let _ = done.send(told);
                self.tell_calendar();
            }
            MeetingTask::Calendar(hears) => self.calendar = Some(hears),
        }
    }

    /// Follows the mails that are in the outbox and that nobody has told this hub of.
    pub(super) async fn follow_queued(&mut self) {
        if !self.is_restored {
            // All of them are about to be read.
            return;
        }
        let ids = match self.store.meeting_orders().await {
            Ok(ids) => ids,
            Err(error) => {
                tracing::error!(%error, "the mails about meetings cannot be read");
                let again = Instant::now() + self.config.retry_after;
                self.read_again_at.get_or_insert(again);
                return;
            }
        };
        for id in ids {
            if !self.parcels.contains_key(&id) {
                self.prepare_to_withhold().await;
                self.take_on(id).await;
            }
        }
    }

    /// How something the user presses now waits in the outbox.
    async fn begins(&mut self, now: Timestamp) -> OutboxItem {
        self.prepare_to_withhold().await;
        // While my-mail ends it is still taken, as the user pressed it, and nobody can take it back any more.
        let undo = if self.stop_at.is_some() {
            UndoWindow::Off
        } else {
            self.undo_window()
        };
        OutboxItem::new(now, undo, false)
    }

    /// Whether these go readable to somebody the user always encrypts to without having agreed to it: mails about meetings can't be
    /// encrypted.
    async fn agrees(
        &self,
        letters: &[MeetingLetter],
        agreed: Option<&Marked>,
    ) -> Result<(), NotQueued> {
        let people = letters.iter().flat_map(|letter| letter.mail.to.clone());
        let people: Vec<Recipient> = people.collect();
        match not_agreed(self.protects.as_deref(), &people, agreed).await {
            Some(marked) => Err(NotQueued::Marked(marked)),
            None => Ok(()),
        }
    }

    async fn queue_answer(
        &mut self,
        letter: MeetingLetter,
        reply: &NewMeetingReply,
        agreed: Option<&Marked>,
    ) -> Result<DraftId, NotQueued> {
        let account = letter.account;
        if self.own(account).is_none() {
            return Err(Problem::no_account().into());
        }
        self.agrees(std::slice::from_ref(&letter), agreed).await?;
        let now = Timestamp::now();
        let item = self.begins(now).await;
        let before = self.earlier_answer(account, reply).await?;
        let order = order_of(letter, &item, now).ok_or_else(stopped_problem)?;
        if let Some(before) = before {
            // Nothing seals it while the store lets it go.
            self.halt(before).await;
        }
        let queued = match self.store.queue_meeting(order.clone(), before).await {
            // The mark was set after all: that one goes, and this one follows.
            Err(StoreError::MayBeOut { .. }) if before.is_some() => {
                self.store.queue_meeting(order, None).await
            }
            Ok(id) => {
                if let Some(before) = before {
                    self.is_taken_back(before);
                }
                Ok(id)
            }
            failed => failed,
        };
        let id = queued.map_err(|error| {
            tracing::error!(%error, "an answer to an invitation could not be put in the outbox");
            Problem::from_store(&error)
        })?;
        self.follow_order(id, item).await;
        Ok(id)
    }

    /// Puts the mails to people the server may not have told into the outbox, all or none.
    async fn tell_people(
        &mut self,
        letters: Vec<MeetingLetter>,
        notices: Vec<i64>,
        agreed: Option<&Marked>,
    ) -> Result<(), NotQueued> {
        if (letters.iter()).any(|letter| self.own(letter.account).is_none()) {
            return Err(Problem::no_account().into());
        }
        self.agrees(&letters, agreed).await?;
        let now = Timestamp::now();
        let item = self.begins(now).await;
        let orders: Option<Vec<_>> = letters
            .into_iter()
            .map(|letter| order_of(letter, &item, now))
            .collect();
        let orders = orders.ok_or_else(stopped_problem)?;
        let queued = self.store.queue_for_notices(orders, notices).await;
        let queued = queued.map_err(|error| {
            tracing::error!(%error, "mails about a meeting could not be put in the outbox");
            Problem::from_store(&error)
        })?;
        for id in queued {
            self.follow_order(id, item).await;
        }
        Ok(())
    }

    /// The question whether people were told is over, or asked again.
    fn tell_calendar(&self) {
        if let Some(calendar) = &self.calendar {
            // It ends only with the core.
            let _ = calendar.send(calendar::Input::Mailed);
        }
    }

    /// The answer to the same meeting that waits and can still be taken back.
    async fn earlier_answer(
        &self,
        account: AccountId,
        reply: &NewMeetingReply,
    ) -> Result<Option<DraftId>, Problem> {
        let given = self.store.meeting_replies(account, reply.uid.clone()).await;
        let given = given.map_err(|error| Problem::from_store(&error))?;
        let same = given
            .iter()
            .filter(|one| one.occurrence == reply.occurrence);
        Ok(same
            .filter_map(|one| one.on_its_way)
            .find(|id| self.parcels.get(id).is_some_and(Parcel::can_be_taken_back)))
    }

    /// An order was put into the outbox: it is followed from here on. `item` is how it waits there.
    async fn follow_order(&mut self, id: DraftId, item: OutboxItem) {
        self.take_on(id).await;
        let time_to_undo = self.time_to_undo(self.undo_window());
        let retry_after = self.config.retry_after;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            // It is stored, and goes as soon as the drafts can be read.
            self.read_again_at
                .get_or_insert_with(|| Instant::now() + retry_after);
            return;
        };
        parcel.begins_to_wait(item, time_to_undo);
    }

    fn is_taken_back(&mut self, id: DraftId) {
        self.parcels.remove(&id);
        // What was laid at the provider for it goes, too.
        self.giving_back.soon();
    }

    /// Undo: takes an order out of the outbox for good, unless it is on its way, or out.
    pub(super) async fn take_order_back(&mut self, id: DraftId) {
        if let Err(problem) = self.try_to_take_back(id).await {
            self.answer(id, OutboxTask::TakeMeetingBack, Err(problem));
        }
    }

    async fn try_to_take_back(&mut self, id: DraftId) -> Result<(), Problem> {
        let too_late = WritingEvent::Notice(Notice::TooLate { draft: id });
        let can_be = |parcel: &Parcel<M>| parcel.is_order() && parcel.can_be_taken_back();
        if !self.parcels.get(&id).is_some_and(can_be) {
            self.emit(too_late);
            return Ok(());
        }
        // They were one press: all of them or none.
        let beside = self.store.meetings_beside(id).await;
        let Some(mut together) = beside.map_err(|error| Problem::from_store(&error))? else {
            self.emit(too_late);
            return Ok(());
        };
        if !(together.iter()).all(|other| self.parcels.get(other).is_none_or(can_be)) {
            self.emit(too_late);
            return Ok(());
        }
        together.push(id);
        for one in together {
            self.settled(one).await?;
            // Nothing seals it while the store lets it go.
            self.halt(one).await;
        }
        match self.store.take_meeting_back(id).await {
            Ok(taken) => {
                for one in taken {
                    self.is_taken_back(one);
                }
            }
            Err(StoreError::MayBeOut { .. }) => self.emit(too_late),
            Err(error) => {
                // It goes out all the same, which the user has to hear.
                tracing::error!(%error, "a mail about a meeting could not be taken back");
                return Err(Problem::from_store(&error));
            }
        }
        Ok(())
    }

    /// Tells how the orders go, where that changed.
    pub(super) fn tell_orders(&mut self) {
        let offline = self.is_offline();
        let before = std::mem::take(&mut self.told_orders);
        let mut news = Vec::new();
        for (id, parcel) in self.parcels.iter().filter(|(_, one)| one.is_order()) {
            let state = parcel.order_state(offline);
            if before.get(id) != Some(&state) {
                news.push(OrderNews { draft: *id, state });
            }
            self.told_orders.insert(*id, state);
        }
        let gone = before
            .iter()
            .filter(|(id, state)| **state != OrderState::Over && !self.told_orders.contains_key(id))
            .map(|(id, _)| OrderNews {
                draft: *id,
                state: OrderState::Over,
            });
        news.extend(gone);
        for over in news.iter().filter(|news| news.state == OrderState::Over) {
            let draft = over.draft;
            self.emit(WritingEvent::Notice(Notice::MeetingOver { draft }));
        }
        // Also of one that was thrown away and brought back.
        let is_new = |news: &OrderNews| !before.contains_key(&news.draft);
        if (news.iter()).any(|news| news.state == OrderState::Over || is_new(news)) {
            self.tell_calendar();
        }
        if let Some(reading) = &self.reading {
            for news in news {
                // It ends only with the core.
                let _ = reading.send(reading::Input::Order(news));
            }
        }
    }

    /// Says that an order needs the user: nobody knows whether it was sent, or it was not, for `reason`. `false` when `id` is none.
    pub(super) fn tell_of_order(&self, id: DraftId, reason: Option<FailureReason>) -> bool {
        let Some(parcel) = self.parcels.get(&id).filter(|parcel| parcel.is_order()) else {
            return false;
        };
        let about = parcel.about_meeting();
        self.emit(WritingEvent::Notice(match reason {
            Some(reason) => Notice::MeetingFailed {
                draft: id,
                about,
                account: parcel.row.account,
                reason,
            },
            None => Notice::MeetingUnsure { draft: id, about },
        }));
        true
    }
}

#[cfg(test)]
mod tests {
    use my_mail_compose::ThreadHeaders;

    use super::*;

    fn mail() -> MeetingMail {
        let person = |name: &str, address: &str| Recipient::new(name, address.parse().unwrap());
        let id = |text: &str| text.parse().unwrap();
        MeetingMail {
            from: person("Me", "me@example.com"),
            to: vec![person("Priya Raman", "priya@example.org")],
            subject: Subject::new("Accepted: Q1 planning"),
            text: "Me accepted.".to_owned(),
            method: Method::Reply,
            calendar: "BEGIN:VCALENDAR\r\nMETHOD:REPLY\r\nEND:VCALENDAR\r\n".to_owned(),
            thread: ThreadHeaders {
                in_reply_to: Some(id("<a@example.org>")),
                references: vec![id("<b@example.org>"), id("<a@example.org>")],
            },
        }
    }

    fn order() -> Order {
        let kind = MeetingMailKind::Answer(InvitationAnswer::Accepted);
        Order::of(&mail(), kind, "Q1 planning".to_owned()).unwrap()
    }

    #[test]
    fn an_order_reads_back_as_the_mail_it_was_made_of() {
        let stored = serde_json::to_string(&order()).unwrap();
        let read = Order::read(&stored).unwrap();
        assert_eq!(read.mail(), Some(mail()));
        let about = read.about();
        assert_eq!(
            about.kind,
            MeetingMailKind::Answer(InvitationAnswer::Accepted)
        );
        assert_eq!(about.title, "Q1 planning");
        assert_eq!(about.to[0].label(), "Priya Raman");
        let fields = read.fields();
        assert_eq!(fields.subject, "Accepted: Q1 planning");
        assert_eq!(fields.people().len(), 1);
    }

    /// Whatever of it is another one by now: nobody agreed to that.
    #[test]
    fn an_order_that_was_changed_is_no_mail() {
        let changes: [fn(&mut Order); 7] = [
            |order| order.to[0].address = "mallory@example.org".to_owned(),
            |order| order.from.address = "you@example.com".to_owned(),
            |order| order.subject.push('!'),
            |order| order.text.push('!'),
            |order| order.calendar.push(' '),
            |order| order.method = "CANCEL".to_owned(),
            |order| order.thread = Thread::default(),
        ];
        for (number, change) in changes.into_iter().enumerate() {
            let mut order = order();
            change(&mut order);
            assert!(order.mail().is_none(), "{number}");
        }
        let unreadable: [fn(&mut Order); 3] = [
            |order| order.to.clear(),
            |order| order.to[0].address = "nobody".to_owned(),
            |order| order.method = "SHOUT".to_owned(),
        ];
        for change in unreadable {
            let mut order = order();
            change(&mut order);
            assert!(order.whole().is_none());
        }
        for text in ["", "{}", "null", "{\"kind\":\"else\"}"] {
            assert!(Order::read(text).is_none(), "{text}");
        }
    }

    #[test]
    fn what_a_mail_is_reads_back() {
        for kind in [
            MeetingMailKind::Answer(InvitationAnswer::Accepted),
            MeetingMailKind::Answer(InvitationAnswer::Tentative),
            MeetingMailKind::Answer(InvitationAnswer::Declined),
            MeetingMailKind::Invitation,
            MeetingMailKind::Change,
            MeetingMailKind::Cancellation,
        ] {
            assert_eq!(MeetingMailKind::from(Kind::from(kind)), kind);
        }
    }

    #[test]
    fn every_method_is_known_by_its_name() {
        for method in [
            Method::Publish,
            Method::Request,
            Method::Reply,
            Method::Add,
            Method::Cancel,
            Method::Refresh,
            Method::Counter,
            Method::DeclineCounter,
        ] {
            assert_eq!(method_of(method.name()), Some(method));
        }
        assert_eq!(method_of("reply"), None, "we write it in capitals");
    }

    /// It names people and what they meet for.
    #[test]
    fn nothing_of_a_mail_is_in_a_log() {
        let shown = format!("{:?}", order());
        for word in ["Q1", "example", "Priya", "BEGIN"] {
            assert!(!shown.contains(word), "{shown}");
        }
    }
}
