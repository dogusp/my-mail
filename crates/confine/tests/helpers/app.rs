//! See `linux/app.rs`: the tests with a real helper run where helpers do.
#![allow(unsafe_code, clippy::unwrap_used, clippy::panic, clippy::print_stdout)]

#[cfg(target_os = "linux")]
#[path = "linux/app.rs"]
mod linux;

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}
