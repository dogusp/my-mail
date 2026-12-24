//! The accessibility interface of macOS, which `VoiceOver` uses. The program that started the test needs the right to it:
//! GitHub's machines give it to their agent.
#![allow(unsafe_code)] // Apple has no other way.

use std::path::Path;
use std::process::Command;
use std::ptr::{self, NonNull};

use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType};

pub(super) struct Hands {
    pub(super) app: CFRetained<AXUIElement>,
}

/// An attribute of an element; `None` when it has none, or is gone.
pub(super) fn attribute(of: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    let mut value: *const CFType = ptr::null();
    // SAFETY: `value` is there for the answer, which is ours to release when the call succeeded.
    unsafe {
        let error = of.copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut value));
        if error != AXError::Success {
            return None;
        }
        NonNull::new(value.cast_mut()).map(|value| CFRetained::from_raw(value))
    }
}

/// A text of an element; nothing when it has none.
pub(super) fn text(of: &AXUIElement, name: &str) -> String {
    attribute(of, name)
        .and_then(|value| value.downcast::<CFString>().ok())
        .map(|value| value.to_string())
        .unwrap_or_default()
}

/// Qt gives a control's name as its title, a text's words as its value, and the engine some as descriptions.
fn name(of: &AXUIElement) -> String {
    ["AXTitle", "AXDescription", "AXValue"]
        .into_iter()
        .map(|name| text(of, name))
        .find(|name| !name.is_empty())
        .unwrap_or_default()
}

/// `false` when it can't be pressed.
pub(super) fn press(element: &AXUIElement) -> bool {
    let press = CFString::from_static_str("AXPress");
    // SAFETY: a plain call on an element that is held.
    unsafe { element.perform_action(&press) == AXError::Success }
}

impl Hands {
    /// For the windows of this process.
    pub(super) fn on(process: u32) -> Self {
        // SAFETY: plain calls.
        let (may, app) = unsafe {
            let process = process.try_into().unwrap();
            (AXIsProcessTrusted(), AXUIElement::new_application(process))
        };
        assert!(may, "this test may not use accessibility (System Settings)");
        Self { app }
    }

    /// Everything in the app's windows, with its name. Something may go while it is looked at: the next look tells.
    pub(super) fn everything(&self) -> Vec<(String, CFRetained<AXUIElement>)> {
        let mut seen = Vec::new();
        let mut left = inside(&self.app, "AXWindows");
        while let Some(element) = left.pop() {
            left.extend(inside(&element, "AXChildren"));
            seen.push((name(&element), element));
        }
        seen
    }

    /// The same without what has no name.
    fn look(&self) -> Vec<(String, CFRetained<AXUIElement>)> {
        let mut seen = self.everything();
        seen.retain(|(name, _)| !name.is_empty());
        seen
    }

    pub(super) fn names(&self) -> Vec<String> {
        self.look().into_iter().map(|(name, _)| name).collect()
    }

    /// Presses what is called `wanted`, or else what has it in its name. `false` when nothing like it can be pressed.
    pub(super) fn press(&self, wanted: &str) -> bool {
        let seen = self.look();
        let whole = seen.iter().filter(|(name, _)| name == wanted);
        let part = seen
            .iter()
            .filter(|(name, _)| name != wanted && name.contains(wanted));
        whole.chain(part).any(|(_, element)| press(element))
    }

    pub(super) fn come_to_the_front(&self) {
        let front = CFString::from_static_str("AXFrontmost");
        // SAFETY: the attribute is a truth value, by Apple's documentation.
        let _ = unsafe {
            self.app
                .set_attribute_value(&front, CFBoolean::new(true).as_ref())
        };
    }
}

/// The elements in a list of an element.
pub(super) fn inside(element: &AXUIElement, list: &str) -> Vec<CFRetained<AXUIElement>> {
    let Some(list) = attribute(element, list).and_then(|list| list.downcast::<CFArray>().ok())
    else {
        return Vec::new();
    };
    // SAFETY: the attributes asked for here are arrays of elements, by Apple's documentation.
    let list = unsafe { CFRetained::cast_unchecked::<CFArray<AXUIElement>>(list) };
    list.iter().collect()
}

/// What takes a picture of the whole screen.
pub(super) fn picture(file: &Path) -> Command {
    let mut command = Command::new("/usr/sbin/screencapture");
    command.arg("-x").arg(file);
    command
}
