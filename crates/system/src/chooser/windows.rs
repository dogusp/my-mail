//! Which window a dialog belongs to on Windows. Without one it could end up behind my-mail, and the window would go on
//! taking clicks.
#![allow(unsafe_code)] // A window is a bare number to Windows.

use std::num::NonZeroIsize;

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle,
    Win32WindowHandle, WindowHandle,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// A window of ours.
pub(super) struct Owner(NonZeroIsize);

/// The window the user works in, if it is one of ours.
pub(super) fn window() -> Option<Owner> {
    // SAFETY: it takes nothing, and its answer may be null.
    let window = unsafe { GetForegroundWindow() };
    let owner = NonZeroIsize::new(window.0 as isize)?;
    let mut process = 0;
    // SAFETY: a window that is gone meanwhile leaves `process` as it is, which outlives the call.
    unsafe { GetWindowThreadProcessId(window, Some(&raw mut process)) };
    (process == std::process::id()).then_some(Owner(owner))
}

impl HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = RawWindowHandle::Win32(Win32WindowHandle::new(self.0));
        // SAFETY: it was a window of this process a moment ago. A dialog whose owner is gone is refused by Windows, which
        // looks at the number and never reads from it.
        Ok(unsafe { WindowHandle::borrow_raw(handle) })
    }
}

impl HasDisplayHandle for Owner {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}
