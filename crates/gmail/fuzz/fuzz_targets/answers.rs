//! Any JSON value as a message, its content, or a page of the history.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_gmail::fuzzing;

fuzz_target!(|text: &str| {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
        fuzzing::answers(&value);
    }
});
