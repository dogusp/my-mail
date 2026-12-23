//! Any text as an error answer, `Retry-After`, the browser's answer or a client's file.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_gmail::fuzzing;

fuzz_target!(|text: &str| fuzzing::words(text));
