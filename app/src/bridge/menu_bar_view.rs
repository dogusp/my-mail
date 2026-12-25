//! What the Mac's menu bar says (DESIGN §3.46). Plain Rust: it is tested on every system, and only a Mac shows it
//! (`app/src/chrome/macos.rs`).
//!
//! What can't be done now is dimmed and never hidden. Here every word begins with a capital, as macOS has it; nowhere else.

use my_mail_core::ThemePreference;
use my_mail_core::commands::{CommandId, asks_to_empty, availability, command, in_message_window};
use my_mail_system::menu_bar::{Does, Entry, Item, Menu, Role, System};

use super::acting::Acting;
use super::commands_view::{offered, ready};

/// Names of ours that are no command.
pub(crate) const SOURCE_CODE: &str = "source-code";
pub(crate) const REPORT: &str = "report-a-problem";

/// Which of our windows has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Front {
    Main,
    /// The main one, while something in it has to be finished first: a dialog, or the first sign-in.
    Busy,
    /// The window of a single message.
    Message,
    /// One in which a mail is written.
    Writing,
    /// None: the system's, or there is no window.
    Nothing,
}

/// Where a line's command is done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Where {
    /// In the window in front.
    Here,
    /// In the main window, which comes to the front for it.
    Main,
    /// In no window.
    Anywhere,
}

/// Where `id` is done when `front` is in front; `None` when it is about something that is not there.
pub(crate) fn place(id: CommandId, front: Front) -> Option<Where> {
    use CommandId as C;
    if matches!(
        id,
        C::NewMail | C::SystemTheme | C::LightTheme | C::DarkTheme
    ) {
        return Some(Where::Anywhere);
    }
    // These choose no message and no folder themselves.
    let main = matches!(
        id,
        C::About
            | C::OpenSettings
            | C::AutomaticReplies
            | C::ImportExport
            | C::OpenSharedCalendar
            | C::NewVersion
            | C::AddAccount
            | C::Search
            | C::ShowMail
            | C::ShowCalendar
            | C::ShowContacts
            | C::GoToInbox
            | C::GoToFolder
            | C::CommandPalette
            | C::Shortcuts
            | C::SyncNow
            | C::NewEvent
            | C::NewContact
    );
    match front {
        Front::Main => Some(Where::Here),
        Front::Message if in_message_window(id) => Some(Where::Here),
        Front::Message | Front::Writing | Front::Nothing if main => Some(Where::Main),
        Front::Message | Front::Writing | Front::Nothing | Front::Busy => None,
    }
}

/// What the bar depends on beside what the commands do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // each is a fact of its own
pub(crate) struct Around {
    pub(crate) front: Front,
    /// A field or a text that is written has it.
    pub(crate) writing: bool,
    /// The text of a mail has it, which has formatting.
    pub(crate) formatted: bool,
    pub(crate) folders_shown: bool,
    pub(crate) reading_shown: bool,
    pub(crate) theme: ThemePreference,
}

/// A command under the name it has in the bar; none that isn't built.
fn ours(id: CommandId, title: &str, acting: &Acting, front: Front) -> Option<Entry> {
    // F2 is the folder pane's own: a key of the bar works everywhere, and this one can mean another thing elsewhere.
    let keys = if id == CommandId::RenameFolder {
        ""
    } else {
        command(id).shown_keys()
    };
    offered().any(|one| one.id == id).then(|| {
        Entry::Item(Item {
            title: title.to_owned(),
            keys,
            enabled: can(id, acting, front),
            checked: false,
            does: Does::Command(id.id()),
        })
    })
}

/// Whether the command can be done now.
fn can(id: CommandId, acting: &Acting, front: Front) -> bool {
    match place(id, front) {
        Some(Where::Here) => ready(id, acting),
        // Whatever the window in front has.
        Some(Where::Main | Where::Anywhere) => {
            acting.offered(id) && availability(id, &acting.situation()).is_ok()
        }
        None => false,
    }
}

/// The groups with lines between them.
fn grouped(groups: impl IntoIterator<Item = Vec<Option<Entry>>>) -> Vec<Entry> {
    let mut entries = Vec::new();
    for group in groups {
        let mut group = group.into_iter().flatten().peekable();
        if group.peek().is_some() && !entries.is_empty() {
            entries.push(Entry::Separator);
        }
        entries.extend(group);
    }
    entries
}

fn plain(title: &str, entries: Vec<Entry>) -> Menu {
    Menu {
        title: title.to_owned(),
        role: Role::Plain,
        entries,
    }
}

/// The bar as it is now.
#[allow(clippy::too_many_lines)] // the table of DESIGN §3.46, line by line
pub(crate) fn menus(acting: &Acting, around: Around) -> Vec<Menu> {
    use CommandId as C;
    let now = acting.situation();
    let ours = |id, title: &str| ours(id, title, acting, around.front);
    let system = |which, title: &str| Some(Entry::System(which, title.to_owned()));
    let item = |title: &str, keys, enabled, does| {
        Some(Entry::Item(Item {
            title: title.to_owned(),
            keys,
            enabled,
            checked: false,
            does,
        }))
    };
    let press = |title: &str, keys, enabled| item(title, keys, enabled, Does::Press);
    let window = around.front != Front::Nothing;
    let writing = window && around.writing;
    let formatted = window && around.formatted;
    let about = |title: &str, name| item(title, "", true, Does::Command(name));
    let favourite = now.folder.as_ref().is_some_and(|folder| folder.favourite);
    let theme = |title: &str, theme, id: CommandId| {
        Entry::Item(Item {
            title: title.to_owned(),
            keys: "",
            enabled: true,
            checked: around.theme == theme,
            does: Does::Command(id.id()),
        })
    };
    // Text that is written has its own steps back.
    let undo = if writing {
        press("Undo", "Ctrl+Z", true)
    } else {
        ours(C::Undo, "Undo")
    };
    let folders = if around.folders_shown {
        "Hide Folder List"
    } else {
        "Show Folder List"
    };
    let reading = if around.reading_shown {
        "Hide Reading Pane"
    } else {
        "Show Reading Pane"
    };
    let empty = match &now.folder {
        Some(folder) if asks_to_empty(folder) => format!("Empty {}…", folder.name.as_str()),
        _ => "Empty Folder".to_owned(),
    };
    let (junk, junk_id) = if ready(C::NotJunk, acting) {
        ("Not Junk", C::NotJunk)
    } else {
        ("Mark as Junk", C::Junk)
    };
    let (other, other_id) = if ready(C::MoveToFocused, acting) {
        ("Move to Focused", C::MoveToFocused)
    } else {
        ("Move to Other", C::MoveToOther)
    };
    vec![
        plain(
            my_mail_core::APP_NAME,
            grouped([
                vec![ours(C::About, "About my-mail")],
                vec![
                    ours(C::OpenSettings, "Settings…"),
                    ours(C::AutomaticReplies, "Automatic Replies…"),
                ],
                vec![ours(C::NewVersion, "Check for a New Version…")],
                vec![ours(C::AddAccount, "Add an Account…")],
                vec![system(System::Services, "Services")],
                vec![
                    system(System::Hide, "Hide my-mail"),
                    system(System::HideOthers, "Hide Others"),
                    system(System::ShowAll, "Show All"),
                ],
                vec![system(System::Quit, "Quit my-mail")],
            ]),
        ),
        plain(
            "File",
            grouped([
                vec![
                    ours(C::NewMail, "New Mail"),
                    ours(C::NewEvent, "New Event"),
                    ours(C::NewContact, "New Contact"),
                    ours(C::NewFolder, "New Folder…"),
                ],
                vec![
                    ours(C::OpenWindow, "Open in Its Own Window"),
                    system(System::Close, "Close"),
                ],
                vec![
                    ours(C::SaveAs, "Save Message as File…"),
                    ours(C::ImportExport, "Import and Export…"),
                ],
            ]),
        ),
        plain(
            "Edit",
            grouped([
                vec![undo, press("Redo", "Ctrl+Shift+Z", writing)],
                vec![
                    press("Cut", "Ctrl+X", writing),
                    press("Copy", "Ctrl+C", window),
                    press("Paste", "Ctrl+V", writing),
                    press("Paste Without Formatting", "Ctrl+Alt+Shift+V", formatted),
                    press("Select All", "Ctrl+A", window),
                ],
                vec![ours(C::Search, "Search")],
            ]),
        ),
        plain(
            "Format",
            grouped([
                vec![
                    press("Bold", "Ctrl+B", formatted),
                    press("Italic", "Ctrl+I", formatted),
                    press("Underline", "Ctrl+U", formatted),
                ],
                vec![
                    press("Bulleted List", "Ctrl+Shift+8", formatted),
                    press("Numbered List", "Ctrl+Shift+7", formatted),
                    press("Quote", "Ctrl+Shift+9", formatted),
                ],
                vec![
                    press("Link…", "Ctrl+K", formatted),
                    press("Clear Formatting", "Ctrl+\\", formatted),
                ],
            ]),
        ),
        plain(
            "View",
            grouped([
                vec![
                    ours(C::ToggleFolders, folders),
                    ours(C::ToggleReadingPane, reading),
                ],
                vec![
                    ours(C::ZoomIn, "Zoom In"),
                    ours(C::ZoomOut, "Zoom Out"),
                    ours(C::ZoomReset, "Actual Size"),
                ],
                vec![Some(Entry::Menu(plain(
                    "Theme",
                    vec![
                        theme("System", ThemePreference::System, C::SystemTheme),
                        theme("Light", ThemePreference::Light, C::LightTheme),
                        theme("Dark", ThemePreference::Dark, C::DarkTheme),
                    ],
                )))],
                vec![system(System::FullScreen, "Enter Full Screen")],
            ]),
        ),
        plain(
            "Go",
            grouped([
                vec![
                    ours(C::ShowMail, "Mail"),
                    ours(C::ShowCalendar, "Calendar"),
                    ours(C::ShowContacts, "Contacts"),
                ],
                vec![
                    ours(C::GoToInbox, "Inbox"),
                    ours(C::GoToFolder, "Folder…"),
                    ours(C::NextTab, "Focused or Other"),
                ],
                vec![
                    ours(C::NextMessage, "Next Message"),
                    ours(C::PreviousMessage, "Previous Message"),
                ],
                vec![ours(C::CommandPalette, "Command Palette…")],
            ]),
        ),
        plain(
            "Folder",
            grouped([
                vec![ours(C::SyncNow, "Sync Now")],
                vec![
                    ours(C::NewFolderInside, "New Folder Inside…"),
                    ours(C::RenameFolder, "Rename…"),
                    ours(C::DeleteFolder, "Delete Folder"),
                ],
                vec![
                    ours(C::MarkAllRead, "Mark All as Read"),
                    ours(C::EmptyFolder, &empty),
                ],
                vec![if favourite {
                    ours(C::RemoveFavourite, "Remove from Favourites")
                } else {
                    ours(C::AddFavourite, "Add to Favourites")
                }],
            ]),
        ),
        plain(
            "Message",
            grouped([
                vec![
                    ours(C::Reply, "Reply"),
                    ours(C::ReplyAll, "Reply All"),
                    ours(C::Forward, "Forward"),
                ],
                vec![
                    ours(C::Archive, "Archive"),
                    ours(C::Delete, "Delete"),
                    ours(C::Move, "Move to…"),
                    ours(C::Snooze, "Snooze…"),
                ],
                vec![
                    ours(C::MarkRead, "Mark as Read"),
                    ours(C::MarkUnread, "Mark as Unread"),
                    ours(C::ToggleFlag, "Flag or Clear Flag"),
                    ours(C::FlagDate, "Flag with a Date…"),
                    ours(C::Categories, "Categories…"),
                ],
                vec![
                    ours(other_id, other),
                    ours(junk_id, junk),
                    ours(C::BlockPictures, "Block Pictures from Sender"),
                ],
                vec![ours(C::ViewSource, "View Source")],
            ]),
        ),
        Menu {
            title: "Window".to_owned(),
            role: Role::Window,
            entries: grouped([
                vec![
                    system(System::Minimise, "Minimise"),
                    system(System::Zoom, "Zoom"),
                ],
                vec![system(System::AllToFront, "Bring All to Front")],
            ]),
        },
        Menu {
            title: "Help".to_owned(),
            role: Role::Help,
            entries: grouped([vec![
                ours(C::Shortcuts, "Keyboard Shortcuts"),
                about("Source Code", SOURCE_CODE),
                about("Report a Problem", REPORT),
            ]]),
        },
    ]
}

/// The lines of the Dock's menu, under the open windows.
pub(crate) fn dock() -> Vec<Item> {
    [
        (CommandId::NewMail, "New Mail"),
        (CommandId::Search, "Search"),
    ]
    .map(|(id, title)| Item {
        title: title.to_owned(),
        keys: "",
        enabled: true,
        checked: false,
        does: Does::Command(id.id()),
    })
    .into()
}

#[cfg(test)]
mod tests {
    use my_mail_core::SelectionFacts;
    use my_mail_core::commands::{COMMANDS, Keyboard, signs};

    use super::super::acting::Choice;
    use super::*;

    const AROUND: Around = Around {
        front: Front::Main,
        writing: false,
        formatted: false,
        folders_shown: true,
        reading_shown: true,
        theme: ThemePreference::Dark,
    };

    fn items(menus: &[Menu]) -> impl Iterator<Item = (&str, &Item)> {
        menus.iter().flat_map(|menu| {
            menu.entries.iter().filter_map(|entry| match entry {
                Entry::Item(item) => Some((menu.title.as_str(), item)),
                _ => None,
            })
        })
    }

    fn enabled(menus: &[Menu], title: &str) -> bool {
        let (_, item) = items(menus).find(|(_, item)| item.title == title).unwrap();
        item.enabled
    }

    /// The menus of the table in DESIGN §3.46, each with its line there.
    fn designed() -> Vec<(String, String)> {
        let design = include_str!("../../../docs/DESIGN.md");
        let start = design.find("### 3.46").unwrap();
        design[start..]
            .lines()
            .skip_while(|line| !line.trim_start().starts_with("| my-mail |"))
            .take_while(|line| line.trim_start().starts_with('|'))
            .map(|line| {
                let mut cells = line.trim().trim_matches('|').split(" | ");
                let menu = cells.next().unwrap().trim();
                let menu = menu.split(" (").next().unwrap();
                (menu.to_owned(), cells.next().unwrap().trim().to_owned())
            })
            .collect()
    }

    /// Every line is in the design's table, in its menu, with its keys as a Mac writes them.
    #[test]
    fn the_bar_is_the_designs() {
        let bar = menus(&Acting::default(), AROUND);
        let designed = designed();
        let names = |menus: Vec<&String>| menus.into_iter().cloned().collect::<Vec<_>>();
        assert_eq!(
            names(bar.iter().map(|menu| &menu.title).collect()),
            names(designed.iter().map(|(menu, _)| menu).collect())
        );
        for (menu, line) in &designed {
            for (_, item) in items(&bar).filter(|(of, _)| of == menu) {
                let keys = match item.does {
                    Does::Press | Does::Command("rename-folder") => item.keys,
                    Does::Command(name) => COMMANDS
                        .iter()
                        .find(|command| command.id.id() == name)
                        .and_then(|command| command.keys_on(Keyboard::Mac).first().copied())
                        .unwrap_or_default(),
                };
                let wanted = if item.title.starts_with("Undo") {
                    format!("Undo … {}", signs(keys))
                } else if item.title.starts_with("Empty") {
                    "Empty Inbox…".to_owned()
                } else {
                    format!("{} {}", item.title, signs(keys)).trim().to_owned()
                };
                assert!(line.contains(&wanted), "{menu}: {wanted:?} in {line:?}");
            }
        }
    }

    #[test]
    fn the_bar_always_has_the_same_lines() {
        let kinds = |menus: &[Menu]| -> Vec<usize> {
            menus.iter().map(|menu| menu.entries.len()).collect()
        };
        let nothing = Acting::default();
        let first = kinds(&menus(&nothing, AROUND));
        let mut chosen = Acting::default();
        chosen.choose(Choice {
            known: SelectionFacts {
                messages: 2,
                ..SelectionFacts::default()
            },
            ..Choice::default()
        });
        let other = Around {
            front: Front::Nothing,
            writing: true,
            formatted: true,
            folders_shown: false,
            reading_shown: false,
            theme: ThemePreference::System,
        };
        for acting in [&nothing, &chosen] {
            for around in [AROUND, other] {
                assert_eq!(kinds(&menus(acting, around)), first);
            }
        }
    }

    #[test]
    fn what_cannot_be_done_is_dimmed() {
        let nothing = Acting::default();
        let reading = menus(&nothing, AROUND);
        for (title, can) in [
            ("New Mail", true),
            ("Archive", false),
            ("Bold", false),
            ("Paste", false),
            ("Copy", true),
            ("Report a Problem", true),
        ] {
            assert_eq!(enabled(&reading, title), can, "{title}");
        }
        let text = Around {
            writing: true,
            formatted: true,
            ..AROUND
        };
        let writing = menus(&nothing, text);
        for title in ["Bold", "Paste", "Paste Without Formatting", "Undo", "Redo"] {
            assert!(enabled(&writing, title), "{title}");
        }
        // In a field there is nothing to format, and without a window nothing to write in.
        let field = menus(
            &nothing,
            Around {
                writing: true,
                ..AROUND
            },
        );
        assert!(enabled(&field, "Cut") && !enabled(&field, "Bold"));
        let none = menus(
            &nothing,
            Around {
                front: Front::Nothing,
                ..text
            },
        );
        assert!(!enabled(&none, "Cut") && !enabled(&none, "Copy") && enabled(&none, "New Mail"));
    }

    #[test]
    fn a_command_is_done_where_it_belongs() {
        use CommandId as C;
        use Where::{Anywhere, Here, Main};
        let fronts = [
            Front::Main,
            Front::Busy,
            Front::Message,
            Front::Writing,
            Front::Nothing,
        ];
        for (id, places) in [
            (C::NewMail, [Some(Anywhere); 5]),
            (
                C::OpenSettings,
                [Some(Here), None, Some(Main), Some(Main), Some(Main)],
            ),
            (
                C::CommandPalette,
                [Some(Here), None, Some(Here), Some(Main), Some(Main)],
            ),
            (C::Archive, [Some(Here), None, Some(Here), None, None]),
            (C::RenameFolder, [Some(Here), None, None, None, None]),
        ] {
            assert_eq!(fronts.map(|front| place(id, front)), places, "{id:?}");
        }
        // A window of a message has no settings, and they still open.
        let mut acting = Acting::default();
        acting.in_window = true;
        let bar = menus(
            &acting,
            Around {
                front: Front::Message,
                ..AROUND
            },
        );
        assert!(enabled(&bar, "Settings…") && !enabled(&bar, "New Folder…"));
    }

    #[test]
    fn what_is_shown_can_be_hidden_and_the_theme_has_its_tick() {
        let title = |around, menu: usize| match &menus(&Acting::default(), around)[menu].entries[0]
        {
            Entry::Item(item) => item.title.clone(),
            entry => panic!("{entry:?}"),
        };
        assert_eq!(title(AROUND, 4), "Hide Folder List");
        assert_eq!(
            title(
                Around {
                    folders_shown: false,
                    ..AROUND
                },
                4
            ),
            "Show Folder List"
        );
        let bar = menus(&Acting::default(), AROUND);
        let themes = bar[4].entries.iter().find_map(|entry| match entry {
            Entry::Menu(menu) => Some(menu),
            _ => None,
        });
        let ticks: Vec<bool> = items(std::slice::from_ref(themes.unwrap()))
            .map(|(_, item)| item.checked)
            .collect();
        assert_eq!(ticks, [false, false, true]);
    }

    #[test]
    fn the_docks_menu_has_what_starts_something() {
        let names: Vec<_> = dock().into_iter().map(|item| item.does).collect();
        assert_eq!(names, [Does::Command("new-mail"), Does::Command("search")]);
    }
}
