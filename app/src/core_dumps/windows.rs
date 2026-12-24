//! Windows writes no core dumps. Its own reports of crashes are the user's setting (ARCHITECTURE §9.11); that they are
//! written without the heap, where messages and tokens are, is asked for beside the note of a crash
//! (`shims/crash_windows.cpp`).

#[allow(clippy::unnecessary_wraps)] // The same on every system.
pub(super) fn turn_off() -> std::io::Result<()> {
    Ok(())
}
