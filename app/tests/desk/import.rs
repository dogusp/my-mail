//! The way through "Import and export" (DESIGN §3.43), with the keyboard only.

use super::{App, keysym};

/// Tab until the keyboard is on `item`.
pub(crate) fn tab_to(app: &mut App, item: &str) {
    for _ in 0..40 {
        app.press(&[keysym::TAB]);
        let moved = app.expect("focus moved item=");
        if moved.contains(&format!("item={item} ")) {
            return;
        }
    }
    panic!("Tab never reaches {item}");
}

pub(crate) fn step(name: &str) -> String {
    format!("import dialog shown step=\"{name}\"")
}

pub(crate) fn stands(import: u32, state: &str) -> String {
    format!("an import stands import={import} state={state} ")
}

pub(crate) fn open_import_and_export(app: &mut App) {
    app.press(&[keysym::CONTROL, u32::from(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::END]);
    app.press(&[keysym::UP]);
    app.press(&[keysym::UP]);
    app.expect("settings section shown section=\"Import and export\"");
}

/// From "What is in …" until it has begun, all of it into a new folder.
pub(crate) fn bring_it_in(app: &mut App) {
    app.expect(&step("what"));
    app.focus("filesFolder0");
    tab_to(app, "files-continue");
    app.press(&[keysym::RETURN]);
    app.expect(&step("where"));
    app.focus("filesAccount");
    // The button can be pressed once the account said that it takes old mail.
    tab_to(app, "files-start");
    app.press(&[keysym::RETURN]);
    app.expect(&step(""));
}

/// The page again, wherever its focus was: the keyboard on the button that chooses files.
pub(crate) fn page_anew(app: &mut App) {
    app.drain();
    // What is over the page closes first.
    for _ in 0..4 {
        app.press(&[keysym::ESCAPE]);
        let moved = app.expect("focus moved item=");
        if moved.contains("item=messageList ") {
            return page_from_the_list(app);
        }
    }
    panic!("Esc never reaches the messages");
}

/// The page, when the keyboard is on the messages and nothing is open.
pub(crate) fn page_from_the_list(app: &mut App) {
    open_import_and_export(app);
    tab_to(app, "chooseFiles");
}
