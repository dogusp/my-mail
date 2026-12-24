//! macOS: the folders Apple's file system guide names, below the user's library.

use std::path::PathBuf;

use super::{NAME, Purpose};

pub(super) fn folder(purpose: Purpose, variable: fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let library = variable("HOME")?.join("Library");
    let below = match purpose {
        Purpose::Data | Purpose::Settings | Purpose::State => "Application Support",
        Purpose::Cache => "Caches",
    };
    Some(library.join(below).join(NAME))
}
