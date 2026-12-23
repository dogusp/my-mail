//! Linux: the folders where an administrator puts certificates, for `update-ca-trust` and `update-ca-certificates`.
//!
//! In the Flatpak they are not to be seen; there the person adds a company's certificate to my-mail.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use super::Found;
use crate::pem;

/// Fedora and its relatives; Debian and its; Arch; openSUSE. Packages of a company use the folders under `/usr/share`.
const TRUSTED: [&str; 6] = [
    "etc/pki/ca-trust/source/anchors",
    "usr/share/pki/ca-trust-source/anchors",
    "usr/local/share/ca-certificates",
    "etc/ca-certificates/trust-source/anchors",
    "etc/pki/trust/anchors",
    "usr/share/pki/trust/anchors",
];
const FORBIDDEN: [&str; 6] = [
    "etc/pki/ca-trust/source/blocklist",
    "usr/share/pki/ca-trust-source/blocklist",
    "etc/ca-certificates/trust-source/blocklist",
    "usr/share/ca-certificates/trust-source/blocklist",
    "etc/pki/trust/blocklist",
    "usr/share/pki/trust/blocklist",
];
/// Where Debian lists the files under `DEBIAN`; one with `!` before it is forbidden.
const DEBIAN_LIST: &str = "etc/ca-certificates.conf";
const DEBIAN: &str = "usr/share/ca-certificates";

/// The most files that are looked at, and how deep folders lie in each other.
const FILES: usize = 1000;
const DEPTH: u8 = 4;

pub(crate) fn read() -> Found {
    read_at(Path::new("/"))
}

fn read_at(root: &Path) -> Found {
    let all = |folders: &[&str]| {
        let (mut found, mut left) = (Vec::new(), FILES);
        for folder in folders {
            folder_of(&root.join(folder), DEPTH, &mut left, &mut found);
        }
        found
    };
    let mut forbidden = all(&FORBIDDEN);
    let list = file(&root.join(DEBIAN_LIST)).unwrap_or_default();
    for line in String::from_utf8_lossy(&list).lines().take(FILES) {
        let name = line.trim().strip_prefix('!').map(Path::new);
        // Only names below that folder.
        let is_below = |name: &&Path| {
            let mut parts = name.components();
            parts.all(|part| matches!(part, std::path::Component::Normal(_)))
        };
        if let Some(name) = name.filter(is_below) {
            let bytes = file(&root.join(DEBIAN).join(name)).unwrap_or_default();
            forbidden.extend(pem::certificates(&bytes));
        }
    }
    Found {
        trusted: all(&TRUSTED),
        forbidden,
    }
}

fn folder_of(folder: &Path, depth: u8, left: &mut usize, found: &mut Vec<Vec<u8>>) {
    let Some(depth) = depth.checked_sub(1) else {
        return;
    };
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let Some(less) = left.checked_sub(1) else {
            tracing::warn!("there are more certificates in the system's folders than are read");
            return;
        };
        *left = less;
        if path.is_dir() {
            folder_of(&path, depth, left, found);
        } else if let Some(bytes) = file(&path) {
            // Also a file that others cannot read says nothing here.
            found.extend(pem::certificates(&bytes));
        }
    }
}

/// A file as a whole, if it is an ordinary one that is not too large.
fn file(path: &Path) -> Option<Vec<u8>> {
    if !fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    let limit = u64::try_from(pem::FILE).ok()? + 1;
    let read = File::open(path).ok()?.take(limit).read_to_end(&mut bytes);
    (read.ok()? <= pem::FILE).then_some(bytes)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn some(count: usize) -> Vec<Vec<u8>> {
        let mut all = pem::certificates(include_bytes!("../../roots/mozilla.pem"));
        all.truncate(count);
        all
    }

    fn put(root: &Path, name: &str, bytes: &[u8]) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn every_system_s_folders_are_read() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(read_at(home.path()), Found::default());
        let some = some(12);
        for (folder, der) in TRUSTED.iter().chain(&FORBIDDEN).zip(&some) {
            put(home.path(), &format!("{folder}/company/one.crt"), der);
            put(home.path(), &format!("{folder}/README"), b"no certificate");
        }
        let found = read_at(home.path());
        assert_eq!(
            (found.trusted, found.forbidden),
            (some[..6].to_vec(), some[6..].to_vec())
        );
    }

    #[test]
    fn debian_writes_down_whom_it_forbids() {
        let home = tempfile::tempdir().unwrap();
        let some = some(3);
        put(
            home.path(),
            "usr/share/ca-certificates/mozilla/A.crt",
            &some[0],
        );
        put(
            home.path(),
            "usr/share/ca-certificates/mozilla/B.crt",
            &some[1],
        );
        put(home.path(), "usr/share/C.crt", &some[2]);
        let list = "# comment\nmozilla/A.crt\n!mozilla/B.crt\n!../C.crt\n!/etc/passwd\n!mozilla/missing.crt\n";
        put(home.path(), DEBIAN_LIST, list.as_bytes());
        let found = read_at(home.path());
        assert_eq!(
            (found.trusted.len(), found.forbidden),
            (0, some[1..2].to_vec())
        );
    }

    #[test]
    fn a_folder_has_an_end() {
        let home = tempfile::tempdir().unwrap();
        let der = &some(1)[0];
        let folder = TRUSTED[2];
        // A folder that contains itself.
        put(home.path(), &format!("{folder}/one.crt"), der);
        let inside = home.path().join(folder).join("again");
        std::os::unix::fs::symlink(home.path().join(folder), inside).unwrap();
        assert_eq!(read_at(home.path()).trusted.len(), usize::from(DEPTH));
        put(
            home.path(),
            &format!("{folder}/large.crt"),
            &vec![b'\n'; pem::FILE + 1],
        );
        assert_eq!(read_at(home.path()).trusted.len(), usize::from(DEPTH));
    }
}
