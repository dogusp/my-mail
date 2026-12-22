//! The environment Qt `WebEngine` is started in (ARCHITECTURE §7.2). The engine takes its switches
//! from environment variables, so `main` sets them before any thread exists, whatever the user's
//! environment says, and [`LaunchEnvironment`](crate::LaunchEnvironment) gives the user's values back
//! to every process my-mail starts.

use std::ffi::OsStr;

/// The engine's switches:
///
/// - no name and no address leads anywhere, so the engine cannot open a connection. Its requests are
///   refused one by one as well; this also stops what is none (`<link rel="preconnect">` connects
///   without asking anybody). Remote pictures are fetched by my-mail itself;
/// - no proxy, which would be asked for those names instead;
/// - no pings when a link is clicked.
const SWITCHES: &str = "--host-resolver-rules=\"MAP * ~NOTFOUND\" --no-proxy-server --no-pings";

/// Every variable that changes what the engine may do, and its value; `None` is unset.
pub const WEB_ENGINE_ENVIRONMENT: [(&str, Option<&str>); 4] = [
    ("QTWEBENGINE_CHROMIUM_FLAGS", Some(SWITCHES)),
    // Set to anything, it turns the sandbox off.
    ("QTWEBENGINE_DISABLE_SANDBOX", None),
    // It opens a port through which every page can be read and changed.
    ("QTWEBENGINE_REMOTE_DEBUGGING", None),
    // Without it a screen reader finds no message on Linux. It costs nothing until one runs.
    ("QTWEBENGINE_ENABLE_LINUX_ACCESSIBILITY", Some("1")),
];

/// Whether the environment is the one above.
pub(crate) fn is_locked_down() -> bool {
    WEB_ENGINE_ENVIRONMENT
        .iter()
        .all(|(name, value)| std::env::var_os(name).as_deref() == value.map(OsStr::new))
}
