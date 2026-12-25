//! The copy in Sent of a mail that went out through an outgoing server. Many servers put one there by themselves and announce nothing
//! about it, so it is looked for first, and only then is ours put there.
//!
//! - **Nothing here ever leads to another sending.** The mail is sent, the user has heard so, and the outbox shows it no more.
//! - It is looked for at once and at the times of [`WritingConfig::copy_pauses`]; where the server is known to keep copies, longer.
//! - Before ours is uploaded it is written down that it is. Without an answer, or after my-mail ended, that is asked for again, and what
//!   is there already is not put there twice.
//! - Who keeps copies is learned from the first mails ([`Store::note_sent_copy`]), and the user's own choice comes before it.
//! - When the server's own comes after ours, ours goes ([`WritingConfig::copy_late`]).
//! - What the server refuses for good, or [`MAX_REFUSALS`] times, is said: the only copy is on this computer. The row stays until the
//!   user has it tried again or deletes it.
//! - A look that is refused so often is not repeated for ever either: the server is asked once to take ours, and its no is said.
//!
//! [`WritingConfig::copy_pauses`]: crate::writing::WritingConfig::copy_pauses
//! [`WritingConfig::copy_late`]: crate::writing::WritingConfig::copy_late

use std::io::Read as _;
use std::time::Duration;

use my_mail_compose::State;
use my_mail_model::{DraftId, FolderRole, SentCopy as Keeper, ServerId, Timestamp};
use my_mail_provider::ErrorKind;
use my_mail_provider::ProviderError;
use my_mail_provider::imap::{Kept, OwnMessage, SentLook};
use my_mail_store::{
    CopyState, ParcelBytes, ParcelRow, ParcelState, SentCopies, SentCopy, Store, StoreError,
};
use sha2::{Digest as _, Sha256};
use tokio::time::Instant;

use super::looking::{Behind, NotSeen, sent_message};
use super::{Job, Parcel, STORE_AGAIN, What, Work};
use crate::mail::Mailbox;
use crate::reading::Problem;
use crate::writing::hub::{Hub, Report};
use crate::writing::parcels::SENT;
use crate::writing::server_draft::End;
use crate::writing::view::OutboxTask;

/// How often a server may refuse the copy before the user is told.
const MAX_REFUSALS: u32 = 5;

/// How far the copy of a mail is.
pub(super) struct Copying {
    began: Instant,
    next: Instant,
    /// A look had no answer: that none was found says nothing about the server then.
    is_unclear: bool,
    /// It was written down just now that ours is put there, and nothing of it was uploaded.
    is_untried: bool,
    /// How often it was tried in vain in a row.
    failures: usize,
}

impl Copying {
    fn new(copy: &ParcelRow, now: Instant) -> Self {
        let wait = copy.next_look_at.map_or(0, |at| {
            at.unix_millis()
                .saturating_sub(Timestamp::now().unix_millis())
        });
        Self {
            began: now,
            next: now + Duration::from_millis(u64::try_from(wait).unwrap_or_default()),
            is_unclear: false,
            is_untried: false,
            failures: 0,
        }
    }

    /// The next of `times`, which count from the beginning.
    fn next_of(&self, times: &[Duration], now: Instant) -> Option<Instant> {
        times
            .iter()
            .map(|time| self.began + *time)
            .filter(|at| *at > now)
            .min()
    }
}

/// What came of a step for the copy.
#[derive(Debug)]
pub(in crate::writing) enum Filed {
    Looked(Result<SentLook, NotSeen>),
    Put(Result<Kept, NotPut>),
    /// The server's own that came beside ours, which is gone now.
    Yielded(Result<Option<ServerId>, NotSeen>),
    /// The task died.
    Nothing,
}

/// Why the copy is not in Sent.
#[derive(Debug, thiserror::Error)]
pub(in crate::writing) enum NotPut {
    #[error(transparent)]
    Seen(#[from] NotSeen),
    #[error("the copy that was made for Sent is damaged")]
    Damaged,
    #[error("the copy that was made for Sent cannot be read")]
    Unread(#[source] std::io::Error),
}

impl From<ProviderError> for NotPut {
    fn from(error: ProviderError) -> Self {
        Self::Seen(error.into())
    }
}

/// What a failure means for the copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// It passes by itself, however long it takes.
    Passes,
    /// The server said no.
    Refused,
    /// It will not be put there without the user.
    Over,
}

impl NotPut {
    fn verdict(&self) -> Verdict {
        match self {
            Self::Damaged => Verdict::Over,
            Self::Unread(_) => Verdict::Refused,
            Self::Seen(error) => error.verdict(),
        }
    }
}

impl NotSeen {
    fn verdict(&self) -> Verdict {
        match self {
            Self::NoFolder => Verdict::Over,
            Self::Provider(error) => match error.kind() {
                ErrorKind::QuotaExceeded | ErrorKind::TooLarge => Verdict::Over,
                ErrorKind::SignInAgain
                | ErrorKind::PermissionMissing
                | ErrorKind::BlockedByAdmin
                | ErrorKind::ApiDisabled
                | ErrorKind::Offline
                | ErrorKind::NotSecure
                | ErrorKind::PrivateServer
                | ErrorKind::Throttled
                | ErrorKind::ServiceUnavailable
                | ErrorKind::OutcomeUnknown
                | ErrorKind::Cancelled => Verdict::Passes,
                _ => Verdict::Refused,
            },
            // Gmail keeps its own copies: nothing is put there, so the first two say nothing of one.
            Self::Gmail(_) | Self::Sealed(_) | Self::Store(_) | Self::NoMailbox => Verdict::Passes,
        }
    }
}

/// The bytes that are put into Sent: with Bcc, when there is any.
fn copy_of(parcel: &ParcelRow) -> &ParcelBytes {
    parcel.for_sent.as_ref().unwrap_or(&parcel.bytes)
}

impl Behind {
    async fn sent_folder(&self) -> Result<ServerId, NotSeen> {
        let folder = self.folder(FolderRole::SentItems).await?;
        folder.ok_or(NotSeen::NoFolder)
    }

    async fn look_for_copy(&self, parcel: &ParcelRow) -> Result<SentLook, NotSeen> {
        let mailbox = self.mailbox()?;
        let folder = self.sent_folder().await?;
        let sent = sent_message(parcel, &folder);
        Ok(mailbox.was_sent(&folder, &sent).await?)
    }

    async fn put_copy(&self, parcel: &ParcelRow, was_tried: bool) -> Result<Kept, NotPut> {
        let mailbox = self.mailbox()?;
        let folder = self.sent_folder().await?;
        let bytes = copy_of(parcel);
        let mut source = whole(&self.store, bytes).await?;
        let message = OwnMessage {
            internet_id: &parcel.internet_id,
            source: &mut source,
            size: bytes.size,
            date: Some(parcel.written_at),
            was_tried,
        };
        Ok(mailbox.file_sent(&folder, message).await?)
    }

    async fn yield_copy(&self, parcel: &ParcelRow) -> Result<Option<ServerId>, NotSeen> {
        let mailbox = self.mailbox()?;
        let folder = self.sent_folder().await?;
        let Some(server_id) = parcel.copy.id.clone() else {
            return Ok(None);
        };
        let sent = sent_message(parcel, &folder);
        Ok(mailbox.yield_in_sent(&folder, &sent, &server_id).await?)
    }
}

/// The bytes of the copy, once they are proven to be the ones that were sealed.
async fn whole(store: &Store, bytes: &ParcelBytes) -> Result<tokio::fs::File, NotPut> {
    let (store, bytes) = (store.clone(), bytes.clone());
    let read = tokio::task::spawn_blocking(move || {
        let open = || {
            store
                .open_draft_file(&bytes.file)
                .map_err(|error| match error {
                    StoreError::Io { source, .. } => NotPut::Unread(source),
                    error => NotPut::Seen(error.into()),
                })
        };
        let mut file = open()?;
        let (mut hash, mut buffer) = (Sha256::new(), vec![0; 64 * 1024]);
        loop {
            let read = file.read(&mut buffer).map_err(NotPut::Unread)?;
            if read == 0 {
                break;
            }
            hash.update(&buffer[..read]);
        }
        if <[u8; 32]>::from(hash.finalize()) != bytes.sha256 {
            return Err(NotPut::Damaged);
        }
        // Opened anew: it is read from the beginning.
        open()
    });
    match read.await {
        Ok(read) => read.map(tokio::fs::File::from_std),
        Err(error) => Err(NotPut::Unread(std::io::Error::other(error))),
    }
}

impl<M> Parcel<M> {
    /// The part of it whose copy is still to come, or to be looked at again. One that is missing waits for the user.
    fn uncopied(&self) -> Option<&ParcelRow> {
        self.row.parcels.iter().find(|one| {
            one.state == ParcelState::Sent
                && match one.copy.state {
                    CopyState::Looking | CopyState::Putting | CopyState::Missing => true,
                    CopyState::There => one.next_look_at.is_some(),
                    CopyState::None | CopyState::Left => false,
                }
        })
    }

    /// Whether it was sent, and the only copy of it is here.
    pub(super) fn is_copy_missing(&self) -> bool {
        self.item.map(|item| item.state()) == Some(State::Sent)
            && self
                .uncopied()
                .is_some_and(|one| one.copy.state == CopyState::Missing)
    }

    /// When something is due for the copy.
    pub(super) fn copies_at(&self) -> Option<Instant> {
        self.filing.as_ref().map(|filing| filing.next)
    }

    /// The connection is back.
    pub(super) fn copy_soon(&mut self, now: Instant) {
        // The late look has its time.
        let is_late = self
            .uncopied()
            .is_some_and(|one| one.copy.state == CopyState::There);
        if let Some(filing) = self.filing.as_mut().filter(|_| !is_late) {
            filing.next = now;
        }
    }
}

impl<M: Mailbox> Hub<M> {
    /// Goes on with the copy of a mail that was sent, and forgets the mail when there is nothing more to do for it.
    pub(super) async fn copy_next(&mut self, id: DraftId, now: Instant, offline: bool) {
        let is_ending = self.stop_at.is_some();
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Some(one) = parcel.uncopied().cloned() else {
            parcel.filing = None;
            return self.forget_sent(id, now).await;
        };
        if one.copy.state == CopyState::Missing {
            parcel.filing = None;
            return;
        }
        let filing = parcel.filing.get_or_insert_with(|| Copying::new(&one, now));
        // What is not done when my-mail ends is so at the next start.
        if offline || is_ending || filing.next > now {
            return;
        }
        let Some(behind) = self.behind(one.made_of.account) else {
            return;
        };
        if self.copy_after(id) == CopyState::None {
            // The account was somewhere else, or nowhere, when this was sent. Gmail keeps its own copy of whatever leaves there, and of
            // the others nobody could say more.
            return self.write_copy(id, &one, nothing_to_do(), None, now).await;
        }
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        // Else an earlier upload may have arrived, also one from before my-mail ended.
        let was_tried = !parcel
            .filing
            .as_mut()
            .is_some_and(|filing| std::mem::take(&mut filing.is_untried));
        let work = Work::begin(&mut self.tasks, async move {
            let filed = match one.copy.state {
                CopyState::Putting => Filed::Put(behind.put_copy(&one, was_tried).await),
                CopyState::There => Filed::Yielded(behind.yield_copy(&one).await),
                _ => Filed::Looked(behind.look_for_copy(&one).await),
            };
            Report::Ended(id, End::Filed(Box::new(filed)))
        });
        parcel.job = Some(Job::new(What::Copy, work));
    }

    pub(super) async fn filed(&mut self, id: DraftId, filed: Filed, now: Instant) {
        let Some(parcel) = self.parcels.get(&id) else {
            return;
        };
        let Some(one) = parcel.uncopied().cloned() else {
            return;
        };
        match filed {
            Filed::Looked(Ok(SentLook::Copy(copy))) => {
                self.learn_keeper(&one, Keeper::Server).await;
                let there = SentCopy {
                    state: CopyState::There,
                    tries: 0,
                    id: Some(copy),
                    is_ours: false,
                };
                self.write_copy(id, &one, there, None, now).await;
            }
            // One of that name is there, and nobody can say more.
            Filed::Looked(Ok(SentLook::Somewhere | SentLook::Unsure))
            | Filed::Put(Ok(Kept::Unsure)) => {
                self.write_copy(id, &one, nothing_to_do(), None, now).await;
            }
            Filed::Looked(Ok(SentLook::Nothing)) => self.not_found(id, &one, now).await,
            Filed::Put(Ok(Kept::There(copy))) => {
                self.wrote(one.made_of.account, SENT);
                let there = SentCopy {
                    state: CopyState::There,
                    tries: 0,
                    id: Some(copy.server_id),
                    is_ours: true,
                };
                let late = self.config.copy_late[0];
                self.write_copy(id, &one, there, Some(late), now).await;
            }
            Filed::Put(Ok(Kept::Unseen)) => {
                tracing::warn!("a copy in Sent was taken and is not to be seen");
                self.refused_copy(id, &one, now).await;
            }
            Filed::Put(Err(error)) => {
                tracing::warn!(%error, "a copy could not be put into Sent");
                match error.verdict() {
                    Verdict::Passes => self.copy_later(id, now),
                    Verdict::Refused => self.refused_copy(id, &one, now).await,
                    Verdict::Over => self.miss_copy(id, &one, now).await,
                }
            }
            Filed::Yielded(result) => self.yielded(id, &one, result, now).await,
            Filed::Looked(Err(NotSeen::NoFolder)) => self.miss_copy(id, &one, now).await,
            Filed::Looked(Err(error)) => {
                tracing::warn!(%error, "it could not be looked for the copy in Sent");
                match error.verdict() {
                    Verdict::Passes => self.copy_later(id, now),
                    Verdict::Refused | Verdict::Over => self.refused_look(id, &one, now).await,
                }
            }
            Filed::Nothing => self.copy_later(id, now),
        }
    }

    /// No copy is there yet. When the time for the server's own is over, ours goes there.
    async fn not_found(&mut self, id: DraftId, one: &ParcelRow, now: Instant) {
        let known = match self.store.sent_copies(one.made_of.account).await {
            Ok(known) => known,
            Err(error) => {
                tracing::error!(%error, "it cannot be read who keeps copies in Sent");
                return self.copy_later(id, now);
            }
        };
        // A provider that is known to keep them is believed until a mail shows something else.
        let usual = self.store.capabilities(one.made_of.account).await;
        let is_kept = known.who().or(usual.ok().map(|can| can.sent_copy)) == Some(Keeper::Server);
        let pauses = &self.config.copy_pauses;
        let longer = &self.config.copy_pauses_kept;
        let Some(filing) = self
            .parcels
            .get_mut(&id)
            .and_then(|one| one.filing.as_mut())
        else {
            return;
        };
        filing.failures = 0;
        let next = filing.next_of(pauses, now);
        let next = next.or_else(|| filing.next_of(longer, now).filter(|_| is_kept));
        if let Some(next) = next {
            filing.next = next;
            return;
        }
        if !filing.is_unclear {
            self.learn_keeper(one, Keeper::Ours).await;
        }
        self.write_copy(id, one, ours_next(known, 0), None, now)
            .await;
    }

    /// The server does not let us look. After some times nobody knows more than before, and ours is next. The server is asked once to
    /// take it, as it says no to that too when it still refuses the look before it.
    async fn refused_look(&mut self, id: DraftId, one: &ParcelRow, now: Instant) {
        let filing = self.parcels.get_mut(&id);
        if let Some(filing) = filing.and_then(|one| one.filing.as_mut()) {
            filing.is_unclear = true;
        }
        if one.copy.tries.saturating_add(1) < MAX_REFUSALS {
            return self.refused_copy(id, one, now).await;
        }
        match self.store.sent_copies(one.made_of.account).await {
            Ok(known) => {
                let copy = ours_next(known, MAX_REFUSALS - 1);
                self.write_copy(id, one, copy, None, now).await;
            }
            Err(error) => {
                tracing::error!(%error, "it cannot be read who keeps copies in Sent");
                self.copy_later(id, now);
            }
        }
    }

    async fn yielded(
        &mut self,
        id: DraftId,
        one: &ParcelRow,
        result: Result<Option<ServerId>, NotSeen>,
        now: Instant,
    ) {
        let result = result.unwrap_or_else(|error| {
            tracing::debug!(%error, "it could not be looked for a second copy in Sent");
            None
        });
        if let Some(theirs) = result {
            // It came after all, only later than was waited for.
            self.learn_keeper(one, Keeper::Server).await;
            self.wrote(one.made_of.account, SENT);
            let there = SentCopy {
                state: CopyState::There,
                tries: 0,
                id: Some(theirs),
                is_ours: false,
            };
            return self.write_copy(id, one, there, None, now).await;
        }
        let late = &self.config.copy_late;
        let filing = self.parcels.get(&id).and_then(|one| one.filing.as_ref());
        let next = filing.and_then(|filing| filing.next_of(late, now));
        let next = next.map(|at| at.saturating_duration_since(now));
        self.write_copy(id, one, one.copy.clone(), next, now).await;
    }

    async fn refused_copy(&mut self, id: DraftId, one: &ParcelRow, now: Instant) {
        let tries = one.copy.tries.saturating_add(1);
        if tries >= MAX_REFUSALS {
            return self.miss_copy(id, one, now).await;
        }
        let copy = SentCopy {
            tries,
            ..one.copy.clone()
        };
        let pauses = &self.config.pauses;
        let step = usize::try_from(tries).unwrap_or(usize::MAX) - 1;
        let wait = pauses[step.min(pauses.len() - 1)];
        self.write_copy(id, one, copy, Some(wait), now).await;
    }

    async fn miss_copy(&mut self, id: DraftId, one: &ParcelRow, now: Instant) {
        let copy = SentCopy {
            state: CopyState::Missing,
            ..one.copy.clone()
        };
        self.write_copy(id, one, copy, None, now).await;
    }

    /// Nothing is known to have changed: the same step again after a pause.
    fn copy_later(&mut self, id: DraftId, now: Instant) {
        let pauses = self.config.pauses;
        let Some(filing) = self
            .parcels
            .get_mut(&id)
            .and_then(|one| one.filing.as_mut())
        else {
            return;
        };
        filing.is_unclear = true;
        filing.next = now + pauses[filing.failures.min(pauses.len() - 1)];
        filing.failures += 1;
    }

    /// Writes down where the copy is, and what is next for it after `wait`.
    async fn write_copy(
        &mut self,
        id: DraftId,
        one: &ParcelRow,
        copy: SentCopy,
        wait: Option<Duration>,
        now: Instant,
    ) {
        let at = wait.map(|wait| super::later(Timestamp::now(), Some(wait)));
        let state = copy.state;
        if let Err(error) = self.store.set_parcel_copy(one.id, copy, at).await {
            tracing::error!(%error, "it could not be written down where a copy in Sent is");
            // As it was: the same step finds what this one did.
            if let Some(filing) = self
                .parcels
                .get_mut(&id)
                .and_then(|one| one.filing.as_mut())
            {
                filing.next = now + STORE_AGAIN;
            }
            return;
        }
        self.reload(id).await;
        if let Some(filing) = self
            .parcels
            .get_mut(&id)
            .and_then(|one| one.filing.as_mut())
        {
            filing.failures = 0;
            filing.next = now + wait.unwrap_or_default();
            if state == CopyState::There && one.copy.state != state {
                filing.began = now;
            }
            filing.is_untried = one.copy.state == CopyState::Looking && state == CopyState::Putting;
        }
    }

    /// Notes who put the copy there. A mail that was sent again says nothing about it: its copy can be that of the first attempt.
    async fn learn_keeper(&self, one: &ParcelRow, keeper: Keeper) {
        if one.may_be_out {
            return;
        }
        match self.store.note_sent_copy(one.made_of.account, keeper).await {
            Ok(true) => self.show_account(one.made_of.account),
            Ok(false) => {}
            // The next mail shows it too.
            Err(error) => tracing::warn!(%error, "it could not be noted who keeps copies in Sent"),
        }
    }

    /// "Try the copy again".
    pub(in crate::writing) async fn copy_again(&mut self, id: DraftId) {
        let result = self.begin_copy_again(id).await;
        self.answer(id, OutboxTask::CopyAgain, result);
    }

    async fn begin_copy_again(&mut self, id: DraftId) -> Result<(), Problem> {
        let parcel = self
            .parcels
            .get(&id)
            .filter(|one| one.is_copy_missing() && !one.row.dropped);
        let one = parcel.and_then(Parcel::uncopied).cloned();
        let one = one.ok_or_else(Problem::not_found)?;
        let copy = SentCopy {
            state: CopyState::Putting,
            tries: 0,
            id: None,
            is_ours: true,
        };
        let written = self.store.set_parcel_copy(one.id, copy, None).await;
        written.map_err(|error| Problem::from_store(&error))?;
        if let Some(parcel) = self.parcels.get_mut(&id) {
            // An earlier one may have arrived.
            parcel.filing = None;
        }
        self.reload(id).await;
        Ok(())
    }
}

/// Ours goes into Sent now, which was refused so often before, unless the user wants none of ours there.
fn ours_next(known: SentCopies, tries: u32) -> SentCopy {
    if known.chosen == Some(Keeper::Server) {
        return nothing_to_do();
    }
    SentCopy {
        state: CopyState::Putting,
        tries,
        id: None,
        is_ours: true,
    }
}

/// There is nothing to do for a copy.
const fn nothing_to_do() -> SentCopy {
    SentCopy {
        state: CopyState::None,
        tries: 0,
        id: None,
        is_ours: false,
    }
}
