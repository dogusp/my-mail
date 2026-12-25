//! Linux: a window is what we draw, and every desktop leaves it to us (DESIGN §3.1).

use super::{Dressed, Told};

/// It goes by the package.
pub(crate) fn name_program() {}

pub(crate) const HAS_PART: bool = false;

pub(crate) fn dress(_window: u64, _own: bool, _told: Told) -> Dressed {
    Dressed::default()
}

/// A window is as high as it was asked for.
pub(crate) fn title_bar_added() -> f64 {
    0.0
}

pub(crate) fn place_maximise(_window: u64, _place: [i32; 4]) {}

/// The desktop entry is what menus and docks know of us.
pub(crate) fn started() {}

pub(crate) fn before_raise() {}

/// There is no way that every desktop has (DESIGN §3.17).
pub(crate) fn icon_number(_unread: i32) {}

pub(crate) fn show_menu(_window: u64) {}

pub(crate) fn title_double_clicked(_window: u64) {}
