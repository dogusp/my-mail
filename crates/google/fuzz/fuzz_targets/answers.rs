//! Any JSON value as an event, a calendar and a contact.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_google::fuzzing;

fuzz_target!(|text: &str| {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
        fuzzing::answers(&value);
    }
});
