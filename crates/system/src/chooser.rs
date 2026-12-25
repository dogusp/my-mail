//! The system's own dialogs for files. They belong to the window the user works in: on Windows that is found here, on
//! macOS the dialog is a sheet of the main window.

#[cfg(windows)]
#[path = "chooser/windows.rs"]
mod owner;

use std::path::PathBuf;

use rfd::{AsyncFileDialog, FileHandle};

/// What the user is to choose.
#[derive(Debug, Clone, Copy)]
pub enum Choice<'a> {
    /// Where to save one file, first proposed under this name. The dialog asks before a file is replaced.
    SaveAs(&'a str),
    /// A folder.
    Folder,
    /// Any number of files; with extensions only those, under a name for them.
    Files(Option<(&'a str, &'a [&'a str])>),
    /// One file with one of these extensions, under a name for them.
    File(&'a str, &'a [&'a str]),
    /// Any number of files, any of them: those with these extensions, under a name for them, are shown first. A Mac has no
    /// such choice in its panel and shows all.
    FilesFirst(&'a str, &'a [&'a str]),
}

/// Asks with `title` over the dialog, and waits as long as it takes. Nothing when the user chose nothing, or no dialog
/// could be shown: the systems do not tell one from the other.
pub async fn choose(title: &str, choice: Choice<'_>) -> Vec<PathBuf> {
    let dialog = AsyncFileDialog::new().set_title(title);
    #[cfg(windows)]
    let dialog = match owner::window() {
        Some(owner) => dialog.set_parent(&owner),
        None => dialog,
    };
    let one = |chosen: Option<FileHandle>| chosen.into_iter().collect::<Vec<_>>();
    let chosen = match choice {
        Choice::SaveAs(name) => one(dialog.set_file_name(name).save_file().await),
        Choice::Folder => one(dialog.set_can_create_directories(true).pick_folder().await),
        Choice::File(name, extensions) => {
            one(dialog.add_filter(name, extensions).pick_file().await)
        }
        Choice::Files(only) => {
            let dialog = match only {
                Some((name, extensions)) => dialog.add_filter(name, extensions),
                None => dialog,
            };
            dialog.pick_files().await.unwrap_or_default()
        }
        Choice::FilesFirst(name, extensions) => {
            let dialog = if cfg!(windows) {
                let dialog = dialog.add_filter(name, extensions);
                dialog.add_filter("All files", &["*"])
            } else {
                dialog
            };
            dialog.pick_files().await.unwrap_or_default()
        }
    };
    chosen
        .iter()
        .map(|file| file.path().to_path_buf())
        .collect()
}
