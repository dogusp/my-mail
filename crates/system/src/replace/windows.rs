//! A name that is given only when it is free, on Windows: its own call replaces nothing unless it is told to.
#![allow(unsafe_code)] // One plain call of Windows.

use std::io;
use std::path::Path;

use windows::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};

use crate::full_path::full_path;

pub(super) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (full_path(from)?, full_path(to)?);
    // SAFETY: both paths end with a zero and outlive the call.
    unsafe { MoveFileExW(&from, &to, MOVEFILE_WRITE_THROUGH) }?;
    Ok(())
}
