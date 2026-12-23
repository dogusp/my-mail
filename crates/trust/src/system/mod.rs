//! Whom the administrator of this computer trusts, and whom he forbade. Each system keeps that in its own way.
//!
//! **Only what was added here counts, not the system's whole list:** that one is made for web sites.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::read;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::read;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::read;

/// What a system says (DER).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) trusted: Vec<Vec<u8>>,
    pub(crate) forbidden: Vec<Vec<u8>>,
}
