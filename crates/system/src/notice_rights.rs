//! Whether the user lets my-mail show notifications, on the system that asks them (`docs/DESIGN.md` §3.46). **Not tried yet** on macOS:
//! it compiles, and never ran.

#[cfg(target_os = "macos")]
#[path = "notice_rights/macos.rs"]
mod here;

/// Has `answer` told, once and on a thread of the system's, whether the user refused my-mail its notifications. Where the system asks
/// nobody, and for a program that is not installed, it is never told.
#[cfg_attr(not(target_os = "macos"), allow(clippy::needless_pass_by_value))]
pub fn ask(answer: impl Fn(bool) + Send + 'static) {
    #[cfg(target_os = "macos")]
    here::ask(answer);
    #[cfg(not(target_os = "macos"))]
    drop(answer);
}

/// Opens the page of the system's settings where the user can allow them; nothing where there is none. It waits for the system.
pub fn open_settings() {
    #[cfg(target_os = "macos")]
    here::open_settings();
}
