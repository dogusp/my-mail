//! How much memory a file can make the reader take. A process of its own: nothing else may run beside it.

#![cfg(target_os = "linux")]
#![expect(clippy::unwrap_used, reason = "the helpers of tests")]

mod maker;
mod support;

use maker::{Coding, File, Folder, Layout};
use support::open;

/// The most memory the process has had, in MB.
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let line = status.lines().find_map(|line| line.strip_prefix("VmHWM:"));
    let number = line.and_then(|line| line.split_whitespace().next()?.parse::<u64>().ok());
    number.unwrap() / 1024
}

#[test]
fn folders_that_all_name_each_other_take_little() {
    // 3,000 folders, and each says that all of them are in it: 9 million names.
    let numbers = 0x600..0x600 + 3000;
    let mut file = File::new(Layout::Unicode, Coding::None);
    let folders = numbers.clone().map(|index| Folder::new(index, "k"));
    file.folders = vec![Folder::new(0x500, "Outer").folders(folders)];
    file.is_shared = true;
    for index in numbers {
        file.same.push((index << 5 | 0xd, 0x500 << 5 | 0xd));
    }
    let bytes = file.make().bytes;
    let mut pst = open(bytes);
    let before = peak();
    let contents = pst.contents().unwrap();
    // So many are more work than is allowed, and that is said.
    assert!(contents.is_damaged && (!contents.is_complete || contents.folders.len() == 3001));
    assert!(peak() - before < 60, "{} MB", peak() - before);
}
