#![no_main]
//! What a server says. The first letter chooses how it is read.

use libfuzzer_sys::fuzz_target;
use my_mail_dav::fuzzing::{busy, listing, refusal, ways_to_sign_in};

fuzz_target!(|bytes: &[u8]| {
    match bytes.split_first() {
        Some((b'r', rest)) => refusal(403, rest),
        Some((b'c', rest)) => refusal(409, rest),
        Some((b'b', rest)) => busy(rest),
        Some((b'w', rest)) => ways_to_sign_in(rest),
        Some((_, rest)) => listing(rest),
        None => {}
    }
});
