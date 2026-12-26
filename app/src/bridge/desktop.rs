//! The clipboard, the window's id for the portals, the main window coming to the front and how the
//! system writes dates, from the C++
//! shim (`app/shims/desktop.cpp`).

use cxx_qt_lib::QString;
use my_mail_core::ParentWindow;

use crate::{chrome, raise};

#[cxx_qt::bridge]
pub mod ffi {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/desktop.h");

        /// Puts `text` on the clipboard, whole.
        #[cxx_name = "copyToClipboard"]
        fn copy_to_clipboard(text: &QString);

        /// The X11 id of the application's window; 0 on other window systems.
        #[cxx_name = "x11WindowId"]
        fn x11_window_id() -> u64;

        /// Calls `changed` whenever the main window becomes or stops being the active one.
        #[cxx_name = "followActiveWindow"]
        fn follow_active_window(changed: fn(bool));

        /// Whether a screen reader asks for what is on the screen.
        #[cxx_name = "screenReaderActive"]
        fn screen_reader_active() -> bool;

        /// Calls `changed` whenever one begins to, or none does any more. To be called once.
        #[cxx_name = "followScreenReader"]
        fn follow_screen_reader(changed: fn(bool));

        /// Brings the main window up; its X11 id, 0 on other window systems.
        #[cxx_name = "raiseMainWindow"]
        fn raise_main_window(token: &QString, activate: bool) -> u64;

        /// The system's short date format, in Qt's letters.
        #[cxx_name = "systemDateFormat"]
        fn system_date_format() -> QString;

        /// The system's short time format, in Qt's letters.
        #[cxx_name = "systemTimeFormat"]
        fn system_time_format() -> QString;

        /// What the system writes between the thousands of a number.
        #[cxx_name = "systemGroupSeparator"]
        fn system_group_separator() -> QString;

        /// Puts a number on the application's icon, none for 0.
        #[allow(dead_code)] // on Windows alone
        #[cxx_name = "setIconNumber"]
        fn set_icon_number(number: i32);

        /// The name of the window that has the keyboard, "window" for one without, empty for none of ours.
        #[allow(dead_code)] // on a Mac alone
        #[cxx_name = "frontWindow"]
        fn front_window() -> QString;

        /// Whether the main screen takes keys now.
        #[allow(dead_code)] // on a Mac alone
        #[cxx_name = "mainScreenListens"]
        fn main_screen_listens() -> bool;

        /// What the keyboard writes in: 0 nothing, 1 plain text, 2 the text of a mail.
        #[allow(dead_code)] // on a Mac alone
        #[cxx_name = "keyboardWritesIn"]
        fn keyboard_writes_in() -> i32;

        /// my-mail goes on without a window, and shows the main one when the user comes back.
        #[allow(dead_code)] // on a Mac alone
        #[cxx_name = "stayWithoutWindows"]
        fn stay_without_windows();

        /// Shows the main window again when it was closed.
        #[allow(dead_code)] // on a Mac alone
        #[cxx_name = "showMainWindow"]
        fn show_main_window();

        /// Makes the drawing the picture of every window; false when it cannot be drawn.
        #[cxx_name = "setWindowIcon"]
        fn set_window_icon(svg: &[u8]) -> bool;

        /// Icons are never looked for in the desktop's themes, on the disk; false when Qt would still find one there.
        #[cxx_name = "useNoIconTheme"]
        fn use_no_icon_theme() -> bool;

        /// Qt's version, as it runs.
        #[cxx_name = "qtVersion"]
        fn qt_version() -> QString;

        /// The first day of the week: 1 is Monday, 7 Sunday.
        #[cxx_name = "systemFirstDayOfWeek"]
        fn system_first_day_of_week() -> i32;

        /// Gives the next window the desktop's permission to come to the front.
        #[cxx_name = "allowNewWindow"]
        fn allow_new_window(token: &QString);
    }
}

/// The icon of the package, for the desktops that do not find it by our name: one that is not installed there, or
/// that asks the window for its picture (X11).
const WINDOW_ICON: &[u8] =
    include_bytes!("../../../packaging/flatpak/io.github.dogusp.my-mail.svg");

/// Has Qt look for no icon outside of the program: each one costs milliseconds, and the window has hundreds.
pub(crate) fn use_no_icon_theme() {
    if !ffi::use_no_icon_theme() {
        tracing::warn!("icons are still looked for in the desktop's themes");
    }
}

/// Gives every window our icon.
pub(crate) fn set_window_icon() {
    if !ffi::set_window_icon(WINDOW_ICON) {
        tracing::warn!("the window icon could not be drawn");
    }
}

/// The window the portals put the browser in front of: `x11:<id>` on X11, none on Wayland (Qt
/// does not export an xdg-foreign handle) and without a window.
pub(crate) fn parent_window() -> ParentWindow {
    match ffi::x11_window_id() {
        0 => ParentWindow::none(),
        id => ParentWindow::x11(id),
    }
}

/// The next window that opens may come to the front, because of what the user did elsewhere; `token` is
/// the desktop's permission for that, empty for none.
pub(crate) fn allow_new_window(token: &str) {
    if !token.is_empty() {
        ffi::allow_new_window(&QString::from(token));
    }
}

/// Brings the main window to the front because the user clicked a notification; `token` is the
/// desktop's permission for that, empty for none.
pub(crate) fn raise_window(token: &str) {
    chrome::before_raise();
    let time = raise::click_time(token);
    let permission = QString::from(token);
    let window = ffi::raise_main_window(&permission, time.is_none());
    tracing::debug!(
        permitted = !token.is_empty(),
        timed = time.is_some(),
        "main window raised"
    );
    let (Some(time), Ok(window)) = (time, u32::try_from(window)) else {
        return;
    };
    if window == 0 {
        return;
    }
    if let Err(error) = raise::activate(None, window, time) {
        tracing::debug!(%error, "the click's time could not be given; asking without it");
        ffi::raise_main_window(&permission, true);
    }
}
