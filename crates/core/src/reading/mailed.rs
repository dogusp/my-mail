//! Answers to invitations that go out as mails: what the card says of them, and the press that makes one.
//!
//! The writing hub sends them, as parcels that are never sent twice, and tells how they go ([`OrderNews`]). What was answered is what the
//! store says ([`Store::meeting_replies`]), so the card says the same after a restart, and in every mail about the same meeting.
//!
//! Where the calendar takes the answer the mail waits beside the change, and is in the outbox once the calendar has it (`to_calendar.rs`).

use std::sync::Arc;

use my_mail_compose::Recipient;
use my_mail_meeting_mail::{MeetingMailError, stamp};
use my_mail_model::{AccountId, DraftId, EmailAddress, MessageId, Timestamp};
use my_mail_store::{InvitationAnswer, KeptBody, MeetingReply, NewMeetingReply, Store};
use tokio::sync::{mpsc, oneshot};

use super::calendars::Given;
use super::hub::{Card, Hub, Report};
use super::meeting::by_mail::{ByMail, Held, MeetingKey, Reading};
use super::meeting::reply::{self, CannotAnswer, Press};
use super::view::{
    AnswerByMail, AnswerProgress, Invitation, Problem, ReadingCommand, ReadingEvent,
};
use super::{Desktop, log};
use crate::mail::Mailbox;
use crate::protection::Marked;
use crate::writing::{self, MeetingTask, NotQueued, OrderNews, OrderState};

/// What is known of the user's answers to the meeting on a card.
pub(super) struct Mailed {
    account: AccountId,
    key: MeetingKey,
    /// Whom an answer comes from.
    from: Option<EmailAddress>,
    /// For this occurrence, the newest first.
    replies: Vec<MeetingReply>,
}

impl Mailed {
    pub(super) const fn new(account: AccountId, key: MeetingKey) -> Self {
        Self {
            account,
            key,
            from: None,
            replies: Vec::new(),
        }
    }

    /// Whose meeting it is, and which.
    pub(super) fn meeting(&self) -> (AccountId, MeetingKey) {
        (self.account, self.key.clone())
    }

    /// Whether there is a mail with the answer that was given then, or with a later one, sent or not.
    pub(super) fn has_given_since(&self, at: Timestamp) -> bool {
        self.replies.iter().any(|reply| reply.stamped_at >= at)
    }

    /// The last answer to just what the card shows. Another time of the same meeting was not answered with it.
    fn latest(&self) -> Option<&MeetingReply> {
        self.replies
            .iter()
            .find(|reply| reply.about == self.key.about)
    }

    fn has(&self, draft: DraftId) -> bool {
        self.replies
            .iter()
            .any(|reply| reply.on_its_way == Some(draft))
    }

    async fn renew(&mut self, store: &Store) {
        if self.from.is_none() {
            match store.account(self.account).await {
                Ok(account) => self.from = account.map(|account| account.address),
                Err(error) => log(&error, "an account could not be read"),
            }
        }
        match store
            .meeting_replies(self.account, self.key.uid.clone())
            .await
        {
            Ok(mut replies) => {
                replies.retain(|reply| reply.occurrence == self.key.occurrence);
                self.replies = replies;
            }
            Err(error) => log(&error, "the answers to a meeting could not be read"),
        }
    }
}

/// What the user pressed.
#[derive(Clone)]
pub(super) struct Pressed {
    pub(super) answer: InvitationAnswer,
    pub(super) propose: Option<(Timestamp, Timestamp)>,
    pub(super) comment: String,
    /// To whom it may go readable.
    pub(super) agreed: Option<Marked>,
}

impl Pressed {
    /// The answer in a command, and the message with the invitation. `None` for every other command.
    pub(super) fn of(command: ReadingCommand) -> Option<(MessageId, Self)> {
        let (message, answer, propose, comment, agreed) = match command {
            ReadingCommand::AnswerInvitation {
                message,
                answer,
                propose,
                comment,
            } => (message, answer, propose, comment, None),
            ReadingCommand::AnswerReadably {
                message,
                answer,
                propose,
                comment,
                agreed,
            } => (message, answer, propose, comment, Some(agreed)),
            _ => return None,
        };
        let pressed = Self {
            answer,
            propose,
            comment,
            agreed,
        };
        Some((message, pressed))
    }
}

/// Why an answer is not in the outbox.
pub(super) enum NotGiven {
    Problem(Problem),
    /// It would go readable to somebody the user always encrypts to: this is asked about first.
    Asks(Box<Pressed>, Marked),
}

impl<M: Mailbox, D: Desktop> Hub<M, D> {
    /// Tells the cards of mails that were judged a moment ago, with what was answered.
    pub(super) async fn tell_judged(&mut self) {
        for message in std::mem::take(&mut self.judged) {
            self.renew_card(message).await;
            self.tell_card(message);
        }
    }

    async fn renew_card(&mut self, message: MessageId) {
        let card = self.cards.get_mut(&message);
        if let Some(mailed) = card.and_then(|card| card.mailed.as_mut()) {
            mailed.renew(&self.store).await;
        }
        self.renew_takes(message).await;
    }

    /// The card of an invitation that is answered by mail; `None` for any other, and where nobody sends.
    pub(super) fn mailed_card(&self, message: MessageId, card: &Card) -> Option<Invitation> {
        let mailed = card.mailed.as_ref().filter(|_| self.writer.is_some())?;
        let latest = mailed.latest();
        let on_its_way = latest.and_then(|reply| Some((reply.on_its_way?, reply.stamped_at)));
        let calendar = card.calendar.as_ref();
        let into_calendar = calendar.map_or(AnswerProgress::None, |calendar| {
            calendar.answer(&mailed.key, self.is_offline()).0
        });
        // A press that came to nothing is said first: the answer before it stays.
        let (draft, progress) = if self.pressing.contains(&message) {
            (None, AnswerProgress::Sending)
        } else if let Some(ended) = self.ended.get(&message) {
            (None, ended.clone())
        } else if into_calendar != AnswerProgress::None {
            // Its mail goes out after that.
            (None, into_calendar)
        } else if let Some((draft, given_at)) = on_its_way {
            let progress = progress_of(self.orders.get(&draft), given_at);
            (Some(draft), progress)
        } else {
            (None, AnswerProgress::None)
        };
        let by_mail = AnswerByMail {
            to: card.meeting.organiser(),
            from: mailed.from.clone(),
            draft,
        };
        let given = match calendar {
            Some(calendar) => calendar.given(&mailed.key, latest, card.meeting.answer()),
            None => latest.map(|reply| (reply.answer, reply.propose)),
        };
        let availability = card.availability.clone();
        let meeting = &card.meeting;
        let mut invitation = meeting.mailed_card(progress, given, availability, by_mail);
        if let Some(calendar) = calendar {
            calendar.complete(&mut invitation, &mailed.key);
        }
        Some(invitation)
    }

    /// The user answered an invitation that came by mail.
    pub(super) async fn answer_by_mail(&mut self, message: MessageId, pressed: Pressed) {
        let body = self.outer_body_of(message).await;
        let shown = self.cards.get(&message);
        let shown = shown.and_then(|card| Some((card, self.mailed_card(message, card)?)));
        let (Some(body), Some(writer), Some((card, invitation))) = (body, &self.writer, shown)
        else {
            self.tell_card(message);
            return;
        };
        if !invitation.can_answer {
            // Two at a time could arrive in either order.
            self.tell_card(message);
            return;
        }
        // What cannot be proposed is not left out: the answer alone is not what the user gave.
        let refused = pressed.propose.and_then(|(start, end)| {
            let is_none = !invitation.can_propose || pressed.answer == InvitationAnswer::Accepted;
            if is_none || start >= end {
                Some(Problem::no_proposals())
            } else {
                (start <= Timestamp::now()).then(Problem::proposal_passed)
            }
        });
        if let Some(problem) = refused {
            self.ended.insert(message, AnswerProgress::Failed(problem));
            self.tell_card(message);
            return;
        }
        let key = card.mailed.as_ref().map(|mailed| mailed.key.clone());
        let side = card.calendar.as_ref().map(|calendar| &calendar.side);
        let taking = side
            .and_then(|side| side.for_answer(pressed.answer))
            .cloned();
        let calendars = self.calendars.clone();
        // An answer that goes by mail alone takes the place of one that waits for the calendar.
        let waits = card.calendar.as_ref().filter(|calendar| {
            let mut takes = calendar.takes.iter();
            takes.any(|take| take.reply.is_some())
        });
        let is_replaced = waits.is_some();
        let title = card.meeting.title().to_owned();
        let (store, writer, report) = (self.store.clone(), writer.clone(), self.report.clone());
        self.tasks.spawn(async move {
            let given = pressed.clone();
            let queued = async {
                let key = key.ok_or_else(Problem::not_found)?;
                let made = make(&store, (message, &key), body, &title, pressed).await?;
                match (calendars, taking) {
                    // The mail waits there until the calendar has the answer.
                    (Some(calendars), Some(taking)) => calendars.answer(&taking, &key, made).await,
                    (calendars, _) => {
                        let account = made.account;
                        queue(&writer, made).await?;
                        if let Some(calendars) = calendars.filter(|_| is_replaced) {
                            calendars.send(account);
                        }
                        Ok::<_, NotQueued>(())
                    }
                }
            };
            let queued = queued.await;
            let queued = queued.map_err(|error| match error {
                NotQueued::Problem(problem) => NotGiven::Problem(problem),
                NotQueued::Marked(marked) => NotGiven::Asks(Box::new(given), marked),
            });
            let _ = report.send(Report::Mailed(message, queued));
        });
        self.ended.remove(&message);
        self.pressing.insert(message);
        self.tell_card(message);
    }

    /// The answer is in the outbox or on its way into the calendar, or could not be put there.
    pub(super) async fn mailed(&mut self, message: MessageId, queued: Result<(), NotGiven>) {
        self.pressing.remove(&message);
        if let Err(error) = queued {
            match error {
                NotGiven::Problem(problem) => {
                    tracing::warn!(reason = ?problem.reason, "an invitation could not be answered");
                    self.ended.insert(message, AnswerProgress::Failed(problem));
                }
                // The card is as it was before, and the question stands over it.
                NotGiven::Asks(given, marked) => self.emit(ReadingEvent::AnswerAsks {
                    message,
                    answer: given.answer,
                    propose: given.propose,
                    comment: given.comment,
                    marked,
                }),
            }
            self.renew_card(message).await;
            self.tell_card(message);
            return;
        }
        let key = |card: &Card| {
            let mailed = card.mailed.as_ref()?;
            Some((mailed.account, mailed.key.uid.clone()))
        };
        // Another mail about the same meeting may be in view, too.
        let of = self.cards.get(&message).and_then(key);
        let same = self.cards.iter();
        let same = same.filter(|(id, card)| **id == message || (of.is_some() && key(card) == of));
        let same: Vec<MessageId> = same.map(|(id, _)| *id).collect();
        for message in same {
            self.renew_card(message).await;
            self.tell_card(message);
        }
    }

    /// An answer the card knows, and when it was given.
    fn reply_of(
        &self,
        message: MessageId,
        is_it: impl Fn(&MeetingReply) -> bool,
    ) -> Option<(InvitationAnswer, Timestamp)> {
        let mailed = self.cards.get(&message)?.mailed.as_ref()?;
        let reply = mailed.replies.iter().find(|reply| is_it(reply))?;
        Some((reply.answer, reply.stamped_at))
    }

    /// How an answer goes.
    pub(super) async fn order_told(&mut self, news: OrderNews) {
        let OrderNews { draft, state } = news;
        self.orders.insert(draft, state);
        let shown = self.cards.iter().filter(|(_, card)| {
            let mailed = card.mailed.as_ref();
            mailed.is_some_and(|mailed| mailed.has(draft))
        });
        let shown: Vec<MessageId> = shown.map(|(id, _)| *id).collect();
        for message in shown {
            if state == OrderState::Over {
                let given = self.reply_of(message, |reply| reply.on_its_way == Some(draft));
                // It was sent or taken back, which the store knows.
                self.renew_card(message).await;
                let sent = given.and_then(|(_, stamped_at)| {
                    self.reply_of(message, |reply| {
                        reply.on_its_way.is_none() && reply.stamped_at == stamped_at
                    })
                });
                if let Some((answer, _)) = sent {
                    self.emit(ReadingEvent::AnswerSent { message, answer });
                }
            }
            self.tell_card(message);
        }
    }
}

/// How the mail with an answer does, which was given at `given_at`.
fn progress_of(state: Option<&OrderState>, given_at: Timestamp) -> AnswerProgress {
    match state {
        // The writing hub tells of every one soon after the start.
        None => AnswerProgress::Waiting {
            until: given_at,
            delayed: true,
        },
        Some(OrderState::Held { until }) => AnswerProgress::Waiting {
            until: *until,
            delayed: false,
        },
        Some(OrderState::Waits { delayed }) => AnswerProgress::Waiting {
            until: given_at,
            delayed: *delayed,
        },
        Some(OrderState::Sending) => AnswerProgress::Sending,
        Some(OrderState::Unsure) => AnswerProgress::Unknown,
        // Why is said in the Outbox, which has what helps.
        Some(OrderState::Failed(_)) => AnswerProgress::Failed(Problem::not_mailed()),
        // The store has not been told yet that it went.
        Some(OrderState::Over) => AnswerProgress::None,
    }
}

/// Makes the mail with the answer.
async fn make(
    store: &Store,
    (message, shown): (MessageId, &MeetingKey),
    body: Arc<KeptBody>,
    title: &str,
    pressed: Pressed,
) -> Result<Given, Problem> {
    let from_store = |error| Problem::from_store(&error);
    let read = store.message_to_read(message).await.map_err(from_store)?;
    let read = read.ok_or_else(Problem::not_found)?;
    let account = store.account(read.message.account).await;
    let account = account.map_err(from_store)?;
    let account = account.ok_or_else(Problem::no_account)?;
    let replies = store.meeting_replies(account.id, shown.uid.clone()).await;
    let replies = replies.map_err(from_store)?;
    // One that still waits for the calendar goes out before this one, too.
    let takes = store.meeting_takes(account.id, shown.uid.clone()).await;
    let takes = takes.map_err(from_store)?;
    let waiting = takes.iter().filter_map(|take| take.reply.as_ref());
    let given = replies.iter().chain(waiting);
    let last = given
        .filter(|reply| reply.occurrence == shown.occurrence)
        .map(|reply| reply.stamped_at)
        .max();
    let at = given_at(Timestamp::now(), last);
    let from = Recipient::new(account.display_name.as_str(), account.address);
    let reply = NewMeetingReply {
        uid: shown.uid.clone(),
        occurrence: shown.occurrence.clone(),
        about: shown.about.clone(),
        answer: pressed.answer,
        propose: pressed.propose,
        stamped_at: at,
    };
    let (note, agreed) = (pressed.comment.clone(), pressed.agreed);
    let shown = shown.clone();
    let made = tokio::task::spawn_blocking(move || {
        let mail = body.meeting.as_deref().and_then(ByMail::read);
        let mail = mail.ok_or_else(Problem::not_found)?;
        let reading = Reading::of(&read);
        if mail.key(&reading).as_ref() != Some(&shown) {
            // It is another invitation than the one the user saw.
            return Err(Problem::not_found());
        }
        let press = Press {
            answer: pressed.answer,
            propose: pressed.propose,
            note: &pressed.comment,
            at,
        };
        // Nobody knows which other addresses the server lets the account send as, so it answers for them (`SENT-BY`).
        reply::answer(&mail, &reading, Held::NotAsked, &press, (&from, &[])).map_err(|error| {
            tracing::warn!(%error, "no answer to an invitation could be made");
            match error {
                CannotAnswer::Mail(MeetingMailError::TakesNoOtherTime) => Problem::no_proposals(),
                _ => Problem::not_mailed(),
            }
        })
    });
    let mail = made.await.map_err(|error| {
        tracing::error!(%error, "an answer to an invitation could not be made");
        Problem::not_mailed()
    })??;
    Ok(Given {
        account: account.id,
        mail,
        title: title.to_owned(),
        reply,
        note,
        agreed,
    })
}

/// Has the mail put into the outbox.
async fn queue(
    writer: &mpsc::UnboundedSender<writing::Input>,
    given: Given,
) -> Result<(), NotQueued> {
    let (done, queued) = oneshot::channel();
    let task = MeetingTask::Answer {
        account: given.account,
        mail: Box::new(given.mail),
        title: given.title,
        reply: given.reply,
        agreed: given.agreed,
        done,
    };
    // Both fail only when my-mail ends: then nothing was put there.
    writer
        .send(writing::Input::Meeting(task))
        .map_err(|_| Problem::not_mailed())?;
    queued.await.map_err(|_| Problem::not_mailed())??;
    Ok(())
}

/// When an answer is given that follows one of `last`: always later, in whole seconds.
pub(crate) fn given_at(now: Timestamp, last: Option<Timestamp>) -> Timestamp {
    let moment = |at: Timestamp| jiff::Timestamp::from_millisecond(at.unix_millis()).ok();
    let stamped = moment(now).map(|now| stamp(now, last.and_then(moment)));
    stamped.map_or(now, |at| Timestamp::from_unix_millis(at.as_millisecond()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis)
    }

    #[test]
    fn a_later_answer_says_a_later_time() {
        assert_eq!(given_at(at(5_999), None), at(5_000));
        assert_eq!(given_at(at(5_999), Some(at(5_000))), at(6_000));
        assert_eq!(given_at(at(5_999), Some(at(90_000))), at(91_000));
        assert_eq!(given_at(at(90_000), Some(at(5_000))), at(90_000));
    }

    #[test]
    fn what_the_card_says_follows_the_outbox() {
        let waits = |until, delayed| AnswerProgress::Waiting {
            until: at(until),
            delayed,
        };
        let failed = AnswerProgress::Failed(Problem::not_mailed());
        let refused = OrderState::Failed(my_mail_compose::FailureReason::Refused);
        for (state, expected) in [
            (None, waits(1, true)),
            (Some(OrderState::Held { until: at(9) }), waits(9, false)),
            (Some(OrderState::Waits { delayed: false }), waits(1, false)),
            (Some(OrderState::Waits { delayed: true }), waits(1, true)),
            (Some(OrderState::Sending), AnswerProgress::Sending),
            (Some(OrderState::Unsure), AnswerProgress::Unknown),
            (Some(refused), failed),
            (Some(OrderState::Over), AnswerProgress::None),
        ] {
            assert_eq!(progress_of(state.as_ref(), at(1)), expected, "{state:?}");
        }
    }
}
