//! The colours of a contrast theme, as they are now (`docs/DESIGN.md` §3.45).

// A plain function of Windows without pointers.
#![allow(unsafe_code)]

use windows::Win32::Graphics::Gdi::{
    COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_HOTLIGHT, COLOR_WINDOW,
    COLOR_WINDOWTEXT, GetSysColor,
};

/// One of them, by Windows' name for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colour {
    /// The ground.
    Window,
    /// Text on it.
    WindowText,
    /// What is chosen.
    Highlight,
    /// Text on that.
    HighlightText,
    /// Links.
    Hotlight,
    /// What is disabled.
    GrayText,
}

/// Its red, green and blue.
#[must_use]
pub fn colour(which: Colour) -> [u8; 3] {
    let index = match which {
        Colour::Window => COLOR_WINDOW,
        Colour::WindowText => COLOR_WINDOWTEXT,
        Colour::Highlight => COLOR_HIGHLIGHT,
        Colour::HighlightText => COLOR_HIGHLIGHTTEXT,
        Colour::Hotlight => COLOR_HOTLIGHT,
        Colour::GrayText => COLOR_GRAYTEXT,
    };
    // SAFETY: it takes a number and answers one; for one it doesn't know that is black.
    // Windows writes a colour as `0x00BBGGRR`.
    let [red, green, blue, _] = unsafe { GetSysColor(index) }.to_le_bytes();
    [red, green, blue]
}
