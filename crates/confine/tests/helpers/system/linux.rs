//! What the prisoner tries that only Linux has.

use std::io;

/// One system call. The return value, or the error.
pub(crate) fn call(number: i64, with: [i64; 6]) -> io::Result<i64> {
    // SAFETY: none in general; the tests ask for calls that the filter refuses, or with harmless arguments. If one
    // gets through and does harm, it does it to this process, and the test fails, which is what it is for.
    let result =
        unsafe { libc::syscall(number, with[0], with[1], with[2], with[3], with[4], with[5]) };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

/// A handler that never comes back.
extern "C" fn nap(_: libc::c_int) {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// A handler that does nothing.
extern "C" fn ignore(_: libc::c_int) {}

fn handle(signal: libc::c_int, handler: extern "C" fn(libc::c_int)) {
    // SAFETY: both handlers are functions of the right type and touch no memory of the program.
    let before = unsafe { libc::signal(signal, handler as *const () as libc::sighandler_t) };
    assert_ne!(before, libc::SIG_ERR);
}

/// Sends every other thread of this process a signal whose handler keeps it for ever.
pub(crate) fn blind() -> u64 {
    handle(libc::SIGABRT, nap);
    let own = i64::from(std::process::id());
    let hit = (own + 1..own + 20_000).filter(|thread| {
        call(
            libc::SYS_tgkill,
            [own, *thread, libc::SIGABRT.into(), 0, 0, 0],
        )
        .is_ok()
    });
    hit.count() as u64
}

/// The limit counts every kind of memory here.
pub(crate) fn take_uncounted(_: u64) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// The kernel keeps no memory that is in no process here.
pub(crate) fn take_unseen(_: u64) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(crate) fn queue_signals() -> u64 {
    let own = i64::from(std::process::id());
    let all = u64::MAX;
    call(
        libc::SYS_rt_sigprocmask,
        [0, (&raw const all).addr().cast_signed() as i64, 0, 8, 0, 0],
    )
    .unwrap();
    (0..1_000_000)
        .take_while(|_| call(libc::SYS_tgkill, [own, own, 40, 0, 0, 0]).is_ok())
        .count() as u64
}

pub(crate) fn prepare() {}

/// How many files, pipes and sockets are open.
pub(crate) fn open() -> usize {
    let is_open =
        |number: &i64| call(libc::SYS_fcntl, [*number, libc::F_GETFD.into(), 0, 0, 0, 0]).is_ok();
    (0..4096).filter(is_open).count()
}

pub(crate) fn print_in_c() {
    // SAFETY: a constant text that ends with a zero.
    unsafe { libc::puts(c"in C too".as_ptr()) };
    // SAFETY: nothing means all of C's streams.
    unsafe { libc::fflush(std::ptr::null_mut()) };
}

pub(crate) fn connect(path: &str) -> io::Result<std::os::unix::net::UnixStream> {
    std::os::unix::net::UnixStream::connect(path)
}

/// Asks another process for its limits, which the owner may.
pub(crate) fn reach(process: u64) -> io::Result<i64> {
    let process = i64::try_from(process).unwrap();
    call(libc::SYS_prlimit64, [process, 0, 0, 0, 0, 0])
}

pub(crate) fn new_code() -> io::Result<i64> {
    let kind = i64::from(libc::MAP_PRIVATE | libc::MAP_ANONYMOUS);
    let all = i64::from(libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC);
    call(libc::SYS_mmap, [0, 4096, all, kind, -1, 0])
}

pub(crate) fn ignore_the_first_warning() {
    handle(libc::SIGXCPU, ignore);
}

pub(crate) fn close_all() {
    for number in 3..16 {
        let _ = call(libc::SYS_close, [number, 0, 0, 0, 0, 0]);
    }
}
