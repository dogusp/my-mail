//! A window that draws its own title bar on Windows (`docs/DESIGN.md` §3.45): it still gets the system's shadow and corners,
//! its animations, and the snap layouts, which Windows shows beside whatever a window calls its maximise button.
//!
//! On a Mac the bar and its buttons are the system's own, and my-mail draws under them (§3.46): only where they end is asked, and
//! what a double click there does.
//!
//! On Windows the window is Qt's, without a frame. Windows gives those things only to one whose style has a frame, so the style gets
//! it back here, and Qt goes on answering that nothing of it takes room (`WM_NCCALCSIZE`).

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{Told, dress, set_button, show_menu, undress};

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::{buttons_end, double_clicked, draw, height};

/// The maximise button in its window: pixels of the screen, from the window's upper left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Button {
    /// From the left edge.
    pub left: i32,
    /// From the upper edge.
    pub top: i32,
    /// How wide it is; nothing when it doesn't show.
    pub width: i32,
    /// How high it is.
    pub height: i32,
}

impl Button {
    /// Whether the point is on it.
    #[must_use]
    pub fn holds(self, x: i32, y: i32) -> bool {
        (self.left..self.left.saturating_add(self.width)).contains(&x)
            && (self.top..self.top.saturating_add(self.height)).contains(&y)
    }
}

/// A rectangle on the desktop, in the screen's pixels; the right and the lower edge are not part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area {
    /// The left edge.
    pub left: i32,
    /// The upper edge.
    pub top: i32,
    /// The right edge.
    pub right: i32,
    /// The lower edge.
    pub bottom: i32,
}

/// What a maximised window may draw on. Windows puts such a window's frame beyond the screen's edges, as wide as the frame is at
/// that screen's scaling, and `window` with it; ours has no frame to hide there.
///
/// `work` is the `screen` without the taskbar. A taskbar that hides itself takes nothing of it, and comes back when the pointer
/// reaches the edge: so one pixel is left free at each edge that has one (`hiding`: left, top, right, bottom). A window that is as large as the screen
/// is in full screen and stays so.
#[must_use]
pub fn maximised(window: Area, screen: Area, work: Area, hiding: [bool; 4]) -> Area {
    if window == screen && work != screen {
        return window;
    }
    let free = hiding.map(i32::from);
    Area {
        left: window.left.max(work.left).max(screen.left + free[0]),
        top: window.top.max(work.top).max(screen.top + free[1]),
        right: window.right.min(work.right).min(screen.right - free[2]),
        bottom: window.bottom.min(work.bottom).min(screen.bottom - free[3]),
    }
}

/// What the pointer does on the button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Did {
    /// It is over it.
    Over,
    /// It has gone.
    Gone,
    /// The left button went down on it.
    Down,
    /// It went up on it.
    Up,
}

/// How the button looks, and when it was clicked. Windows tells of the pointer there as of its own title bar's, so nobody
/// else sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pointer {
    /// The pointer is over it.
    pub hovered: bool,
    /// It is held down.
    pub pressed: bool,
}

impl Pointer {
    /// What it is after `did`, and whether that was a click.
    #[must_use]
    pub fn after(self, did: Did) -> (Self, bool) {
        let clicked = did == Did::Up && self.pressed;
        let next = match did {
            Did::Over => Self {
                hovered: true,
                ..self
            },
            Did::Gone => Self::default(),
            Did::Down => Self {
                hovered: true,
                pressed: true,
            },
            Did::Up => Self {
                hovered: true,
                pressed: false,
            },
        };
        (next, clicked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_button_ends_where_the_next_begins() {
        let button = Button {
            left: 100,
            top: 1,
            width: 46,
            height: 47,
        };
        for (x, y, on) in [
            (100, 1, true),
            (145, 47, true),
            (99, 20, false),
            (146, 20, false),
            (120, 0, false),
            (120, 48, false),
        ] {
            assert_eq!(button.holds(x, y), on, "{x},{y}");
        }
        assert!(!Button::default().holds(0, 0));
        let far = Button {
            left: i32::MAX,
            width: 5,
            ..button
        };
        assert!(!far.holds(0, 20));
    }

    #[test]
    fn a_maximised_window_draws_where_the_screen_is() {
        let area = |left, top, right, bottom| Area {
            left,
            top,
            right,
            bottom,
        };
        let none = [false; 4];
        let screen = area(0, 0, 1024, 768);
        let work = area(0, 0, 1024, 720);
        // The frame at 100, 125, 150 and 200 %, and none.
        for frame in [8, 9, 11, 15, 0] {
            let window = area(-frame, -frame, 1024 + frame, 720 + frame);
            assert_eq!(maximised(window, screen, work, none), work, "{frame}");
        }
        // A second screen, left of and above the first, with the taskbar at its left.
        let second = area(-2560, -400, 0, 1040);
        let beside = area(-2496, -400, 0, 1040);
        let window = area(-2507, -411, 11, 1051);
        assert_eq!(maximised(window, second, beside, none), beside);
        // Taskbars that hide themselves.
        let over = area(-8, -8, 1032, 776);
        for (hiding, room) in [
            ([false, false, false, true], area(0, 0, 1024, 767)),
            ([true, false, false, false], area(1, 0, 1024, 768)),
            ([false, true, true, false], area(0, 1, 1023, 768)),
        ] {
            assert_eq!(maximised(over, screen, screen, hiding), room);
        }
        assert_eq!(maximised(over, screen, screen, none), screen);
        // Full screen.
        assert_eq!(maximised(screen, screen, work, none), screen);
    }

    #[test]
    fn a_click_is_down_and_up_on_it() {
        let play = |all: &[Did]| {
            all.iter()
                .fold((Pointer::default(), 0), |(now, clicks), did| {
                    let (next, clicked) = now.after(*did);
                    (next, clicks + u32::from(clicked))
                })
        };
        let resting = Pointer {
            hovered: true,
            pressed: false,
        };
        assert_eq!(play(&[Did::Over]), (resting, 0));
        assert_eq!(
            play(&[Did::Over, Did::Down]).0,
            Pointer {
                hovered: true,
                pressed: true
            }
        );
        assert_eq!(play(&[Did::Over, Did::Down, Did::Up]), (resting, 1));
        // Pressed elsewhere and let go here, or pressed here and left.
        assert_eq!(play(&[Did::Over, Did::Up]), (resting, 0));
        assert_eq!(
            play(&[Did::Down, Did::Gone, Did::Over, Did::Up]),
            (resting, 0)
        );
        assert_eq!(play(&[Did::Down, Did::Gone]), (Pointer::default(), 0));
    }
}
