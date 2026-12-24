//! See `shared/liar.rs`: the tests with a real helper run where helpers do.
#![allow(clippy::unwrap_used, clippy::panic, clippy::print_stdout)]

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[path = "shared/liar.rs"]
mod shared;

fn main() {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    shared::main();
}
