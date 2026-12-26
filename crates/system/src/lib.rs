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
//! | [`notice_rights`] | nobody is asked | nobody is asked | whether the user refused them |
//! | `door` | in my-mail-core, by D-Bus | a named pipe | in my-mail-core, a socket |
//! | `speller` | in my-mail-spell, Hunspell's files | `ISpellChecker` | `NSSpellChecker` |
//! | `disk` | in my-mail-store, `statvfs` | `GetDiskFreeSpaceExW` | in my-mail-store, `statvfs` |
//! | `title_bar` | nothing to do | the frame, the snap layouts, the window's menu | where the system's buttons end |
//! | `contrast` | nothing to do | the colours of a contrast theme | nothing to do |
//! | [`menu_bar`] | none | none | `NSMenu` |
//! | `dock` | none | Qt's, on the taskbar | the number on the icon |
//! | `taskbar` | the desktop entry | whose windows are ours, the tasks of the icon | the Dock's menu, in `menu_bar` |
//! | `libraries` | nothing to do | `SetDefaultDllDirectories` | the hardened runtime (`packaging/macos`) |
//!
//! What Linux does over D-Bus is safe Rust and stays where it is used.

pub mod folders;
pub mod menu_bar;
pub mod notice_rights;
pub mod ours;
pub mod private;
pub mod replace;

#[cfg(any(windows, target_os = "macos"))]
pub mod chooser;
#[cfg(windows)]
pub mod contrast;
#[cfg(windows)]
pub mod disk;
#[cfg(target_os = "macos")]
pub mod dock;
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
#[cfg(windows)]
pub mod taskbar;
pub mod title_bar;
