//! Any JSON value as one item of a delta answer, read as a folder, as a message and as
//! the user's profile. Valid JSON
//! reaches the item parsers far more often than raw bytes do.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_graph::fuzzing;

fuzz_target!(|text: &str| {
    if let Ok(item) = serde_json::from_str::<serde_json::Value>(text) {
        fuzzing::folder(&item);
        fuzzing::message(&item);
        fuzzing::addresses(&item);
    }
});
