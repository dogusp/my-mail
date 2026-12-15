//! The clipboard and the window's id for the portals, from the C++ shim
//! (`app/shims/desktop.cpp`).

use my_mail_core::ParentWindow;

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
