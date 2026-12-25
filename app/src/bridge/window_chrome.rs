//! `WindowChrome`: the system's part of a window that draws its own title bar (`docs/DESIGN.md` §3.45, §3.46). Each `OwnWindow`
//! has one. What it does is [`chrome`]'s, which is another file on each system; on Linux there is nothing to do.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QRectF, QSizeF};

use super::session::own_title_bar;
use crate::chrome::{self, Told};

/// What a system's own title bar takes of the height, as far as is known before there is one: the highest of them, GNOME's
/// and KDE's at their usual sizes.
const TITLE_BAR: f64 = 40.0;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QObject>);
        include!("cxx-qt-lib/qrectf.h");
        /// A place in a window.
        type QRectF = cxx_qt_lib::QRectF;
        include!("cxx-qt-lib/qsizef.h");
        /// The size of a window.
        type QSizeF = cxx_qt_lib::QSizeF;
    }

    #[namespace = "mymail"]
    unsafe extern "C++" {
        include!("my-mail/shims/desktop.h");

        /// See there.
        ///
        /// # Safety
        ///
        /// `window` is null or a living object, on Qt's thread.
        #[cxx_name = "windowHandle"]
        unsafe fn window_handle(window: *mut QObject) -> u64;

        /// See there.
        ///
        /// # Safety
        ///
        /// `window` is null or a living object, on Qt's thread.
        #[cxx_name = "windowRoom"]
        unsafe fn window_room(window: *mut QObject) -> QRectF;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(bool, corners, READ, NOTIFY)]
        #[qproperty(bool, maximise_hovered, READ, NOTIFY)]
        #[qproperty(bool, maximise_pressed, READ, NOTIFY)]
        #[qproperty(f64, buttons_end, READ, NOTIFY)]
        type WindowChrome = super::WindowChromeRust;

        /// The system knows of the window: it can be told where the maximise button is.
        #[qsignal]
        fn dressed(self: Pin<&mut WindowChrome>);

        /// The maximise button was clicked, which only the system saw.
        #[qsignal]
        fn maximise_clicked(self: Pin<&mut WindowChrome>);

        /// The window shows, or its state is another: the system does its part, or none where the window doesn't draw its `own`
        /// title bar.
        ///
        /// # Safety
        ///
        /// `window` is null or a living object, on Qt's thread.
        #[qinvokable]
        unsafe fn dress(self: Pin<&mut WindowChrome>, window: *mut QObject, own: bool);

        /// The size a window that opens now gets: the `wanted` one, or as much of it as the screen has room for.
        ///
        /// # Safety
        ///
        /// `window` is null or a living object, on Qt's thread.
        #[qinvokable]
        unsafe fn fitting(self: &WindowChrome, window: *mut QObject, wanted: &QSizeF) -> QSizeF;

        /// Where a window that is made now is put, and how large: the `wanted` size as far as it fits, in the middle of the screen. Of
        /// the place only a Mac makes use, where Qt adds the height of the system's title bar above it.
        ///
        /// # Safety
        ///
        /// `window` is null or a living object, on Qt's thread.
        #[qinvokable]
        unsafe fn opening(self: &WindowChrome, window: *mut QObject, wanted: &QSizeF) -> QRectF;

        /// Where the maximise button is in the window, whose pixels are `scale` of the screen's.
        #[qinvokable]
        fn place_maximise(self: &WindowChrome, place: &QRectF, scale: f64);

        /// The system's menu of the window, at the pointer.
        #[qinvokable]
        fn show_menu(self: &WindowChrome);

        /// A double click on the title area: what the user has set for it in the system.
        #[qinvokable]
        fn title_double_clicked(self: &WindowChrome);
    }

    impl cxx_qt::Threading for WindowChrome {}
}

/// The Rust side of `WindowChrome`.
#[derive(Default)]
pub struct WindowChromeRust {
    /// The system cuts round corners.
    corners: bool,
    maximise_hovered: bool,
    maximise_pressed: bool,
    /// Where the system's own buttons at the left end; 0 when there are none.
    buttons_end: f64,
    /// The window it was last told of.
    window: u64,
}

impl qobject::WindowChrome {
    unsafe fn dress(mut self: Pin<&mut Self>, window: *mut qobject::QObject, own: bool) {
        if !chrome::HAS_PART {
            return;
        }
        // SAFETY: as this function's own.
        let window = unsafe { qobject::window_handle(window) };
        if window == 0 {
            return;
        }
        let thread = self.qt_thread();
        let told: Told = Box::new(move |hovered, pressed, clicked| {
            // Windows waits for the answer to its message: what follows from a click comes after it.
            let _ = thread.queue(move |chrome| chrome.maximise(hovered, pressed, clicked));
        });
        let now = chrome::dress(window, own, told);
        self.as_mut().rust_mut().window = window;
        if self.corners != now.corners {
            self.as_mut().rust_mut().corners = now.corners;
            self.as_mut().corners_changed();
        }
        if (self.buttons_end - now.buttons_end).abs() > f64::EPSILON {
            self.as_mut().rust_mut().buttons_end = now.buttons_end;
            self.as_mut().buttons_end_changed();
        }
        self.dressed();
    }

    unsafe fn fitting(&self, window: *mut qobject::QObject, wanted: &QSizeF) -> QSizeF {
        // SAFETY: as this function's own.
        let room = unsafe { qobject::window_room(window) };
        let (width, height) = fitting((wanted.width(), wanted.height()), size_of_room(&room));
        QSizeF::new(width, height)
    }

    unsafe fn opening(&self, window: *mut qobject::QObject, wanted: &QSizeF) -> QRectF {
        // SAFETY: as this function's own.
        let room = unsafe { qobject::window_room(window) };
        let added = if own_title_bar() {
            chrome::title_bar_added()
        } else {
            0.0
        };
        let [x, y, width, height] = opening(
            (wanted.width(), wanted.height()),
            (room.x(), room.y()),
            size_of_room(&room),
            added,
        );
        QRectF::new(x, y, width, height)
    }

    fn maximise(mut self: Pin<&mut Self>, hovered: bool, pressed: bool, clicked: bool) {
        if self.maximise_hovered != hovered {
            self.as_mut().rust_mut().maximise_hovered = hovered;
            self.as_mut().maximise_hovered_changed();
        }
        if self.maximise_pressed != pressed {
            self.as_mut().rust_mut().maximise_pressed = pressed;
            self.as_mut().maximise_pressed_changed();
        }
        if clicked {
            self.maximise_clicked();
        }
    }

    fn place_maximise(&self, place: &QRectF, scale: f64) {
        let place = [place.x(), place.y(), place.width(), place.height()];
        chrome::place_maximise(self.window, place.map(|one| pixels(one * scale)));
    }

    fn show_menu(&self) {
        chrome::show_menu(self.window);
    }

    fn title_double_clicked(&self) {
        chrome::title_double_clicked(self.window);
    }
}

/// What a window can have of the screen's room.
fn size_of_room(room: &QRectF) -> (f64, f64) {
    let bar = if own_title_bar() { 0.0 } else { TITLE_BAR };
    (room.width(), room.height() - bar)
}

/// The place and the size to ask for, so that the window is in the middle of the room after `added` came on top of it.
fn opening(wanted: (f64, f64), corner: (f64, f64), room: (f64, f64), added: f64) -> [f64; 4] {
    let (width, height) = fitting(wanted, room);
    let before = |room: f64, taken: f64| ((room - taken) / 2.0).floor().max(0.0);
    [
        corner.0 + before(room.0, width),
        corner.1 + before(room.1, height) + added,
        width,
        height - added,
    ]
}

/// As much of `wanted` as there is `room` for; all of it where the room isn't known.
fn fitting(wanted: (f64, f64), room: (f64, f64)) -> (f64, f64) {
    if room.0 <= 0.0 || room.1 <= 0.0 {
        return wanted;
    }
    (wanted.0.min(room.0), wanted.1.min(room.1))
}

/// A whole pixel of the screen.
#[allow(clippy::cast_possible_truncation)] // a window is far smaller, and `as` stops at the ends
fn pixels(length: f64) -> i32 {
    length.round() as i32
}

#[cfg(test)]
mod tests {
    use super::{fitting, opening, pixels};

    #[test]
    fn a_window_opens_no_larger_than_the_screen_has_room() {
        let wanted = (1280.0, 800.0);
        assert_eq!(fitting(wanted, (1920.0, 1032.0)), wanted);
        assert_eq!(fitting(wanted, (1024.0, 720.0)), (1024.0, 720.0));
        assert_eq!(fitting(wanted, (1366.0, 728.0)), (1280.0, 728.0));
        for unknown in [(-1.0, -1.0), (0.0, 0.0), (1920.0, -41.0)] {
            assert_eq!(fitting(wanted, unknown), wanted);
        }
    }

    #[test]
    fn a_window_opens_in_the_middle_with_what_is_added_above_it() {
        let wanted = (1280.0, 800.0);
        // A Mac with 1024 x 768: the menu bar is above, the Dock below. With the 32 that are added it fills the room.
        let small = opening(wanted, (0.0, 30.0), (1024.0, 674.0), 32.0);
        assert_eq!(small, [0.0, 62.0, 1024.0, 642.0]);
        let large = opening(wanted, (0.0, 24.0), (1920.0, 971.0), 28.0);
        assert_eq!(large, [320.0, 137.0, 1280.0, 772.0]);
        // The second screen, left of the first.
        let second = opening(wanted, (-1920.0, 0.0), (1920.0, 1080.0), 0.0);
        assert_eq!(second, [-1600.0, 140.0, 1280.0, 800.0]);
        let unknown = opening(wanted, (0.0, 0.0), (0.0, 0.0), 28.0);
        assert_eq!(unknown, [0.0, 28.0, 1280.0, 772.0]);
    }

    #[test]
    fn a_place_is_whole_pixels_of_the_screen() {
        assert_eq!([1.0, 46.0 * 1.25, 47.5, -0.4].map(pixels), [1, 58, 48, 0]);
        assert_eq!(pixels(f64::INFINITY), i32::MAX);
    }
}
