//! Whose windows my-mail draws: what differs between the systems in the interface goes by this one name (DESIGN §3.45, §3.46).

/// The system's name for the interface.
pub(crate) fn name() -> &'static str {
    #[cfg(feature = "test-endpoints")]
    if let Ok(name) = std::env::var(SYSTEM_VAR) {
        return if name == "windows" {
            "windows"
        } else {
            "macos"
        };
    }
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

pub(crate) fn is_mac() -> bool {
    name() == "macos"
}

/// Has a test build draw the windows of that system (`windows` or `macos`) on this one, to look at them. What the system itself
/// does is not there.
#[cfg(feature = "test-endpoints")]
const SYSTEM_VAR: &str = "MY_MAIL_TEST_SYSTEM";
