//! Windows. **Not tried yet**: it compiles, and never ran.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
use std::path::Path;

/// Opens for reading. A link was looked for before: opening the link itself (`FILE_FLAG_OPEN_REPARSE_POINT`) would
/// also refuse the files `OneDrive` has only online.
pub(super) fn open(path: &Path, _may_be_link: bool) -> io::Result<File> {
    File::open(path)
}

/// A name of a file as text. Half of a pair of UTF-16 is replaced.
pub(crate) fn name(name: &OsStr) -> String {
    name.to_string_lossy().into_owned()
}

/// A path that is not text, as numbers.
pub(crate) fn units(path: &OsStr) -> Vec<u16> {
    path.encode_wide().collect()
}

/// The path again. Always `Some` here; elsewhere there are numbers that are no path.
#[allow(clippy::unnecessary_wraps)] // The same on every system.
pub(crate) fn from_units(units: &[u16]) -> Option<OsString> {
    Some(OsString::from_wide(units))
}
