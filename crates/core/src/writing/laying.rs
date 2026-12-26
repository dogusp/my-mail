//! Handing over a sealed mail to Gmail, once: it is laid into a draft there, and that draft is sent by its number
//! ([`my_mail_provider::gmail_post`]).
//!
//! What came of it is one of the same three things as at an outgoing server ([`Handed`]).
//!
//! - **What lies there is written down before it is asked for, and after** ([`Notes::lies`]), so that nothing of ours stays at Gmail
//!   that nobody here knows of.
//! - **The same draft goes at most once.** So as long as it is there, sending a mail again sends that draft, and nobody gets it twice.
//!   Another draft takes its place only when somebody else changed it, or when it is gone and the user said that the mail may arrive twice.
//! - A draft that is gone may have been sent from another device: nobody knows, and it is never made anew by itself.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};

use my_mail_model::ServerId;
use my_mail_provider::gmail_post::{
    AtGmail, GmailDelivery, GmailLetter, GmailLook, GmailPost, GmailPostError,
};
use my_mail_provider::post::MarkError;
use my_mail_store::{ParcelBytes, ParcelRow, Store, StoreError};
use sha2::{Digest, Sha256};

use super::carrier::{Handed, NotHanded};
use super::seal::NotSealed;

/// A sealed mail for Gmail.
pub(super) struct Letter<'a> {
    pub(super) one: &'a ParcelRow,
    /// The conversation it answers in.
    pub(super) thread: Option<ServerId>,
    /// The user was told that it may arrive twice, and wants it to go again.
    pub(super) may_go_twice: bool,
}

/// How it is written down where the mail stands at Gmail.
pub(super) trait Notes {
    /// This lies there now, or is asked for next.
    async fn lies(&self, remote: String) -> Result<(), MarkError>;

    /// From now on nobody can know whether the mail is out. Asked once at most.
    async fn mark(&self, remote: String) -> Result<(), MarkError>;
}

/// What came of handing it over.
#[derive(Debug)]
pub(super) struct Laid {
    pub(super) handed: Handed,
    /// Somebody else changed the draft it was in. That one stays in Drafts, and the mail went into another.
    pub(super) is_other_kept: bool,
    /// What went, where another device could change it in the moment before.
    pub(super) went: Option<Box<Went>>,
}

/// A mail Gmail has just sent.
#[derive(Debug)]
pub(super) struct Went {
    post: GmailPost,
    letter: GmailLetter,
    at: AtGmail,
    sent: ServerId,
}

impl Went {
    /// Whether it is another one than was laid down.
    pub(super) async fn otherwise(self) -> bool {
        let Self {
            post,
            letter,
            at,
            sent,
        } = self;
        post.went_otherwise(&letter, &at, &sent).await
    }
}

/// Hands `letter` over, to all or to nobody. When `stop` completes it ends at once with what is true.
pub(super) async fn hand_over(
    store: &Store,
    post: &GmailPost,
    letter: Letter<'_>,
    notes: &impl Notes,
    stop: impl Future<Output = ()>,
) -> Laid {
    let mut stop = std::pin::pin!(stop);
    let is_other_kept = AtomicBool::new(false);
    let ready = tokio::select! {
        biased;
        () = &mut stop => Err(NotHanded::Stopped),
        ready = lay(store, post, &letter, notes, &is_other_kept) => ready,
    };
    let mut went = None;
    let handed = match ready {
        Ok(Lies::There(at)) => {
            let mark = |at: AtGmail| notes.mark(at.to_text());
            match post.send(&at, mark, stop).await {
                GmailDelivery::Accepted(sent) => {
                    // Read while it is here: as soon as this is known it goes.
                    went = read(store, letter.one).await.ok().map(|letter| {
                        Box::new(Went {
                            post: post.clone(),
                            letter,
                            at,
                            sent,
                        })
                    });
                    Handed::Accepted
                }
                // Sent or deleted elsewhere, right now or since it was laid down.
                GmailDelivery::Unknown | GmailDelivery::NotSent(GmailPostError::Gone) => {
                    Handed::Unknown
                }
                GmailDelivery::NotSent(GmailPostError::Stopped) => Handed::Not(NotHanded::Stopped),
                GmailDelivery::NotSent(error) => Handed::Not(error.into()),
            }
        }
        Ok(Lies::Sent(at)) => match notes.mark(at.to_text()).await {
            Ok(()) => Handed::Accepted,
            Err(error) => Handed::Not(GmailPostError::NotMarked(error).into()),
        },
        Ok(Lies::InDoubt(at)) => match notes.mark(at.to_text()).await {
            Ok(()) => Handed::Unknown,
            Err(error) => Handed::Not(GmailPostError::NotMarked(error).into()),
        },
        Err(error) => Handed::Not(error),
    };
    Laid {
        handed,
        is_other_kept: is_other_kept.into_inner(),
        went,
    }
}

/// Where the mail is before it is sent.
enum Lies {
    /// This is what is to be sent. The draft can be gone.
    There(AtGmail),
    /// An earlier attempt came through, or another device sent it.
    Sent(AtGmail),
    /// Another one could make two of the mail: an earlier attempt had no answer, and its draft is somebody else's by now, which the
    /// request can still send; or an earlier text of the mail was sent from another device.
    InDoubt(AtGmail),
}

/// Sees to it that a draft at Gmail holds the mail.
async fn lay(
    store: &Store,
    post: &GmailPost,
    letter: &Letter<'_>,
    notes: &impl Notes,
    is_other_kept: &AtomicBool,
) -> Result<Lies, NotHanded> {
    let one = letter.one;
    let sealed = read(store, one).await?;
    let so_far = noted(one);
    let note = |at: AtGmail| notes.lies(at.to_text());
    let thread = letter.thread.as_ref();
    let laid = match post.lay(&sealed, thread, so_far.as_ref(), note).await {
        Err(GmailPostError::ChangedElsewhere) => {
            if let Some(so_far) = so_far.filter(AtGmail::was_handed_over)
                && one.may_be_out
                && !letter.may_go_twice
            {
                return Ok(Lies::InDoubt(so_far));
            }
            // As it is there, it is still a draft, so ours was not sent; and it is somebody else's text now.
            tracing::info!("a mail's draft at Gmail was changed elsewhere; it goes in another");
            // Once the new one is noted nothing here knows of the other any more. So the user hears of it, whatever becomes of this
            // attempt.
            let written = async |at: AtGmail| {
                note(at).await?;
                is_other_kept.store(true, Ordering::Relaxed);
                Ok(())
            };
            post.lay(&sealed, thread, None, written).await?
        }
        Err(GmailPostError::Gone) => {
            let Some(so_far) = so_far else {
                return Err(GmailPostError::Gone.into());
            };
            if so_far.draft_id().is_none() {
                // An earlier text of it was sent from another device.
                if !letter.may_go_twice {
                    return Ok(Lies::InDoubt(so_far));
                }
                return Ok(Lies::There(post.lay(&sealed, thread, None, note).await?));
            }
            if !one.may_be_out || !so_far.was_handed_over() {
                return Ok(Lies::There(so_far));
            }
            match post.settle(&sealed, &so_far).await? {
                GmailLook::Sent(_) => return Ok(Lies::Sent(so_far)),
                GmailLook::Unsure if letter.may_go_twice => {
                    post.lay(&sealed, thread, None, note).await?
                }
                GmailLook::Unsure | GmailLook::StillDraft { .. } => {
                    return Ok(Lies::There(so_far));
                }
            }
        }
        Err(GmailPostError::SentElsewhere) => {
            return so_far
                .map(Lies::Sent)
                .ok_or_else(|| GmailPostError::SentElsewhere.into());
        }
        laid => {
            let laid = laid?;
            match so_far {
                // It is the same draft; only its first attempt says since when to look for it.
                Some(so_far) if one.may_be_out && so_far.was_handed_over() => {
                    return Ok(Lies::There(so_far));
                }
                _ => laid,
            }
        }
    };
    notes
        .lies(laid.to_text())
        .await
        .map_err(GmailPostError::NotMarked)?;
    Ok(Lies::There(laid))
}

/// What is known of the draft of a mail at Gmail.
pub(super) fn noted(one: &ParcelRow) -> Option<AtGmail> {
    let at = AtGmail::from_text(one.remote.as_deref()?);
    if at.is_none() {
        tracing::error!("it cannot be read where a mail lies at Gmail");
    }
    at
}

/// The mail as Gmail gets it: with the people in Bcc, whom it reads from the header and takes out for the others.
pub(super) async fn read(store: &Store, one: &ParcelRow) -> Result<GmailLetter, NotHanded> {
    let bytes = one.for_sent.as_ref().unwrap_or(&one.bytes);
    let bytes = whole(store, bytes).await?;
    Ok(GmailLetter::read(bytes, &one.recipients)?)
}

/// The bytes of a mail, once they are proven to be the ones that were sealed.
pub(super) async fn whole(store: &Store, sealed: &ParcelBytes) -> Result<Vec<u8>, NotHanded> {
    let (store, name, sha256) = (store.clone(), sealed.file.clone(), sealed.sha256);
    let read = tokio::task::spawn_blocking(move || {
        let mut bytes = Vec::new();
        let mut file = store.open_draft_file(&name)?;
        std::io::Read::read_to_end(&mut file, &mut bytes).map_err(NotSealed::Disk)?;
        let is_whole = <[u8; 32]>::from(Sha256::digest(&bytes)) == sha256;
        Ok(is_whole.then_some(bytes))
    });
    match read.await {
        Ok(Ok(Some(bytes))) => Ok(bytes),
        Ok(Ok(None)) => {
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
