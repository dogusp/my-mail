//! The changes of calendars and contacts that wait for the user, as the engines tell them.
//!
//! Most of them stop with the answer to their own request. Some stop with what becomes of another one: the server's answer to the change before
//! them shows that somebody else was there, or that the event is gone. The store notes it, and here it is seen, so that it is told as well.

use std::collections::HashSet;

use my_mail_model::ItemChangeId;
use my_mail_store::{ItemEnd, ItemState, WaitingItem};

/// Those the owner knows of.
#[derive(Debug, Default)]
pub(crate) struct AtRest {
    known: HashSet<(ItemChangeId, ItemEnd)>,
}

impl AtRest {
    /// The owner was told how this one ended.
    pub(crate) fn told(&mut self, id: ItemChangeId, end: ItemEnd) {
        self.known.retain(|(known, _)| *known != id);
        if matches!(end, ItemEnd::Question | ItemEnd::Failed) {
            self.known.insert((id, end));
        }
    }

    /// Looks at what waits now. Those that came to rest since, for the owner to be told.
    pub(crate) fn news<'a>(
        &mut self,
        waiting: impl Iterator<Item = &'a WaitingItem>,
    ) -> Vec<(ItemChangeId, ItemEnd)> {
        let now: Vec<_> = waiting
            .filter_map(|item| Some((item.id, end(item.state)?)))
            .collect();
        let before = std::mem::take(&mut self.known);
        self.known = now.iter().copied().collect();
        now.into_iter()
            .filter(|one| !before.contains(one))
            .collect()
    }
}

/// `None`: it is on its way.
const fn end(state: ItemState) -> Option<ItemEnd> {
    match state {
        ItemState::Question => Some(ItemEnd::Question),
        ItemState::Failed => Some(ItemEnd::Failed),
        ItemState::Held | ItemState::Ready | ItemState::Asked => None,
    }
}
