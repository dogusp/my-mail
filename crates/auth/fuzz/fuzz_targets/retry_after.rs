//! Any `Retry-After` header value: never a panic.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_auth::fuzzing;

fuzz_target!(|value: &[u8]| fuzzing::retry_after(value));
