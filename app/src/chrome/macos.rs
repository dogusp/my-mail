//! macOS: the window's buttons are the system's, and so is what a double click on the title area does (DESIGN §3.46).

use my_mail_system::title_bar;

use my_mail_core::commands::{CommandId, find};
use my_mail_core::{AppCommand, AppPage, Command, SettingChange, ThemePreference};
use my_mail_system::menu_bar;

use super::{Dressed, Told};
use crate::bridge::commands::perform;
use crate::bridge::compose::run as run_desk;
use crate::bridge::desktop::{ffi as desktop, parent_window, raise_window};
use crate::bridge::menu_bar_view::{Around, Front, REPORT, SOURCE_CODE, Where, dock, menus, place};
use crate::bridge::sign_in::send;
use crate::bridge::{acting, hub};

/// It goes by the package.
pub(crate) fn name_program() {}

pub(crate) const HAS_PART: bool = true;

/// The number of Qt's handle as the system has it.
fn handle(window: u64) -> isize {
    isize::try_from(window.cast_signed()).unwrap_or_default()
}

pub(crate) fn dress(window: u64, own: bool, _told: Told) -> Dressed {
    // Our header stands where it would be written.
    title_bar::draw(handle(window), !own);
    let end = if own {
        title_bar::buttons_end(handle(window))
    } else {
        0.0
    };
    Dressed {
        corners: true,
        buttons_end: end,
    }
}

/// Qt makes a window that reaches under the title bar as high as if it had one besides (`QCocoaWindow::initialize`, 6.12).
pub(crate) fn title_bar_added() -> f64 {
    title_bar::height()
}

/// The menu bar and the Dock's menu, and my-mail stays when its last window is closed.
pub(crate) fn started() {
    desktop::stay_without_windows();
    let content = Box::new(|| acting::with(|acting| menus(acting, around())));
    menu_bar::install(content, &dock(), Box::new(run));
}

/// A window that was closed is no window to raise.
pub(crate) fn before_raise() {
    desktop::show_main_window();
}

fn front() -> Front {
    let name = desktop::front_window().to_string();
    if name == "mainWindow" {
        if desktop::main_screen_listens() {
            Front::Main
        } else {
            Front::Busy
        }
    } else if hub::front().is_some() {
        Front::Message
    } else if name.is_empty() {
        Front::Nothing
    } else {
        Front::Writing
    }
}

fn around() -> Around {
    let settings = hub::settings();
    let writes_in = desktop::keyboard_writes_in();
    Around {
        front: front(),
        writing: writes_in > 0,
        formatted: writes_in > 1,
        folders_shown: settings.folder_pane_shown,
        reading_shown: settings.reading_pane_shown,
        theme: settings.theme,
    }
}

/// A line was chosen.
fn run(name: &str) {
    let open = |page| {
        let window = parent_window();
        send(Command::App(AppCommand::OpenPage { page, window }));
    };
    match name {
        SOURCE_CODE => return open(AppPage::Source),
        REPORT => return open(AppPage::Report),
        _ => {}
    }
    let theme = |theme| hub::change_setting(SettingChange::Theme(theme));
    let Some(id) = find(name).map(|command| command.id) else {
        return;
    };
    match place(id, front()) {
        Some(Where::Here) => perform(id, None),
        Some(Where::Anywhere) => match id {
            CommandId::SystemTheme => theme(ThemePreference::System),
            CommandId::LightTheme => theme(ThemePreference::Light),
            CommandId::DarkTheme => theme(ThemePreference::Dark),
            _ => run_desk(|desk| desk.write(acting::with(|acting| acting.account(false)))),
        },
        Some(Where::Main) => {
            raise_window("");
            hub::run_in_main(id);
        }
        None => tracing::debug!(command = name, "a command that cannot run now"),
    }
}

pub(crate) fn place_maximise(_window: u64, _place: [i32; 4]) {}

/// "99+" above 99, as on Windows.
pub(crate) fn icon_number(unread: i32) {
    let words = match unread {
        ..=0 => String::new(),
        1..=99 => unread.to_string(),
        _ => "99+".to_owned(),
    };
    my_mail_system::dock::set_number(&words);
}

pub(crate) fn show_menu(_window: u64) {}

pub(crate) fn title_double_clicked(window: u64) {
    title_bar::double_clicked(handle(window));
}
