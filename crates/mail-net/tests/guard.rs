//! The tests' guard, from the outside: a test runs itself again as a process of its own, which must not live to tell.

#![allow(clippy::unwrap_used)]

use my_mail_net::{Host, NetError, PlainStream, Reach};

const PROBE: &str = "MY_MAIL_GUARD_PROBE";

/// Whether this is the process that is to end.
fn is_probe() -> bool {
    std::env::var_os(PROBE).is_some()
}

fn ends(test: &str, whom: &str) {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test])
        .env(PROBE, "1")
        .env_remove("MY_MAIL_LIVE")
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(101), "{output:?}");
    assert!(
        error.contains(&format!("a test build asked {whom} for")),
        "{error}"
    );
}

#[tokio::test]
async fn a_name_of_another_computer_is_not_looked_up() {
    if is_probe() {
        let host = Host::new("mail.example.com").unwrap();
        let _ = PlainStream::connect(&host, 993, &Reach::Anywhere).await;
        return;
    }
    ends(
        "a_name_of_another_computer_is_not_looked_up",
        "mail.example.com",
    );
}

#[tokio::test]
async fn another_computer_is_not_connected_to() {
    if is_probe() {
        let host = Host::new("mail.example.invalid").unwrap();
        let there = Reach::Checked(vec!["192.0.2.1".parse().unwrap()]);
        let _ = PlainStream::connect(&host, 993, &there).await;
        return;
    }
    ends("another_computer_is_not_connected_to", "192.0.2.1");
}

#[tokio::test]
async fn a_name_nobody_has_is_not_asked_for() {
    let host = Host::new("mail.example.invalid").unwrap();
    let error = PlainStream::connect(&host, 993, &Reach::Anywhere).await;
    assert!(matches!(error, Err(NetError::Lookup(_))), "{error:?}");
}
