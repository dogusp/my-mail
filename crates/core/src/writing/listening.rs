//! What is to be said before the interface is there. The core starts first and reads what was left when my-mail ended, and nobody hears
//! an event that comes before its listener: the toasts of that moment would be gone.
//!
//! So every [`Notice`](super::Notice) waits until whoever shows them says so ([`WritingCommand::Listen`](super::WritingCommand::Listen)),
//! and none counts as heard before. States and lists don't wait: they are asked for.

use std::sync::{Mutex, PoisonError};

use super::hub::Hub;
use super::view::WritingEvent;
use crate::Event;
use crate::mail::Mailbox;
use crate::reading::Problem;

#[derive(Default)]
pub(super) struct Listening {
    /// Whether somebody shows the notices.
    is_there: bool,
    /// Those that came before that.
    early: Mutex<Vec<WritingEvent>>,
    /// One toast says it in each run (`held_back.rs`).
    has_told_held_back: bool,
    /// Why the signatures could not be read at the start: whoever asks for them hears it.
    pub(super) no_signatures: Option<Problem>,
}

impl Listening {
    /// Whether it can be said now of a mail that it was held back. True once in a run.
    pub(super) const fn may_tell_held_back(&self) -> bool {
        self.is_there && !self.has_told_held_back
    }

    pub(super) const fn told_held_back(&mut self) {
        self.has_told_held_back = true;
    }
}

impl<M: Mailbox> Hub<M> {
    /// Tells it now, or a notice as soon as somebody shows it.
    pub(super) fn say(&self, event: WritingEvent) {
        if !self.listening.is_there && matches!(event, WritingEvent::Notice(_)) {
            let early = self.listening.early.lock();
            early.unwrap_or_else(PoisonError::into_inner).push(event);
            return;
        }
        self.events.emit(Event::Writing(event));
    }

    /// The interface is there, and hears what is told from now on.
    pub(super) async fn listens(&mut self) {
        self.listening.is_there = true;
        let early = self.listening.early.get_mut();
        let early = std::mem::take(early.unwrap_or_else(PoisonError::into_inner));
        for event in early {
            self.events.emit(Event::Writing(event));
        }
        self.say_held_back().await;
    }
}
