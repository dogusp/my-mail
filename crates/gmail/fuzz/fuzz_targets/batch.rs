//! The answer to a batch: a content type, a line break, and the body.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_gmail::fuzzing;

fuzz_target!(|data: &[u8]| {
    let end = data.iter().position(|byte| *byte == b'\n').unwrap_or(0);
    let content_type = String::from_utf8_lossy(&data[..end]);
    fuzzing::batch(&content_type, &data[end..]);
});
