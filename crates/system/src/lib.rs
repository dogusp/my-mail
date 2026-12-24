//! What my-mail asks of the operating system, one small safe interface for each thing, and behind it one file for each
//! system (`docs/ARCHITECTURE.md` §9.17). The rest of my-mail does not name systems.
//!
//! | Module | Linux | Windows | macOS |
//! | --- | --- | --- | --- |
//! | [`folders`] | the XDG directories | `%LOCALAPPDATA%` | `~/Library` |
//! | [`private`] | modes | rights for the user alone, `Zone.Identifier` | modes, `com.apple.quarantine` |
//! | [`replace`] | once | again while a virus scanner holds the file | once |
//! | `opener` | in my-mail-core, by the portal | `ShellExecuteExW` | `NSWorkspace` |
//! | `chooser` | in my-mail-core, by the portal | the system's dialogs | the system's panels |
//! | `notifications` | in my-mail-core, by D-Bus | toasts | `UNUserNotificationCenter` |
//! | `door` | in my-mail-core, by D-Bus | a named pipe | in my-mail-core, a socket |
//! | `speller` | in my-mail-spell, Hunspell's files | `ISpellChecker` | `NSSpellChecker` |
//! | `disk` | in my-mail-store, `statvfs` | `GetDiskFreeSpaceExW` | in my-mail-store, `statvfs` |
//! | `libraries` | nothing to do | `SetDefaultDllDirectories` | the hardened runtime (`packaging/macos`) |
//!
//! What Linux does over D-Bus is safe Rust and stays where it is used.

pub mod folders;
pub mod ours;
pub mod private;
pub mod replace;

#[cfg(any(windows, target_os = "macos"))]
pub mod chooser;
#[cfg(windows)]
pub mod disk;
#[cfg(windows)]
pub mod door;
#[cfg(windows)]
mod full_path;
#[cfg(windows)]
pub mod libraries;
#[cfg(any(windows, target_os = "macos"))]
pub mod notifications;
#[cfg(any(windows, target_os = "macos"))]
pub mod opener;
#[cfg(windows)]
mod rights;
#[cfg(any(windows, target_os = "macos"))]
pub mod speller;
