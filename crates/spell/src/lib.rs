//! Spell checking for what the user writes (`docs/ARCHITECTURE.md` §9.7).
//!
//! It works with the Hunspell dictionaries on this computer ([`find`]) and nothing leaves it.
//! [`Speller`] does the work on a thread of its own: reading a dictionary takes up to a second
//! and a suggestion a tenth of one. A word is right when any of the languages that are on knows it.
//! Offsets are in UTF-16 units, as Qt counts.

mod checker;
mod dictionary;
mod find;
mod marks;
mod personal;
mod service;
mod text;

pub use dictionary::{Dictionary, DictionaryError};
pub use find::{Found, MOST_LANGUAGES, automatic, desktop_languages, find, standard_directories};
pub use marks::{Mark, mark_at, moved, written};
pub use personal::{PersonalWords, WordsError};
pub use service::{Choice, Event, Languages, Speller, Ticket};
pub use text::{Word, word_at, words};
