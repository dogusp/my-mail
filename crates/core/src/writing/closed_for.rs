//! Which of our keys opens the encrypted drafts of this computer, and what is done when that is not the one it should be.
//!
//! - A draft is encrypted for its writer with the key of the account it is written from. **That key may be replaced or removed, and the draft
//!   may go to another account.** What only the old key opens is then closed anew for the one that is used now, beside the hub, one draft at
//!   a time ([`Hub::see_to_keys`]). It stays the same draft: nothing the user agreed to changes.
//! - **A key is removed only after the drafts have left it** ([`Hub::see_to_keys`]). Whatever can't leave it is named, and whoever asked
//!   decides; nothing is lost without a word. While something is still under way nobody can name it all, and the key stays. One
//!   that was just thrown away belongs to them as long as Undo brings it back.
//! - Nothing reads the files of a draft while they are exchanged: neither what is made of it to be sent, nor a window that is being kept.

use std::collections::{BTreeMap, BTreeSet};

use my_mail_model::{AccountId, DraftId};
use my_mail_store::{DraftRow, DraftText, FileCopy, OwnKeyId, Protection, SealedFrom, Store};
use tokio::sync::oneshot;
use tokio::task::Id;
use tokio::time::Instant;

use super::closing::{Closer, NotClosed};
use super::hub::{Hub, Report};
use super::parcels::Parcel;
use crate::keys::ForDrafts;
use crate::mail::Mailbox;

/// Which key each account's drafts are to be encrypted with. An account that isn't in it has none that can be used.
pub(super) type Keys = BTreeMap<AccountId, OwnKeyId>;

/// A key that is to be removed.
struct Leaving {
    key: OwnKeyId,
    reply: oneshot::Sender<BTreeSet<DraftId>>,
    until: Instant,
}

/// What is known of it.
#[derive(Default)]
pub(super) struct ClosedFor {
    /// Another number whenever a key or an account changed: what was found out before counts no more.
    news: u64,
    asked: Option<u64>,
    known: Option<(u64, Keys)>,
    /// The draft that is closed anew now.
    now: Option<(DraftId, Id)>,
    /// Those that were tried since the news, whatever came of it.
    tried: BTreeSet<DraftId>,
    /// Whoever wants to remove a key waits for its drafts to leave it.
    leaving: Vec<Leaving>,
}

impl ClosedFor {
    fn known(&self) -> Option<&Keys> {
        let (news, keys) = self.known.as_ref()?;
        (*news == self.news).then_some(keys)
    }

    /// Whether the files of this draft are being exchanged: nobody reads them now.
    pub(super) fn is_at(&self, draft: DraftId) -> bool {
        self.now.is_some_and(|(id, _)| id == draft)
    }

    pub(super) const fn is_at_work(&self) -> bool {
        self.now.is_some()
    }

    /// When somebody has waited long enough.
    pub(super) fn wake(&self) -> Option<Instant> {
        self.leaving.iter().map(|one| one.until).min()
    }

    /// Something about our keys or the accounts changed.
    pub(super) fn has_news(&mut self) {
        self.news += 1;
    }
}

/// A draft, closed for another key.
pub(super) struct Anew {
    /// The account whose key it is.
    account: AccountId,
    /// [`DraftRow::version`] of what it was made of.
    version: i64,
    text: Option<(Vec<u8>, OwnKeyId)>,
    files: Vec<FileCopy>,
}

/// Whether a part of the draft is closed for another key than `key`, or nobody knows for which.
fn is_for_another(row: &DraftRow, key: Option<OwnKeyId>) -> bool {
    parts(row).any(|its| its.is_none() || its != key)
}

/// The key of each part of a draft that is encrypted here, also of one that was thrown away ([`Parcel::can_be_had`]).
fn parts(row: &DraftRow) -> impl Iterator<Item = Option<OwnKeyId>> + '_ {
    let is_here = row.protection == Protection::Encrypted;
    let text = (is_here && row.has_sealed_text).then_some(row.sealed_for);
    let files = row
        .files
        .iter()
        .filter(move |file| is_here && !file.dropped && file.stored.is_some())
        .filter(|file| file.sealed_size.is_some())
        .map(|file| file.sealed_for);
    text.into_iter().chain(files)
}

/// Whether anything of the draft is closed for a key.
pub(super) fn has_closed(row: &DraftRow) -> bool {
    parts(row).next().is_some()
}

/// Closes everything of the draft `id` for the key its account uses now. `None` when that is so already, or the draft is another by now.
async fn close_anew(
    store: &Store,
    closer: &Closer,
    id: DraftId,
) -> Result<Option<Anew>, NotClosed> {
    let Some((row, text)) = store.draft_and_text(id).await? else {
        return Ok(None);
    };
    if row.protection != Protection::Encrypted {
        return Ok(None);
    }
    let key = closer.protects.closes_with(closer.account.clone()).await?;
    let text = match text {
        DraftText::Sealed(sealed) if row.sealed_for != Some(key) => {
            let open = closer.protects.open(sealed).await?;
            let anew = closer.protects.close(closer.account.clone(), open).await?;
            Some((anew.bytes, anew.key))
        }
        _ => None,
    };
    let mut files = Vec::new();
    for file in &row.files {
        let is_sealed = file.stored.is_some() && file.sealed_size.is_some();
        if file.dropped || !is_sealed || file.sealed_for == Some(key) {
            continue;
        }
        let bytes = closer.read(file).await?;
        let size = bytes.len() as u64;
        let (copy, key) = closer.close(bytes).await?;
        files.push(FileCopy {
            file: file.id,
            copy,
            sealed_from: Some(SealedFrom { size, key }),
        });
    }
    if text.is_none() && files.is_empty() {
        return Ok(None);
    }
    Ok(Some(Anew {
        account: row.account,
        version: row.version,
        text,
        files,
    }))
}

impl<M: Mailbox> Hub<M> {
    /// The key drafts of this account are encrypted with now, as far as that is known.
    pub(super) fn closing_key(&self, account: AccountId) -> Option<OwnKeyId> {
        self.closed_for.known()?.get(&account).copied()
    }

    /// A key is to be removed: from now on nothing is encrypted for it, and what is, leaves it first. Or it stays.
    pub(super) fn hear_of_key(&mut self, news: ForDrafts) {
        self.closed_for.has_news();
        match news {
            ForDrafts::Leave { key, reply } => self.closed_for.leaving.push(Leaving {
                key,
                reply,
                until: Instant::now() + self.config.key_patience,
            }),
            ForDrafts::Stays => {
                // What could not be encrypted while it was to go is kept now.
                let waiting = self.windows.iter();
                let waiting = waiting.filter(|(_, window)| window.guard.not_saved.is_some());
                let waiting: Vec<_> = waiting.map(|(compose, _)| *compose).collect();
                for compose in waiting {
                    self.touch(compose);
                }
            }
        }
    }

    /// Looks for drafts that another key opens than the one that is used now, and has the next of them closed anew.
    pub(super) fn see_to_keys(&mut self) {
        let now = Instant::now();
        let is_wanted = !self.closed_for.leaving.is_empty()
            || self
                .windows
                .values()
                .any(|one| one.guard.wanted == Protection::Encrypted)
            || self
                .parcels
                .values()
                .any(|one| one.can_be_had(now) && has_closed(&one.row));
        if !is_wanted || self.stop_at.is_some() {
            return;
        }
        let Some(protects) = self.protects.clone() else {
            // There are no keys, so none can be removed either.
            self.closed_for.leaving.clear();
            return;
        };
        let news = self.closed_for.news;
        if self.closed_for.known().is_none() {
            // Nobody waits for ever for an answer that never comes.
            self.answer_leaving(false);
            if self.closed_for.asked == Some(news) {
                return;
            }
            self.closed_for.asked = Some(news);
            self.closed_for.tried.clear();
            let accounts: Vec<_> = self
                .accounts
                .iter()
                .map(|own| (own.id, own.sender.address.address().to_string()))
                .collect();
            self.tasks.spawn(async move {
                let mut keys = Keys::new();
                for (account, address) in accounts {
                    match protects.closes_with(address).await {
                        Ok(key) => {
                            keys.insert(account, key);
                        }
                        Err(error) => tracing::debug!(%error, "an account has no key for drafts"),
                    }
                }
                Report::ClosingKeys(news, keys)
            });
            return;
        }
        if self.closed_for.is_at_work() {
            return self.answer_leaving(false);
        }
        if let Some(id) = self.next_for_another() {
            return self.begin_anew(id);
        }
        self.answer_leaving(true);
    }

    /// The next draft to be closed anew, of those that nothing is done with now.
    fn next_for_another(&self) -> Option<DraftId> {
        let is_free = |id: DraftId| {
            let mut windows = self.windows.values();
            !windows.any(|window| window.id == Some(id) && window.is_closing())
        };
        let now = Instant::now();
        let found = self.parcels.iter().find(|(id, parcel)| {
            let key = self.closing_key(parcel.row.account);
            key.is_some()
                && parcel.can_be_had(now)
                && is_for_another(&parcel.row, key)
                && !self.closed_for.tried.contains(id)
                && parcel.is_idle()
                && is_free(**id)
        });
        found.map(|(id, _)| *id)
    }

    fn begin_anew(&mut self, id: DraftId) {
        self.closed_for.tried.insert(id);
        let account = self.parcels.get(&id).map(|parcel| parcel.row.account);
        let Some(closer) = account.and_then(|account| self.closer(account)) else {
            return;
        };
        let store = self.store.clone();
        let task = self.tasks.spawn(async move {
            Report::ClosedAnew(id, Box::new(close_anew(&store, &closer, id).await))
        });
        let task = task.id();
        self.closed_for.now = Some((id, task));
        let mut windows = self.windows.values_mut();
        if let Some(window) = windows.find(|window| window.id == Some(id)) {
            window.begins_closing();
        }
    }

    pub(super) fn closing_keys(&mut self, news: u64, keys: Keys) {
        self.closed_for.known = Some((news, keys));
    }

    /// A draft was closed for another key, or could not be. In that case it stays as it is, and the old key opens it.
    pub(super) async fn closed_anew(&mut self, id: DraftId, made: Result<Option<Anew>, NotClosed>) {
        let account = self.parcels.get(&id).map(|parcel| parcel.row.account);
        match made {
            // It went to another account meanwhile, which has another key.
            Ok(Some(made)) if account != Some(made.account) => {
                self.closed_for.tried.remove(&id);
            }
            Ok(Some(made)) => {
                let written = self
                    .store
                    .reseal_draft(id, made.version, made.text, made.files)
                    .await;
                match written {
                    Ok(true) => {}
                    // It was written meanwhile.
                    Ok(false) => {
                        self.closed_for.tried.remove(&id);
                    }
                    Err(error) => {
                        tracing::error!(%error, "a draft could not be written for another key");
                    }
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "a draft could not be encrypted for another key");
            }
        }
        self.closed_for.now = None;
        self.reload(id).await;
        self.keep_what_waited(id).await;
    }

    /// The task with this number broke. Whether it was one of these.
    pub(super) async fn lost_anew(&mut self, task: Id) -> bool {
        let Some((id, _)) = self.closed_for.now.take_if(|(_, its)| *its == task) else {
            return false;
        };
        self.keep_what_waited(id).await;
        true
    }

    /// Tells whoever wants to remove a key which drafts and messages would be lost with it. `is_settled`: nothing more can be done for
    /// them. **Until then nobody is told anything that could be agreed to:** a draft that is being encrypted for the key right now is
    /// not among those that are. Who waits too long gets no answer, and the key stays.
    fn answer_leaving(&mut self, is_settled: bool) {
        if self.closed_for.leaving.is_empty() {
            return;
        }
        // What is under way may have been encrypted before the key was to go.
        let mut windows = self.windows.values();
        let is_closed_now = windows.any(|window| {
            let is_copied = window.guard.wanted == Protection::Encrypted && window.is_copying();
            window.is_closing() || is_copied
        });
        let now = Instant::now();
        let is_busy = |parcel: &Parcel<M>| {
            let is_it = parcel.row.protection == Protection::Encrypted && parcel.can_be_had(now);
            is_it && !parcel.is_idle()
        };
        let is_under_way = is_closed_now || self.parcels.values().any(is_busy);
        let is_known = is_settled && self.is_restored && !is_under_way;
        for one in std::mem::take(&mut self.closed_for.leaving) {
            if !is_known {
                if now < one.until {
                    self.closed_for.leaving.push(one);
                } else {
                    tracing::warn!("a key stays: it isn't known what would be lost with it");
                }
                continue;
            }
            let is_lost = |parcel: &Parcel<M>| {
                let mut parts = parts(&parcel.row);
                let is_there = parcel.can_be_had(now) && !parcel.is_sent();
                is_there && parts.any(|its| its.is_none_or(|its| its == one.key))
            };
            let all = self.parcels.iter();
            let lost = all.filter(|(_, parcel)| is_lost(parcel));
            // Nobody waits any more when the program that asked is ending.
            let _ = one.reply.send(lost.map(|(id, _)| *id).collect());
        }
    }
}
