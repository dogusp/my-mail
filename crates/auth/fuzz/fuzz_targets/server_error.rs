//! Any fields of an error answer, as the browser's redirect or the token endpoint carries them:
//! what is kept is short and free of control and invisible characters.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_auth::fuzzing;

fuzz_target!(|input: (&str, Option<&str>, Vec<u32>, [Option<&str>; 4])| {
    let (error, description, codes, ids) = input;
    fuzzing::server_error(error, description, &codes, ids);
});
