//! What only Windows has (DESIGN §3.45), on its real desktop: asked of the system, and tried with the pointer and the keys a user
//! has. The taskbar's number and the snap layouts are in the pictures: Windows has no question for them.
#![allow(unsafe_code)] // Windows has no other way.

use std::fmt::Write as _;
use std::time::Duration;

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_TYPE, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_PATH_INFO, DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_WINDOW, ClientToScreen, GetDC, GetMonitorInfoW, GetPixel, GetSysColor,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ReleaseDC,
};
use windows::Win32::UI::Accessibility::{
    HCF_AVAILABLE, HCF_HIGHCONTRASTON, HIGHCONTRASTW, IUIAutomationElement,
    UIA_ButtonControlTypeId, UIA_CONTROLTYPE_ID, UIA_EditControlTypeId, UIA_ListItemControlTypeId,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput, VIRTUAL_KEY, VK_ESCAPE,
    VK_LEFT, VK_LWIN, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetForegroundWindow, GetWindowRect, HTCLIENT, HTMAXBUTTON, IsZoomed,
    SMTO_ABORTIFHUNG, SPI_GETHIGHCONTRAST, SPI_SETHIGHCONTRAST, SPIF_SENDCHANGE,
    SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SendMessageTimeoutW, SetCursorPos, SetWindowPos,
    SystemParametersInfoW, WM_NCHITTEST,
};
use windows::core::PWSTR;

use super::{Findings, Stage, comes_true};
use crate::Desktop as _;

pub(super) fn look(stage: &Stage, row: &str, found: &mut Findings) {
    // Places are asked for in the screen's own pixels. SAFETY: a plain call; when it was said before, it stays.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    stage.hands.come_to_the_front();
    let window = stage.hands.window().unwrap();
    names_and_roles(stage, row, found);
    tasks(found);
    title_bar(stage, window, found);
    another_scaling(stage, window, found);
    contrast_theme(stage, window, found);
}

pub(super) fn leave(stage: &Stage) {
    stage.press("Close");
}

/// The first thing that shows under this name.
fn named(stage: &Stage, wanted: &str) -> Option<IUIAutomationElement> {
    let seen = stage.hands.everything().unwrap_or_default();
    let it = seen.into_iter().find(|(name, _)| name == wanted);
    it.map(|(_, element)| element)
}

fn place(stage: &Stage, wanted: &str) -> Option<RECT> {
    // SAFETY: a call to an object that is held.
    unsafe { named(stage, wanted)?.CurrentBoundingRectangle().ok() }
}

fn middle(of: RECT) -> POINT {
    POINT {
        x: i32::midpoint(of.left, of.right),
        y: i32::midpoint(of.top, of.bottom),
    }
}

/// What Windows takes the point for in this window.
fn hit(window: HWND, at: POINT) -> Option<u32> {
    let [low, high] = [at.x, at.y].map(|one| one.cast_unsigned() & 0xFFFF);
    let mut answer = 0;
    // SAFETY: the message carries numbers only, and the answer's place outlives the call.
    let came = unsafe {
        SendMessageTimeoutW(
            window,
            WM_NCHITTEST,
            WPARAM(0),
            LPARAM(isize::try_from((high << 16) | low).unwrap()),
            SMTO_ABORTIFHUNG,
            10_000,
            Some(&raw mut answer),
        )
    };
    (came.0 != 0).then(|| u32::try_from(answer).unwrap_or(u32::MAX))
}

/// Everything a window draws, in the screen's pixels.
fn drawn(window: HWND) -> RECT {
    let mut inside = RECT::default();
    let mut corner = POINT::default();
    // SAFETY: the places outlive the calls.
    unsafe {
        GetClientRect(window, &raw mut inside).unwrap();
        assert!(ClientToScreen(window, &raw mut corner).as_bool());
    }
    RECT {
        left: corner.x,
        top: corner.y,
        right: corner.x + inside.right,
        bottom: corner.y + inside.bottom,
    }
}

fn whole(window: HWND) -> RECT {
    let mut place = RECT::default();
    // SAFETY: the place outlives the call.
    unsafe { GetWindowRect(window, &raw mut place) }.unwrap();
    place
}

/// The screen without the taskbar.
fn work_area(window: HWND) -> RECT {
    let mut screen = MONITORINFO {
        cbSize: u32::try_from(size_of::<MONITORINFO>()).unwrap(),
        ..MONITORINFO::default()
    };
    // SAFETY: the structure says its size and outlives the call.
    let known = unsafe {
        GetMonitorInfoW(
            MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
            &raw mut screen,
        )
    };
    assert!(known.as_bool());
    screen.rcWork
}

fn is_large(window: HWND) -> bool {
    // SAFETY: a plain call.
    unsafe { IsZoomed(window) }.as_bool()
}

fn move_to(at: POINT) {
    // SAFETY: a plain call.
    unsafe { SetCursorPos(at.x, at.y) }.unwrap();
    std::thread::sleep(Duration::from_millis(300));
}

fn send(input: &INPUT) {
    // SAFETY: the input is whole and says its size.
    let sent = unsafe {
        SendInput(
            std::slice::from_ref(input),
            i32::try_from(size_of::<INPUT>()).unwrap(),
        )
    };
    assert_eq!(sent, 1, "Windows takes no input from this test");
    std::thread::sleep(Duration::from_millis(80));
}

fn click(at: POINT) {
    let button = |what: MOUSE_EVENT_FLAGS| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: what,
                ..MOUSEINPUT::default()
            },
        },
    };
    move_to(at);
    send(&button(MOUSEEVENTF_LEFTDOWN));
    send(&button(MOUSEEVENTF_LEFTUP));
}

fn key(which: VIRTUAL_KEY, up: bool) {
    let mut keyboard = KEYBDINPUT {
        wVk: which,
        ..KEYBDINPUT::default()
    };
    if up {
        keyboard.dwFlags = KEYEVENTF_KEYUP;
    }
    send(&INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: keyboard },
    });
}

/// The Windows key together with another one.
fn with_windows(which: VIRTUAL_KEY) {
    key(VK_LWIN, false);
    key(which, false);
    key(which, true);
    key(VK_LWIN, true);
}

/// Maximised, the window is as large as the screen without the taskbar, and none of it is beyond the edges.
fn fills_the_screen(stage: &Stage, window: HWND, how: &str, found: &mut Findings) {
    let is_large = comes_true(|| is_large(window));
    found.check(is_large, format!("{how}: maximised"));
    if !is_large {
        return;
    }
    let (drawn, work) = (drawn(window), work_area(window));
    found.check(
        drawn == work,
        format!("{how}: it draws {drawn:?}, there is room for {work:?}"),
    );
    // The corner belongs to Close. In a scaling such as 125 % the window's width is no whole number of Qt's pixels, and what is up to one of
    // the screen's further out can't be hit.
    let close = place(stage, "Close");
    found.check(
        close.is_some_and(|close| {
            close.top == work.top && (work.right..=work.right + 1).contains(&close.right)
        }),
        format!("{how}: Close is at {close:?}"),
    );
}

fn title_bar(stage: &Stage, window: HWND, found: &mut Findings) {
    // On a small screen the window opens as large as the room there is, and could not be told from a maximised one.
    let wanted = (scaled(window, 800), scaled(window, 600));
    resize(window, wanted.0, wanted.1);
    let is_so = comes_true(|| size(window) == wanted);
    let now = size(window);
    found.check(
        is_so,
        format!("asked to be {wanted:?} large, the window is {now:?}"),
    );
    // The buttons follow the window's edge, and Windows is told of their new place. What is not right is said below.
    comes_true(|| {
        place(stage, "Maximise").is_some_and(|place| {
            place.right <= whole(window).right && hit(window, middle(place)) == Some(HTMAXBUTTON)
        })
    });
    for (name, wanted) in [("Maximise", HTMAXBUTTON), ("Minimise", HTCLIENT)] {
        let answer = place(stage, name).and_then(|place| hit(window, middle(place)));
        found.check(
            answer == Some(wanted),
            format!("on {name} Windows is answered {answer:?}, it should be {wanted}"),
        );
    }
    let Some(button) = place(stage, "Maximise") else {
        return;
    };
    // Its edges are where the picture has them, to the pixel.
    let row = middle(button).y;
    for (x, wanted) in [
        (button.left - 1, HTCLIENT),
        (button.left, HTMAXBUTTON),
        (button.right - 1, HTMAXBUTTON),
        (button.right, HTCLIENT),
    ] {
        let answer = hit(window, POINT { x, y: row });
        found.check(
            answer == Some(wanted),
            format!("{x} of {button:?} is answered {answer:?}, it should be {wanted}"),
        );
    }

    let before = whole(window);
    // Beside the buttons, where nothing is: the window comes to the front.
    click(POINT {
        x: i32::midpoint(before.left, before.right),
        y: before.top + 4,
    });
    // The layouts come while the pointer rests there.
    move_to(middle(button));
    std::thread::sleep(Duration::from_secs(2));
    stage.picture("4-snap-layouts");

    let restore = |how: &str, found: &mut Findings| {
        if let Some(button) = place(stage, "Restore") {
            click(middle(button));
        }
        let is_back = comes_true(|| !is_large(window) && whole(window) == before);
        let now = whole(window);
        found.check(
            is_back,
            format!("{how}: back to {before:?}, it is at {now:?}"),
        );
    };
    click(middle(button));
    fills_the_screen(stage, window, "a click", found);
    stage.picture("5-maximised");
    restore("a click", found);
    with_windows(VK_UP);
    fills_the_screen(stage, window, "Win+Up", found);
    restore("Win+Up", found);

    smallest(window, before, found);

    with_windows(VK_LEFT);
    let work = work_area(window);
    let half = RECT {
        right: i32::midpoint(work.left, work.right),
        ..work
    };
    let near = |now: RECT| {
        [
            now.left - half.left,
            now.top - half.top,
            now.right - half.right,
            now.bottom - half.bottom,
        ]
        .iter()
        .all(|far| far.abs() <= 1)
    };
    let is_there = comes_true(|| near(drawn(window)));
    let now = drawn(window);
    found.check(
        is_there,
        format!("Win+Left: it draws {now:?}, the left half is {half:?}"),
    );
    stage.picture("6-snapped");
    refuse_the_offer();
}

/// Beside a window that takes a part of the screen, Windows offers others for the rest, and has the keyboard for it.
fn refuse_the_offer() {
    key(VK_ESCAPE, false);
    key(VK_ESCAPE, true);
}

/// The window's size, with what is around it.
fn size(window: HWND) -> (i32, i32) {
    let now = whole(window);
    (now.right - now.left, now.bottom - now.top)
}

/// A length in the pixels of the window's screen.
fn scaled(window: HWND, length: i32) -> i32 {
    // SAFETY: a plain call.
    length * i32::try_from(unsafe { GetDpiForWindow(window) }).unwrap() / 96
}

/// Asks the window to be this large.
fn resize(window: HWND, width: i32, height: i32) {
    let how = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    // SAFETY: a plain call.
    unsafe { SetWindowPos(window, None, 0, 0, width, height, how) }.unwrap();
}

/// It can be made as small as `Theme.windowMinWidth` and `windowMinHeight` say, and no smaller. It needs less than half of a screen
/// that is 1024 wide.
fn smallest(window: HWND, before: RECT, found: &mut Findings) {
    // A maximised window has no smallest size to ask for.
    if is_large(window) {
        found.check(false, "still maximised: its smallest size is not known");
        return;
    }
    let wanted = (scaled(window, 500), scaled(window, 560));
    resize(window, 100, 100);
    let is_so = comes_true(|| size(window) == wanted);
    found.check(
        is_so,
        format!(
            "the smallest window is {:?}, it should be {wanted:?}",
            size(window)
        ),
    );
    resize(
        window,
        before.right - before.left,
        before.bottom - before.top,
    );
    let is_back = comes_true(|| whole(window) == before);
    found.check(is_back, "it can be made large again");
}

/// The scaling of a screen in the steps that Windows offers, beside the one it recommends: from, now, to. Windows' own settings use these two
/// questions, which its headers don't name; so this is for a machine for tests only.
#[repr(C)]
#[derive(Default)]
struct Steps {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    least: i32,
    now: i32,
    most: i32,
}

#[repr(C)]
#[derive(Default)]
struct Step {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    wanted: i32,
}

/// The first screen, as Windows' questions about screens want it.
fn screen() -> Option<DISPLAYCONFIG_DEVICE_INFO_HEADER> {
    let (mut paths, mut modes) = (0, 0);
    // SAFETY: the numbers and the lists outlive the calls, and the lists are as long as the numbers say.
    unsafe {
        let asked =
            GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &raw mut paths, &raw mut modes);
        if asked.0 != 0 {
            return None;
        }
        let mut all = vec![DISPLAYCONFIG_PATH_INFO::default(); paths as usize];
        let mut ways = vec![DISPLAYCONFIG_MODE_INFO::default(); modes as usize];
        let asked = QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &raw mut paths,
            all.as_mut_ptr(),
            &raw mut modes,
            ways.as_mut_ptr(),
            None,
        );
        let first = all.first().filter(|_| asked.0 == 0)?;
        Some(DISPLAYCONFIG_DEVICE_INFO_HEADER {
            adapterId: first.sourceInfo.adapterId,
            id: first.sourceInfo.id,
            ..DISPLAYCONFIG_DEVICE_INFO_HEADER::default()
        })
    }
}

/// Maximised at another scaling, where the frame that Windows puts beyond the edges has another width.
fn another_scaling(stage: &Stage, window: HWND, found: &mut Findings) {
    let Some(screen) = screen() else {
        found.note("not tried at another scaling: Windows doesn't tell of its screens");
        return;
    };
    let mut steps = Steps {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(-3),
            size: u32::try_from(size_of::<Steps>()).unwrap(),
            ..screen
        },
        ..Steps::default()
    };
    // SAFETY: the structure begins with its header, says its size and outlives the call.
    let asked = unsafe { DisplayConfigGetDeviceInfo((&raw mut steps).cast()) };
    let next = if steps.now < steps.most {
        steps.now + 1
    } else {
        steps.now - 1
    };
    if asked != 0 || next < steps.least {
        found.note(format!(
            "not tried at another scaling: this screen has none ({asked}, {} to {})",
            steps.least, steps.most
        ));
        return;
    }
    let set = |wanted: i32| {
        let step = Step {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_TYPE(-4),
                size: u32::try_from(size_of::<Step>()).unwrap(),
                ..screen
            },
            wanted,
        };
        // SAFETY: as above.
        unsafe { DisplayConfigSetDeviceInfo((&raw const step).cast()) }
    };
    // SAFETY: a plain call.
    let dpi = || unsafe { GetDpiForWindow(window) };
    let before = dpi();
    let done = set(next);
    let is_other = comes_true(|| dpi() != before);
    let how = format!("Win+Up at {} dpi", dpi());
    found.check(is_other, format!("{how}, it was {before} ({done})"));
    if is_other {
        with_windows(VK_UP);
        // From the half of the screen it goes to the upper quarter first.
        if !comes_true(|| is_large(window)) {
            refuse_the_offer();
            // SAFETY: a plain call.
            let is_in_front = comes_true(|| unsafe { GetForegroundWindow() } == window);
            found.check(is_in_front, format!("{how}: in front after Escape"));
            with_windows(VK_UP);
        }
        fills_the_screen(stage, window, &how, found);
        stage.picture("6-other-scaling");
    }
    set(steps.now);
    found.check(comes_true(|| dpi() == before), "the scaling is as before");
}

fn pixel(at: POINT) -> COLORREF {
    // SAFETY: the picture of the whole screen, given back after the look.
    unsafe {
        let screen = GetDC(None);
        let colour = GetPixel(screen, at.x, at.y);
        ReleaseDC(None, screen);
        colour
    }
}

/// The window's ground is Windows' own while a contrast theme is on, and ours again after it.
fn contrast_theme(stage: &Stage, window: HWND, found: &mut Findings) {
    // Above what stands in the title area, under the frame's line.
    let ground = || {
        let place = whole(window);
        pixel(POINT {
            x: i32::midpoint(place.left, place.right),
            y: drawn(window).top + 4,
        })
    };
    // SAFETY: a plain call.
    let theirs = || COLORREF(unsafe { GetSysColor(COLOR_WINDOW) });
    let size = u32::try_from(size_of::<HIGHCONTRASTW>()).unwrap();
    let mut before = HIGHCONTRASTW {
        cbSize: size,
        ..HIGHCONTRASTW::default()
    };
    // SAFETY: the structure says its size and outlives the call. The text it is given is Windows' own.
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            size,
            Some((&raw mut before).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .unwrap();
    let (ours, white) = (ground(), theirs());
    let set = |theme: &mut HIGHCONTRASTW| {
        // SAFETY: as above; the theme's name ends in a zero and outlives the call.
        unsafe {
            SystemParametersInfoW(
                SPI_SETHIGHCONTRAST,
                size,
                Some(std::ptr::from_mut(theme).cast()),
                SPIF_SENDCHANGE,
            )
        }
    };
    let mut name: Vec<u16> = "High Contrast Black\0".encode_utf16().collect();
    let done = set(&mut HIGHCONTRASTW {
        cbSize: size,
        dwFlags: HCF_AVAILABLE | HCF_HIGHCONTRASTON,
        lpszDefaultScheme: PWSTR(name.as_mut_ptr()),
    });
    let is_on = comes_true(|| theirs() != white);
    found.check(
        is_on,
        format!(
            "a contrast theme can be switched on: {done:?}, {white:?} became {:?}",
            theirs()
        ),
    );
    let follows = comes_true(|| ground() == theirs());
    found.check(
        follows,
        format!(
            "under it the ground is {:?}, Windows' is {:?}",
            ground(),
            theirs()
        ),
    );
    stage.picture("7-contrast-theme");
    let done = set(&mut before);
    let is_back = comes_true(|| ground() == ours);
    found.check(
        is_back,
        format!(
            "after it ({done:?}) the ground is {:?}, it was {ours:?}",
            ground()
        ),
    );
}

/// The menu of the icon: Windows keeps it in a file of its own, one for each program.
fn tasks(found: &mut Findings) {
    let folder = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap())
        .join(r"Microsoft\Windows\Recent\CustomDestinations");
    let wide = |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let options = ["--new-mail", "--search"].map(wide);
    let is_there = || {
        let files = std::fs::read_dir(&folder).into_iter().flatten().flatten();
        files
            .filter_map(|file| std::fs::read(file.path()).ok())
            .any(|file| {
                options
                    .iter()
                    .all(|option| file.windows(option.len()).any(|part| part == option))
            })
    };
    found.check(
        comes_true(is_there),
        "the icon in the taskbar has New mail and Search",
    );
}

/// What Narrator says of each: its name and what it is. Whatever takes the keyboard has both.
fn names_and_roles(stage: &Stage, row: &str, found: &mut Findings) {
    let seen = stage.hands.everything().unwrap();
    let mut table = String::new();
    let mut nameless = Vec::new();
    let mut known: Vec<(String, UIA_CONTROLTYPE_ID)> = Vec::new();
    for (name, element) in seen {
        // SAFETY: calls to an object that is held. What has gone meanwhile is left out.
        let (Ok(kind), Ok(role), Ok(takes_keys)) = (unsafe {
            (
                element.CurrentControlType(),
                element.CurrentLocalizedControlType(),
                element.CurrentIsKeyboardFocusable(),
            )
        }) else {
            continue;
        };
        let takes_keys = takes_keys.as_bool();
        let line = format!(
            "{} {name:?}{}",
            role.display(),
            if takes_keys { ", takes keys" } else { "" }
        );
        let _ = writeln!(table, "{line}");
        if takes_keys && name.is_empty() {
            nameless.push(line);
        }
        known.push((name, kind));
    }
    std::fs::write(stage.folder.join("narrator.txt"), table).unwrap();
    found.note(format!("{} things are said to Narrator", known.len()));
    found.check(nameless.is_empty(), format!("without a name: {nameless:?}"));
    for (wanted, role) in [
        ("Maximise", UIA_ButtonControlTypeId),
        ("Close", UIA_ButtonControlTypeId),
        ("Search", UIA_EditControlTypeId),
        (row, UIA_ListItemControlTypeId),
    ] {
        let is_there = known
            .iter()
            .any(|(name, kind)| *kind == role && name.contains(wanted));
        found.check(is_there, format!("{wanted:?} is said to be a {role:?}"));
    }
}
