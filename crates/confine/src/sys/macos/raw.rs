//! The calls into macOS that have no safe function anywhere.
#![allow(unsafe_code)]

use std::ffi::{c_char, c_int, c_void};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::time::Duration;

use rustix::event::kqueue::{Event, EventFilter, EventFlags, ProcessEvents, kevent};
use rustix::io::Errno;
use rustix::mm::{MapFlags, ProtFlags};
use rustix::process::Pid;

/// `<sandbox.h>`: what is asked for is a profile by its name.
const SANDBOX_NAMED: u64 = 1;

// In the system's C library, which every program has. The names and forms are those of `<sandbox.h>`.
unsafe extern "C" {
    /// The name of the profile that leaves computing and nothing else: a text, of which this is the first letter.
    static kSBXProfilePureComputation: c_char;
    fn sandbox_init(profile: *const c_char, flags: u64, error: *mut *mut c_char) -> c_int;
    fn sandbox_free_error(error: *mut c_char);
}

/// Puts this process into the sandbox for programs that only compute. There is no way out of it.
///
/// Apple has called the function deprecated for years and offers nothing else to a program that isn't in its store;
/// Chromium, Firefox and OpenSSH lock themselves in with it. If it ever goes away, no helper starts any more.
pub(super) fn only_compute() -> io::Result<()> {
    let mut error = std::ptr::null_mut();
    // SAFETY: the name is a constant text of the system that ends with a zero; only its address is taken. The third is a
    // place for one pointer, which the function sets if it fails.
    let result = unsafe {
        sandbox_init(
            &raw const kSBXProfilePureComputation,
            SANDBOX_NAMED,
            &raw mut error,
        )
    };
    if result == 0 {
        return Ok(());
    }
    let failed = io::Error::last_os_error();
    if !error.is_null() {
        // SAFETY: set by the function above, for us to free, once.
        unsafe { sandbox_free_error(error) };
    }
    Err(failed)
}

/// No debugger can be put on this process any more (`ptrace(2)`). It ends the process if one is there already.
pub(super) fn no_debugger() -> io::Result<()> {
    // SAFETY: this request uses none of the other three.
    match unsafe { libc::ptrace(libc::PT_DENY_ATTACH, 0, std::ptr::null_mut(), 0) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Everything that would end a program with a report by macOS (`SA_CORE` in xnu's `signalvar.h`).
const CRASHES: [c_int; 9] = [
    libc::SIGQUIT,
    libc::SIGILL,
    libc::SIGTRAP,
    libc::SIGABRT,
    libc::SIGEMT,
    libc::SIGFPE,
    libc::SIGBUS,
    libc::SIGSEGV,
    libc::SIGSYS,
];

extern "C" fn end_without_a_report(signal: c_int) {
    // SAFETY: takes a number and does not return, and may be called from a signal.
    unsafe { libc::_exit(super::CRASHED + signal) }
}

/// A crash ends the process by itself, with a code that names the signal, instead of by the signal: macOS writes a report
/// only about the latter, with the state of the processor in it.
pub(super) fn crash_quietly() -> io::Result<()> {
    // SAFETY: a structure of numbers and an address, for which zeros are as good as any.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = end_without_a_report as extern "C" fn(c_int) as *const () as usize;
    // On the stack Rust keeps for this, as the other one may be what is full.
    action.sa_flags = libc::SA_ONSTACK;
    for signal in CRASHES {
        // SAFETY: a function of the right type that touches no memory of the program. What was there before is not needed.
        if unsafe { libc::sigaction(signal, &raw const action, std::ptr::null_mut()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// Closes a file, socket or pipe by its number, if it is open.
///
/// Only [`begin`](super::begin) calls it, as the first thing of the process: what is closed was left open by my-mail or by
/// a library in it.
pub(super) fn close(number: RawFd) {
    // SAFETY: no value in this process owns the number: it is none of the standard handles, `helper::run` asks its
    // caller to have nothing open, and nothing was opened since. A number that is not open changes nothing.
    unsafe { libc::close(number) };
}

/// Has a queue tell when the process `parent` ends and when the other end of `input` is closed.
pub(super) fn tell_of_the_end(queue: &OwnedFd, parent: Pid, input: &File) -> Result<(), Errno> {
    let ends = EventFilter::Proc {
        pid: parent,
        flags: ProcessEvents::EXIT,
    };
    let closes = EventFilter::Read(input.as_raw_fd());
    let nothing = std::ptr::null_mut();
    let changes = [
        Event::new(ends, EventFlags::ADD, nothing),
        // `CLEAR`: it tells once of each piece that arrives, and not for as long as one lies there.
        Event::new(closes, EventFlags::ADD | EventFlags::CLEAR, nothing),
    ];
    let mut none: [Event; 0] = [];
    // SAFETY: `input` stays open as long as the queue: both live until the process ends (`watch`). Were it closed, the
    // queue would forget it, and touch no memory of ours.
    unsafe { kevent(queue, &changes, &mut none, Some(Duration::ZERO)) }.map(drop)
}

/// Waits until one of the two has happened. It asks for no memory: it begins while the lock is tried (`lock`).
pub(super) fn wait_for_the_end(queue: &OwnedFd) -> Result<(), Errno> {
    loop {
        let mut room = [const { MaybeUninit::<Event>::uninit() }; 2];
        // SAFETY: nothing new is asked for, so no number is handed over.
        let (told, _) = unsafe { kevent(queue, &[], &mut room, None) }?;
        let is_the_end = |event: &Event| match event.filter() {
            EventFilter::Read(_) => event.flags().contains(EventFlags::EOF),
            _ => true,
        };
        if told.iter().any(is_the_end) {
            return Ok(());
        }
    }
}

/// What a process has used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Used {
    /// The system's work for it included.
    pub processor: Duration,
    /// In bytes: what is its own and was written to, also where the system has compressed it or put it into the swap space
    /// (the "footprint"). Only what is mapped into it: `mod.rs`, "Memory".
    pub memory: u64,
}

pub(super) fn used(process: u32) -> io::Result<Used> {
    let process = c_int::try_from(process).map_err(io::Error::other)?;
    // SAFETY: a structure of numbers, for which zeros are as good as any.
    let mut used: libc::rusage_info_v0 = unsafe { std::mem::zeroed() };
    // SAFETY: the place has the form that goes with this version of the question.
    let result =
        unsafe { libc::proc_pid_rusage(process, libc::RUSAGE_INFO_V0, (&raw mut used).cast()) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    let ticks = u128::from(used.ri_user_time) + u128::from(used.ri_system_time);
    let nanoseconds = in_nanoseconds(ticks)?;
    Ok(Used {
        processor: Duration::from_nanos(u64::try_from(nanoseconds).unwrap_or(u64::MAX)),
        memory: used.ri_phys_footprint,
    })
}

/// Takes new memory from the system in pieces of this size and writes into each, until there is no more or it was `most`.
/// Gives it back and says how much it was. A piece has room for an address.
///
/// Nothing here asks the allocator: it has memory in reserve, which no limit counts any more, or needs more than is left, and
/// then it ends the process.
pub(super) fn take_pieces(piece: usize, most: u64) -> u64 {
    // Each piece begins with the address of the one before.
    let mut last = std::ptr::null_mut::<c_void>();
    let mut taken = 0;
    while taken < most {
        // SAFETY: new memory at a place the system chooses.
        let new = unsafe {
            rustix::mm::mmap_anonymous(
                std::ptr::null_mut(),
                piece,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::PRIVATE,
            )
        };
        let Ok(place) = new else { break };
        // SAFETY: the beginning of what was just made, at a page's, which nobody else knows.
        unsafe { place.cast::<*mut c_void>().write_volatile(last) };
        last = place;
        taken += piece as u64;
    }
    while !last.is_null() {
        // SAFETY: made and written above.
        let before = unsafe { last.cast::<*mut c_void>().read_volatile() };
        // SAFETY: made above in this size, and not used any more.
        let _ = unsafe { rustix::mm::munmap(last, piece) };
        last = before;
    }
    taken
}

/// Processor time is counted in ticks of the clock, which are nanoseconds only on Intel's processors.
#[allow(deprecated)] // Only by the crate, which would rather have it in another one.
fn in_nanoseconds(ticks: u128) -> io::Result<u128> {
    let mut tick = libc::mach_timebase_info { numer: 0, denom: 0 };
    // SAFETY: a place for the two numbers.
    let result = unsafe { libc::mach_timebase_info(&raw mut tick) };
    if result != 0 || tick.denom == 0 {
        return Err(io::Error::other("the length of a tick is unknown"));
    }
    Ok(ticks * u128::from(tick.numer) / u128::from(tick.denom))
}

/// Keeps these pages out of the swap space, if the system allows it. They have to be whole.
pub(crate) fn keep(pages: &[u8]) -> bool {
    // SAFETY: the range is that of a slice, so it is mapped. The call reads and changes nothing in it.
    unsafe { rustix::mm::mlock(pages.as_ptr().cast_mut().cast(), pages.len()) }.is_ok()
}

/// The opposite of [`keep`], for the same pages.
pub(crate) fn let_go(pages: &[u8]) {
    // SAFETY: as above. It fails only for memory that is not mapped, and changes nothing then.
    let _ = unsafe { rustix::mm::munlock(pages.as_ptr().cast_mut().cast(), pages.len()) };
}

/// Ends the process at once, from any thread. Nothing registered for the end of the program runs, because the
/// main thread may be in the middle of anything.
pub(super) fn leave() -> ! {
    // SAFETY: takes a number and does not return. Nothing in memory is used after it.
    unsafe { libc::_exit(0) }
}
