//! See `linux/prisoner.rs`: the tests with a real helper run where helpers do.
#![allow(unsafe_code)] // To try what safe code cannot.
#![allow(clippy::unwrap_used, clippy::panic, clippy::print_stdout)]

#[cfg(target_os = "linux")]
#[path = "linux/prisoner.rs"]
mod linux;

fn main() -> std::process::ExitCode {
    #[cfg(target_os = "linux")]
    return linux::main();
    #[cfg(not(target_os = "linux"))]
    std::process::ExitCode::FAILURE
}
