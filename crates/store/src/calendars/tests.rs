//! The calendars against a made-up server of each kind: [`world`] is the server and the core around the store, [`model`] random
//! histories, [`sequences`] every short history of one change, [`handed`] who may have got something already, [`saw`] what others write among waiting changes, [`cases`] what has to be so in particular, and [`reviewed`] what a
//! review found.

mod cases;
mod handed;
mod model;
mod reviewed;
mod saw;
mod sequences;
mod world;
