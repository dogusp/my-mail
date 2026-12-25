//! The mails to the guests of a meeting whose server doesn't tell them. What is in them is the core's to write ([`GuestMails`]); here
//! they are stored in one step with the outcome of the change they are about. So a guest gets each of them once, however often my-mail
//! stops: before that step the change is asked for again, and after it the mails are in the outbox.

use std::future::Future;
use std::pin::Pin;

use my_mail_model::{AccountId, DraftId, ItemChangeId, Timestamp};
use my_mail_provider::calendar::Calendars;
use my_mail_store::{ItemCall, ItemEnd, ItemOutcome, NewMeetingOrder, StoreError};

use super::after::{Afterwards, HeldBack};
use super::engine::Worker;

/// The mails that follow from a change.
#[derive(Debug, Clone, Default)]
pub struct Written {
    /// The mails; none when nobody has to hear of it.
    pub mails: Vec<NewMeetingOrder>,
    /// So many people should have got one and have no mail address.
    pub no_address: usize,
    /// Those no mail is written to until the user says so, as it would go readable. They are in none of the `mails`.
    pub held: Option<HeldBack>,
}

/// The mails, once they are written.
pub type Writing<'a> = Pin<Box<dyn Future<Output = Option<Written>> + Send + 'a>>;

/// Writes to guests in place of a server.
pub trait GuestMails: Send + Sync {
    /// The mails that follow from a change of `account` that came to `outcome`: to all whom `after` says are to be told by mail and to
    /// those its server didn't reach. There can be none, when nobody has to hear of it after all. `None` when they cannot be written:
    /// then `after` is kept, and the user hears that nobody was told.
    ///
    /// Nothing is stored or sent by this. Whoever asks twice gets the same mails.
    fn write<'a>(
        &'a self,
        account: AccountId,
        after: &'a Afterwards,
        outcome: &'a ItemOutcome,
    ) -> Writing<'a>;

    /// These are in the outbox now, and are to be sent.
    fn queued(&self, mails: Vec<DraftId>);
}

impl<M, G> Worker<M, G>
where
    M: my_mail_graph::AccessTokens,
    G: my_mail_gmail::AccessTokens,
{
    /// Stores what a change came to, with the mails that follow from it and what is left to say or do.
    pub(super) async fn answered(
        &self,
        id: ItemChangeId,
        outcome: &ItemOutcome,
        after: Option<&Afterwards>,
        now: Timestamp,
    ) -> Result<ItemEnd, StoreError> {
        let Some(after) = after else {
            let done = self.store.item_change_done(id, outcome.clone(), None, now);
            return done.await;
        };
        let into = match &after.call {
            ItemCall::Move(call) => call
                .account
                .and_then(|account| self.others.calendars(account)),
            _ => None,
        };
        let after = self.with_addresses(after, into.as_ref()).await;
        if after.needs_mail() {
            let written = self.mails.write(self.account, &after, outcome).await;
            if let Some(Written {
                mails,
                no_address,
                held,
            }) = written
            {
                let held = after.held_back(held);
                let left = after.clone().after_mails(no_address);
                let left = left.iter().chain(&held);
                let told = self.store.item_change_told(
                    id,
                    outcome.clone(),
                    left.flat_map(|left| stored(Some(left))).collect(),
                    mails,
                    now,
                );
                match told.await {
                    Ok((end, queued)) => {
                        if !queued.is_empty() {
                            self.mails.queued(queued);
                        }
                        return Ok(end);
                    }
                    // The account the mails were to go from is gone meanwhile. The change is made all the same.
                    Err(StoreError::NotFound { .. }) => {
                        tracing::warn!("nobody is there any more to write to the guests");
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        let told =
            self.store
                .item_change_told(id, outcome.clone(), stored(Some(&after)), Vec::new(), now);
        Ok(told.await?.0)
    }

    /// `after` with who the user is at the servers, when that decides who gets a mail, now or once the user says so.
    async fn with_addresses(
        &self,
        after: &Afterwards,
        into: Option<&Calendars<M, G>>,
    ) -> Afterwards {
        let mut after = after.clone();
        if !after.all_told() {
            after.me = own(&self.calendars).await;
            if let Some(into) = into {
                after.me_there = own(into).await;
            }
        }
        after
    }
}

/// The user's addresses at a server. Without them the account's own has to do.
async fn own<M, G>(calendars: &Calendars<M, G>) -> Vec<String>
where
    M: my_mail_graph::AccessTokens,
    G: my_mail_gmail::AccessTokens,
{
    match calendars.own_addresses().await {
        Ok(all) => all.iter().map(|one| one.as_str().to_owned()).collect(),
        Err(error) => {
            tracing::warn!(%error, "the user's addresses at the server are not known");
            Vec::new()
        }
    }
}

fn stored(after: Option<&Afterwards>) -> Vec<String> {
    let text = after.map(Afterwards::to_stored).transpose();
    match text {
        Ok(text) => text.into_iter().collect(),
        Err(error) => {
            tracing::error!(%error, "what is left to do after a change cannot be stored");
            Vec::new()
        }
    }
}
