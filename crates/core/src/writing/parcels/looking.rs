//! Looking for a sealed mail whose sending got no answer, by what its server shows: whether it was sent.
//!
//! - **At a mail server only "it was sent" is ever found out.** That it is nowhere proves nothing: a server may keep no copy, or keep it
//!   later. So nothing is sent again by it, and the user decides.
//! - **At Gmail the draft it was sent from says more.** While it is there the mail did not go, and the same draft goes again by itself:
//!   it goes once at most, also when the first request comes through late.
//! - It is looked for at once and at the times of [`WritingConfig::look_pauses`], counted from the moment from which nobody knew; then
//!   the user is asked. After a restart the looks begin again, and one from yesterday is looked for once.
//! - **While the question is open the looking goes on**, seldom and without a word: a copy that comes late, an answer or a report that it
//!   could not be delivered closes it.
//! - Before it is sent again there is one look more ([`Hub::begin_handing`]).
//!
//! [`WritingConfig::look_pauses`]: crate::writing::WritingConfig::look_pauses

use std::sync::Arc;
use std::time::Duration;

use my_mail_compose::{Evidence, State, Wait};
use my_mail_graph::SendState;
use my_mail_model::{AccountId, DraftId, FolderRole, ServerId, Timestamp};
use my_mail_provider::gmail_post::{AtGmail, GmailLook, GmailPost, GmailPostError};
use my_mail_provider::imap::{FolderPosition, ImapMailbox, SentLook, SentMessage};
use my_mail_provider::{Client, ProviderError};
use my_mail_store::{ParcelRow, ParcelState, SentEnd, Store, StoreError};
use tokio::time::Instant;

use super::{Job, Parcel, STORE_AGAIN, What, Work, later};
use crate::mail::Mailbox;
use crate::reading::Problem;
use crate::writing::carrier::NotHanded;
use crate::writing::courier::Way;
use crate::writing::hub::{Hub, Report};
use crate::writing::laying;
use crate::writing::mailing::{self, AtMicrosoft};
use crate::writing::server_draft::{End, Leave};
use crate::writing::versions::folder_at;

/// How far the looking for a mail is.
pub(super) struct Search {
    /// When it began, and how long nobody had known by then. The clock of the computer is read only for the second: it can be set.
    began: Instant,
    before: Duration,
    next: Instant,
}

impl Search {
    fn of(parcels: &[ParcelRow], now: Instant) -> Self {
        let marked = parcels.iter().filter_map(|one| one.marked_at).min();
        let before = marked.map_or(0, |at| {
            Timestamp::now()
                .unix_millis()
                .saturating_sub(at.unix_millis())
        });
        Self {
            began: now,
            before: Duration::from_millis(u64::try_from(before).unwrap_or_default()),
            next: now,
        }
    }

    /// The next of `times`; `None` when all of them are over.
    fn next_of(&self, times: &[Duration], now: Instant) -> Option<Instant> {
        let passed = self
            .before
            .saturating_add(now.saturating_duration_since(self.began));
        let next = times.iter().filter(|time| **time > passed).min()?;
        Some(now + next.saturating_sub(passed))
    }
}

/// What a look showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::writing) enum Sought {
    /// It was sent.
    Sent,
    /// It was not: its draft is still at Gmail as it was.
    StillThere,
    /// Nothing says so, which proves nothing.
    Nothing,
    /// There was no answer.
    NoAnswer,
}

/// Why a look had no answer.
#[derive(Debug, thiserror::Error)]
pub(in crate::writing) enum NotSeen {
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Gmail(#[from] GmailPostError),
    /// The sealed mail cannot be read.
    #[error(transparent)]
    Sealed(#[from] NotHanded),
    #[error("there is no mailbox to look in")]
    NoMailbox,
    #[error("the mailbox has no folder for sent mail")]
    NoFolder,
}

/// The mailbox behind an outgoing server, or Gmail.
pub(super) struct Behind {
    pub(super) store: Store,
    account: AccountId,
    /// `None`: it cannot be reached now.
    mailbox: Option<ImapMailbox>,
    gmail: Option<GmailPost>,
    microsoft: Option<Arc<dyn AtMicrosoft>>,
}

impl Behind {
    pub(super) fn mailbox(&self) -> Result<&ImapMailbox, NotSeen> {
        self.mailbox.as_ref().ok_or(NotSeen::NoMailbox)
    }

    pub(super) async fn folder(&self, role: FolderRole) -> Result<Option<ServerId>, StoreError> {
        folder_at(&self.store, self.account, self.mailbox.as_ref(), role).await
    }

    /// Where Sent ends now. A mail goes without that, too: the looks for it are less thorough then.
    pub(super) async fn sent_end(&self) -> Option<SentEnd> {
        let mailbox = self.mailbox.as_ref()?;
        let folder = self.folder(FolderRole::SentItems).await.ok().flatten()?;
        match mailbox.position(&folder).await {
            Ok(FolderPosition { validity, next }) => Some(SentEnd {
                folder,
                numbers: next.map(|next| (validity, next)),
            }),
            Err(error) => {
                tracing::debug!(%error, "it is not known where Sent ends");
                None
            }
        }
    }

    /// Looks for these parts of a mail.
    async fn seek(self, parcels: Vec<ParcelRow>) -> Sought {
        if let Some(post) = &self.gmail {
            return self.seek_at_gmail(post, &parcels).await;
        }
        if let Some(post) = &self.microsoft {
            return self.seek_at_microsoft(&**post, &parcels).await;
        }
        for parcel in &parcels {
            match self.is_sent(parcel).await {
                Ok(true) => {}
                Ok(false) => return Sought::Nothing,
                Err(error) => {
                    tracing::warn!(%error, "it could not be looked whether a mail was sent");
                    return Sought::NoAnswer;
                }
            }
        }
        if parcels.is_empty() {
            Sought::Nothing
        } else {
            Sought::Sent
        }
    }

    /// The same at Gmail. What not all of them say is said of none.
    async fn seek_at_gmail(&self, post: &GmailPost, parcels: &[ParcelRow]) -> Sought {
        let mut all = None;
        for parcel in parcels {
            let one = match self.look_at_gmail(post, parcel).await {
                Ok(one) => one,
                Err(error) => {
                    tracing::warn!(%error, "it could not be looked whether a mail was sent");
                    return Sought::NoAnswer;
                }
            };
            if one == Sought::Nothing || all.is_some_and(|all| all != one) {
                return Sought::Nothing;
            }
            all = Some(one);
        }
        all.unwrap_or(Sought::Nothing)
    }

    /// The same at Microsoft, where the message keeps its number when it is sent.
    async fn seek_at_microsoft(&self, post: &dyn AtMicrosoft, parcels: &[ParcelRow]) -> Sought {
        let mut all = None;
        for parcel in parcels.iter().filter(|one| !one.is_certainly_here()) {
            let one = match mailing::noted(parcel) {
                Some(at) => match post.state(&at).await {
                    Ok(SendState::Sent) => Sought::Sent,
                    Ok(SendState::StillDraft) => Sought::StillThere,
                    Ok(SendState::Gone) => Sought::Nothing,
                    Err(error) => {
                        tracing::warn!(%error, "it could not be looked whether a mail was sent");
                        return Sought::NoAnswer;
                    }
                },
                None => Sought::Nothing,
            };
            if one == Sought::Nothing || all.is_some_and(|all| all != one) {
                return Sought::Nothing;
            }
            all = Some(one);
        }
        all.unwrap_or(Sought::Nothing)
    }

    async fn look_at_gmail(&self, post: &GmailPost, parcel: &ParcelRow) -> Result<Sought, NotSeen> {
        // Without a draft that was asked to be sent it left another way, before the account was here.
        let at = laying::noted(parcel).filter(AtGmail::was_handed_over);
        let Some(at) = at.filter(|_| !parcel.is_certainly_here()) else {
            return Ok(Sought::Nothing);
        };
        let letter = laying::read(&self.store, parcel).await?;
        Ok(match post.settle(&letter, &at).await? {
            GmailLook::Sent(_) => Sought::Sent,
            GmailLook::StillDraft { is_changed: false } => Sought::StillThere,
            // What is there is somebody else's by now.
            GmailLook::StillDraft { is_changed: true } | GmailLook::Unsure => Sought::Nothing,
        })
    }

    /// Whether Sent or the Inbox shows that it was sent. One of them is enough, also when the other does not answer.
    async fn is_sent(&self, parcel: &ParcelRow) -> Result<bool, NotSeen> {
        if parcel.is_certainly_here() {
            return Ok(false);
        }
        let mailbox = self.mailbox()?;
        let says_so = |look| matches!(look, SentLook::Copy(_) | SentLook::Somewhere);
        let in_sent = async {
            let Some(folder) = self.folder(FolderRole::SentItems).await? else {
                return Ok(false);
            };
            let sent = sent_message(parcel, &folder);
            Ok(says_so(mailbox.was_sent(&folder, &sent).await?))
        };
        let in_sent: Result<bool, NotSeen> = in_sent.await;
        if matches!(in_sent, Ok(true)) {
            return in_sent;
        }
        let in_inbox = async {
            let Some(folder) = self.folder(FolderRole::Inbox).await? else {
                return Ok(false);
            };
            // It comes back when the user is among those it went to, or by a list.
            let sent = sent_message(parcel, &folder);
            Ok(says_so(mailbox.was_sent(&folder, &sent).await?)
                || mailbox.is_told_of(&folder, &sent).await?)
        };
        let in_inbox: Result<bool, NotSeen> = in_inbox.await;
        match in_inbox {
            Ok(true) => Ok(true),
            in_inbox => in_sent.and(in_inbox),
        }
    }
}

/// What a mail is known by in `folder`, with where that ended before it left, when that is known of this folder.
pub(super) fn sent_message<'a>(parcel: &'a ParcelRow, folder: &ServerId) -> SentMessage<'a> {
    let end = parcel.sent_end.as_ref();
    let numbers = end
        .filter(|end| end.folder == *folder)
        .and_then(|end| end.numbers);
    SentMessage {
        internet_id: &parcel.internet_id,
        written_at: parcel.written_at,
        size: parcel.bytes.size,
        copy_size: parcel.for_sent.as_ref().unwrap_or(&parcel.bytes).size,
        since: numbers.map(|(validity, next)| FolderPosition {
            validity,
            next: Some(next),
        }),
    }
}

impl<M> Parcel<M> {
    /// Whether it leaves through an outgoing server and nobody knows if an attempt of it came through: also when a later one was
    /// certainly refused.
    pub(super) fn is_in_doubt(&self) -> bool {
        let state = self.item.map(|item| item.state());
        self.way == Way::Parcel
            && match state {
                Some(State::Unknown(_)) => true,
                Some(State::Failed(_)) => self.may_be_out(),
                _ => false,
            }
    }

    /// When it is looked for next.
    pub(super) fn looks_at(&self) -> Option<Instant> {
        self.search.as_ref().map(|search| search.next)
    }

    /// The connection is back: what is looked for is so at once.
    pub(super) fn look_soon(&mut self, now: Instant) {
        if let Some(search) = &mut self.search {
            search.next = now;
        }
    }

    /// my-mail ends: a look can be made at the next start, and what is done for a copy in Sent goes on there. An upload that is
    /// cut off is noted, so it is looked for before another one.
    pub(in crate::writing) fn end_search(&mut self) {
        if self.way == Way::Parcel {
            self.end_look();
        }
        if let Some(job) = self.job.take_if(|job| job.what == What::Copy) {
            job.work.abort();
        }
    }
}

impl<M: Mailbox> Hub<M> {
    /// The mailbox of `account`, which is at a mail server or at Gmail.
    pub(super) fn behind(&self, account: AccountId) -> Option<Behind> {
        let (mut mailbox, mut gmail) = (None, None);
        let mut microsoft: Option<Arc<dyn AtMicrosoft>> = None;
        match self.client(account)? {
            Ok(Client::Imap(there)) => mailbox = Some(there),
            Ok(Client::Gmail(there)) => gmail = Some(GmailPost::new(&there)),
            Ok(Client::Graph(there)) => microsoft = Some(Arc::new(there)),
            Err(error) => {
                tracing::debug!(%error, "the mailbox behind an outgoing server cannot be asked");
            }
        }
        Some(Behind {
            store: self.store.clone(),
            account,
            mailbox,
            gmail,
            microsoft,
        })
    }

    /// Looks for a mail that is in doubt, when it is time to.
    pub(super) fn begin_search(&mut self, id: DraftId, now: Instant, offline: bool) {
        let is_ending = self.stop_at.is_some();
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        parcel.stop_file();
        let rows = &parcel.row.parcels;
        let search = parcel.search.get_or_insert_with(|| Search::of(rows, now));
        if !offline && !is_ending && search.next <= now {
            self.seek(id);
        }
    }

    /// Looks for the mail `id` once.
    pub(super) fn seek(&mut self, id: DraftId) {
        let Some(parcel) = self.parcels.get(&id) else {
            return;
        };
        let Some(behind) = self.behind(parcel.row.account) else {
            return;
        };
        let parcels = parcel.row.parcels.iter();
        let parcels: Vec<_> = parcels
            // A part whose turn has not come is nowhere yet, and says nothing of the one before it.
            .filter(|one| one.state != ParcelState::Sent && !one.is_certainly_here())
            .cloned()
            .collect();
        let patience = self.config.look_patience;
        let work = Work::begin(&mut self.tasks, async move {
            let sought = tokio::time::timeout(patience, behind.seek(parcels)).await;
            Report::Ended(id, End::Sought(sought.unwrap_or(Sought::NoAnswer)))
        });
        if let Some(parcel) = self.parcels.get_mut(&id) {
            parcel.job = Some(Job::new(What::Look, work));
        }
    }

    pub(super) async fn sought(&mut self, id: DraftId, sought: Sought, now: Instant) {
        let quietly = now + self.config.look_quietly;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Some(item) = parcel.item.filter(|_| !parcel.row.dropped) else {
            return;
        };
        if sought == Sought::Sent {
            return self.found_out(id, now).await;
        }
        if let State::Queued(_) = item.state() {
            // It goes again, as the user wants.
            parcel.looked_at = Some(now);
            return;
        }
        if sought == Sought::StillThere && matches!(item.state(), State::Unknown(_)) {
            return self.goes_again(id, now).await;
        }
        let Some(search) = &mut parcel.search else {
            return;
        };
        let is_open = matches!(item.state(), State::Unknown(_)) && !parcel.looked;
        let next = is_open.then(|| search.next_of(&self.config.look_pauses, now));
        search.next = next.flatten().unwrap_or(quietly);
        if !parcel.looked && next.flatten().is_none() {
            self.unsure(id).await;
        }
    }

    /// It was certainly not sent so far, so it goes again by itself, as the same draft. That an attempt of it was never settled stays
    /// noted, for the request can still be on its way.
    async fn goes_again(&mut self, id: DraftId, now: Instant) {
        let pauses = self.config.pauses;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Some(before) = parcel.item else {
            return;
        };
        // That it may arrive twice was agreed to for the attempt that is over: a further one is not covered by it.
        parcel.leave = Leave::default();
        let at = Timestamp::now();
        let mut item = before;
        if let Err(error) = item.verified(Evidence::NotSent) {
            tracing::error!(%error, "a mail was found that nobody looked for");
            return;
        }
        if let State::Failed(reason) = item.state() {
            (parcel.item, parcel.search, parcel.looked) = (Some(item), None, true);
            if self.write_item(id).await.is_err() {
                self.withhold().await;
            }
            return self.tell_failure(id, reason);
        }
        let pause = pauses[parcel.tries.min(pauses.len() - 1)];
        let wait = Wait::Until(later(at, Some(pause)));
        let _ = item.wait_for(wait);
        parcel.item = Some(item);
        let row = parcel.outbox_row();
        let written = match row {
            Some(row) => self.store.send_parcels_again(id, row).await,
            None => Ok(false),
        };
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        if !matches!(written, Ok(true)) {
            if let Err(error) = written {
                tracing::error!(%error, "the outbox could not be written");
            }
            // Nobody knows, as it is stored; the next look finds the same.
            parcel.item = Some(before);
            if let Some(search) = &mut parcel.search {
                search.next = now + STORE_AGAIN;
            }
            return;
        }
        tracing::info!("a mail is still a draft at Gmail and goes again");
        (parcel.search, parcel.looked_at, parcel.looked) = (None, None, false);
        parcel.waits(wait, now, at, &pauses);
        self.reload(id).await;
    }

    /// It was sent after all.
    async fn found_out(&mut self, id: DraftId, now: Instant) {
        let copy = self.copy_after(id);
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let is_more = parcel.has_more();
        let Some(item) = &mut parcel.item else {
            return;
        };
        // Those whose turn has not come go on.
        let is_fine = if is_more {
            !matches!(item.state(), State::Unknown(_)) || item.send_again().is_ok()
        } else {
            item.verified(Evidence::Sent).is_ok()
        };
        if !is_fine {
            tracing::error!("a mail was found that nobody looked for");
            return;
        }
        (parcel.search, parcel.looked_at) = (None, None);
        let ends = parcel.ends_of_doubt(copy);
        parcel.ends.extend(ends);
        // What the store refuses is offered to it again, and until then it says that nobody knows, which sends nothing.
        let _ = self.write_item(id).await;
        if !is_more {
            self.sent(id, now).await;
        }
    }

    /// The user wants to know now.
    pub(super) fn search_again(&mut self, id: DraftId) -> Result<(), Problem> {
        if self.is_offline() {
            return Err(Problem::offline());
        }
        let parcel = self.parcels.get_mut(&id).ok_or_else(Problem::not_found)?;
        parcel.looked = false;
        parcel.look_soon(Instant::now());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAUSES: [Duration; 3] = [
        Duration::from_secs(10),
        Duration::from_secs(60),
        Duration::from_secs(300),
    ];

    #[tokio::test(start_paused = true)]
    async fn the_times_count_from_when_nobody_knew_and_not_from_the_last_look() {
        let began = Instant::now();
        let search = Search {
            began,
            before: Duration::ZERO,
            next: began,
        };
        let after = |seconds| began + Duration::from_secs(seconds);
        assert_eq!(search.next_of(&PAUSES, began), Some(after(10)));
        // One that took long leaves out what is over.
        assert_eq!(search.next_of(&PAUSES, after(61)), Some(after(300)));
        assert_eq!(search.next_of(&PAUSES, after(300)), None);
    }

    #[tokio::test(start_paused = true)]
    async fn after_a_restart_the_time_before_it_counts() {
        let began = Instant::now();
        let mut search = Search {
            began,
            before: Duration::from_secs(50),
            next: began,
        };
        let next = began + Duration::from_secs(10);
        assert_eq!(search.next_of(&PAUSES, began), Some(next));
        search.before = Duration::from_hours(24);
        assert_eq!(search.next_of(&PAUSES, began), None);
    }
}
