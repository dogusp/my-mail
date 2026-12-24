//! Paths for Windows' own calls. The standard library does the same for its calls, and does not offer it.

use std::io;
use std::path::{Component, Path, Prefix};

use windows::core::HSTRING;

/// `path` in full and with the mark `\\?\`: only with it does Windows take one longer than 260 characters.
/// ("Maximum Path Length Limitation" in Microsoft's documentation; without the mark it depends on a setting of the computer.)
pub(crate) fn full_path(path: &Path) -> io::Result<HSTRING> {
    let path = std::path::absolute(path)?;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Ok(HSTRING::from(path.as_path()));
    };
    let wide = |text: &str| text.encode_utf16().collect::<Vec<_>>();
    let whole: Vec<u16> = std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).collect();
    let marked = match prefix.kind() {
        Prefix::Disk(_) => [wide(r"\\?\"), whole].concat(),
        // `\\server\share`, whose two first characters the mark replaces.
        Prefix::UNC(..) => [wide(r"\\?\UNC\"), whole[2..].to_vec()].concat(),
        _ => whole,
    };
    Ok(HSTRING::from_wide(&marked))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_of_path_is_marked_once() {
        for (path, full) in [
            (r"C:\a\b", r"\\?\C:\a\b"),
            ("C:/a/../b", r"\\?\C:\b"),
            (r"\\server\share\a", r"\\?\UNC\server\share\a"),
            (r"\\?\C:\a", r"\\?\C:\a"),
            (r"\\?\UNC\server\share\a", r"\\?\UNC\server\share\a"),
        ] {
            assert_eq!(full_path(Path::new(path)).unwrap().to_string_lossy(), full);
        }
        let here = std::env::current_dir().unwrap();
        let relative = full_path(Path::new("a")).unwrap().to_string_lossy();
        assert!(relative.starts_with(r"\\?\") && relative.ends_with(r"\a"));
        assert!(relative.contains(here.file_name().unwrap().to_str().unwrap()));
    }
}
