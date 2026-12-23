//! Sending an answer to an invitation, and finding out whether one arrived.

use std::time::Duration;

use my_mail_graph::{EventId, GraphClient, GraphError, MeetingAnswer, MeetingReply, TimeSpan};
use my_mail_model::Timestamp;
use my_mail_store::{InvitationAnswer, PendingAnswer, Store, StoreError};

use super::meeting::answer_of;
use super::view::Problem;
use crate::mail::Mailbox;

/// How often the calendar is asked whether an answer arrived.
const QUESTIONS: u32 = 3;

/// What became of an answer.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// The server has it.
    Sent,
    /// Nothing was sent (or nothing more is known than before): try again when that can help.
    Later(Problem),
    /// It is not known whether it arrived.
    Unknown,
    /// It was refused.
    Refused(Problem),
    /// The meeting is no longer there to be answered.
    NoMeeting,
}

/// Sends `pending`, or finds out whether it was sent when an earlier attempt left that open.
///
/// An answer that mails the organiser is never simply sent twice: that it is about to be sent is on
/// the disk before it is, so also a crash in between ends in the question to the calendar.
pub(super) async fn send<M: Mailbox>(
    client: GraphClient<M>,
    store: Store,
    mut pending: PendingAnswer,
    between: Duration,
) -> Outcome {
    let Some(event) = EventId::from_stored(pending.event.as_str()) else {
        return Outcome::NoMeeting;
    };
    if pending.asked_at.is_some() {
        return confirm(&client, &event, &pending, between).await;
    }
    let now = match client.event(&event).await {
        Ok(Some(now)) if !now.is_cancelled => now,
        Ok(_) => return Outcome::NoMeeting,
        Err(error) => return failed(&error),
    };
    if let Some((start, _)) = pending.propose {
        // Both may have changed while it waited for a connection.
        if !now.asks.allows_proposals {
            return Outcome::Refused(Problem::no_proposals());
        }
        if start <= Timestamp::now() {
            return Outcome::Refused(Problem::proposal_passed());
        }
    }
    let plain = pending.propose.is_none() && pending.comment.is_empty();
    if plain && answer_of(now.response) == Some(pending.answer) {
        return Outcome::Sent;
    }
    pending.asked_at = Some(Timestamp::now());
    if let Err(error) = store.put_answer(pending.clone()).await {
        return kept(&error);
    }
    let propose = pending
        .propose
        .and_then(|(start, end)| TimeSpan::new(start, end));
    let answer = MeetingAnswer {
        reply: match pending.answer {
            InvitationAnswer::Accepted => MeetingReply::Accept,
            InvitationAnswer::Tentative => MeetingReply::Tentative { propose },
            InvitationAnswer::Declined => MeetingReply::Decline { propose },
        },
        comment: pending.comment.clone(),
        tell_organizer: now.asks.response_requested,
    };
    let error = match client.answer_meeting(&event, &answer).await {
        Ok(()) => return Outcome::Sent,
        Err(GraphError::OutcomeUnknown(_)) => {
            return confirm(&client, &event, &pending, between).await;
        }
        Err(error) => error,
    };
    // It certainly did not arrive, so it may be sent again.
    pending.asked_at = None;
    if let Err(error) = store.put_answer(pending).await {
        return kept(&error);
    }
    failed(&error)
}

fn kept(error: &StoreError) -> Outcome {
    match error {
        StoreError::NotFound { .. } => Outcome::NoMeeting,
        error => Outcome::Refused(Problem::from_store(error)),
    }
}

fn failed(error: &GraphError) -> Outcome {
    let problem = Problem::from_graph(error);
    match problem.reason {
        super::ProblemReason::NotFound => Outcome::NoMeeting,
        // Signed in again, or the keyring unlocked, it goes out.
        super::ProblemReason::SignInAgain | super::ProblemReason::KeyringLocked => {
            Outcome::Later(problem)
        }
        _ if problem.passes() => Outcome::Later(problem),
        _ => Outcome::Refused(problem),
    }
}

/// Asks the calendar whether the answer arrived, a few times: it takes a moment to show there.
async fn confirm<M: Mailbox>(
    client: &GraphClient<M>,
    event: &EventId,
    pending: &PendingAnswer,
    between: Duration,
) -> Outcome {
    // The same answer as before proves nothing about its comment or its proposal.
    let tells = pending.before != Some(pending.answer);
    for question in 0..QUESTIONS {
        if question > 0 {
            tokio::time::sleep(between * question).await;
        }
        match client.event(event).await {
            Ok(Some(now)) if answer_of(now.response) == Some(pending.answer) => {
                return if tells {
                    Outcome::Sent
                } else {
                    Outcome::Unknown
                };
            }
            Ok(Some(_)) => {}
            // Exchange takes a declined meeting out of the calendar.
            Ok(None) if pending.answer == InvitationAnswer::Declined => return Outcome::Sent,
            Ok(None) => return Outcome::NoMeeting,
            Err(error) => match failed(&error) {
                Outcome::Refused(_) => return Outcome::Unknown,
                outcome => return outcome,
            },
        }
    }
    Outcome::Unknown
}
