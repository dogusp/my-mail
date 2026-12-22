//! Any bytes as the answer to something the app changed: a batch, a draft, a category, a sender's
//! instruction, automatic replies, an upload.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_graph::fuzzing;

fuzz_target!(|body: &[u8]| {
    fuzzing::written(body);
});
