//! Windows' side of it: a second procedure before the window's own.

// Windows and their procedures are bare pointers to Windows.
#![allow(unsafe_code)]
// It packs small numbers into wide ones, and takes them out as here.
#![allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_COLOR_NONE, DwmExtendFrameIntoClientArea,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, ScreenToClient,
};
use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETAUTOHIDEBAREX, APPBARDATA, DefSubclassProc,
    RemoveWindowSubclass, SHAppBarMessage, SetWindowSubclass,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnableMenuItem, GWL_STYLE, GetCursorPos, GetSystemMenu, GetWindowLongPtrW, HTMAXBUTTON,
    IsZoomed, KillTimer, MF_BYCOMMAND, MF_ENABLED, MF_GRAYED, NCCALCSIZE_PARAMS, PostMessageW,
    SC_CLOSE, SC_MAXIMIZE, SC_MOVE, SC_RESTORE, SC_SIZE, STYLESTRUCT, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetMenuDefaultItem,
    SetTimer, SetWindowLongPtrW, SetWindowPos, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
    WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN,
    WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_STYLECHANGING, WM_SYSCOMMAND, WM_TIMER,
    WS_CAPTION, WS_THICKFRAME, WindowFromPoint,
};

use super::{Area, Button, Did, Pointer, maximised};

/// Whom the changes are told: how the button looks now, and whether it was clicked.
pub type Told = Box<dyn Fn(Pointer, bool)>;

/// Our procedure among those of a window.
const OURS: usize = 0x6D6D;

/// How often it is looked whether the pointer is still on the maximise button, in milliseconds, while it is.
const LOOKS: u32 = 50;

const FRAME: u32 = WS_THICKFRAME.0 | WS_CAPTION.0;

struct Dressed {
    button: Cell<Button>,
    pointer: Cell<Pointer>,
    told: Told,
}

thread_local! {
    /// The windows of this thread that have our procedure, by their handle, and what it was given.
    ///
    /// Windows can say the same (`GetWindowSubclass`), but the common controls that a program without a manifest for their version 6 gets
    /// have that call without its name, and a program that asks for the name does not start.
    static DRESSED: RefCell<HashMap<isize, *mut Dressed>> = RefCell::default();
}

fn handle(window: isize) -> HWND {
    HWND(window as *mut _)
}

/// Gives `window`, by its `HWND`, what one with a system's title bar has. To be called on the window's thread, which `told` is
/// called on too. A window that has it already keeps its first `told`. Answers whether the system cuts round corners, as Windows
/// 11 does.
///
/// # Errors
///
/// When Windows refuses; the window is then a plain one without a frame.
pub fn dress(window: isize, told: Told) -> io::Result<bool> {
    let window = handle(window);
    if of(window).is_none() {
        add(window, told)?;
    }
    frame(window)
}

fn add(window: HWND, told: Told) -> io::Result<()> {
    let dressed = Box::into_raw(Box::new(Dressed {
        button: Cell::default(),
        pointer: Cell::default(),
        told,
    }));
    // SAFETY: the procedure has the right shape, and what it is given lives until `WM_NCDESTROY` or `undress`.
    if !unsafe { SetWindowSubclass(window, Some(procedure), OURS, dressed as usize) }.as_bool() {
        // SAFETY: it was made above, and nobody has it.
        drop(unsafe { Box::from_raw(dressed) });
        return Err(io::Error::last_os_error());
    }
    DRESSED.with_borrow_mut(|all| all.insert(window.0 as isize, dressed));
    Ok(())
}

fn frame(window: HWND) -> io::Result<bool> {
    // SAFETY: the window is one of this thread; all that is pointed to outlives the calls.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_STYLE);
        SetWindowLongPtrW(window, GWL_STYLE, style | FRAME as isize);
        // One line of the frame below the window's own picture is what the system draws the shadow for.
        let margins = MARGINS {
            cyTopHeight: 1,
            ..MARGINS::default()
        };
        DwmExtendFrameIntoClientArea(window, &raw const margins)?;
        // The line round the window is ours. Only Windows 11 has one of its own.
        let none = DWMWA_COLOR_NONE;
        let known = DwmSetWindowAttribute(
            window,
            DWMWA_BORDER_COLOR,
            (&raw const none).cast(),
            size_of_val(&none) as u32,
        );
        settle(window)?;
        Ok(known.is_ok())
    }
}

/// Has the window measure its frame anew.
///
/// # Safety
///
/// `window` is one of this thread.
unsafe fn settle(window: HWND) -> io::Result<()> {
    let only = SWP_FRAMECHANGED
        | SWP_NOMOVE
        | SWP_NOSIZE
        | SWP_NOZORDER
        | SWP_NOOWNERZORDER
        | SWP_NOACTIVATE;
    // SAFETY: as this function's own.
    Ok(unsafe { SetWindowPos(window, None, 0, 0, 0, 0, only) }?)
}

/// Where the maximise button of a dressed window is.
pub fn set_button(window: isize, button: Button) {
    if let Some(dressed) = of(handle(window)) {
        // SAFETY: as in `procedure`; it is the window's thread.
        unsafe { &*dressed }.button.set(button);
    }
}

/// Leaves the window to the system again, which then draws its own title bar.
pub fn undress(window: isize) {
    let window = handle(window);
    if of(window).is_none() {
        return;
    }
    remove(window);
    let margins = MARGINS::default();
    let own = DWMWA_COLOR_DEFAULT;
    // SAFETY: the window is one of this thread; all that is pointed to outlives the calls. When one of them fails, a line or
    // a shadow looks a little different.
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(window, &raw const margins);
        let _ = DwmSetWindowAttribute(
            window,
            DWMWA_BORDER_COLOR,
            (&raw const own).cast(),
            size_of_val(&own) as u32,
        );
        let _ = settle(window);
    }
}

/// The system's menu of the window, at the pointer; it does what is chosen there.
pub fn show_menu(window: isize) {
    let window = handle(window);
    // SAFETY: the window is one of this thread, the menu is its own, and all that is pointed to outlives the calls. What fails
    // leaves the menu away.
    unsafe {
        let menu = GetSystemMenu(window, false);
        let mut at = POINT::default();
        if menu.is_invalid() || GetCursorPos(&raw mut at).is_err() {
            return;
        }
        let large = IsZoomed(window).as_bool();
        for (command, works) in [
            (SC_RESTORE, large),
            (SC_MOVE, !large),
            (SC_SIZE, !large),
            (SC_MAXIMIZE, !large),
        ] {
            let how = if works { MF_ENABLED } else { MF_GRAYED };
            let _ = EnableMenuItem(menu, command, MF_BYCOMMAND | how);
        }
        let _ = SetMenuDefaultItem(menu, SC_CLOSE, 0);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            window,
            None,
        );
        if let Ok(chosen @ 1..) = usize::try_from(chosen.0) {
            let _ = PostMessageW(Some(window), WM_SYSCOMMAND, WPARAM(chosen), LPARAM(0));
        }
    }
}

/// Takes the procedure away, and what it was given.
fn remove(window: HWND) {
    if let Some(dressed) = DRESSED.with_borrow_mut(|all| all.remove(&(window.0 as isize))) {
        // SAFETY: it is ours, on the window's thread; after this nobody has what it was given.
        unsafe {
            let _ = RemoveWindowSubclass(window, Some(procedure), OURS);
            drop(Box::from_raw(dressed));
        }
    }
}

/// What our procedure of the window was given.
fn of(window: HWND) -> Option<*mut Dressed> {
    DRESSED.with_borrow(|all| all.get(&(window.0 as isize)).copied())
}

/// Whether the pointer is on the maximise button, and nothing of another window over it.
fn is_on_button(window: HWND, button: Button) -> bool {
    let mut at = POINT::default();
    // SAFETY: the window is there, and the point outlives the calls.
    unsafe {
        GetCursorPos(&raw mut at).is_ok()
            && WindowFromPoint(at) == window
            && ScreenToClient(window, &raw mut at).as_bool()
            && button.holds(at.x, at.y)
    }
}

/// The part of `window`, a maximised one, that is on its screen.
fn on_the_screen(window: RECT) -> RECT {
    let mut known = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..MONITORINFO::default()
    };
    // SAFETY: the structure says its size, and all that is pointed to outlives the calls.
    let is_known = unsafe {
        GetMonitorInfoW(
            MonitorFromRect(&raw const window, MONITOR_DEFAULTTONEAREST),
            &raw mut known,
        )
    };
    if !is_known.as_bool() {
        return window;
    }
    let area = |of: RECT| Area {
        left: of.left,
        top: of.top,
        right: of.right,
        bottom: of.bottom,
    };
    let hiding = [ABE_LEFT, ABE_TOP, ABE_RIGHT, ABE_BOTTOM].map(|edge| {
        let mut asked = APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            uEdge: edge,
            rc: known.rcMonitor,
            ..APPBARDATA::default()
        };
        // SAFETY: as above.
        unsafe { SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &raw mut asked) != 0 }
    });
    let room = maximised(
        area(window),
        area(known.rcMonitor),
        area(known.rcWork),
        hiding,
    );
    RECT {
        left: room.left,
        top: room.top,
        right: room.right,
        bottom: room.bottom,
    }
}

/// The two halves of a point in a message, which may be left of or above the first screen.
fn point(position: LPARAM) -> POINT {
    POINT {
        x: i32::from(position.0 as i16),
        y: i32::from((position.0 >> 16) as i16),
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    what: WPARAM,
    more: LPARAM,
    _ours: usize,
    given: usize,
) -> LRESULT {
    // SAFETY: `dress` made it, and it is freed only with this procedure. It is only ever shared: a message can come while
    // another one is answered.
    let dressed = unsafe { &*(given as *const Dressed) };
    let on_button = what.0 == HTMAXBUTTON as usize;
    let tell = |did| {
        let (next, clicked) = dressed.pointer.get().after(did);
        if dressed.pointer.replace(next) != next || clicked {
            (dressed.told)(next, clicked);
        }
    };
    match message {
        // Qt sets the style anew when the window is maximised or gets other flags.
        WM_STYLECHANGING if what.0 as i32 == GWL_STYLE.0 => {
            // SAFETY: with this message comes a `STYLESTRUCT`, which may be changed.
            unsafe { (*(more.0 as *mut STYLESTRUCT)).styleNew |= FRAME };
        }
        // Qt lets the window draw on all of itself.
        WM_NCCALCSIZE if what.0 != 0 => {
            // SAFETY: the message goes on as it came, and with it comes an `NCCALCSIZE_PARAMS`, which may be changed. Asking for the
            // taskbars can let another message in, so nothing of it is held meanwhile.
            unsafe {
                let answer = DefSubclassProc(window, message, what, more);
                if IsZoomed(window).as_bool() {
                    let sizes = more.0 as *mut NCCALCSIZE_PARAMS;
                    let whole = (*sizes).rgrc[0];
                    (*sizes).rgrc[0] = on_the_screen(whole);
                }
                return answer;
            }
        }
        WM_NCHITTEST => {
            let mut at = point(more);
            // SAFETY: the window is there, and the point outlives the call.
            let known = unsafe { ScreenToClient(window, &raw mut at) }.as_bool();
            if known && dressed.button.get().holds(at.x, at.y) {
                return LRESULT(HTMAXBUTTON as isize);
            }
        }
        WM_NCMOUSEMOVE if on_button => {
            // Windows can say that the pointer left while it rests there, so that is looked at. SAFETY: a plain call; without the
            // timer the button would only look hovered too long.
            unsafe { SetTimer(Some(window), OURS, LOOKS, None) };
            tell(Did::Over);
        }
        // From the button to the rest of the window.
        WM_NCMOUSEMOVE | WM_NCMOUSELEAVE | WM_MOUSELEAVE => {
            if !is_on_button(window, dressed.button.get()) {
                tell(Did::Gone);
            }
        }
        WM_TIMER if what.0 == OURS => {
            if !is_on_button(window, dressed.button.get()) {
                // SAFETY: the timer is ours.
                let _ = unsafe { KillTimer(Some(window), OURS) };
                tell(Did::Gone);
            }
            return LRESULT(0);
        }
        // The system would draw its own button, pressed.
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if on_button => {
            tell(Did::Down);
            return LRESULT(0);
        }
        WM_NCLBUTTONUP if on_button => {
            tell(Did::Up);
            return LRESULT(0);
        }
        WM_NCDESTROY => remove(window),
        _ => {}
    }
    // SAFETY: the message goes on to the procedures after ours, as it came.
    unsafe { DefSubclassProc(window, message, what, more) }
}
