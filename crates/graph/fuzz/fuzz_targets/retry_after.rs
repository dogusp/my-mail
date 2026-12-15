//! Any `Retry-After` header value: never a panic, never a wait beyond a day.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_graph::fuzzing;

fuzz_target!(|value: &[u8]| fuzzing::retry_after(value));
