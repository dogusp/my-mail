//! Any text typed as the directory (tenant): never a panic, and what is accepted is a URL path
//! segment made of safe characters that reads back to the same tenant.

#![no_main]

use libfuzzer_sys::fuzz_target;
use my_mail_auth::fuzzing;

fuzz_target!(|text: &str| fuzzing::tenant(text));
