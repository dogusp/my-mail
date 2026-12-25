//! The system's part of a window that draws its own title bar, and the number on my-mail's icon: another file on each system, with the same functions.

#[cfg_attr(windows, path = "chrome/windows.rs")]
#[cfg_attr(target_os = "macos", path = "chrome/macos.rs")]
#[cfg_attr(not(any(windows, target_os = "macos")), path = "chrome/linux.rs")]
mod system;

pub(crate) use system::{
    HAS_PART, before_raise, dress, icon_number, name_program, place_maximise, show_menu, started,
    title_bar_added, title_double_clicked,
};

/// Whom the system's part tells of the maximise button: whether the pointer is over it, whether it is held down, and whether it
/// was clicked just now.
pub(crate) type Told = Box<dyn Fn(bool, bool, bool)>;

/// What a window is like after [`dress`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Dressed {
    /// The system cuts round corners.
    pub(crate) corners: bool,
    /// Where the system's own buttons at the left end; 0 without them.
    pub(crate) buttons_end: f64,
}
