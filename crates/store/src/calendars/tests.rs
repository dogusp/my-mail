//! The calendars against a made-up server of each kind: [`world`] is the server and the core around the store, [`model`] random
//! histories, [`sequences`] every short history of one change, [`handed`] who may have got something already, [`saw`] what others write among waiting changes, [`cases`] what has to be so in particular,
//! [`managing`] what the user does with the calendars themselves, [`files`] the files that go with events, [`reviewed`] what a review found,
//! [`after_cut`] the meetings that are named once a series was cut, [`again`] a cut whose new series was taken back, [`differing`] meetings that differ from a series that waits, [`places`] where events were, [`takes`] what comes in by mail with the answer
//! that follows it, and [`told`] the mails to guests.

mod after_cut;
mod again;
mod cases;
mod differing;
mod files;
mod handed;
mod imports;
mod made_from_sight;
mod managing;
mod model;
mod places;
mod reviewed;
mod saw;
mod sequences;
mod takes;
mod told;
mod world;
