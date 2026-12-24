// What is written down when the application crashes: only the signal and the time, for the next start
// to say so (docs/ARCHITECTURE.md §9.11). A signal handler is the one thing safe Rust cannot install.
// crash.cpp is for the systems with signals, crash_windows.cpp for Windows.
#pragma once

#include "rust/cxx.h"

#include <cstdint>

namespace mymail {

// From now on a crash writes "signal seconds" to the file `path` (bytes, without a zero; UTF-8 on
// Windows, where an exception's code stands for the signal) and goes on as it would have: with the
// handler that was there, or the system's (a core dump, an error report). Call it once,
// after everything that installs handlers of its own has started. False when the path cannot be used
// or a handler could not be installed.
bool noteCrashesIn(rust::Slice<const std::uint8_t> path);

} // namespace mymail
