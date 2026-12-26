//! The writing hub over a real store and a mailbox that remembers (`wiremock`, on this computer):
//! what the user sees, and what is left on the server.

mod answered;
mod at_gmail;
mod closed_for;
mod closed_there;
mod copying;
mod desk;
mod drafts_there;
mod elsewhere;
mod from_file;
mod google;
mod graph;
mod handing;
mod heard_again;
mod hidden;
mod interleavings;
mod kept_secret;
mod leaving;
mod locks;
mod looking;
mod meanwhile;
mod meetings;
mod office;
mod office_proof;
mod own_drafts;
#[path = "../../../provider/tests/post_office/mod.rs"]
#[allow(
    clippy::duplicate_mod,
    reason = "the tests of the accounts have its mailbox for themselves"
)]
mod post_office;
mod proof;
mod protected;
mod queued_meetings;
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
mod whom;
mod windows;
mod wire;
mod world;

pub(super) use support::{Death, StepGate, WriteGate};
