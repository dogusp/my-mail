//! Handing over a sealed mail to the outgoing server of its account (SMTP), once.
//!
//! What came of it is one of three things ([`Handed`]), and [`Handed::outcome`] says what each means for the mail. The hub
//! writes that down; nothing here does, and nothing here tries again.
//!
//! - **What goes is what was sealed**: the bytes are read whole and compared before the server hears of them.
//! - **The mark comes before the end of the message** ([`my_mail_provider::post::PostConnection::send`]): a mail without one was not sent.
//! - A reason on this side (my-mail ends, the disk refuses the mark) is no try, however often it happens.

use std::future::Future;
use std::time::Duration;

use my_mail_compose::{FailureReason, Outcome, Wait};
use my_mail_graph::GraphError;
use my_mail_model::{AccountId, EmailAddress, Timestamp};
use my_mail_provider::ErrorKind;
use my_mail_provider::gmail_post::GmailPostError;
use my_mail_provider::post::{
    Delivery, Envelope, MarkError, Next, Post, PostError, PostLimits, Refusal, Sealed as Handing,
};
use my_mail_store::{PostTakes, Store, StoreError};

use super::seal::{Look, NotSealed, look};
use super::server_draft::{Remedy, later, remedy};

/// How long is waited before the next attempt, each time longer; the last one again and again.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pauses<'a> {
    /// After an answer that passes.
    pub(super) passing: &'a [Duration],
    /// After a server that ended the conversation before it had the mail.
    pub(super) reached: &'a [Duration],
}

/// A sealed mail as it is stored.
#[derive(Clone)]
pub(super) struct Load {
    /// Whose mail it is.
    pub(super) account: AccountId,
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
    /// The same at Gmail.
    #[error(transparent)]
    Gmail(#[from] GmailPostError),
    /// The same at Microsoft.
    #[error(transparent)]
    Microsoft(#[from] GraphError),
    /// The bytes here are not those that were sealed. The server heard nothing of them.
    #[error("the sealed mail is damaged")]
    Damaged,
    /// They could not be read, which may pass.
    #[error("the sealed mail could not be read")]
    Unread(#[source] NotSealed),
    /// It could not be written down that it goes now.
    #[error("the mark was not written")]
    NotMarked,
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
        let connection = post.connect().await?;
        note_limits(store, load.account, connection.limits()).await;
        Ok((bytes, envelope, connection))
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

/// Keeps what the server says that it takes: the next mail that doesn't fit is told so while it is written.
async fn note_limits(store: &Store, account: AccountId, limits: PostLimits) {
    let said = PostTakes {
        max_size: limits.max_size,
        eight_bit: limits.takes_8bit,
        international: limits.takes_international,
    };
    if let Err(error) = store.note_post_takes(account, said, Timestamp::now()).await {
        tracing::warn!(%error, "what a server takes could not be written down");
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

impl NotHanded {
    /// How the attempt ends. `tries` is how often in a row it was not handed over, and `now` when that was the last time.
    pub(super) fn outcome(&self, tries: usize, now: Timestamp, pauses: Pauses<'_>) -> Outcome {
        let pause = |pauses: &[Duration]| {
            let pause = pauses.get(tries).or(pauses.last());
            super::server_draft::later(now, Some(pause.copied().unwrap_or_default()))
        };
        let next = match self {
            // The next start, or whoever stopped it, says when.
            Self::Stopped => return Outcome::NotMade(Wait::Nothing),
            Self::Unread(_) | Self::NotMarked | Self::Gmail(GmailPostError::NotMarked(_)) => {
                return Outcome::NotMade(Wait::Until(pause(pauses.passing)));
            }
            Self::Damaged => return Outcome::Refused(FailureReason::NotAsAgreed),
            // The disk did not take the mark.
            Self::Post(error) if error.is_not_marked() => {
                return Outcome::NotMade(Wait::Until(pause(pauses.passing)));
            }
            Self::Post(error) => error.next(),
            Self::Microsoft(error) => {
                return match remedy(error) {
                    Remedy::Connection => Outcome::NotAccepted(Wait::Connection),
                    Remedy::SignIn => Outcome::NotAccepted(Wait::SignIn),
                    Remedy::Later(least) => {
                        let asked = later(now, least);
                        let until = pause(pauses.passing).max(asked);
                        Outcome::NotAccepted(Wait::Until(until))
                    }
                    Remedy::Soon(_) => Outcome::NotAccepted(Wait::Until(pause(pauses.passing))),
                    Remedy::None(reason) => Outcome::Refused(reason),
                };
            }
            // A draft that is not what it was is looked at anew by the next attempt.
            Self::Gmail(error) => match error.next().unwrap_or(Next::Later) {
                Next::Later => {
                    let least = error.retry_after().unwrap_or_default();
                    let until = pause(pauses.passing);
                    let asked = super::server_draft::later(now, Some(least));
                    return Outcome::NotAccepted(Wait::Until(until.max(asked)));
                }
                next => next,
            },
        };
        match next {
            Next::Later => Outcome::NotAccepted(Wait::Until(pause(pauses.passing))),
            Next::WhenOnline => Outcome::NotAccepted(Wait::Connection),
            Next::Again => Outcome::NotAccepted(Wait::Reached(pause(pauses.reached))),
            Next::SignIn => Outcome::NotAccepted(Wait::SignIn),
            Next::Never(refusal) => Outcome::Refused(reason(refusal)),
        }
    }

    /// What the server said against the mail, for the user, as it is stored: it names people, and is never logged.
    pub(super) fn said(&self) -> Option<String> {
        #[derive(serde::Serialize)]
        struct Person<'a> {
            address: &'a str,
            said: String,
        }
        #[derive(serde::Serialize)]
        struct Said<'a> {
            #[serde(skip_serializing_if = "Vec::is_empty")]
            people: Vec<Person<'a>>,
            #[serde(skip_serializing_if = "Option::is_none")]
            said: Option<String>,
        }
        let Self::Post(error) = self else {
            return None;
        };
        let people = error.refused_recipients().into_iter().map(|one| Person {
            address: one.address.as_str(),
            said: one.reply.text().for_user().to_owned(),
        });
        let said = Said {
            people: people.collect(),
            said: error.server_text().map(|text| text.for_user().to_owned()),
        };
        let is_empty = said.people.is_empty() && said.said.is_none();
        // Texts alone cannot fail to be written.
        (!is_empty)
            .then(|| serde_json::to_string(&said).ok())
            .flatten()
    }
}

impl Handed {
    /// The same of every end.
    pub(super) fn outcome(&self, tries: usize, now: Timestamp, pauses: Pauses<'_>) -> Outcome {
        match self {
            Self::Accepted => Outcome::Accepted,
            Self::Unknown => Outcome::NoAnswer,
            Self::Not(error) => error.outcome(tries, now, pauses),
        }
    }

    /// The same as [`NotHanded::said`].
    pub(super) fn said(&self) -> Option<String> {
        match self {
            Self::Not(error) => error.said(),
            Self::Accepted | Self::Unknown => None,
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
        // The first cannot be about what is sealed here: a message attached to it that is not plain goes as a file
        // (`crates/mime`), so another sealing would be the same.
        Refusal::EightBit | Refusal::Other => FailureReason::Refused,
    }
}
