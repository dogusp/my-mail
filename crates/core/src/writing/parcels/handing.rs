//! Sending a mail that was sealed here, through an outgoing server or at Gmail: one attempt, from the note that it begins to what is
//! known of it.
//!
//! 1. It is written down that an attempt begins; then the task hands the bytes over ([`hand_over`]).
//! 2. **The task writes one thing, the mark**: that nobody can know from now on whether the mail is out. What ended before that is
//!    tried again by itself; what ended after it is only ever asked about.
//! 3. **The hub alone writes what came of it**, together with where the mail is in the outbox ([`Parcel::ends`]). While that is not
//!    written, nothing else is begun for the mail.
//!
//! An account sends one mail after the other: servers count connections, and lock an account whose password is refused too often.

use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use my_mail_compose::{
    AttemptId, FailureReason, OutboxItem, Outcome, Recipient, RecipientEntry, State, Wait,
};
use my_mail_model::{AccountId, DraftId, EmailAddress, Timestamp, address_key};
use my_mail_provider::Client;
use my_mail_provider::gmail_post::GmailPost;
use my_mail_provider::post::{MarkError, MessageFacts, Post};
use my_mail_store::{CopyState, OutboxRow, ParcelEnd, ParcelRow, ParcelState, Store};
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::looking::Behind;
use super::{Job, Parcel, Pause, STORE_AGAIN, What, Work, later};
use crate::mail::{At, Mailbox};
use crate::reading::Problem;
use crate::writing::carrier::{Handed, Load, NotHanded, Pauses, hand_over};
use crate::writing::hub::{Hub, Report};
use crate::writing::laying::{self, Laid, Letter, Notes};
use crate::writing::mailing::{self, AtMicrosoft};
use crate::writing::record::Answered;
use crate::writing::seal::Look;
use crate::writing::server_draft::End;
use crate::writing::versions;

/// The handing over of a sealed mail that is under way.
pub(super) struct Handing<M> {
    /// The parcel, as the store numbers them.
    sealed: i64,
    /// What the account signed in with.
    mailbox: M,
    /// Dropping it ends the attempt, unless the mail may be out already: then its answer is waited for.
    stop: Option<oneshot::Sender<()>>,
}

/// It could not be written down that the end of a mail may leave: the outbox says something else by now.
#[derive(Debug, thiserror::Error)]
#[error("this is not the attempt under way any more")]
struct NotUnderWay;

impl<M> Parcel<M> {
    pub(super) fn is_sending(&self) -> bool {
        let job = self.job.as_ref();
        job.is_some_and(|job| matches!(job.what, What::Send(_)))
    }

    /// Ends the handing over of a sealed mail that did not come as far as the mark. It goes again.
    pub(super) fn stop_handing(&mut self) {
        let job = self.job.as_mut();
        if let Some(handing) = job.and_then(|job| job.handing.as_mut()) {
            handing.stop = None;
        }
    }

    /// Whether a sealed part of it may be out, and nobody knows.
    pub(super) fn may_be_out(&self) -> bool {
        let mut parcels = self.row.parcels.iter();
        parcels.any(|one| one.state != ParcelState::Sent && !one.is_certainly_here())
    }

    /// Whether some have it, and others not yet: one who is in Bcc gets a part of his own.
    pub(super) fn is_partly_sent(&self) -> bool {
        let is_sent = |one: &ParcelRow| one.state == ParcelState::Sent;
        let parcels = &self.row.parcels;
        parcels.iter().any(is_sent) && !parcels.iter().all(is_sent)
    }

    /// Those who have it, and those who don't, by the names they were written with. As a mail stops at the first letter that is refused,
    /// the first who doesn't have it is the one it was refused for.
    pub(super) fn who_has_it(&self) -> (Vec<Recipient>, Vec<Recipient>) {
        let people = self.fields.people();
        let named = |address: &EmailAddress| {
            let key = address_key(address.as_str());
            let mut people = people.iter().flat_map(RecipientEntry::people);
            let known = people.find(|one| address_key(one.address().as_str()) == key);
            known.map_or_else(|| Recipient::new("", address.clone()), Clone::clone)
        };
        let of = |is_sent: bool| {
            let parts = self.row.parcels.iter();
            let parts = parts.filter(|one| (one.state == ParcelState::Sent) == is_sent);
            let people = parts.flat_map(|one| one.recipients.iter().map(named));
            people.collect::<Vec<_>>()
        };
        (of(true), of(false))
    }

    /// Whether a part of it is certainly still to go, whatever became of the one that is in doubt.
    pub(super) fn has_more(&self) -> bool {
        let mut parcels = self.row.parcels.iter();
        parcels.any(|one| one.state != ParcelState::Sent && one.is_certainly_here())
    }

    /// Those of which nobody knew are out, as it turned out.
    pub(super) fn ends_of_doubt(&self, copy: CopyState) -> Vec<(i64, ParcelEnd)> {
        let parcels = self.row.parcels.iter().enumerate();
        parcels
            .filter(|(_, one)| one.state != ParcelState::Sent && !one.is_certainly_here())
            .map(|(place, one)| (one.id, ParcelEnd::Sent(copy_of_part(place, copy))))
            .collect()
    }

    /// Whether the server ended the last conversation before it had the mail.
    pub(super) fn waits_since_reached(&self) -> bool {
        let state = self.item.map(|item| item.state());
        matches!(state, Some(State::Queued(Wait::Reached(_))))
    }

    /// It waits like this, which began `at`.
    pub(super) fn waits(
        &mut self,
        wait: Wait,
        now: Instant,
        at: Timestamp,
        pauses: &[Duration; 4],
    ) {
        let until = |time: Timestamp| {
            let left = time.unix_millis().saturating_sub(at.unix_millis());
            now + Duration::from_millis(u64::try_from(left).unwrap_or_default())
        };
        self.pause = match wait {
            Wait::Nothing => Pause::Nothing,
            // The system doesn't say when a single server is back, so that is tried, too.
            Wait::Connection => Pause::Connection(now + pauses[self.tries.min(pauses.len() - 1)]),
            Wait::SignIn => Pause::SignIn,
            Wait::Until(time) | Wait::Reached(time) => Pause::Until(until(time), time),
        };
        if wait != Wait::Nothing {
            self.tries = self.tries.saturating_add(1);
        }
    }
}

impl Load {
    fn of(parcel: &ParcelRow) -> Self {
        Self {
            account: parcel.made_of.account,
            file: parcel.bytes.file.clone(),
            look: Look {
                facts: MessageFacts {
                    len: parcel.bytes.size,
                    is_8bit: parcel.is_8bit,
                    is_international: parcel.is_international,
                },
                sha256: parcel.bytes.sha256,
            },
            sender: parcel.sender.clone(),
            recipients: parcel.recipients.clone(),
        }
    }
}

/// Only the first part has a copy in Sent: the others are the same mail.
const fn copy_of_part(place: usize, copy: CopyState) -> CopyState {
    if place == 0 { copy } else { CopyState::None }
}

/// How the mails of an account leave.
enum Outlet {
    Microsoft(std::sync::Arc<dyn AtMicrosoft>),
    Server(Post),
    Gmail(GmailPost),
}

/// Who is asked where Sent ends, and until when the mark waits for that.
struct EndOfSent {
    behind: Option<Behind>,
    until: Instant,
}

/// The attempt under way, for what is written down of a mail at a provider that has drafts.
struct AtProvider<'a> {
    store: &'a Store,
    parcel: i64,
    order: OutboxRow,
    is_marked: &'a AtomicBool,
    #[cfg(test)]
    dies: &'a crate::writing::tests::Death,
}

impl Notes for AtProvider<'_> {
    async fn lies(&self, remote: String) -> Result<(), MarkError> {
        match self.store.set_parcel_remote(self.parcel, remote).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(NotUnderWay.into()),
            Err(error) => Err(error.into()),
        }
    }

    async fn mark(&self, remote: String) -> Result<(), MarkError> {
        #[cfg(test)]
        self.dies.at(false);
        let marked = self
            .store
            .mark_parcel(self.parcel, self.order.clone(), None, Some(remote));
        match marked.await {
            Ok(true) => self.is_marked.store(true, Ordering::Relaxed),
            Ok(false) => return Err(NotUnderWay.into()),
            Err(error) => return Err(error.into()),
        }
        #[cfg(test)]
        self.dies.at(true);
        Ok(())
    }
}

/// Hands one sealed mail over at Gmail or Microsoft, with the mark right before its draft is sent. `stopped` ends that only before the mark.
async fn attempt_at_provider(
    store: &Store,
    outlet: &Outlet,
    letter: Letter<'_>,
    order: OutboxRow,
    stopped: oneshot::Receiver<()>,
    #[cfg(test)] dies: &crate::writing::tests::Death,
) -> Laid {
    let is_marked = AtomicBool::new(false);
    let notes = AtProvider {
        store,
        parcel: letter.one.id,
        order,
        is_marked: &is_marked,
        #[cfg(test)]
        dies,
    };
    let stop = unwanted(stopped, &is_marked);
    match outlet {
        Outlet::Gmail(post) => laying::hand_over(store, post, letter, &notes, stop).await,
        Outlet::Microsoft(post) => mailing::hand_over(store, &**post, letter, &notes, stop).await,
        // It has a way of its own ([`attempt_once`]).
        Outlet::Server(_) => Laid {
            handed: Handed::Not(NotHanded::Stopped),
            is_other_kept: false,
            went: None,
        },
    }
}

/// Completes when the attempt is not wanted any more and nothing is marked.
async fn unwanted(stopped: oneshot::Receiver<()>, is_marked: &AtomicBool) {
    let _ = stopped.await;
    if is_marked.load(Ordering::Relaxed) {
        // Its answer is wanted for as long as my-mail runs.
        std::future::pending::<()>().await;
    }
}

/// The first part that has not gone, when it and all after it only wait. The parts go one after the other, in their order.
fn next_part(parts: &[ParcelRow]) -> Option<&ParcelRow> {
    let mut left = parts.iter().filter(|one| one.state != ParcelState::Sent);
    let one = left.next()?;
    let can_go = one.marked_at.is_none()
        && one.state == ParcelState::Waiting
        && left.all(|one| one.state == ParcelState::Waiting);
    can_go.then_some(one)
}

/// Hands one sealed mail over, with the mark right before its end leaves. `stopped` ends that only before the mark.
async fn attempt_once(
    store: &Store,
    outlet: &Post,
    one: &ParcelRow,
    order: OutboxRow,
    end: EndOfSent,
    stopped: oneshot::Receiver<()>,
    #[cfg(test)] dies: &crate::writing::tests::Death,
) -> Handed {
    let EndOfSent { behind, until } = end;
    let is_marked = AtomicBool::new(false);
    let (found, noted) = oneshot::channel();
    let mark = async || {
        #[cfg(test)]
        dies.at(false);
        let end = tokio::time::timeout_at(until, noted).await;
        let end = end.ok().and_then(Result::ok).flatten();
        let end = end.or_else(|| one.sent_end.clone());
        match store.mark_parcel(one.id, order, end, None).await {
            Ok(true) => is_marked.store(true, Ordering::Relaxed),
            Ok(false) => return Err(MarkError::from(NotUnderWay)),
            Err(error) => return Err(error.into()),
        }
        #[cfg(test)]
        dies.at(true);
        Ok(())
    };
    let stop = unwanted(stopped, &is_marked);
    // It has to be known before the end of the mail leaves, and is asked for meanwhile.
    let find_end = async {
        if let Some(behind) = behind {
            let _ = found.send(behind.sent_end().await);
        } else {
            drop(found);
        }
        std::future::pending::<Infallible>().await
    };
    let load = Load::of(one);
    tokio::select! {
        handed = hand_over(store, outlet, &load, mark, stop) => handed,
        never = find_end => match never {},
    }
}

/// One attempt, with all it needs.
struct Attempt {
    store: Store,
    outlet: Outlet,
    one: ParcelRow,
    order: OutboxRow,
    end: EndOfSent,
    stopped: oneshot::Receiver<()>,
    /// See [`Letter::may_go_twice`].
    may_go_twice: bool,
    answers: Option<Answered>,
    #[cfg(test)]
    dies: std::sync::Arc<crate::writing::tests::Death>,
}

impl Attempt {
    async fn run(self) -> Laid {
        let (store, one) = (&self.store, &self.one);
        match &self.outlet {
            Outlet::Server(outlet) => {
                let handed = attempt_once(
                    store,
                    outlet,
                    one,
                    self.order,
                    self.end,
                    self.stopped,
                    #[cfg(test)]
                    &self.dies,
                );
                Laid {
                    handed: handed.await,
                    is_other_kept: false,
                    went: None,
                }
            }
            outlet @ (Outlet::Gmail(_) | Outlet::Microsoft(_)) => {
                let letter = Letter {
                    one,
                    thread: versions::conversation(store, one.made_of.account, self.answers).await,
                    may_go_twice: self.may_go_twice,
                };
                attempt_at_provider(
                    store,
                    outlet,
                    letter,
                    self.order,
                    self.stopped,
                    #[cfg(test)]
                    &self.dies,
                )
                .await
            }
        }
    }
}

/// Whose work the copy in Sent of a mail is that left from `mailbox`: Gmail and Microsoft keep one of their own.
fn copy_at(mailbox: &impl Mailbox) -> CopyState {
    let at = mailbox.at();
    if at.is_microsoft() || matches!(at, At::Gmail(..)) {
        CopyState::None
    } else {
        CopyState::Looking
    }
}

impl<M: Mailbox> Hub<M> {
    fn outlet(&self, account: AccountId, mailbox: &M) -> Option<Outlet> {
        if let Some(post) = mailbox.outgoing() {
            return Some(Outlet::Server(post));
        }
        match self.client(account)? {
            Ok(Client::Gmail(mailbox)) => Some(Outlet::Gmail(GmailPost::new(&mailbox))),
            Ok(Client::Graph(mailbox)) => Some(Outlet::Microsoft(std::sync::Arc::new(mailbox))),
            Ok(_) => None,
            Err(error) => {
                tracing::warn!(%error, "an account cannot be asked to send");
                None
            }
        }
    }

    /// The same as [`copy_at`], for a mail that turned out to be sent.
    pub(super) fn copy_after(&self, id: DraftId) -> CopyState {
        let account = self.parcels.get(&id).map(|parcel| parcel.row.account);
        let own = account.and_then(|account| self.own(account));
        own.map_or(CopyState::Looking, |own| copy_at(&own.mailbox))
    }

    /// From when on, while my-mail ends, no mail is handed over any more. The rest of the time is for the answers to those that are
    /// marked: without one nobody would know what became of them.
    pub(in crate::writing) fn sends_until(&self) -> Option<Instant> {
        self.stop_at?.checked_sub(self.config.quit_patience / 4)
    }

    /// Ends what is still under way when that time is over.
    pub(super) fn end_sending(&mut self, now: Instant) {
        if self.sends_until().is_some_and(|until| until <= now) {
            for parcel in self.parcels.values_mut() {
                parcel.stop_handing();
            }
        }
    }

    /// The sealed mail `id` goes out, unless another of its account does just now.
    pub(super) async fn begin_handing(&mut self, id: DraftId, now: Instant) {
        if self.sends_until().is_some_and(|until| until <= now) || self.is_held_up_by_another(id) {
            return;
        }
        let pauses = self.config.pauses;
        let Some(account) = self.parcels.get(&id).map(|parcel| parcel.row.account) else {
            return;
        };
        let mut others = self.parcels.values();
        if others.any(|one| one.row.account == account && one.is_sending()) {
            return;
        }
        let Some(mailbox) = self.own(account).map(|own| own.mailbox.clone()) else {
            return;
        };
        let is_refused = self.refused_outlets.contains(&account);
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        if is_refused {
            // It would be refused again, and too many of those lock the account.
            parcel.pause = Pause::SignIn;
            return;
        }
        let outlet = self.outlet(account, &mailbox);
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Some(outlet) = outlet else {
            tracing::warn!("it is not known how the mails of an account leave");
            return parcel.put_off(now, None, &pauses);
        };
        let Some(one) = next_part(&parcel.row.parcels).cloned() else {
            tracing::error!("a sealed mail is not one that can go");
            return self.failed(id, FailureReason::NotAsAgreed).await;
        };
        if one.may_be_out {
            // Only the user sends it once more, and by now it may be known that there is no need to.
            let holds = self.config.look_holds;
            let looked = parcel.looked_at.take();
            if looked.is_none_or(|at| now.saturating_duration_since(at) > holds) {
                if self.stop_at.is_none() {
                    self.seek(id);
                }
                return;
            }
        }
        let Some(before) = parcel.item else {
            return;
        };
        let mut item = before;
        let Ok(attempt) = item.begin(Timestamp::now()) else {
            return;
        };
        parcel.item = Some(item);
        parcel.saving.has_to_look_again();
        let is_written = self.write_item(id).await.is_ok();
        // What the first attempt may have left in Sent is there already when it is sent again.
        let behind = self.behind(account).filter(|_| !one.may_be_out);
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let Some(order) = parcel.outbox_row().filter(|_| is_written) else {
            // Nothing goes out that is not written down.
            (parcel.item, parcel.unwritten) = (Some(before), None);
            return parcel.put_off(now, Some(STORE_AGAIN), &pauses);
        };
        let sealed = one.id;
        let (may_go_twice, answers) = (parcel.leave.sent, parcel.fields.answers.clone());
        let (stop, stopped) = oneshot::channel::<()>();
        let whole = Attempt {
            store: self.store.clone(),
            outlet,
            one,
            order,
            end: EndOfSent {
                behind,
                until: Instant::now() + self.config.end_patience,
            },
            stopped,
            may_go_twice,
            answers,
            #[cfg(test)]
            dies: std::sync::Arc::clone(&self.config.handing_dies),
        };
        let work = Work::begin(&mut self.tasks, async move {
            let laid = whole.run().await;
            Report::Ended(id, End::Handed { attempt, laid })
        });
        parcel.job = Some(Job {
            what: What::Send(attempt),
            work,
            handing: Some(Handing {
                sealed,
                mailbox,
                stop: Some(stop),
            }),
        });
    }

    pub(super) async fn handed(
        &mut self,
        id: DraftId,
        attempt: AttemptId,
        handing: &Handing<M>,
        handed: Handed,
        now: Instant,
    ) {
        let Some(tries) = self.parcels.get(&id).map(|parcel| parcel.tries) else {
            return;
        };
        if let Handed::Not(error) = &handed {
            tracing::warn!(%error, "a mail was not sent");
        }
        let at = Timestamp::now();
        let pauses = Pauses {
            passing: &self.config.pauses,
            reached: &self.config.reached_pauses,
        };
        let outcome = handed.outcome(tries, at, pauses);
        self.handing_ended(id, attempt, handing, outcome, handed.said(), (now, at))
            .await;
    }

    /// The task that handed it over ended without a word. Only what the store says of the mark tells how far it came: the writing of
    /// a mark that nobody waited for any more is over before this is read.
    pub(super) async fn handing_lost(
        &mut self,
        id: DraftId,
        attempt: AttemptId,
        handing: &Handing<M>,
        now: Instant,
    ) {
        let at = Timestamp::now();
        let row = self.store.draft(id).await;
        let is_here = row.ok().flatten().is_some_and(|row| {
            let mut parcels = row.parcels.iter();
            parcels.any(|one| one.id == handing.sealed && one.marked_at.is_none())
        });
        let outcome = if is_here {
            let pause = self.config.pauses[0];
            Outcome::NotAccepted(Wait::Until(later(at, Some(pause))))
        } else {
            Outcome::NoAnswer
        };
        self.handing_ended(id, attempt, handing, outcome, None, (now, at))
            .await;
    }

    /// Writes down what came of the attempt, and says what the user has to know of it.
    async fn handing_ended(
        &mut self,
        id: DraftId,
        attempt: AttemptId,
        handing: &Handing<M>,
        outcome: Outcome,
        refused: Option<String>,
        (now, at): (Instant, Timestamp),
    ) {
        let pauses = self.config.pauses;
        let Some(parcel) = self.parcels.get_mut(&id) else {
            return;
        };
        let parts = &parcel.row.parcels;
        let place = parts.iter().position(|one| one.id == handing.sealed);
        let is_accepted = outcome == Outcome::Accepted;
        let is_more = is_accepted
            && parts
                .iter()
                .any(|one| one.id != handing.sealed && one.state != ParcelState::Sent);
        let Some(item) = &mut parcel.item else {
            return;
        };
        let outcome = if is_more {
            // The next part goes at once, and that is no other try.
            Outcome::NotMade(Wait::Nothing)
        } else {
            outcome
        };
        if let Err(error) = item.finish(attempt, outcome) {
            tracing::error!(%error, "the end of a sending fits no attempt");
        }
        let state = item.state();
        // Of one that was refused the user hears at once.
        parcel.looked = matches!(state, State::Failed(_));
        (parcel.search, parcel.looked_at) = (None, None);
        parcel.pause = Pause::Nothing;
        let end = match state {
            // Where its copy is, is a question of its own.
            _ if is_accepted => {
                let copy = copy_at(&handing.mailbox);
                ParcelEnd::Sent(copy_of_part(place.unwrap_or_default(), copy))
            }
            State::Sent => ParcelEnd::Sent(copy_at(&handing.mailbox)),
            State::Sending(_) | State::Unknown(_) => ParcelEnd::Unknown,
            State::Failed(_) => ParcelEnd::Refused { refused },
            State::Held { .. } | State::Queued(_) | State::TakenBack => {
                ParcelEnd::NotSent { refused }
            }
        };
        parcel.ends.push((handing.sealed, end));
        if let State::Queued(wait) = state {
            parcel.waits(wait, now, at, &pauses);
        }
        let account = parcel.row.account;
        if state == State::Queued(Wait::SignIn) {
            let own = self.own(account);
            if own.is_some_and(|own| own.mailbox.is_same(&handing.mailbox)) {
                self.refused_outlets.insert(account);
            } else if let Some(parcel) = self.parcels.get_mut(&id) {
                // The account has another sign-in since.
                parcel.lift();
            }
        }
        let is_written = self.write_item(id).await.is_ok();
        match state {
            State::Sent => self.sent(id, now).await,
            State::Failed(reason) => {
                if !is_written {
                    // What is stored would send it at the next start.
                    self.withhold().await;
                }
                self.tell_failure(id, reason);
            }
            // The next step asks the user about one of which nobody knows.
            _ => {}
        }
    }

    /// What came of the last attempt is written down: only then can anything else be decided about the mail.
    pub(in crate::writing) async fn settled(&mut self, id: DraftId) -> Result<(), Problem> {
        match self.parcels.get(&id) {
            Some(parcel) if !parcel.ends.is_empty() => self.write_item(id).await,
            _ => Ok(()),
        }
    }

    /// The user says that a sealed mail was sent.
    pub(super) async fn take_sealed_as_sent(
        &mut self,
        id: DraftId,
        item: OutboxItem,
    ) -> Result<(), Problem> {
        let copy = self.copy_after(id);
        let parcel = self.parcels.get_mut(&id).ok_or_else(Problem::not_found)?;
        let before = (
            parcel.item,
            std::mem::take(&mut parcel.ends),
            parcel.unwritten,
        );
        parcel.ends = parcel.ends_of_doubt(copy);
        parcel.item = Some(item);
        if parcel.has_more() {
            // The others have not got it: that goes on.
            let mut item = before.0.unwrap_or(item);
            item.send_again().map_err(|_| Problem::not_found())?;
            parcel.item = Some(item);
            (parcel.search, parcel.looked_at, parcel.looked) = (None, None, false);
        }
        if let Err(problem) = self.write_item(id).await {
            if let Some(parcel) = self.parcels.get_mut(&id) {
                (parcel.item, parcel.ends, parcel.unwritten) = before;
                parcel.looked = false;
            }
            return Err(problem);
        }
        // It goes on with its copy.
        Ok(())
    }
}
