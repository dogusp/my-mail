//! Any body of a `200` from the token endpoint: never a panic, and accepted tokens are not empty
//! and expire after the request, within a week.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_auth::fuzzing;

fuzz_target!(|body: &[u8]| fuzzing::token_success(body));
