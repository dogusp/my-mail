//! What a mail left at Gmail that is not to go any more: the draft it was laid into is taken away again.
//!
//! The mail was taken back, thrown away, sealed as something else or moved to another account. Its text is on this computer, and a
//! draft of the same beside it would be one too many in Drafts. The store knows what lies there ([`Store::laid_behind`]), also after a
//! restart, until it is gone; without a connection it waits. A draft that somebody else changed is theirs and stays, and the user hears
//! of it.

use std::collections::HashMap;
use std::sync::Arc;

use my_mail_graph::GraphError;
use my_mail_model::AccountId;
use my_mail_provider::Client;
use my_mail_provider::gmail_post::{AtGmail, GmailPost, GmailPostError, GmailTakenBack};
use my_mail_store::{LaidBehind, Store, StoreError};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::mail::Mailbox;
use crate::writing::hub::{DISCARDED, Hub, Mail, Report};
use crate::writing::mailing::{self, AtMicrosoft};
use crate::writing::view::Notice;

/// When something is taken away next.
#[derive(Default)]
pub(in crate::writing) struct GivingBack {
    at: Option<Instant>,
    tries: usize,
    /// Something was left behind while the last look at the store ran.
    is_more: bool,
    work: Option<AbortHandle>,
}

impl GivingBack {
    /// Something may lie there that is not wanted any more.
    pub(in crate::writing) fn soon(&mut self) {
        self.at = Some(Instant::now());
        self.tries = 0;
        self.is_more = true;
    }

    /// When it goes on.
    pub(in crate::writing) const fn at(&self) -> Option<Instant> {
        self.at
    }

    /// my-mail ends; it goes on at the next start.
    pub(in crate::writing) fn end(&mut self) {
        self.at = None;
        if let Some(work) = self.work.take() {
            work.abort();
        }
    }
}

/// What came of one go.
#[derive(Default)]
pub(in crate::writing) struct GivenBack {
    /// The accounts in whose Drafts something changed.
    accounts: Vec<AccountId>,
    /// The subjects of the drafts that somebody else changed.
    kept: Vec<String>,
    /// Something is still there, or may be.
    is_left: bool,
}

/// Why one was not taken away.
#[derive(Debug, thiserror::Error)]
enum NotGiven {
    #[error(transparent)]
    Gmail(#[from] GmailPostError),
    #[error(transparent)]
    Microsoft(#[from] GraphError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// Where drafts of ours may lie.
enum Place {
    Gmail(GmailPost),
    Microsoft(Arc<dyn AtMicrosoft>),
}

async fn give_back(store: &Store, posts: &HashMap<AccountId, Place>) -> GivenBack {
    let mut given = GivenBack::default();
    let behind = match store.laid_behind().await {
        Ok(behind) => behind,
        Err(error) => {
            tracing::warn!(%error, "it cannot be read what lies at Gmail");
            given.is_left = true;
            return given;
        }
    };
    for one in behind {
        // An account that is at neither now has it when it is there again.
        let Some(post) = posts.get(&one.account) else {
            continue;
        };
        match take_away(store, post, &one).await {
            Ok(GmailTakenBack::Deleted | GmailTakenBack::Gone) => given.accounts.push(one.account),
            Ok(GmailTakenBack::Kept { subject }) => given.kept.push(subject.as_str().to_owned()),
            Ok(GmailTakenBack::NotYet) => given.is_left = true,
            Err(error) => {
                tracing::warn!(%error, "a draft that is not wanted any more is still at Gmail");
                given.is_left = true;
            }
        }
    }
    given
}

async fn take_away(
    store: &Store,
    post: &Place,
    one: &LaidBehind,
) -> Result<GmailTakenBack, NotGiven> {
    let post = match post {
        Place::Gmail(post) => post,
        Place::Microsoft(post) => {
            mailing::take_back(&**post, &one.remote).await?;
            store.forget_laid(one.id).await?;
            return Ok(GmailTakenBack::Gone);
        }
    };
    let taken = if let Some(at) = AtGmail::from_text(&one.remote) {
        post.take_back(&at).await?
    } else {
        tracing::error!("it cannot be read where a mail lies at Gmail");
        GmailTakenBack::Gone
    };
    if taken != GmailTakenBack::NotYet {
        store.forget_laid(one.id).await?;
    }
    Ok(taken)
}

impl<M: Mailbox> Hub<M> {
    /// Takes away what was left at Gmail, when it is time to.
    pub(in crate::writing) fn give_back(&mut self, now: Instant) {
        if self.giving_back.at.is_none_or(|at| at > now)
            || self.is_offline()
            || self.stop_at.is_some()
        {
            return;
        }
        let work = self.giving_back.work.as_ref();
        if work.is_some_and(|work| !work.is_finished()) {
            // Its end says when it goes on.
            self.giving_back.at = None;
            return;
        }
        let mut posts = HashMap::new();
        for own in &self.accounts {
            let place = match self.client(own.id) {
                Some(Ok(Client::Gmail(mailbox))) => Place::Gmail(GmailPost::new(&mailbox)),
                Some(Ok(Client::Graph(mailbox))) => Place::Microsoft(Arc::new(mailbox)),
                _ => continue,
            };
            posts.insert(own.id, place);
        }
        (self.giving_back.at, self.giving_back.is_more) = (None, false);
        if posts.is_empty() {
            return;
        }
        let store = self.store.clone();
        let work = async move { Report::GivenBack(give_back(&store, &posts).await) };
        self.giving_back.work = Some(self.tasks.spawn(work));
    }

    pub(in crate::writing) async fn given_back(&mut self, given: GivenBack, now: Instant) {
        self.giving_back.work = None;
        for account in given.accounts {
            self.wrote(account, DISCARDED);
        }
        for subject in given.kept {
            let notice = Notice::CopyKept {
                subject,
                was_sent: false,
                changed_at: None,
            };
            self.tell_of_another(notice, Mail::None).await;
        }
        let giving = &mut self.giving_back;
        if giving.is_more {
            giving.at = Some(now);
        } else if given.is_left {
            let pauses = &self.config.pauses;
            giving.at = Some(now + pauses[giving.tries.min(pauses.len() - 1)]);
            giving.tries = giving.tries.saturating_add(1);
        }
    }
}
