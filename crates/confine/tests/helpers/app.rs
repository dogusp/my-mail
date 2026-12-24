//! See `shared/app.rs`: the tests with a real helper run where helpers do.
#![allow(unsafe_code, clippy::unwrap_used, clippy::panic, clippy::print_stdout)]

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[path = "shared/app.rs"]
mod shared;

fn main() {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    shared::main();
}
