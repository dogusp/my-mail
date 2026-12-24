//! `NSMenu`. **Not tried yet**: it compiles, and never ran.

// Actions are named to AppKit by selectors, and a class of our own is what it calls back.
#![allow(unsafe_code)]

use std::cell::{Cell, OnceCell, RefCell};
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::encode::{Encode, Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventMask,
    NSEventModifierFlags, NSEventType, NSMenu, NSMenuDelegate, NSMenuItem, NSWindow,
};
use objc2_foundation::{NSInteger, NSPoint, NSString};

use super::{Does, Entry, Item, Keys, Menu, Role, System, meant};

/// What is in the bar now.
type Content = Box<dyn Fn() -> Vec<Menu>>;
/// Whom a line's name is told.
type Told = Box<dyn Fn(&'static str)>;

struct Parts {
    content: Content,
    told: Told,
    /// The lines in their order, with what the system shows for each.
    lines: RefCell<Vec<(Retained<NSMenuItem>, Line)>>,
    monitor: OnceCell<Retained<AnyObject>>,
    /// How many lines are the bar's; those of the Dock's menu follow.
    in_bar: Cell<usize>,
}

/// What pressing a line does.
#[derive(Debug, Clone, Copy)]
enum Line {
    Ours(Does, &'static str),
    System(System),
    None,
}

/// A place for an action.
#[repr(transparent)]
struct Action(Option<Sel>);

// SAFETY: it is a `SEL`, which can be null.
unsafe impl Encode for Action {
    const ENCODING: Encoding = Encoding::Sel;
}

// SAFETY: and this a `SEL *`.
unsafe impl RefEncode for Action {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Self::ENCODING);
}

define_class!(
    // SAFETY: NSObject asks nothing of its subclasses, and the class has no `Drop` of its own.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MyMailMenuBar"]
    #[ivars = Parts]
    /// The bar: what its menus ask and tell.
    struct Bar;

    unsafe impl NSObjectProtocol for Bar {}

    // SAFETY: the method is as Apple declares it.
    unsafe impl NSMenuDelegate for Bar {
        #[unsafe(method(menuNeedsUpdate:))]
        fn needs_update(&self, _menu: &NSMenu) {
            self.update();
        }
    }

    impl Bar {
        /// Keys are the window's as long as one has them. A panel of the system's gets those of its text fields, which it knows by
        /// the actions of an "Edit" menu.
        // SAFETY: the method is as Apple declares it in `NSMenuDelegate`; both pointers are for answers.
        #[unsafe(method(menuHasKeyEquivalent:forEvent:target:action:))]
        fn has_key(
            &self,
            _menu: &NSMenu,
            event: &NSEvent,
            target: *mut *mut AnyObject,
            action: *mut Action,
        ) -> Bool {
            let editing = key_window(self.mtm())
                .filter(|window| !is_ours(window))
                .and_then(|_| pressed(event))
                .and_then(|keys| editing(&keys));
            let (Some(editing), Some(target), Some(action)) =
                (editing, NonNull::new(target), NonNull::new(action))
            else {
                return Bool::NO;
            };
            // SAFETY: AppKit gives a place for each answer. No target is "whoever has the keyboard".
            unsafe {
                target.write(std::ptr::null_mut());
                action.write(Action(Some(editing)));
            }
            Bool::YES
        }

        #[unsafe(method(choose:))]
        fn choose(&self, item: &NSMenuItem) {
            let line = usize::try_from(item.tag())
                .ok()
                .and_then(|at| self.ivars().lines.borrow().get(at).map(|(_, line)| *line));
            match line {
                Some(Line::Ours(Does::Command(name), _)) => (self.ivars().told)(name),
                Some(Line::Ours(Does::Press, keys)) => press(self.mtm(), keys),
                Some(Line::System(_) | Line::None) | None => {}
            }
        }
    }
);

thread_local! {
    /// AppKit holds no delegate.
    static BAR: OnceCell<Retained<Bar>> = const { OnceCell::new() };
}

/// Puts the menus into the bar and `dock` into the menu of the icon in the Dock, once, on the main thread and after the
/// application is there. `content` is asked again each time a menu opens; `told` hears the names of the lines chosen.
pub fn install(content: Content, dock: &[Item], told: Told) {
    let Some(main) = MainThreadMarker::new() else {
        tracing::error!("the menu bar can only be made on the main thread");
        return;
    };
    let menus = content();
    let bar = Bar::alloc(main).set_ivars(Parts {
        content,
        told,
        lines: RefCell::default(),
        monitor: OnceCell::new(),
        in_bar: Cell::new(0),
    });
    // SAFETY: NSObject's `init` takes nothing and gives the object back.
    let bar: Retained<Bar> = unsafe { msg_send![super(bar), init] };
    bar.fill(&menus);
    bar.dock(dock);
    bar.hear_keys();
    BAR.with(|kept| {
        let _ = kept.set(bar);
    });
}

fn key_window(main: MainThreadMarker) -> Option<Retained<NSWindow>> {
    NSApplication::sharedApplication(main).keyWindow()
}

/// Whether Qt draws it; the system's panels are the others.
fn is_ours(window: &NSWindow) -> bool {
    window
        .contentView()
        .is_some_and(|view| view.class().name().to_bytes().starts_with(b"QNSView"))
}

/// The keys of an event as [`Keys`] has them.
fn pressed(event: &NSEvent) -> Option<Keys> {
    let flags = event.modifierFlags();
    Some(Keys {
        key: event
            .charactersIgnoringModifiers()?
            .to_string()
            .to_lowercase(),
        control: flags.contains(NSEventModifierFlags::Control),
        option: flags.contains(NSEventModifierFlags::Option),
        shift: flags.contains(NSEventModifierFlags::Shift),
        command: flags.contains(NSEventModifierFlags::Command),
    })
}

/// What a text field of the system's does for these keys.
fn editing(keys: &Keys) -> Option<Sel> {
    if !keys.command || keys.control || keys.option {
        return None;
    }
    Some(match (keys.key.as_str(), keys.shift) {
        ("x", false) => sel!(cut:),
        ("c", false) => sel!(copy:),
        ("v", false) => sel!(paste:),
        ("a", false) => sel!(selectAll:),
        ("z", false) => sel!(undo:),
        ("z", true) => sel!(redo:),
        _ => return None,
    })
}

/// Presses the keys, where the keyboard is.
fn press(main: MainThreadMarker, written: &str) {
    let (Some(window), Some(keys)) = (key_window(main), Keys::read(written)) else {
        return;
    };
    let application = NSApplication::sharedApplication(main);
    if !is_ours(&window) {
        if let Some(action) = editing(&keys) {
            // SAFETY: AppKit looks for somebody who has this action itself.
            unsafe { application.sendAction_to_from(action, None, None) };
        }
        return;
    }
    let characters = NSString::from_str(&keys.key);
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        // Without the number of a key on the keyboard Qt goes by the character, as it should: where it lies differs.
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind,
            NSPoint::ZERO,
            flags(&keys),
            0.0,
            window.windowNumber(),
            None,
            &characters,
            &characters,
            false,
            0,
        );
        if let Some(event) = event {
            application.postEvent_atStart(&event, false);
        }
    }
}

fn flags(keys: &Keys) -> NSEventModifierFlags {
    [
        (keys.control, NSEventModifierFlags::Control),
        (keys.option, NSEventModifierFlags::Option),
        (keys.shift, NSEventModifierFlags::Shift),
        (keys.command, NSEventModifierFlags::Command),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .fold(NSEventModifierFlags::empty(), |all, (_, flag)| all | flag)
}

/// The system's own lines: what they do and their keys.
fn of_system(which: System) -> (Option<Sel>, &'static str) {
    match which {
        System::Services => (None, ""),
        System::Hide => (Some(sel!(hide:)), "Ctrl+H"),
        System::HideOthers => (Some(sel!(hideOtherApplications:)), "Ctrl+Alt+H"),
        System::ShowAll => (Some(sel!(unhideAllApplications:)), ""),
        System::Quit => (Some(sel!(terminate:)), "Ctrl+Q"),
        System::Close => (Some(sel!(performClose:)), "Ctrl+W"),
        System::Minimise => (Some(sel!(performMiniaturize:)), "Ctrl+M"),
        System::Zoom => (Some(sel!(performZoom:)), ""),
        System::FullScreen => (Some(sel!(toggleFullScreen:)), "Ctrl+Meta+F"),
        System::AllToFront => (Some(sel!(arrangeInFront:)), ""),
    }
}

impl Bar {
    fn mtm(&self) -> MainThreadMarker {
        MainThreadOnly::mtm(self)
    }

    fn fill(&self, menus: &[Menu]) {
        let main = self.mtm();
        let application = NSApplication::sharedApplication(main);
        let bar = NSMenu::new(main);
        for (at, menu) in menus.iter().enumerate() {
            let shown = self.menu(menu);
            // The first is the application's. It and the one of the windows never change, and their keys are the system's.
            if at > 0 && menu.role != Role::Window {
                shown.setAutoenablesItems(false);
                shown.setDelegate(Some(ProtocolObject::from_ref(self)));
            }
            let item = NSMenuItem::new(main);
            item.setTitle(&NSString::from_str(&menu.title));
            item.setSubmenu(Some(&shown));
            bar.addItem(&item);
            match menu.role {
                Role::Plain => {}
                Role::Window => application.setWindowsMenu(Some(&shown)),
                Role::Help => application.setHelpMenu(Some(&shown)),
            }
        }
        application.setMainMenu(Some(&bar));
        self.ivars().in_bar.set(self.ivars().lines.borrow().len());
        self.update();
    }

    fn menu(&self, menu: &Menu) -> Retained<NSMenu> {
        let main = self.mtm();
        let shown = NSMenu::new(main);
        shown.setTitle(&NSString::from_str(&menu.title));
        for entry in &menu.entries {
            let (item, line) = match entry {
                Entry::Separator => (NSMenuItem::separatorItem(main), Line::None),
                Entry::Item(item) => {
                    shown.addItem(&self.ours(item));
                    continue;
                }
                Entry::System(which, title) => (self.system(*which, title), Line::System(*which)),
                Entry::Menu(menu) => {
                    let item = NSMenuItem::new(main);
                    item.setTitle(&NSString::from_str(&menu.title));
                    let inside = self.menu(menu);
                    inside.setAutoenablesItems(false);
                    item.setSubmenu(Some(&inside));
                    (item, Line::None)
                }
            };
            shown.addItem(&item);
            self.ivars().lines.borrow_mut().push((item, line));
        }
        shown
    }

    fn ours(&self, item: &Item) -> Retained<NSMenuItem> {
        let shown = NSMenuItem::new(self.mtm());
        let mut lines = self.ivars().lines.borrow_mut();
        shown.setTag(NSInteger::try_from(lines.len()).unwrap_or(NSInteger::MAX));
        // SAFETY: the target has this action, and lives as long as the application.
        unsafe {
            shown.setTarget(Some(self));
            shown.setAction(Some(sel!(choose:)));
        }
        show_keys(&shown, item.keys);
        show(&shown, item);
        lines.push((shown.clone(), Line::Ours(item.does, item.keys)));
        shown
    }

    fn system(&self, which: System, title: &str) -> Retained<NSMenuItem> {
        let main = self.mtm();
        let item = NSMenuItem::new(main);
        item.setTitle(&NSString::from_str(title));
        let (action, keys) = of_system(which);
        // SAFETY: AppKit's own actions, of whoever has them: the window in front or the application.
        unsafe { item.setAction(action) };
        show_keys(&item, keys);
        if which == System::Services {
            let services = NSMenu::new(main);
            item.setSubmenu(Some(&services));
            NSApplication::sharedApplication(main).setServicesMenu(Some(&services));
        }
        item
    }

    /// The lines as they are now.
    fn update(&self) {
        let menus = (self.ivars().content)();
        let now: Vec<&Entry> = flat(&menus).collect();
        let window = key_window(self.mtm()).is_some();
        let lines = self.ivars().lines.borrow();
        let bar = &lines[..self.ivars().in_bar.get()];
        if bar.len() != now.len() {
            tracing::error!("the menu bar has other lines than before");
            return;
        }
        for ((shown, line), entry) in bar.iter().zip(now) {
            match (line, entry) {
                (Line::Ours(..), Entry::Item(item)) => show(shown, item),
                (Line::System(System::Close | System::FullScreen), _) => shown.setEnabled(window),
                _ => {}
            }
        }
    }

    /// Qt's delegate of the application is asked for the menu in the Dock. The system adds the open windows.
    fn dock(&self, lines: &[Item]) {
        let main = self.mtm();
        let menu = NSMenu::new(main);
        for line in lines {
            let item = self.ours(line);
            show_keys(&item, "");
            menu.addItem(&item);
        }
        let Some(delegate) = NSApplication::sharedApplication(main).delegate() else {
            return;
        };
        if delegate.respondsToSelector(sel!(setDockMenu:)) {
            // SAFETY: it has the property `dockMenu` (qcocoaapplicationdelegate.h), an `NSMenu` it keeps.
            let () = unsafe { msg_send![&*delegate, setDockMenu: &*menu] };
        } else {
            tracing::warn!("Qt takes no menu for the Dock");
        }
    }

    /// The keys no window hears: all of them when there is none, and that of full screen.
    fn hear_keys(&self) {
        let main = self.mtm();
        let heard = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: AppKit gives a living event.
            let keys = pressed(unsafe { event.as_ref() });
            let taken = keys.is_some_and(|keys| {
                BAR.with(|bar| bar.get().is_some_and(|bar| bar.answers(main, &keys)))
            });
            // Nothing handed on ends it here.
            if taken {
                std::ptr::null_mut()
            } else {
                event.as_ptr()
            }
        });
        // SAFETY: the block answers the event it got, or null.
        let monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &heard)
        };
        if let Some(monitor) = monitor {
            let _ = self.ivars().monitor.set(monitor);
        }
    }

    fn answers(&self, main: MainThreadMarker, keys: &Keys) -> bool {
        let (full_screen, written) = of_system(System::FullScreen);
        if let Some(window) = key_window(main) {
            let this = is_ours(&window) && Keys::read(written).as_ref() == Some(keys);
            if let Some(action) = full_screen.filter(|_| this) {
                // SAFETY: AppKit looks for somebody who has this action itself: the window in front.
                unsafe {
                    NSApplication::sharedApplication(main).sendAction_to_from(action, None, None)
                };
            }
            return this;
        }
        let name = meant(&(self.ivars().content)(), keys);
        if let Some(name) = name {
            (self.ivars().told)(name);
        }
        name.is_some()
    }
}

/// The lines of the menus in the order they are made: those of a menu in a menu before the line that opens it.
fn flat(menus: &[Menu]) -> Box<dyn Iterator<Item = &Entry> + '_> {
    Box::new(
        menus
            .iter()
            .flat_map(|menu| &menu.entries)
            .flat_map(|entry| match entry {
                Entry::Menu(menu) => {
                    let inside = flat(std::slice::from_ref(menu));
                    Box::new(inside.chain([entry])) as Box<dyn Iterator<Item = &Entry>>
                }
                entry => Box::new([entry].into_iter()),
            }),
    )
}

fn show(shown: &NSMenuItem, item: &Item) {
    shown.setTitle(&NSString::from_str(&item.title));
    shown.setEnabled(item.enabled);
    shown.setState(if item.checked {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
}

fn show_keys(shown: &NSMenuItem, written: &str) {
    if let Some(keys) = Keys::read(written) {
        shown.setKeyEquivalent(&NSString::from_str(&keys.key));
        shown.setKeyEquivalentModifierMask(flags(&keys));
    } else {
        shown.setKeyEquivalent(&NSString::new());
    }
}
