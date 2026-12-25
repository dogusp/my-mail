//! Windows: the shadow, the corners, the snap layouts and the window's menu (DESIGN §3.45).

use my_mail_core::Task;
use my_mail_system::title_bar::{self, Button};

use super::{Dressed, Told};

pub(crate) const HAS_PART: bool = true;

/// The number of Qt's handle as the system has it.
fn handle(window: u64) -> isize {
    isize::try_from(window.cast_signed()).unwrap_or_default()
}

pub(crate) fn dress(window: u64, own: bool, told: Told) -> Dressed {
    let window = handle(window);
    if !own {
        title_bar::undress(window);
        return Dressed::default();
    }
    let told = Box::new(move |now: title_bar::Pointer, clicked| {
        tracing::debug!(
            hovered = now.hovered,
            pressed = now.pressed,
            clicked,
            "maximise button"
        );
        told(now.hovered, now.pressed, clicked);
    });
    let corners = title_bar::dress(window, told).unwrap_or_else(|error| {
        tracing::warn!(%error, "Windows gives the window no shadow and no snap layouts");
        false
    });
    Dressed {
        corners,
        ..Dressed::default()
    }
}

/// A window is as high as it was asked for.
pub(crate) fn title_bar_added() -> f64 {
    0.0
}

pub(crate) fn place_maximise(window: u64, [left, top, width, height]: [i32; 4]) {
    title_bar::set_button(
        handle(window),
        Button {
            left,
            top,
            width,
            height,
        },
    );
}

/// The taskbar puts our windows under the icon of the Start menu.
pub(crate) fn name_program() {
    if let Err(error) = my_mail_system::taskbar::name_program(crate::APP_ID) {
        tracing::warn!(%error, "the taskbar has another name for my-mail");
    }
}

/// The menu of the icon in the taskbar has what starts something (DESIGN §3.45).
pub(crate) fn started() {
    let tasks = [("New mail", Task::NewMail), ("Search", Task::Search)]
        .map(|(title, task)| (title, task.option()));
    // It writes a file of Windows' own.
    let written = std::thread::Builder::new()
        .name("taskbar".to_owned())
        .spawn(move || {
            if let Err(error) = my_mail_system::taskbar::set_tasks(crate::APP_ID, &tasks) {
                tracing::warn!(%error, "the icon in the taskbar has no tasks");
            }
        });
    if let Err(error) = written {
        tracing::warn!(%error, "no thread for the tasks in the taskbar");
    }
}

pub(crate) fn before_raise() {}

/// Qt draws it over the icon in the taskbar, "99+" above 99.
pub(crate) fn icon_number(unread: i32) {
    crate::bridge::desktop::ffi::set_icon_number(unread);
}

pub(crate) fn show_menu(window: u64) {
    title_bar::show_menu(handle(window));
}

/// Our own title area maximises and restores itself.
pub(crate) fn title_double_clicked(_window: u64) {}
