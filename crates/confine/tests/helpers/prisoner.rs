//! See `shared/prisoner.rs`: the tests with a real helper run where helpers do.
#![allow(unsafe_code)] // To try what safe code cannot.
#![allow(clippy::unwrap_used, clippy::panic, clippy::print_stdout)]

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
#[path = "shared/prisoner.rs"]
mod shared;

fn main() -> std::process::ExitCode {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    return shared::main();
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    std::process::ExitCode::FAILURE
}
