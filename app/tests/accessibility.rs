//! What a screen reader gets from the running app, read from its AT-SPI tree on a desk of its own
//! ([`desk`]): nothing that can be used is without a name, rows hold no hidden words, a switch that is on
//! says so, and the keyboard is where the open dialog is.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr
)]

mod desk;

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use desk::pointer::Eyes;
use desk::{App, Desk, PATIENCE, first_sign_in, keysym};
use serde_json::json;
use zbus::OwnedObjectPath;
use zbus::proxy::CacheProperties;

const F10: u32 = 0xffc7;

/// AT-SPI's numbers for states, as bits of the first word.
const CHECKED: u32 = 1 << 4;
const EXPANDABLE: u32 = 1 << 9;
const EXPANDED: u32 = 1 << 10;
const FOCUSABLE: u32 = 1 << 11;
const SHOWING: u32 = 1 << 25;

/// What a person uses, or what opens above the rest: it needs a name whatever its states are.
const NAMED: [&str; 17] = [
    "button",
    "push button",
    "push button menu",
    "toggle button",
    "check box",
    "radio button",
    "switch",
    "link",
    "text",
    "spin button",
    "page tab",
    "list item",
    "table cell",
    "tree item",
    "menu item",
    "dialog",
    "popup menu",
];

/// The rows a screen reader puts together from everything inside them, hidden or not (Orca does so in a
/// tree). Qt says "tree item", AT-SPI "table cell".
const ROWS: [&str; 2] = ["table cell", "tree item"];

#[derive(Debug, Clone)]
struct Seen {
    role: String,
    name: String,
    description: String,
    states: u32,
    /// The roles and names of what it is inside of, from the window down.
    inside: Vec<(String, String)>,
}

impl Seen {
    fn is(&self, state: u32) -> bool {
        self.states & state != 0
    }

    fn place(&self) -> String {
        let mut place: Vec<String> = self
            .inside
            .iter()
            .filter(|(_, name)| !name.is_empty())
            .map(|(role, name)| format!("{role} {name:?}"))
            .collect();
        place.push(format!("{} {:?}", self.role, self.name));
        place.join(" > ")
    }
}

type Object = (String, OwnedObjectPath);

struct Reader {
    eyes: Eyes,
    connection: zbus::Connection,
}

impl Reader {
    async fn proxy(&self, object: &Object) -> zbus::Proxy<'static> {
        zbus::proxy::Builder::new(&self.connection)
            .destination(object.0.clone())
            .path(object.1.clone())
            .interface("org.a11y.atspi.Accessible")
            .cache_properties(CacheProperties::No)
            .build()
            .await
            .unwrap()
    }

    /// The whole tree, hidden objects too; what is below a hidden one is only read inside a row.
    async fn walk(&self) -> Vec<Seen> {
        let root = OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root").unwrap();
        let mut left = vec![(
            ("org.a11y.atspi.Registry".to_owned(), root),
            Vec::<(String, String)>::new(),
        )];
        let mut seen = Vec::new();
        while let Some((object, inside)) = left.pop() {
            let it = self.proxy(&object).await;
            let role: String = it.call("GetRoleName", &()).await.unwrap_or_default();
            let states: Vec<u32> = it.call("GetState", &()).await.unwrap_or_default();
            let name: String = it.get_property("Name").await.unwrap_or_default();
            let description: String = it.get_property("Description").await.unwrap_or_default();
            let is_screen = !matches!(&*role, "desktop frame" | "application");
            let states = states.first().copied().unwrap_or_default();
            let in_row = inside.iter().any(|(role, _)| ROWS.contains(&&**role));
            let mut below = inside.clone();
            if is_screen {
                below.push((role.clone(), name.clone()));
                seen.push(Seen {
                    role,
                    name,
                    description,
                    states,
                    inside,
                });
                if states & SHOWING == 0 && !in_row {
                    continue;
                }
            }
            let children: Vec<Object> = it.call("GetChildren", &()).await.unwrap_or_default();
            left.extend(
                children
                    .into_iter()
                    .rev()
                    .map(|child| (child, below.clone())),
            );
        }
        seen
    }

    /// The tree once it holds what `is` looks for, or what there was when patience ran out.
    fn tree(&self, desk: &Desk, is: impl Fn(&Seen) -> bool) -> (bool, Vec<Seen>) {
        let deadline = Instant::now() + PATIENCE;
        loop {
            let seen = desk.runtime.block_on(self.walk());
            let found = seen.iter().any(&is);
            if found || Instant::now() > deadline {
                return (found, seen);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// The tree once something with this name shows.
    fn with(&self, desk: &Desk, name: &str) -> Vec<Seen> {
        let (found, seen) = self.tree(desk, |one| one.name == name && one.is(SHOWING));
        assert!(found, "no {name:?} among {seen:#?}");
        seen
    }
}

/// A desk with one message, the app signed in on it, and what reads its tree. `None` where a desk
/// or AT-SPI cannot be had.
fn begin() -> Option<(Desk, Reader, App)> {
    let mut desk = Desk::new()?;
    let Some(eyes) = Eyes::open(&mut desk) else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must have at-spi2-core for this test"
        );
        eprintln!("skipped: at-spi2-core is not installed");
        return None;
    };
    {
        let mut mailbox = desk.graph.mailbox();
        mailbox.add_message("html", "f-inbox", 1_000_000);
        let message = mailbox.messages.get_mut("html").unwrap();
        message.read = true;
        message.properties.insert(
            "body".to_owned(),
            json!({"contentType": "html", "content": "<p>The harvest is in.</p>"}),
        );
    }
    let connection = desk.connection();
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    let reader = Reader { eyes, connection };
    Some((desk, reader, app))
}

const fn key(character: u8) -> u32 {
    character as u32
}

#[test]
fn everything_that_can_be_used_has_a_name() {
    let Some((desk, reader, mut app)) = begin() else {
        return;
    };
    let mut nameless = BTreeSet::new();
    let mut check = |screen: &str, tree: Vec<Seen>| {
        for one in tree {
            let used = one.is(FOCUSABLE) || NAMED.contains(&&*one.role);
            // A window's content and a scroll area can be focused and are named by what they hold.
            let holds = matches!(&*one.role, "filler" | "panel" | "scroll pane" | "label");
            // The page of a message is named by the document around it, "Subject …".
            let named_around = one.role == "web document"
                && one
                    .inside
                    .iter()
                    .rev()
                    .find(|(_, name)| !name.is_empty())
                    .is_some_and(|(role, _)| role == "document");
            if one.is(SHOWING) && one.name.is_empty() && used && !holds && !named_around {
                nameless.insert(format!("{screen}: {}", one.place()));
            }
        }
    };
    check("main screen", reader.with(&desk, "Folders"));
    let popups: [(&str, &[u32], &str); 7] = [
        ("menu of a message", &[keysym::MENU], "Reply all"),
        (
            "folder picker",
            &[keysym::CONTROL, keysym::SHIFT, key(b'v')],
            "Find a folder",
        ),
        (
            "snooze picker",
            &[keysym::CONTROL, key(b'h')],
            "Choose a date and time…",
        ),
        (
            "palette",
            &[keysym::CONTROL, key(b'k')],
            "Type a command or a folder…",
        ),
        ("main menu", &[F10], "Automatic replies…"),
        (
            "shortcuts",
            &[keysym::SHIFT, key(b'/')],
            "Keyboard shortcuts",
        ),
        (
            "Settings",
            &[keysym::CONTROL, key(b',')],
            "Settings sections",
        ),
    ];
    for (screen, keys, name) in popups {
        app.press(&[keysym::HOME]);
        app.press(keys);
        // "Reply all" is in the toolbar too: the menu is there with its own role.
        let (found, tree) = reader.tree(&desk, |one| {
            one.is(SHOWING)
                && one.name == name
                && (screen != "menu of a message" || one.role == "menu item")
        });
        assert!(found, "{screen} never showed {name:?}: {tree:#?}");
        check(screen, tree);
        if screen == "Settings" {
            for page in [
                "Appearance",
                "Mail",
                "Rules",
                "Calendar",
                "Writing",
                "Encryption",
                "Automatic replies",
                "Notifications",
                "Import and export",
                "Keyboard",
                "About",
            ] {
                app.press(&[keysym::DOWN]);
                let (found, tree) = reader.tree(&desk, |one| {
                    one.is(SHOWING) && one.role == "heading" && one.name == page
                });
                assert!(found, "Settings never showed {page}: {tree:#?}");
                check(page, tree);
            }
        }
        app.drain();
        app.press(&[keysym::ESCAPE]);
        app.focus("messageList");
    }
    app.press(&[keysym::CONTROL, key(b'2')]);
    check("agenda", reader.with(&desk, "Agenda"));
    app.press(&[keysym::CONTROL, key(b'1')]);
    app.focus("messageList");
    app.press(&[keysym::CONTROL, key(b'n')]);
    check("writing window", reader.with(&desk, "Formatting"));
    assert!(
        nameless.is_empty(),
        "without a name:\n{}",
        nameless.into_iter().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn rows_hold_no_hidden_words() {
    let Some((desk, reader, _app)) = begin() else {
        return;
    };
    let hidden: BTreeSet<String> = reader
        .with(&desk, "Folders")
        .iter()
        .filter(|one| {
            let row = one
                .inside
                .iter()
                .position(|(role, _)| ROWS.contains(&&**role));
            row.is_some() && !one.is(SHOWING) && !one.name.is_empty()
        })
        .map(Seen::place)
        .collect();
    assert!(hidden.is_empty(), "hidden words in rows: {hidden:#?}");
}

/// Of a list only the rows on screen exist, so a row says itself which it is and of how many.
#[test]
fn rows_say_their_place_and_whether_they_are_open() {
    let Some((desk, reader, mut app)) = begin() else {
        return;
    };
    let tree = reader.with(&desk, "Messages");
    let row = tree
        .iter()
        .find(|one| one.role == "list item")
        .unwrap_or_else(|| panic!("no message among {tree:#?}"));
    assert!(row.description.starts_with("1 of 4. "), "{row:?}");
    assert!(!row.is(EXPANDABLE), "one message alone: {row:?}");
    let account = |one: &Seen, open: bool| {
        ROWS.contains(&&*one.role) && one.is(EXPANDABLE) && one.is(EXPANDED) == open
    };
    let (open, tree) = reader.tree(&desk, |one| account(one, true));
    assert!(open, "the account is open: {tree:#?}");
    app.press(&[keysym::SHIFT, keysym::F6]);
    app.focus("folderTree");
    app.press(&[keysym::HOME]);
    // Past the favourites, to the account.
    for _ in 0..10 {
        app.press(&[keysym::DOWN]);
        app.press(&[keysym::LEFT]);
    }
    let (closed, tree) = reader.tree(&desk, |one| account(one, false));
    assert!(closed, "and says when it is closed: {tree:#?}");
    app.assert_no_problems();
}

#[test]
fn a_switch_that_is_on_says_so() {
    let Some((desk, reader, mut app)) = begin() else {
        return;
    };
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::DOWN]);
    let tree = reader.with(&desk, "Show as conversations");
    let switch = tree
        .iter()
        .find(|one| one.role == "switch" && one.name == "Show as conversations")
        .unwrap_or_else(|| panic!("no switch among {tree:#?}"));
    assert!(
        switch.is(CHECKED),
        "it is on, and says it is off: {switch:?}"
    );
}

/// Opened from Settings, the sign-in card and a menu give the keyboard back to Settings, not to the
/// window behind it, whichever key ends them: the keys go on there, and close it.
#[test]
fn settings_keeps_the_keyboard() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    // What opens it, how far down its page is, what has the keyboard inside, and what ends it.
    let ways: [(&str, usize, &str, &[u32]); 3] = [
        ("addAccount", 0, "item=fieldInput ", &[keysym::ESCAPE]),
        ("markRead", 2, "kind=MenuItem", &[keysym::ESCAPE]),
        (
            "markRead",
            2,
            "kind=MenuItem",
            &[keysym::DOWN, keysym::RETURN],
        ),
    ];
    for (opener, down, inside, ending) in ways {
        app.press(&[keysym::CONTROL, key(b',')]);
        app.focus("settingsNavigation");
        app.press(&[keysym::HOME]);
        for _ in 0..down {
            app.press(&[keysym::DOWN]);
        }
        tab_to(&mut app, opener);
        app.press(&[keysym::RETURN]);
        // The frame of the dialog or the menu has it for a moment first; the keys below are for what is inside.
        app.expect_all(&["focus moved", inside]);
        for one in ending {
            app.press(&[*one]);
        }
        // Straight there, at most over other lines of the menu, and nothing takes it away when the fade is
        // over: never to the window or what is behind Settings.
        std::thread::sleep(Duration::from_millis(600));
        let moved: Vec<String> = app
            .drain()
            .into_iter()
            .filter(|line| line.contains("focus moved") && !line.contains("kind=MenuItem"))
            .collect();
        let back = format!("item={opener} ");
        assert!(
            moved.len() == 1 && moved[0].contains(&back),
            "after {opener}: {moved:#?}"
        );
        app.press(&[keysym::ESCAPE]);
        app.focus("messageList");
    }
    app.assert_no_problems();
    app.quit();
}

/// A press beside an open menu ends it, and the keyboard is back where it was: a screen reader hears nothing
/// of the window behind, neither in Settings nor in the main window.
#[test]
fn a_press_outside_gives_the_keyboard_straight_back() {
    let Some((desk, reader, mut app)) = begin() else {
        return;
    };
    app.press(&[keysym::HOME]);
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    app.press(&[keysym::DOWN]);
    app.press(&[keysym::DOWN]);
    tab_to(&mut app, "markRead");
    let (x, y) = reader.eyes.place(&desk, "Close");
    for _ in 0..3 {
        app.press(&[keysym::RETURN]);
        reader.eyes.hears("focus: menu item");
        std::thread::sleep(Duration::from_millis(400));
        app.drain();
        // The title bar of the dialog: nothing there takes the keyboard.
        app.keys.as_ref().unwrap().click((x - 150, y));
        std::thread::sleep(Duration::from_millis(600));
        let moved: Vec<String> = app
            .drain()
            .into_iter()
            .filter(|line| line.contains("focus moved"))
            .collect();
        assert!(
            moved.len() == 1 && moved[0].contains("item=markRead "),
            "{moved:#?}"
        );
        let heard = reader.eyes.heard();
        assert!(
            heard
                .iter()
                .filter(|said| said.starts_with("focus: "))
                .all(|said| said.contains("Mark as read")),
            "{heard:#?}"
        );
    }
    app.press(&[keysym::ESCAPE]);
    app.focus("messageList");
    app.assert_no_problems();
    app.quit();
}

/// Tab until the keyboard is on `item`.
fn tab_to(app: &mut App, item: &str) {
    for _ in 0..40 {
        app.press(&[keysym::TAB]);
        let moved = app.expect("focus moved item=");
        if moved.contains(&format!("item={item} ")) {
            return;
        }
    }
    panic!("Tab never reaches {item}");
}
