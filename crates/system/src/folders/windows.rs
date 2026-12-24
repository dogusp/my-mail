//! Windows: one folder in the part of the profile that stays on this computer. What can go is below it, so that nothing of
//! the user's is ever taken for it.

use std::path::PathBuf;

use super::{InData, NAME, Purpose};

pub(super) fn folder(purpose: Purpose, variable: fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let local = variable("LOCALAPPDATA")
        .or_else(|| Some(variable("USERPROFILE")?.join("AppData").join("Local")))?;
    let own = local.join(NAME);
    Some(match purpose {
        Purpose::Data | Purpose::Settings | Purpose::State => own,
        Purpose::Cache => InData::Cache.below(&own),
    })
}
