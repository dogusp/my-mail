//! What the hub does for the search among the events. It goes on whether the calendar is on the screen or not.

use std::time::Duration;

use my_mail_store::{Searched, StoreError};
use tokio::time::Instant;

use super::Hub;
use crate::agenda::clock::Clock;
use crate::calendar::search::{self, EventSearch, EventsFound, RecentsAct};
use crate::calendar::shown::Here;
use crate::calendar::view::CalendarEvent;
use crate::mail::Mailbox;
use crate::reading::Desktop;

/// While an event waits for the search index, what is found is looked at again this often.
pub(super) const INDEX_REST: Duration = Duration::from_secs(1);

/// The search that is open.
#[derive(Default)]
pub(super) struct Finding {
    asked: Option<(u64, EventSearch)>,
    /// What the store found.
    stored: Option<my_mail_store::EventsFound>,
    told: Option<EventsFound>,
    /// Not every event is in the index yet: it is looked again then.
    again_at: Option<Instant>,
}

impl Finding {
    pub(super) const fn is_open(&self) -> bool {
        self.asked.is_some()
    }

    /// An event waits for the index.
    pub(super) const fn waits(&self) -> bool {
        self.again_at.is_some()
    }

    pub(super) fn is_due(&self) -> bool {
        self.again_at.is_some_and(|at| at <= Instant::now())
    }
}

impl<M: Mailbox, D: Desktop, C: Clock> Hub<M, D, C> {
    pub(super) fn search(&mut self, request: u64, search: &EventSearch) {
        self.finding = Finding {
            asked: Some((request, search.clone())),
            ..Finding::default()
        };
        self.reads_again = true;
        self.rests_until = Instant::now();
    }

    /// The search is over. One that found something is offered again.
    pub(super) async fn end_search(&mut self) {
        let Finding { asked, told, .. } = std::mem::take(&mut self.finding);
        let Some((_, search)) = asked else {
            return;
        };
        let has_some =
            told.is_some_and(|found| !found.coming.is_empty() || !found.earlier.is_empty());
        if has_some {
            let text = search.text.trim().to_owned();
            let recents = self.store.remember_search(Searched::Events, text).await;
            self.tell_recents(recents);
        }
    }

    pub(super) async fn recents(&mut self, act: &RecentsAct) {
        let recents = match act {
            RecentsAct::Tell => self.store.recent_searches(Searched::Events).await,
            RecentsAct::Forget(text) => {
                let only = Some(text.clone());
                self.store.forget_searches(Searched::Events, only).await
            }
            RecentsAct::Clear => self.store.forget_searches(Searched::Events, None).await,
        };
        self.tell_recents(recents);
    }

    fn tell_recents(&self, recents: Result<Vec<String>, StoreError>) {
        match recents {
            Ok(recents) => self.emit(CalendarEvent::Recents(recents)),
            Err(error) => tracing::warn!(%error, "the last searches cannot be read or kept"),
        }
    }

    /// Looks for what is searched in the store once more.
    pub(super) async fn find_events(&mut self, here: &Here) -> Result<(), StoreError> {
        let Some((_, search)) = &self.finding.asked else {
            return Ok(());
        };
        let wanted = search::wanted(search, here);
        // What comes into the index from here on is seen the next time.
        let waiting = self.store.events_to_be_indexed().await?;
        self.finding.stored = Some(self.store.search_events(wanted).await?);
        self.finding.again_at = (waiting > 0).then(|| Instant::now() + INDEX_REST);
        Ok(())
    }

    /// Tells what was found, when it is not as it was told last.
    pub(super) fn tell_found(&mut self, here: &Here) {
        let (Some((request, search)), Some(stored)) = (&self.finding.asked, &self.finding.stored)
        else {
            return;
        };
        let moves = self.moves();
        let beside = (&self.listed, &moves[..]);
        let found = search::found(*request, &search.text, stored, beside, here);
        if self.finding.told.as_ref() != Some(&found) {
            self.emit(CalendarEvent::Found(Box::new(found.clone())));
            self.finding.told = Some(found);
        }
    }
}
