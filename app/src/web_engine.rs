//! The environment Qt `WebEngine` is started in (ARCHITECTURE §7.2). The engine takes its switches
//! from environment variables, so `main` sets them before any thread exists, whatever the user's
//! environment says, and [`LaunchEnvironment`](crate::LaunchEnvironment) gives the user's values back
//! to every process my-mail starts.

use std::ffi::OsStr;
use std::path::Path;
use std::sync::OnceLock;

/// The engine's switches:
///
/// - no name and no address leads anywhere, so the engine cannot open a connection. Its requests are
///   refused one by one as well; this also stops what is none (`<link rel="preconnect">` connects
///   without asking anybody). Remote pictures are fetched by my-mail itself;
/// - no proxy, which would be asked for those names instead;
/// - no pings when a link is clicked.
const SWITCHES: &str = "--host-resolver-rules=\"MAP * ~NOTFOUND\" --no-proxy-server --no-pings";

/// [`SWITCHES`], and pages are drawn without the graphics card.
const SWITCHES_WITHOUT_GPU: &str =
    "--host-resolver-rules=\"MAP * ~NOTFOUND\" --no-proxy-server --no-pings --disable-gpu";

/// The kernel's drivers whose cards Mesa draws with: only there does the engine use the card.
///
/// With any other (NVIDIA's own) Qt has no buffers it can share with the engine and copies the page in the
/// engine's graphics thread. The thread that draws the window waits for that with the lock of all views
/// held, and when another view begins just then, the graphics thread waits for the lock: the whole
/// application stops for good (`NativeSkiaOutputDevice::Buffer::skImage` and `Compositor::bind`, Qt
/// `WebEngine` 6.140.1 and its development branch on 2026-12-23).
const MESA_DRIVERS: [&str; 5] = ["amdgpu", "i915", "nouveau", "radeon", "xe"];

/// Where the kernel lists the graphics cards.
const CARDS: &str = "/sys/class/drm";

/// The variables that change what the engine may do.
pub const WEB_ENGINE_VARIABLES: [&str; 5] = [
    "QTWEBENGINE_CHROMIUM_FLAGS",
    // Set to anything, it turns the sandbox off.
    "QTWEBENGINE_DISABLE_SANDBOX",
    // It opens a port through which every page can be read and changed.
    "QTWEBENGINE_REMOTE_DEBUGGING",
    // Without it a screen reader finds no message on Linux. It costs nothing until one runs.
    "QTWEBENGINE_ENABLE_LINUX_ACCESSIBILITY",
    // It takes the shared buffers away, or has them where they do not work: see `MESA_DRIVERS`.
    "QTWEBENGINE_FORCE_USE_GBM",
];

/// Chosen once: a card that is plugged in later changes nothing for the engine either.
static SWITCHES_HERE: OnceLock<&str> = OnceLock::new();

/// Takes the graphics card whatever its driver is; before anything asks for the environment.
#[cfg(feature = "test-endpoints")]
pub(crate) fn use_any_card() {
    let _ = SWITCHES_HERE.set(SWITCHES);
}

/// What each of [`WEB_ENGINE_VARIABLES`] is for my-mail on this computer; `None` is unset.
#[must_use]
pub fn web_engine_environment() -> [(&'static str, Option<&'static str>); 5] {
    let switches = *SWITCHES_HERE.get_or_init(|| {
        if draws_with_mesa(Path::new(CARDS)) {
            SWITCHES
        } else {
            SWITCHES_WITHOUT_GPU
        }
    });
    let values = [Some(switches), None, None, Some("1"), None];
    std::array::from_fn(|at| (WEB_ENGINE_VARIABLES[at], values[at]))
}

/// Whether every card that can draw has a driver among [`MESA_DRIVERS`]. Which of several Qt will draw
/// with is not known yet. `false` when there is none or it cannot be told.
fn draws_with_mesa(cards: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(cards) else {
        return false;
    };
    let mut any = false;
    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        if !entry.file_name().as_encoded_bytes().starts_with(b"renderD") {
            continue;
        }
        let driver = std::fs::read_link(entry.path().join("device/driver"));
        let is_known = driver.is_ok_and(|driver| {
            let name = driver.file_name().and_then(OsStr::to_str);
            name.is_some_and(|name| MESA_DRIVERS.contains(&name))
        });
        if !is_known {
            return false;
        }
        any = true;
    }
    any
}

/// Whether the environment is the one above.
pub(crate) fn is_locked_down() -> bool {
    web_engine_environment()
        .iter()
        .all(|(name, value)| std::env::var_os(name).as_deref() == value.map(OsStr::new))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn only_cards_that_mesa_draws_with_are_used() {
        let folder = tempfile::tempdir().unwrap();
        let cards = folder.path().join("drm");
        assert!(!draws_with_mesa(&cards), "no list");
        std::fs::create_dir(&cards).unwrap();
        assert!(!draws_with_mesa(&cards), "no card");
        let add = |name: &str, driver: Option<&str>| {
            let device = cards.join(name).join("device");
            std::fs::create_dir_all(&device).unwrap();
            if let Some(driver) = driver {
                let driver = format!("../../../../bus/pci/drivers/{driver}");
                std::os::unix::fs::symlink(driver, device.join("driver")).unwrap();
            }
        };
        // An output, which draws nothing.
        add("card0-eDP-1", None);
        assert!(!draws_with_mesa(&cards), "an output only");
        add("renderD128", Some("amdgpu"));
        assert!(draws_with_mesa(&cards));
        add("renderD129", Some("nvidia"));
        assert!(!draws_with_mesa(&cards), "two cards");
        std::fs::remove_dir_all(cards.join("renderD129")).unwrap();
        assert!(draws_with_mesa(&cards));
        add("renderD130", None);
        assert!(!draws_with_mesa(&cards), "a driver that is not told");
    }

    #[test]
    fn the_switches_differ_only_in_the_card() {
        assert_eq!(SWITCHES_WITHOUT_GPU, format!("{SWITCHES} --disable-gpu"));
    }
}
