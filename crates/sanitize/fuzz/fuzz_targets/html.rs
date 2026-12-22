//! Any text as a message: the result is safe under both policies and sanitising it again changes
//! nothing (`tests/common/mod.rs` has the checks).

#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../tests/common/mod.rs"]
mod common;

fuzz_target!(|html: &str| common::check(html));
