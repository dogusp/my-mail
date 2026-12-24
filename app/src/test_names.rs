//! Names and values that are no text, for the tests: every system lets a program be started with them.

use std::ffi::OsString;

/// `bytes` as they are. On Windows each stands for a character, and those that are not ASCII for half of one, which is no
/// text either.
pub(crate) fn not_text_from(bytes: Vec<u8>) -> OsString {
    #[cfg(unix)]
    return std::os::unix::ffi::OsStringExt::from_vec(bytes);
    #[cfg(windows)]
    {
        let wide = |byte: u8| u16::from(byte) + if byte.is_ascii() { 0 } else { 0xdc00 };
        let wide: Vec<_> = bytes.into_iter().map(wide).collect();
        std::os::windows::ffi::OsStringExt::from_wide(&wide)
    }
}
