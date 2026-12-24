//! Linux: the Hunspell files that are installed.

use crate::find::{HunspellFiles, standard_directories};
use crate::source::Source;

/// The dictionaries of this computer.
#[must_use]
pub fn of_this_computer() -> impl Source + 'static {
    HunspellFiles::new(standard_directories())
}

/// The languages the desktop is set to, in its order: what it is shown in, then those of its
/// formats. Someone who has an English desktop with Turkish dates writes both.
#[must_use]
pub fn desktop_languages() -> Vec<String> {
    crate::find::desktop_languages()
}
