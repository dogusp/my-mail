//! Linux and macOS.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use my_mail_mime::decode_text;

/// Opens for reading, without waiting for the other end of a pipe.
pub(super) fn open(path: &Path, may_be_link: bool) -> io::Result<File> {
    let link = if may_be_link { 0 } else { libc::O_NOFOLLOW };
    File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | link)
        .open(path)
}

/// A name of a file as text. It is any bytes here; what is not UTF-8 is mostly from a time when it was in the charset
/// of a country.
pub(crate) fn name(name: &OsStr) -> String {
    match name.to_str() {
        Some(name) => name.to_owned(),
        None => decode_text(name.as_bytes(), None, false).text,
    }
}

/// A path that is not text, as numbers.
pub(crate) fn units(path: &OsStr) -> Vec<u16> {
    path.as_bytes().iter().copied().map(u16::from).collect()
}

/// The path again; `None` for what [`units`] does not give.
pub(crate) fn from_units(units: &[u16]) -> Option<OsString> {
    let bytes = units.iter().map(|unit| u8::try_from(*unit).ok());
    bytes.collect::<Option<Vec<_>>>().map(OsString::from_vec)
}
