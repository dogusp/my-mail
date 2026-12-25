//! The writing hub over a real store and a mailbox that remembers (`wiremock`, on this computer):
//! what the user sees, and what is left on the server.

mod answered;
mod copying;
mod desk;
mod elsewhere;
mod graph;
mod handing;
mod heard_again;
mod interleavings;
mod leaving;
mod looking;
mod meanwhile;
mod office;
mod office_proof;
#[path = "../../../provider/tests/post_office/mod.rs"]
#[allow(
    clippy::duplicate_mod,
    reason = "the tests of the accounts have its mailbox for themselves"
)]
mod post_office;
mod proof;
mod quitting;
mod reviewed;
mod right_before;
mod sealed;
mod sealing;
mod sending;
mod sources;
mod steps;
mod stories;
mod support;
mod upgraded;
mod windows;
mod wire;
mod world;

pub(super) use support::{Death, StepGate, WriteGate};
