//! What only a Mac has (DESIGN §3.46), on its real desktop: asked of the system by its interface for screen readers, which also has
//! the menu bar and the Dock.
#![allow(unsafe_code)] // Apple has no other way.

use std::ffi::c_void;
use std::fmt::Write as _;
use std::process::Command;
use std::ptr::NonNull;

use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFBoolean, CFNumber, CFRetained, CFString, CGPoint, CGSize};

use super::hands::{attribute, inside, press, text};
use super::{Findings, Stage, comes_true};
use crate::Desktop as _;

type Element = CFRetained<AXUIElement>;

pub(super) fn look(stage: &Stage, row: &str, found: &mut Findings) {
    stage.hands.come_to_the_front();
    names_and_roles(stage, row, found);
    menu_bar(stage, found);
    title_area(stage, found);
    window_buttons(stage, found);
    icon_and_windows(stage, found);
}

/// Closing the window doesn't end it here.
pub(super) fn leave(stage: &Stage) {
    let quit = line(stage, "my-mail", "Quit my-mail").expect("the menu bar has Quit my-mail");
    assert!(press(&quit.element), "Quit my-mail can't be chosen");
}

/// An element that is another one's attribute.
fn part(of: &AXUIElement, name: &str) -> Option<Element> {
    attribute(of, name)?.downcast::<AXUIElement>().ok()
}

fn is(of: &AXUIElement, name: &str) -> bool {
    attribute(of, name)
        .and_then(|value| value.downcast::<CFBoolean>().ok())
        .is_some_and(|value| value.as_bool())
}

#[derive(Debug, Clone, Copy)]
struct Place {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

/// Where an element is on the screen.
fn place(of: &AXUIElement) -> Option<Place> {
    let (mut corner, mut size) = (CGPoint::default(), CGSize::default());
    let read = |name, kind, into: *mut c_void| {
        let value = attribute(of, name)?.downcast::<AXValue>().ok()?;
        // SAFETY: `into` is a place for what `kind` says, and the call refuses a value of another kind.
        unsafe { value.value(kind, NonNull::new(into)?) }.then_some(())
    };
    read("AXPosition", AXValueType::CGPoint, (&raw mut corner).cast())?;
    read("AXSize", AXValueType::CGSize, (&raw mut size).cast())?;
    Some(Place {
        x: corner.x,
        y: corner.y,
        width: size.width,
        height: size.height,
    })
}

struct Line {
    title: String,
    /// The key, and Apple's number for the modifiers: 0 is ⌘ alone.
    key: String,
    modifiers: Option<i32>,
    enabled: bool,
    element: Element,
}

/// The menus with their lines, as they are now.
fn menus(stage: &Stage) -> Vec<(String, Vec<Line>)> {
    let Some(bar) = part(&stage.hands.app, "AXMenuBar") else {
        return Vec::new();
    };
    let lines = |menu: &AXUIElement| {
        let lists = inside(menu, "AXChildren");
        let all = lists.iter().flat_map(|list| inside(list, "AXChildren"));
        all.map(|element| Line {
            title: text(&element, "AXTitle"),
            key: text(&element, "AXMenuItemCmdChar"),
            modifiers: attribute(&element, "AXMenuItemCmdModifiers")
                .and_then(|value| value.downcast::<CFNumber>().ok())
                .and_then(|value| value.as_i32()),
            enabled: is(&element, "AXEnabled"),
            element,
        })
        .collect()
    };
    inside(&bar, "AXChildren")
        .iter()
        .map(|menu| (text(menu, "AXTitle"), lines(menu)))
        .collect()
}

fn line(stage: &Stage, menu: &str, title: &str) -> Option<Line> {
    let menus = menus(stage);
    let (_, lines) = menus.into_iter().find(|(name, _)| name == menu)?;
    lines.into_iter().find(|line| line.title == title)
}

fn menu_bar(stage: &Stage, found: &mut Findings) {
    let menus = menus(stage);
    let mut table = String::new();
    for (menu, lines) in &menus {
        for line in lines {
            let Line {
                title,
                key,
                modifiers,
                enabled,
                ..
            } = line;
            let _ = writeln!(
                table,
                "{menu} > {title:?} key={key:?} modifiers={modifiers:?} enabled={enabled}"
            );
        }
    }
    std::fs::write(stage.folder.join("menu-bar.txt"), table).unwrap();
    let titles: Vec<&str> = menus.iter().map(|(title, _)| title.as_str()).collect();
    found.check(
        titles.get(1..)
            == Some(&[
                "my-mail", "File", "Edit", "Format", "View", "Go", "Folder", "Message", "Window",
                "Help",
            ]),
        format!("the menu bar has {titles:?}"),
    );
    // Apple's numbers: 0 is ⌘, 1 more is ⇧, 2 ⌥, 4 ⌃, 8 no ⌘.
    for (menu, title, key, modifiers, enabled) in [
        ("my-mail", "Settings…", ",", 0, true),
        ("my-mail", "Quit my-mail", "Q", 0, true),
        ("File", "New Mail", "N", 0, true),
        ("Edit", "Search", "F", 2, true),
        ("Format", "Bold", "B", 0, false),
        ("View", "Hide Reading Pane", "B", 1, true),
        ("Message", "Reply", "R", 0, true),
        ("Message", "Archive", "E", 12, true),
        ("Window", "Minimise", "M", 0, true),
    ] {
        let there = line(stage, menu, title);
        let now = there.map(|line| (line.key, line.modifiers, line.enabled));
        found.check(
            now == Some((key.to_owned(), Some(modifiers), enabled)),
            format!("{menu} > {title}: {now:?}, it should be ({key:?}, {modifiers}, {enabled})"),
        );
    }
    // A line does what it says, and says then what it does next.
    for (now, next) in [
        ("Hide Reading Pane", "Show Reading Pane"),
        ("Show Reading Pane", "Hide Reading Pane"),
    ] {
        let was_chosen = line(stage, "View", now).is_some_and(|line| press(&line.element));
        let is_next = comes_true(|| line(stage, "View", next).is_some());
        found.check(
            was_chosen && is_next,
            format!("View > {now} is chosen, then it is {next}"),
        );
    }
}

/// Nothing of the system's is drawn over our title area: beside the folder button, the ground is the same as below the system's
/// title bar, which ends at 32 at the latest.
fn title_area(stage: &Stage, found: &mut Findings) {
    let (Some(window), Some(button)) = (
        window(stage).and_then(|window| place(&window)),
        folder_button(stage),
    ) else {
        found.check(false, "there is a window with a folder button");
        return;
    };
    let picture = stage.folder.join("title-area.bmp");
    let part = format!(
        "{},{},8,42",
        button.x + button.width + 8.0,
        window.y.round()
    );
    let taken = Command::new("/usr/sbin/screencapture")
        .args(["-x", "-t", "bmp", "-R", &part])
        .arg(&picture)
        .status();
    let bytes = std::fs::read(&picture).unwrap_or_default();
    let colours = [6, 14, 38].map(|row| pixel(&bytes, (1, 2), (row, 42)));
    found.check(
        colours[0].is_some() && colours.iter().all(|colour| *colour == colours[2]),
        format!("the title area has one ground ({taken:?}): {colours:?}"),
    );
}

/// The colour in an uncompressed BMP at this part of its width and height.
fn pixel(bmp: &[u8], right: (u32, u32), down: (u32, u32)) -> Option<[u8; 3]> {
    let number = |at: usize| Some(i32::from_le_bytes(bmp.get(at..at + 4)?.try_into().ok()?));
    if bmp.get(..2)? != b"BM" {
        return None;
    }
    let (start, width, height) = (number(10)?, number(18)?, number(22)?);
    let bytes = usize::from(u16::from_le_bytes(bmp.get(28..30)?.try_into().ok()?)) / 8;
    let place = |(part, of): (u32, u32), whole: i32| (whole.unsigned_abs() * part / of) as usize;
    let (column, mut row) = (place(right, width), place(down, height));
    // From the lowest line up, unless the height is negative.
    if height > 0 {
        row = usize::try_from(height).ok()?.checked_sub(row + 1)?;
    }
    let line = (usize::try_from(width).ok()? * bytes).next_multiple_of(4);
    let at = usize::try_from(start).ok()? + row * line + column * bytes;
    bmp.get(at..at + 3)?.try_into().ok()
}

fn window(stage: &Stage) -> Option<Element> {
    inside(&stage.hands.app, "AXWindows").into_iter().next()
}

/// It hides the folders, or shows them on a screen as small as that of the machine for tests.
const FOLDER_BUTTON: &str = "the folder list";

fn folder_button(stage: &Stage) -> Option<Place> {
    let seen = stage.hands.everything();
    let it = seen.iter().find(|(name, _)| name.contains(FOLDER_BUTTON));
    it.and_then(|(_, element)| place(element))
}

/// The Mac's own buttons stand in our title area, and ours begin after them.
fn window_buttons(stage: &Stage, found: &mut Findings) {
    let Some(window) = window(stage) else {
        found.check(false, "there is a window");
        return;
    };
    let zoom = part(&window, "AXZoomButton").and_then(|button| place(&button));
    let ours = folder_button(stage);
    let (Some(zoom), Some(ours)) = (zoom, ours) else {
        found.check(false, format!("the buttons are at {zoom:?} and {ours:?}"));
        return;
    };
    let gap = ours.x - zoom.x - zoom.width;
    found.check(
        (0.0..24.0).contains(&gap),
        format!("the folder button begins {gap} after the Mac's"),
    );
    // DESIGN §3.46 leaves open whether they can be centred.
    let middle = |place: Place| place.y + place.height / 2.0;
    found.note(format!(
        "the Mac's buttons are {} higher than ours",
        middle(ours) - middle(zoom)
    ));

    let full = |on: bool| {
        let name = CFString::from_static_str("AXFullScreen");
        // SAFETY: the attribute is a truth value.
        let done = unsafe { window.set_attribute_value(&name, CFBoolean::new(on).as_ref()) };
        done == AXError::Success && comes_true(|| is(&window, "AXFullScreen") == on)
    };
    // Its distance to the window's left edge.
    let inset = || Some(folder_button(stage)?.x - place(&window)?.x);
    let before = inset();
    let is_full = full(true);
    let is_at_the_edge = comes_true(|| inset().is_some_and(|inset| inset < 20.0));
    found.check(
        is_full && is_at_the_edge,
        format!("in full screen the folder button is at {:?}", inset()),
    );
    stage.picture("4-full-screen");
    let is_back = full(false) && comes_true(|| inset() == before);
    found.check(
        is_back,
        format!("after it at {:?}, it was {before:?}", inset()),
    );
}

/// The app's icon in the Dock.
fn icon() -> Option<Element> {
    let dock = Command::new("/usr/bin/pgrep")
        .args(["-x", "Dock"])
        .output()
        .ok()?;
    let process = String::from_utf8(dock.stdout).ok()?;
    let process = process.lines().next()?.parse().ok()?;
    // SAFETY: a plain call.
    let dock = unsafe { AXUIElement::new_application(process) };
    inside(&dock, "AXChildren")
        .iter()
        .flat_map(|list| inside(list, "AXChildren"))
        .find(|icon| text(icon, "AXTitle") == "my-mail")
}

/// The number of unread mail is on the icon, and my-mail goes on without its window until the icon brings it back.
fn icon_and_windows(stage: &Stage, found: &mut Findings) {
    let number = || icon().map(|icon| text(&icon, "AXStatusLabel"));
    // Four came, all unread; the one that is open may be read.
    let is_right = comes_true(|| number().is_some_and(|number| number == "3" || number == "4"));
    found.check(
        is_right,
        format!("the icon in the Dock says {:?}", number()),
    );

    let closed = window(stage)
        .and_then(|window| part(&window, "AXCloseButton"))
        .is_some_and(|button| press(&button));
    let is_gone = comes_true(|| window(stage).is_none());
    let goes_on = !menus(stage).is_empty();
    found.check(
        closed && is_gone && goes_on,
        format!("the window closes ({closed}, {is_gone}) and my-mail goes on ({goes_on})"),
    );
    let new_mail = line(stage, "File", "New Mail").map(|line| line.enabled);
    found.check(
        new_mail == Some(true),
        format!("without a window New Mail can be chosen: {new_mail:?}"),
    );
    let pressed = icon().is_some_and(|icon| press(&icon));
    let is_back = comes_true(|| window(stage).is_some());
    found.check(
        pressed && is_back,
        format!("the icon ({pressed}) brings the window back ({is_back})"),
    );
    stage.picture("5-back-from-the-dock");
}

/// What `VoiceOver` says of each: its name and what it is. Whatever can be used has both.
fn names_and_roles(stage: &Stage, row: &str, found: &mut Findings) {
    const USED: [&str; 6] = [
        "AXButton",
        "AXCheckBox",
        "AXMenuButton",
        "AXPopUpButton",
        "AXRadioButton",
        "AXTextField",
    ];
    let mut table = String::new();
    let mut nameless = Vec::new();
    let mut known = Vec::new();
    for (name, element) in stage.hands.everything() {
        let role = text(&element, "AXRole");
        let more = text(&element, "AXSubrole");
        let _ = writeln!(table, "{role} {more} {name:?}");
        // The system names its own three by what they are.
        if USED.contains(&role.as_str()) && name.is_empty() && more.is_empty() {
            nameless.push(format!("{role} at {:?}", place(&element)));
        }
        known.push((name, role));
    }
    std::fs::write(stage.folder.join("voiceover.txt"), table).unwrap();
    found.note(format!("{} things are said to VoiceOver", known.len()));
    found.check(nameless.is_empty(), format!("without a name: {nameless:?}"));
    for (wanted, role) in [(FOLDER_BUTTON, "AXButton"), ("Search", "AXTextField")] {
        let is_there = known
            .iter()
            .any(|(name, kind)| kind == role && name.contains(wanted));
        found.check(is_there, format!("{wanted:?} is said to be an {role}"));
    }
    // The menu bar says it, and our header stands there.
    let title = known
        .iter()
        .any(|(name, role)| name == "my-mail" && role == "AXStaticText");
    found.check(!title, "the system writes no title into the header");
    // Qt has several roles for a row, and only the picture of all tells which it gives.
    let rows: Vec<_> = known
        .iter()
        .filter(|(name, _)| name.contains(row))
        .collect();
    found.check(
        rows.iter()
            .any(|(_, role)| role != "AXUnknown" && !role.is_empty()),
        format!("the message is said to be {rows:?}"),
    );
}
