//! The codes of exceptions, from `ntstatus.h` without their `STATUS_`, that `app/shims/crash_windows.cpp` can
//! meet; `FATAL_APP_EXIT` is what it writes for an `abort()`. The last is the one of Microsoft's compiler.

/// The code the note has, and the name.
pub(in super::super) const KNOWN: &[(i64, &str)] = &[
    (0xC000_0005, "ACCESS_VIOLATION"),
    (0x4000_0015, "FATAL_APP_EXIT"),
    (0xC000_00FD, "STACK_OVERFLOW"),
    (0xC000_0006, "IN_PAGE_ERROR"),
    (0xC000_001D, "ILLEGAL_INSTRUCTION"),
    (0xC000_0094, "INTEGER_DIVIDE_BY_ZERO"),
    (0xC000_0374, "HEAP_CORRUPTION"),
    (0xC000_0409, "STACK_BUFFER_OVERRUN"),
    (0x8000_0003, "BREAKPOINT"),
    (0xE06D_7363, "a C++ exception"),
];
