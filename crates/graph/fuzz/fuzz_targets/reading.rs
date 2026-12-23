//! Any JSON value as what opening a message reads: its body, an attachment, an attached item, a
//! meeting message, an event of the calendar, a contact, a rule, or a list of them.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_graph::fuzzing;

fuzz_target!(|text: &str| {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
        fuzzing::reading(&value);
    }
});
