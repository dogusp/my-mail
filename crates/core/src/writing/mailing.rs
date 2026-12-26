//! Handing over a sealed mail to Microsoft, once: the whole message is laid into Drafts just as it was sealed, and is sent from there by
//! its number. Microsoft's own drafts are written by its server, so nothing that is signed or encrypted could go that way.
//!
//! - **It is noted before the message is laid there**, with its `Message-ID`, and after, with its number ([`Notes::lies`]): after a lost
//!   answer it is looked for and not laid there twice.
//! - **The same draft goes at most once**: it keeps its number when it is sent, and stops being a draft. So whether an attempt came
//!   through can be asked, and as long as it is a draft it goes again.
//! - One that is gone may have been sent or deleted elsewhere: nobody knows, and it is made anew only when the user said so.
//! - What lies there can be read by nobody but its writer when it is encrypted. It is taken away when it is not to go any more.
//!
//! An encrypted draft lies there the same way ([`super::versions`]), and is looked at with [`AtMicrosoft::look`].

use std::future::Future;
use std::time::Duration;

use my_mail_compose::Fragment;
use my_mail_graph::{
    Attachment, AttachmentId, BodyContent, CHECK_HOLDS, GraphClient, GraphError, MessageBody,
    MessageId, MessageRecord, SendState,
};
use my_mail_model::{AccountId, InternetId, Timestamp, address_key};
use my_mail_provider::Client;
use my_mail_store::{ParcelRow, Store};
use sha2::{Digest as _, Sha256};
use tokio::time::Instant;

use super::carrier::{Handed, NotHanded};
use super::laying::{Laid, Letter, Notes, whole};
use super::own_draft;
use super::record::seen;
use super::server_draft::{Trouble, is_in_bin};
use crate::mail::Mailbox;
use crate::protection::Coming;

/// Before the number is known.
const ASKED: &str = "microsoft:asked:";
/// Before the number.
const LIES: &str = "microsoft:lies:";

/// What is asked of Microsoft for it.
pub(super) trait AtMicrosoft: Send + Sync {
    /// Lays the message into Drafts.
    fn lay(&self, message: Vec<u8>) -> Coming<'_, Result<MessageId, GraphError>>;
    /// The message with this `Message-ID`.
    fn find(&self, internet_id: String) -> Coming<'_, Result<Option<MessageId>, GraphError>>;
    /// Whether it is still a draft.
    fn state<'a>(&'a self, id: &'a MessageId) -> Coming<'a, Result<SendState, GraphError>>;
    /// Sends it, once or not at all.
    fn send<'a>(&'a self, id: &'a MessageId) -> Coming<'a, Result<(), GraphError>>;
    /// Deletes it for good.
    fn erase<'a>(&'a self, id: &'a MessageId) -> Coming<'a, Result<(), GraphError>>;
    /// How it stands, for a draft of `account`.
    fn look<'a>(
        &'a self,
        store: &'a Store,
        account: AccountId,
        id: &'a MessageId,
    ) -> Coming<'a, Result<Looks, Trouble>>;
    /// All of it, as the server writes it down.
    fn whole<'a>(&'a self, id: &'a MessageId) -> Coming<'a, Result<Vec<u8>, Trouble>>;
}

/// How a message stands that was laid into Drafts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Looks {
    Draft(Seen),
    /// It is none any more: it was sent.
    Sent,
    Gone,
}

/// A draft as it was seen there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Seen {
    /// The sum of what the server says of it. A new date alone, or a flag, changes nothing of it.
    pub(super) sum: String,
    /// The same of whom it is to and how many files it has, which the server puts in no other words.
    pub(super) frame: String,
    /// Somebody can read something in it. In what we lay there encrypted nobody can.
    pub(super) has_text: bool,
    pub(super) changed_at: Option<Timestamp>,
    pub(super) files: Vec<AttachmentId>,
    pub(super) is_deleted: bool,
}

fn sum_of(record: &MessageRecord, body: &MessageBody, files: &[Attachment]) -> String {
    let mut all = Sha256::new();
    all.update(seen(record, body));
    for file in files {
        for part in [file.file_name().as_str(), &file.media_type] {
            all.update((part.len() as u64).to_le_bytes());
            all.update(part);
        }
        all.update(file.size.to_le_bytes());
    }
    hex(all)
}

fn frame_of(record: &MessageRecord, body: &MessageBody, files: &[Attachment]) -> String {
    let mut all = Sha256::new();
    for (field, people) in [("to", &record.to), ("cc", &record.cc), ("bcc", &body.bcc)] {
        let addresses = people.iter().map(|one| address_key(&one.address));
        let mut addresses: Vec<String> = addresses.collect();
        addresses.sort_unstable();
        all.update(field);
        for one in addresses {
            all.update((one.len() as u64).to_le_bytes());
            all.update(one);
        }
    }
    all.update((files.len() as u64).to_le_bytes());
    hex(all)
}

fn hex(sum: Sha256) -> String {
    use std::fmt::Write as _;

    let sum = sum.finalize();
    sum.iter().fold(String::new(), |mut text, byte| {
        // A text takes whatever is written to it.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn has_text(body: &MessageBody) -> bool {
    match &body.content {
        BodyContent::Text(text) => !text.trim().is_empty(),
        BodyContent::Html(html) => {
            !html.trim().is_empty() && !Fragment::from_mail(html).fragment.text().trim().is_empty()
        }
    }
}

impl<M: Mailbox> AtMicrosoft for GraphClient<M> {
    fn lay(&self, message: Vec<u8>) -> Coming<'_, Result<MessageId, GraphError>> {
        Box::pin(async move { self.create_whole(&message).await })
    }

    fn find(&self, internet_id: String) -> Coming<'_, Result<Option<MessageId>, GraphError>> {
        Box::pin(async move { self.find_whole(&internet_id).await })
    }

    fn state<'a>(&'a self, id: &'a MessageId) -> Coming<'a, Result<SendState, GraphError>> {
        Box::pin(self.send_state(id))
    }

    fn send<'a>(&'a self, id: &'a MessageId) -> Coming<'a, Result<(), GraphError>> {
        Box::pin(self.send_draft(id, Instant::now() + CHECK_HOLDS))
    }

    fn erase<'a>(&'a self, id: &'a MessageId) -> Coming<'a, Result<(), GraphError>> {
        Box::pin(self.erase_draft(id))
    }

    fn look<'a>(
        &'a self,
        store: &'a Store,
        account: AccountId,
        id: &'a MessageId,
    ) -> Coming<'a, Result<Looks, Trouble>> {
        Box::pin(async move {
            let both = tokio::try_join!(self.whole_message(id), self.attachments(id));
            let (record, body, files) = match both {
                Ok((Some((record, body)), files)) => (record, body, files),
                Ok((None, _)) | Err(GraphError::NotFound(_)) => return Ok(Looks::Gone),
                Err(error) => return Err(error.into()),
            };
            if !record.is_draft {
                return Ok(Looks::Sent);
            }
            Ok(Looks::Draft(Seen {
                sum: sum_of(&record, &body, &files),
                frame: frame_of(&record, &body, &files),
                has_text: has_text(&body),
                changed_at: record.modified_at,
                is_deleted: match &record.folder_id {
                    Some(folder) => is_in_bin(store, self, account, folder).await?,
                    None => false,
                },
                files: files.into_iter().map(|file| file.id).collect(),
            }))
        })
    }

    fn whole<'a>(&'a self, id: &'a MessageId) -> Coming<'a, Result<Vec<u8>, Trouble>> {
        Box::pin(async move {
            let gone = || GraphError::InvalidInput("the message's id is none");
            let id = id.as_str().parse().map_err(|_| gone())?;
            own_draft::source(&Client::Graph(self.clone()), &id).await
        })
    }
}

/// The number of the draft a mail was laid into.
pub(super) fn noted(one: &ParcelRow) -> Option<MessageId> {
    MessageId::from_stored(one.remote.as_deref()?.strip_prefix(LIES)?)
}

/// How often and after how long it is looked whether a sending without an answer came through, before that is left to later looks.
const LOOKS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];

/// Hands `letter` over, to all or to nobody. When `stop` completes before the mark it ends at once.
pub(super) async fn hand_over(
    store: &Store,
    post: &dyn AtMicrosoft,
    letter: Letter<'_>,
    notes: &impl Notes,
    stop: impl Future<Output = ()>,
) -> Laid {
    let mut stop = std::pin::pin!(stop);
    let ready = tokio::select! {
        biased;
        () = &mut stop => Err(NotHanded::Stopped),
        ready = lie(store, post, &letter, notes) => ready,
    };
    let handed = match ready {
        Ok(Lies::There(id)) => {
            // Whoever stops it before this is written stops it; after it the answer is waited for.
            let marked = tokio::select! {
                biased;
                () = &mut stop => return laid(Handed::Not(NotHanded::Stopped)),
                marked = notes.mark(format!("{LIES}{}", id.as_str())) => marked,
            };
            match marked {
                Ok(()) => send(post, &id).await,
                Err(_) => Handed::Not(NotHanded::NotMarked),
            }
        }
        Ok(Lies::Sent(id)) => ended(notes, &id, Handed::Accepted).await,
        Ok(Lies::InDoubt(id)) => ended(notes, &id, Handed::Unknown).await,
        Err(error) => Handed::Not(error),
    };
    laid(handed)
}

const fn laid(handed: Handed) -> Laid {
    Laid {
        handed,
        is_other_kept: false,
        went: None,
    }
}

async fn ended(notes: &impl Notes, id: &MessageId, handed: Handed) -> Handed {
    match notes.mark(format!("{LIES}{}", id.as_str())).await {
        Ok(()) => handed,
        Err(_) => Handed::Not(NotHanded::NotMarked),
    }
}

async fn send(post: &dyn AtMicrosoft, id: &MessageId) -> Handed {
    match post.send(id).await {
        Ok(()) => Handed::Accepted,
        Err(GraphError::OutcomeUnknown(error)) => {
            tracing::warn!(%error, "it is not known whether a mail was sent");
            for pause in LOOKS {
                tokio::time::sleep(pause).await;
                if matches!(post.state(id).await, Ok(SendState::Sent)) {
                    return Handed::Accepted;
                }
            }
            Handed::Unknown
        }
        Err(error) => Handed::Not(error.into()),
    }
}

enum Lies {
    /// It is a draft there.
    There(MessageId),
    /// An earlier attempt came through, or another device sent it.
    Sent(MessageId),
    /// An earlier attempt had no answer, and it is gone.
    InDoubt(MessageId),
}

/// Sees to it that the mail lies in Drafts, just as it was sealed.
async fn lie(
    store: &Store,
    post: &dyn AtMicrosoft,
    letter: &Letter<'_>,
    notes: &impl Notes,
) -> Result<Lies, NotHanded> {
    let one = letter.one;
    let mut there = noted(one);
    let was_asked = one
        .remote
        .as_deref()
        .is_some_and(|at| at.starts_with(ASKED));
    if there.is_none() && was_asked {
        there = post.find(one.internet_id.as_str().to_owned()).await?;
    }
    if let Some(id) = there {
        match post.state(&id).await? {
            SendState::StillDraft => {
                note(notes, format!("{LIES}{}", id.as_str())).await?;
                return Ok(Lies::There(id));
            }
            SendState::Sent => return Ok(Lies::Sent(id)),
            SendState::Gone if one.may_be_out && !letter.may_go_twice => {
                return Ok(Lies::InDoubt(id));
            }
            SendState::Gone => {}
        }
    }
    let bytes = whole(store, one.for_sent.as_ref().unwrap_or(&one.bytes)).await?;
    note(notes, format!("{ASKED}{}", one.internet_id.as_str())).await?;
    let id = post.lay(bytes).await?;
    note(notes, format!("{LIES}{}", id.as_str())).await?;
    Ok(Lies::There(id))
}

async fn note(notes: &impl Notes, remote: String) -> Result<(), NotHanded> {
    notes.lies(remote).await.map_err(|_| NotHanded::NotMarked)
}

/// Takes away what was laid there and is not to go any more. One that was sent meanwhile stays.
pub(super) async fn take_back(post: &dyn AtMicrosoft, remote: &str) -> Result<(), GraphError> {
    let id = if let Some(asked) = remote.strip_prefix(ASKED) {
        let Some(asked) = InternetId::new(asked) else {
            return Ok(());
        };
        post.find(asked.as_str().to_owned()).await?
    } else {
        remote.strip_prefix(LIES).and_then(MessageId::from_stored)
    };
    let Some(id) = id else {
        return Ok(());
    };
    if post.state(&id).await? == SendState::StillDraft {
        post.erase(&id).await?;
    }
    Ok(())
}
