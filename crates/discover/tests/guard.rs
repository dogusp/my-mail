//! The tests' guard, from the outside: a test runs itself again as a process of its own, which must not live to tell.

#![allow(clippy::unwrap_used)]

use my_mail_discover::{Address, Discoverer, Network};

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

/// A test that gives no network of its own has none.
#[tokio::test]
async fn the_systems_name_servers_are_not_asked() {
    if is_probe() {
        let discoverer = Discoverer::load().await.unwrap();
        let address = Address::new("ann@example.org").unwrap();
        let _ = discoverer.look_up(&address, Network::Online).await;
        return;
    }
    ends(
        "the_systems_name_servers_are_not_asked",
        "the system's name servers",
    );
}
