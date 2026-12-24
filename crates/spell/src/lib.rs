//! Spell checking for what the user writes (`docs/ARCHITECTURE.md` §9.7).
//!
//! It works with the dictionaries of this computer ([`of_this_computer`]) and nothing leaves it: Hunspell's files on
//! Linux, the system's own spell checker on Windows and macOS.
//! [`Speller`] does the work on a thread of its own: reading a dictionary takes up to a second
//! and a suggestion a tenth of one. A word is right when any of the languages that are on knows it.
//! Offsets are in UTF-16 units, as Qt counts.

mod checker;
mod dictionary;
mod find;
#[cfg_attr(any(windows, target_os = "macos"), path = "here/system.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "here/files.rs")]
mod here;
mod hunspell;
/// Tested everywhere.
#[cfg(any(windows, target_os = "macos", test))]
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
mod letters;
mod marks;
mod personal;
mod service;
mod source;
mod text;

pub use dictionary::{Dictionary, DictionaryError};
pub use find::{HunspellFiles, standard_directories};
pub use here::{desktop_languages, of_this_computer};
pub use marks::{Mark, mark_at, moved, written};
pub use personal::{PersonalWords, WordsError};
pub use service::{Choice, Event, Languages, Speller, Ticket};
pub use source::{Found, MOST_LANGUAGES, Source, automatic};
pub use text::{Word, word_at, words};
