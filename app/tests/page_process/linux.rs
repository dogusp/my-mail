//! System calls filtered, no way to gain rights, namespaces of its own.
#![allow(unsafe_code)]

use std::path::Path;

pub(super) fn end(pid: i32) {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("the process runs");
    let command = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap();
    let command = String::from_utf8_lossy(&command);
    assert!(
        command.contains("--type=renderer"),
        "not a page's process: {command:?}"
    );
    assert!(status.contains("Seccomp:\t2"), "no system call filter");
    assert!(status.contains("NoNewPrivs:\t1"), "can gain rights");
    // In a Flatpak the page's process is in a sandbox that Flatpak made: the user namespace can be the
    // same there, the files it sees are not.
    let is_apart = |kind: &str| {
        let own = std::fs::read_link(format!("/proc/self/ns/{kind}")).unwrap();
        let theirs = std::fs::read_link(format!("/proc/{pid}/ns/{kind}"));
        theirs.expect("the process's namespaces can be read") != own
    };
    let in_flatpak = Path::new("/.flatpak-info").exists();
    assert!(
        is_apart("user") || (in_flatpak && is_apart("mnt")),
        "no namespace of its own"
    );
    let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
    let core = limits.lines().find(|line| line.starts_with("Max core"));
    let soft = core.and_then(|line| line.split_whitespace().nth(4));
    // Not 0: a program that dumps are piped to would still get this one.
    assert_eq!(soft, Some("1"), "a crash dumps the message");
    // SAFETY: a plain system call; the process is the engine's own, as just checked.
    let killed = unsafe { libc::kill(pid, libc::SIGKILL) };
    assert_eq!(killed, 0);
}
