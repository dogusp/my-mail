//! Handing over a sealed mail to the outgoing server of its account (SMTP), once.
//!
//! What came of it is one of three things ([`Handed`]), and [`Handed::verdict`] says what each means for the mail. The hub
//! writes that down; nothing here does, and nothing here tries again.
//!
//! - **What goes is what was sealed**: the bytes are read whole and compared before the server hears of them.
//! - **The mark comes before the end of the message** ([`my_mail_provider::post::PostConnection::send`]): a mail without one was not sent.
//! - A reason on this side (my-mail ends, the disk refuses the mark) is no try, however often it happens.

use std::future::Future;
use std::time::Duration;

use my_mail_compose::{FailureReason, Outcome, Wait};
use my_mail_model::{EmailAddress, Timestamp};
use my_mail_provider::ErrorKind;
use my_mail_provider::post::{
    Delivery, Envelope, MarkError, Next, Post, PostError, Refusal, Sealed as Handing,
};
use my_mail_store::{Store, StoreError};

use super::seal::{Look, NotSealed, look};

/// The pauses after a server that ended the conversation before it had the mail; the last one again and again.
const REACHED_PAUSES: [Duration; 6] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_mins(1),
    Duration::from_mins(5),
    Duration::from_mins(15),
    Duration::from_hours(1),
];

/// A sealed mail as it is stored.
#[derive(Clone)]
pub(super) struct Load {
    /// The name of its bytes in the store.
    pub(super) file: String,
    /// What was found when they were written.
    pub(super) look: Look,
    pub(super) sender: EmailAddress,
    pub(super) recipients: Vec<EmailAddress>,
}

impl std::fmt::Debug for Load {
    /// Without who writes to whom.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Load")
            .field("look", &self.look)
            .field("recipients", &self.recipients.len())
            .finish_non_exhaustive()
    }
}

/// Why a mail was not handed over. Nobody gets it.
#[derive(Debug, thiserror::Error)]
pub(super) enum NotHanded {
    /// The way there, or the server.
    #[error(transparent)]
    Post(#[from] PostError),
    /// The bytes here are not those that were sealed. The server heard nothing of them.
    #[error("the sealed mail is damaged")]
    Damaged,
    /// They could not be read, which may pass.
    #[error("the sealed mail could not be read")]
    Unread(#[source] NotSealed),
    /// my-mail ends, or nobody wants it any more.
    #[error("the sending was stopped")]
    Stopped,
}

/// What is known of a mail after it was handed over, or not.
#[must_use]
#[derive(Debug)]
pub(super) enum Handed {
    /// The server has it.
    Accepted,
    /// Nobody gets it, for certain, also when it was marked.
    Not(NotHanded),
    /// Nobody knows.
    Unknown,
}

/// Hands over `load`, to all or to nobody. `mark` writes down that nobody can know from now on; when `stop` completes it ends
/// at once with what is true.
pub(super) async fn hand_over<F>(
    store: &Store,
    post: &Post,
    load: &Load,
    mark: impl FnOnce() -> F,
    stop: impl Future<Output = ()>,
) -> Handed
where
    F: Future<Output = Result<(), MarkError>>,
{
    let mut stop = std::pin::pin!(stop);
    let ready = async {
        let bytes = whole(store, load).await?;
        // The addresses were tried when it was sealed, so what is stored is not what was written.
        let envelope =
            Envelope::new(&load.sender, &load.recipients).map_err(|_| NotHanded::Damaged)?;
        Ok((bytes, envelope, post.connect().await?))
    };
    let ready = tokio::select! {
        biased;
        () = &mut stop => Err(NotHanded::Stopped),
        ready = ready => ready,
    };
    let (source, envelope, mut connection) = match ready {
        Ok(ready) => ready,
        Err(error) => return Handed::Not(error),
    };
    let handing = Handing {
        envelope: &envelope,
        facts: load.look.facts,
        source,
    };
    let delivery = connection.send(handing, mark, stop).await;
    // What came is known, and nothing about it waits for the goodbye.
    tokio::spawn(connection.quit());
    match delivery {
        Delivery::Accepted => Handed::Accepted,
        Delivery::NotSent(error) if error.kind() == ErrorKind::Cancelled => {
            Handed::Not(NotHanded::Stopped)
        }
        Delivery::NotSent(error) => Handed::Not(error.into()),
        Delivery::Unknown => Handed::Unknown,
    }
}

/// The bytes of a mail, once they are proven to be the ones that were sealed.
async fn whole(store: &Store, load: &Load) -> Result<tokio::fs::File, NotHanded> {
    let (store, name, sealed) = (store.clone(), load.file.clone(), load.look);
    let read = tokio::task::spawn_blocking(move || {
        let there = look(store.open_draft_file(&name)?)?;
        // Opened anew: it is read from the beginning.
        Ok((there, store.open_draft_file(&name)?))
    });
    match read.await {
        Ok(Ok((there, file))) if there == sealed => Ok(tokio::fs::File::from_std(file)),
        Ok(Ok(_) | Err(NotSealed::Fault(_))) => {
            tracing::error!("a sealed mail is not what was sealed; it does not go");
            Err(NotHanded::Damaged)
        }
        Ok(Err(NotSealed::Store(StoreError::Io { source, .. })))
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            tracing::error!("a sealed mail is gone; it does not go");
            Err(NotHanded::Damaged)
        }
        Ok(Err(error)) => Err(NotHanded::Unread(error)),
        Err(_) => Err(NotHanded::Stopped),
    }
}

/// What a mail that was not handed over waits for or needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    /// The attempt ends like this.
    Ends(Outcome),
    /// Its bytes are of no use for this server, but the mail can be sealed in another form: a message attached to it goes as a
    /// file. The attempt is not counted, since the server was not asked for this mail.
    Anew,
}

impl NotHanded {
    /// What is done. `tries` is how often in a row it was not handed over, `now` when that was the last time, and `pauses` are those
    /// after an answer that passes.
    pub(super) fn verdict(&self, tries: usize, now: Timestamp, pauses: &[Duration]) -> Verdict {
        let pause = |pauses: &[Duration]| {
            let pause = pauses.get(tries).or(pauses.last());
            super::server_draft::later(now, Some(pause.copied().unwrap_or_default()))
        };
        let next = match self {
            // The next start, or whoever stopped it, says when.
            Self::Stopped => return Verdict::Ends(Outcome::NotMade(Wait::Nothing)),
            Self::Unread(_) => return Verdict::Ends(Outcome::NotMade(Wait::Until(pause(pauses)))),
            Self::Damaged => {
                return Verdict::Ends(Outcome::Refused(FailureReason::NotAsAgreed));
            }
            // The disk did not take the mark.
            Self::Post(error) if error.is_not_marked() => {
                return Verdict::Ends(Outcome::NotMade(Wait::Until(pause(pauses))));
            }
            Self::Post(error) => error.next(),
        };
        Verdict::Ends(match next {
            Next::Later => Outcome::NotAccepted(Wait::Until(pause(pauses))),
            Next::WhenOnline => Outcome::NotAccepted(Wait::Connection),
            Next::Again => Outcome::NotAccepted(Wait::Reached(pause(&REACHED_PAUSES))),
            Next::SignIn => Outcome::NotAccepted(Wait::SignIn),
            Next::Never(Refusal::EightBit) => return Verdict::Anew,
            Next::Never(refusal) => Outcome::Refused(reason(refusal)),
        })
    }
}

impl Handed {
    /// The same of every end.
    pub(super) fn verdict(&self, tries: usize, now: Timestamp, pauses: &[Duration]) -> Verdict {
        match self {
            Self::Accepted => Verdict::Ends(Outcome::Accepted),
            Self::Unknown => Verdict::Ends(Outcome::NoAnswer),
            Self::Not(error) => error.verdict(tries, now, pauses),
        }
    }
}

/// The user's word for what stands against a mail.
const fn reason(refusal: Refusal) -> FailureReason {
    match refusal {
        Refusal::Recipients => FailureReason::RecipientRefused,
        Refusal::Sender => FailureReason::FromRefused,
        Refusal::Account => FailureReason::SendingNotAllowed,
        Refusal::TooLarge => FailureReason::TooLarge,
        Refusal::International => FailureReason::InternationalAddress,
        Refusal::TooSlow => FailureReason::TriedTooOften,
        Refusal::Damaged => FailureReason::NotAsAgreed,
        // The first is sealed anew before anybody is told.
        Refusal::EightBit | Refusal::Other => FailureReason::Refused,
    }
}
