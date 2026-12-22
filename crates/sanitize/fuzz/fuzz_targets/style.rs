//! Any text as a style sheet, as a `media` attribute and as a `style` attribute.

#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../tests/common/mod.rs"]
mod common;

fuzz_target!(|input: (&str, &str)| {
    let (sheet, inline) = input;
    let quoted = inline.replace('&', "&amp;").replace('"', "&quot;");
    common::check(&format!(
        "<style>{sheet}</style><style media=\"{quoted}\">p{{color:red}}</style><p style=\"{quoted}\">x"
    ));
});
