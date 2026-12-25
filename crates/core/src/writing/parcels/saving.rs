//! Drafts of accounts whose mail leaves from here, and encrypted ones of every account, on their way to their server
//! ([`super::super::versions`]): when a version goes up, when an old one goes, and what has to be looked at before the mail is sent.
//!
//! - Every version is the whole message with all its files. So one goes up at most once in [`WritingConfig::save_there_every`] while the
//!   mail is open, a large one only when its window is closed, and at once when that happens or my-mail ends. On this computer the draft is
//!   saved as always.
//! - **A version that has a file nobody else has is not replaced** before that file is here.
//! - A mail in the outbox is saved nowhere: another device could send that. What was saved before is looked at once more before the mail
//!   goes ([`Hub::stood`]), and thrown away afterwards.
//!
//! [`WritingConfig::save_there_every`]: crate::writing::WritingConfig::save_there_every

use std::sync::Arc;

use my_mail_compose::State;
use my_mail_model::DraftId;
use my_mail_provider::Client;
use my_mail_provider::gmail_post::GmailPost;
use my_mail_store::Protection;
use tokio::time::Instant;

use super::{AFTER_REFUSAL, Job, Parcel, What, Work, new_key};
use crate::mail::Mailbox;
use crate::writing::hub::{Hub, Report};
use crate::writing::record::Fields;
use crate::writing::server_draft::{End, Remedy, TextEnd, Trouble};
use crate::writing::versions::{self, Courier, Place, Stands};
use crate::writing::view::FileFault;

/// From this size on a draft is saved at its server only when its window is closed.
const LARGE: u64 = 5 * 1024 * 1024;

/// When something is done about the versions of a draft.
#[derive(Default)]
pub(super) struct Saving {
    /// While the mail is open, no version goes up before.
    not_before: Option<Instant>,
    /// The server has no place for drafts; it is asked again then.
    only_here_until: Option<Instant>,
    /// The revision of an encrypted draft that could not go there: it may have been too large for it, or without its first text.
    only_here_of: Option<i64>,
    /// When it is tried again to remove what is left of older versions, and how often it was.
    tidy_at: Option<Instant>,
    tidied: usize,
    /// When it was looked last how the draft there stands whose mail is to go. Each look is good for one attempt.
    stood_at: Option<Instant>,
}

impl Saving {
    /// What waits for time alone.
    pub(super) fn wakes(&self) -> impl Iterator<Item = Instant> {
        let times = [self.not_before, self.only_here_until, self.tidy_at];
        times.into_iter().flatten()
    }

    /// An attempt begins, or is over: until the next one, another device can send the draft.
    pub(super) const fn has_to_look_again(&mut self) {
        self.stood_at = None;
    }

    /// Whether the server has no place for the draft at this revision, as far as is known.
    pub(super) fn is_only_here(&self, revision: i64) -> bool {
        self.only_here_until.is_some() && self.only_here_of.is_none_or(|of| of == revision)
    }

    /// What was put off is tried at once.
    pub(super) const fn go_on(&mut self) {
        (self.only_here_until, self.tidy_at, self.tidied) = (None, None, 0);
    }
}

impl<M> Parcel<M> {
    /// Something was taken out of it that may have been why its server would not have it.
    pub(in crate::writing) const fn may_be_taken_now(&mut self) {
        (self.saving.only_here_until, self.saving.only_here_of) = (None, None);
    }

    /// Whether a file only a version of this draft has has to stay there: it could not be fetched yet, and still can be.
    fn holds_version(&self) -> bool {
        self.row.files.iter().any(|file| {
            versions::is_only_there(&self.row, file)
                && self.faults.get(&file.id) != Some(&FileFault::Gone)
        })
    }

    fn size(&self) -> u64 {
        let files = self.row.files.iter().filter(|file| !file.dropped);
        files.fold(0, |size, file| size.saturating_add(file.size))
    }

    /// Whether it still has to be looked how its draft at the server stands, whose mail is about to go.
    pub(super) fn has_to_stand(&self, now: Instant, holds: std::time::Duration) -> bool {
        let at = self.saving.stood_at;
        !self.row.copies.is_empty()
            && !self.may_be_out()
            && at.is_none_or(|at| now.saturating_duration_since(at) > holds)
    }
}

impl<M: Mailbox> Hub<M> {
    /// What is next for a draft whose mail leaves from here, and which is not on its way.
    pub(super) fn begin_next_version(&mut self, id: DraftId, now: Instant, is_paused: bool) {
        let is_open = self.windows.values().any(|window| window.id == Some(id));
        let is_ending = self.stop_at.is_some();
        let Some(parcel) = self.parcels.get(&id) else {
            return;
        };
        if parcel.unwritten.is_some() || parcel.file.is_some() {
            return;
        }
        if let Some(file) = parcel.next_file() {
            if file.dropped || !is_paused {
                self.begin_file(id);
            }
            return;
        }
        let saving = &parcel.saving;
        let is_only_here = saving.is_only_here(parcel.row.revision);
        if is_paused || (is_only_here && saving.only_here_until.is_some_and(|at| at > now)) {
            return;
        }
        if parcel.needs_text() {
            let is_early = saving.not_before.is_some_and(|at| at > now) || parcel.size() > LARGE;
            // About to go: a draft put there now would only have to be removed again.
            let is_going = self.sending_window(id).is_some();
            let waits = !is_ending && (is_going || is_open && is_early);
            if !waits && !parcel.fields.is_too_long && !parcel.holds_version() {
                self.begin(id, What::Text);
            }
            return;
        }
        let is_due = saving.tidy_at.is_none_or(|at| at <= now);
        if versions::is_untidy(&parcel.row) && is_due && !is_ending {
            self.begin(id, What::Text);
        }
    }

    /// Does this for a draft whose mail leaves from here.
    pub(super) fn begin_version(&mut self, id: DraftId, what: What) {
        let Some(account) = self.parcels.get(&id).map(|parcel| parcel.row.account) else {
            return;
        };
        let place = match self.client(account) {
            Some(Ok(Client::Imap(mailbox))) => Place::Server(mailbox),
            Some(Ok(Client::Gmail(mailbox))) => Place::Gmail(GmailPost::new(&mailbox)),
            Some(Ok(Client::Graph(client))) => Place::Microsoft(Arc::new(client)),
            Some(Err(error)) => return self.not_begun(id, what, &error),
            None => return,
        };
        let courier = Courier {
            store: self.store.clone(),
            place,
            draft: id,
            account,
            from: self.own(account).map(|own| own.sender.clone()),
            closer: self.closer(account),
            patience: self.config.late_patience,
            is_last_tidy: self
                .parcels
                .get(&id)
                .is_some_and(|parcel| parcel.saving.tidied >= self.config.pauses.len()),
            #[cfg(test)]
            save_gate: Arc::clone(&self.config.save_gate),
        };
        let patience = self.config.late_patience;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let row = parcel.row.clone();
        let missing = parcel.missing_since;
        let is_last = missing.is_some_and(|since| since.elapsed() >= patience);
        let work = Work::begin(&mut self.tasks, async move {
            let end = match what {
                What::Text => End::Text(courier.save().await),
                What::Discard => End::Discarded(courier.discard(&row, is_last).await),
                // Every other step of such a mail has its own way.
                _ => End::Stood(courier.stands(&row).await),
            };
            Report::Ended(id, end)
        });
        parcel.job = Some(Job::new(what, work));
    }

    /// A version went up, or an old one is gone, or the server has no place for it.
    pub(super) fn version_saved(&mut self, id: DraftId, end: &TextEnd, now: Instant) {
        let (every, pauses) = (self.config.save_there_every, self.config.pauses);
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let is_untidy = versions::is_untidy(&parcel.row);
        let is_encrypted = parcel.row.protection == Protection::Encrypted;
        let revision = parcel.row.revision;
        let saving = &mut parcel.saving;
        saving.only_here_of = is_encrypted.then_some(revision);
        saving.only_here_until = (*end == TextEnd::OnlyHere).then(|| now + AFTER_REFUSAL);
        saving.not_before = Some(now + every);
        if is_untidy {
            let pause = pauses[saving.tidied.min(pauses.len() - 1)];
            saving.tidy_at = Some(now + pause);
            saving.tidied = saving.tidied.saturating_add(1);
        } else {
            (saving.tidy_at, saving.tidied) = (None, 0);
        }
    }

    /// It was looked how the draft at the server stands, whose mail is about to go.
    pub(super) async fn stood(
        &mut self,
        id: DraftId,
        result: Result<Stands, Trouble>,
        now: Instant,
    ) {
        self.reload(id).await;
        let pauses = self.config.pauses;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let is_on_its_way = matches!(
            parcel.item.map(|item| item.state()),
            Some(State::Held { .. } | State::Queued(_))
        );
        if !is_on_its_way {
            return;
        }
        match result {
            Ok(Stands::Ours(None)) => {
                (parcel.saving.stood_at, parcel.tries) = (Some(now), 0);
            }
            Ok(Stands::Ours(Some(at))) => {
                let Some(sealed) = parcel.row.parcels.first().map(|one| one.id) else {
                    // It was sealed anew meanwhile; it is looked again after that.
                    return;
                };
                let given = self.store.draft_copies_to_parcel(sealed, at.to_text());
                match given.await {
                    Ok(_) => {
                        self.reload(id).await;
                        if let Some(parcel) = self.parcels.get_mut(&id) {
                            (parcel.saving.stood_at, parcel.tries) = (Some(now), 0);
                        }
                    }
                    Err(error) => self.troubled(id, &Trouble::from(error), now).await,
                }
            }
            // It is written down of the draft, and that alone asks the user.
            Ok(Stands::Gone) => self.say_gone(id).await,
            Ok(Stands::Changed { other, copies }) => {
                if self.part(id, copies, now).await {
                    self.parted(id, other).await;
                }
            }
            Err(trouble) => match trouble.remedy() {
                Remedy::Connection | Remedy::SignIn => self.troubled(id, &trouble, now).await,
                _ if parcel.tries < pauses.len() => {
                    tracing::warn!(error = %trouble, "it is not known how a draft at the server stands");
                    parcel.put_off(now, None, &pauses);
                }
                // The server is asked in vain. The mail is what the user wants, and it goes.
                _ => {
                    tracing::warn!("a mail goes without a look at its draft");
                    (parcel.saving.stood_at, parcel.tries) = (Some(now), 0);
                }
            },
        }
    }

    /// The mail was sent: what the server has of its draft is thrown away. Whether nothing holds up the rest.
    pub(super) async fn leave_versions(&mut self, id: DraftId, now: Instant) -> bool {
        let Some(parcel) = self.parcels.get(&id) else {
            return false;
        };
        if parcel.row.copies.is_empty() {
            return true;
        }
        let fields = Fields {
            subject: parcel.fields.subject.clone(),
            is_past: true,
            ..Fields::default()
        };
        let left = self
            .store
            .leave_draft_copies(id, new_key(), fields.write())
            .await;
        match left {
            Ok(left) => {
                if let Some(left) = left {
                    self.take_on(left).await;
                }
                self.reload(id).await;
                true
            }
            Err(error) => {
                self.troubled(id, &Trouble::from(error), now).await;
                false
            }
        }
    }

    /// Whether another draft still has to fetch a file from a version of this one, which was left behind.
    pub(super) fn is_fetched_from(&self, id: DraftId) -> bool {
        let Some(left) = self.parcels.get(&id) else {
            return false;
        };
        let next = left.row.left_for.and_then(|next| self.parcels.get(&next));
        next.is_some_and(|next| {
            next.row.files.iter().any(|file| {
                let is_held = next.faults.get(&file.id) == Some(&FileFault::Gone);
                let is_only_there = versions::is_only_there(&left.row, file)
                    || versions::is_only_in_draft(&left.row, file);
                file.server_id.is_none() && !is_held && is_only_there
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_encrypted_draft_that_did_not_fit_may_fit_once_it_is_another() {
        let mut saving = Saving::default();
        assert!(!saving.is_only_here(1));
        saving.only_here_until = Some(Instant::now());
        // The server has no place for any draft.
        assert!(saving.is_only_here(1) && saving.is_only_here(2));
        saving.only_here_of = Some(1);
        assert!(saving.is_only_here(1) && !saving.is_only_here(2));
        saving.go_on();
        assert!(!saving.is_only_here(1));
    }
}
