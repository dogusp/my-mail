//! Linux and its relatives: the XDG Base Directory specification. A variable that is unset, empty or relative does not
//! count, and the default below the home folder is taken.

use std::path::{Path, PathBuf};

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

/// As `xdg-user-dirs` wrote it down for this user, in their language.
pub(super) fn documents(variable: fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let home = variable("HOME")?;
    let settings = variable("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    let text = std::fs::read_to_string(settings.join("user-dirs.dirs")).ok()?;
    documents_in(&text, &home)
}

/// The file has lines as a shell reads them: `XDG_DOCUMENTS_DIR="$HOME/Documents"`, always in quotes and either below the home folder or a
/// whole path. The home folder itself means that there is none.
pub(super) fn documents_in(text: &str, home: &Path) -> Option<PathBuf> {
    let value = text.lines().rev().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == "XDG_DOCUMENTS_DIR").then(|| value.trim())
    })?;
    let value = value.strip_prefix('"')?.strip_suffix('"')?;
    let mut plain = String::new();
    let mut letters = value.chars();
    while let Some(letter) = letters.next() {
        plain.push(match letter {
            '\\' => letters.next()?,
            letter => letter,
        });
    }
    let folder = match plain.strip_prefix("$HOME") {
        Some(below) => home.join(below.trim_matches('/')),
        None => PathBuf::from(plain),
    };
    (folder.is_absolute() && folder != home).then_some(folder)
}

pub(super) fn home(variable: fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    variable("HOME")
}

/// The name outside the sandbox of what the portal for documents lets into it: `/run/user/1000/doc/<id>/Documents` is "Documents".
pub(super) fn outside(path: &Path) -> Option<&Path> {
    let mut parts = path.strip_prefix("/run/user").ok()?.components();
    parts.next()?;
    if parts.next()?.as_os_str() != "doc" {
        return None;
    }
    parts.next()?;
    let below = parts.as_path();
    (!below.as_os_str().is_empty()).then_some(below)
}
