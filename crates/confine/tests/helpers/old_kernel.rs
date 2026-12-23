//! See `linux/old_kernel.rs`: the tests with a real helper run where helpers do.
#![allow(clippy::unwrap_used, clippy::panic, clippy::print_stdout)]

#[cfg(target_os = "linux")]
#[path = "linux/old_kernel.rs"]
mod linux;

fn main() {
    #[cfg(target_os = "linux")]
    linux::main();
}
