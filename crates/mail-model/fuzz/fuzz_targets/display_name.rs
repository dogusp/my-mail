//! Any text made into a display name: one clean line, never longer than the limit, no invisible
//! character (none that reorders text, none of zero width), and cleaning it again changes nothing.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_model::{DisplayName, MAX_DISPLAY_NAME_CHARS, is_default_ignorable};

fuzz_target!(|text: &str| {
    let name = DisplayName::new(text);
    let cleaned = name.as_str();
    assert!(cleaned.chars().count() <= MAX_DISPLAY_NAME_CHARS);
    assert!(
        !cleaned
            .chars()
            .any(|c| c.is_control() || (c.is_whitespace() && c != ' '))
    );
    assert!(!cleaned.chars().any(is_default_ignorable));
    assert!(!cleaned.contains("  "));
    assert_eq!(cleaned.trim(), cleaned);
    assert_eq!(DisplayName::new(cleaned), name);
});
