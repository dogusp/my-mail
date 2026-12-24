//! The writing hub over a real store and a mailbox that remembers (`wiremock`, on this computer):
//! what the user sees, and what is left on the server.

mod answered;
mod elsewhere;
mod heard_again;
mod interleavings;
mod leaving;
mod meanwhile;
mod proof;
mod quitting;
mod reviewed;
mod right_before;
mod sending;
mod steps;
mod support;
mod windows;

pub(super) use support::OutboxGate;
