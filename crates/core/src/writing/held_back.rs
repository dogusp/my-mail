//! A mail that was to be sent when my-mail ended, before it was known whether it goes encrypted. It is a draft again (`guard.rs`), and
//! the user hears of it at the next start: whoever pressed Send and closed my-mail believes that it is out.
//!
//! It is written down of the draft (`drafts.held_back`), said once, and forgotten when it was said or the draft goes out. It is not
//! said before somebody shows it (`listening.rs`). A toast takes the place of the one before it, so with several of them one is said at
//! each start, the oldest first.

use super::hub::Hub;
use super::record::Fields;
use super::view::{ComposeId, Notice, WritingEvent};
use crate::mail::Mailbox;

impl<M: Mailbox> Hub<M> {
    /// my-mail ends, and nobody knows how the mail in this window was to go.
    pub(super) async fn hold_back(&mut self, compose: ComposeId) {
        tracing::warn!("a mail is a draft again: it was not known how it is to go");
        let Some(id) = self.windows.get(&compose).and_then(|window| window.id) else {
            // The store has none of it, and has said so.
            return;
        };
        if let Err(error) = self.store.draft_was_held_back(id).await {
            tracing::error!(%error, "it could not be written down that a mail was not sent");
        }
    }

    /// Says of one mail that it wasn't sent when my-mail ended, once the interface is there and the drafts are read.
    pub(super) async fn say_held_back(&mut self) {
        if !self.listening.may_tell_held_back() || self.stop_at.is_some() {
            return;
        }
        // They stand in the order in which they were first written down.
        let held = self.parcels.iter().find(|(_, parcel)| {
            let row = &parcel.row;
            row.held_back && !row.dropped && row.outbox.is_none()
        });
        let Some((draft, subject)) =
            held.map(|(id, one)| (*id, Fields::read(&one.row.fields).subject))
        else {
            return;
        };
        self.listening.told_held_back();
        self.emit(WritingEvent::Notice(Notice::HeldBack { draft, subject }));
        if let Err(error) = self.store.draft_held_back_was_told(draft).await {
            // It is said once more after the next start.
            tracing::warn!(%error, "it could not be written down that the user was told");
        }
        if let Some(parcel) = self.parcels.get_mut(&draft) {
            parcel.row.held_back = false;
        }
    }
}
