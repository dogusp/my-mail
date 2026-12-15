//! Any ID token: never a panic, and an accepted one names an account of the authority asked, with
//! names that are one clean line. Half the inputs are taken as the whole token; the other half as
//! the claims, wrapped in a JWT, so the fuzzer reaches the claim checks without having to invent
//! base64.

#![no_main]

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use libfuzzer_sys::fuzz_target;
use my_mail_auth::fuzzing;

fuzz_target!(|data: &[u8]| {
    match data.split_first() {
        Some((selector, claims)) if selector % 2 == 1 => {
            let token = format!("eyJhbGciOiJSUzI1NiJ9.{}.c2ln", URL_SAFE_NO_PAD.encode(claims));
            fuzzing::id_token(&token);
        }
        _ => fuzzing::id_token(&String::from_utf8_lossy(data)),
    }
});
