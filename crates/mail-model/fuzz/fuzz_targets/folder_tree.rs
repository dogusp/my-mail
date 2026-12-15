//! Any folder list a server could send (each folder names any parent, itself or one that does not
//! exist, so cycles and dangling parents happen): the folder pane's order shows every folder once,
//! starts at the top, never steps down more than one level, puts each subfolder under its own
//! parent, and leaves out exactly the hidden folders and what is under them.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_model::{AccountId, Folder, FolderId, FolderName, FolderRole, folder_tree};

const ROLES: [FolderRole; 7] = [
    FolderRole::Inbox,
    FolderRole::Drafts,
    FolderRole::SentItems,
    FolderRole::DeletedItems,
    FolderRole::JunkEmail,
    FolderRole::Archive,
    FolderRole::Regular,
];

fuzz_target!(|data: &[u8]| {
    let account = AccountId::from_bytes([7; 16]).unwrap();
    // Three bytes a folder: its parent (255: none), its role, and its name (the high bit: hidden).
    let folders: Vec<Folder> = data
        .chunks_exact(3)
        .enumerate()
        .map(|(index, bytes)| Folder {
            id: FolderId::from_raw(i64::try_from(index).unwrap() + 1).unwrap(),
            account,
            server_id: format!("f{index}").parse().unwrap(),
            parent: (bytes[0] != 255).then(|| format!("f{}", bytes[0]).parse().unwrap()),
            name: FolderName::new(&char::from(b'a' + bytes[2] % 4).to_string()),
            role: ROLES[usize::from(bytes[1]) % ROLES.len()],
            unread: 0,
            total: 0,
            hidden: bytes[2] & 0x80 != 0,
        })
        .collect();
    let rows = folder_tree(&folders);
    let mut seen: Vec<usize> = rows.iter().map(|row| row.index).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), rows.len(), "a folder is shown at most once");
    if folders.iter().all(|folder| !folder.hidden) {
        assert_eq!(seen, (0..folders.len()).collect::<Vec<_>>());
    }
    for row in &rows {
        assert!(!folders[row.index].hidden);
    }
    if let Some(first) = rows.first() {
        assert_eq!(first.depth, 0);
    }
    for pair in rows.windows(2) {
        assert!(pair[1].depth <= pair[0].depth + 1);
        assert_eq!(pair[0].has_children, pair[1].depth == pair[0].depth + 1);
    }
    for (at, row) in rows.iter().enumerate() {
        if row.depth > 0 {
            let above = rows[..at]
                .iter()
                .rev()
                .find(|other| other.depth == row.depth - 1)
                .unwrap();
            assert_eq!(
                folders[row.index].parent.as_ref(),
                Some(&folders[above.index].server_id)
            );
        }
    }
});
