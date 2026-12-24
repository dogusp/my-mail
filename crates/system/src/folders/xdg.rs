//! Linux and its relatives: the XDG Base Directory specification. A variable that is unset, empty or relative does not
//! count, and the default below the home folder is taken.

use std::path::PathBuf;

use super::{NAME, Purpose};

pub(super) fn folder(purpose: Purpose, variable: fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let (own, below_home) = match purpose {
        Purpose::Data => ("XDG_DATA_HOME", ".local/share"),
        Purpose::Settings => ("XDG_CONFIG_HOME", ".config"),
        Purpose::State => ("XDG_STATE_HOME", ".local/state"),
        Purpose::Cache => ("XDG_CACHE_HOME", ".cache"),
    };
    let base = variable(own).or_else(|| Some(variable("HOME")?.join(below_home)))?;
    Some(base.join(NAME))
}
