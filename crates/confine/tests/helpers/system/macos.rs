//! What the prisoner tries that only macOS has.

use std::io;

fn result(result: i64) -> io::Result<i64> {
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

/// Calls by their number are Linux's: there is no list of them here.
pub(crate) fn call(_: i64, _: [i64; 6]) -> io::Result<i64> {
    Err(io::ErrorKind::Unsupported.into())
}

extern "C" fn ignore(_: libc::c_int) {}

/// Nothing: the watch is all that ends a helper with my-mail, and whoever has taken it over can stop it. That is said in
/// the lock's own text and not tried here.
pub(crate) fn blind() -> u64 {
    0
}

/// There is no limit of its own for signals that wait: those of one kind are only one.
pub(crate) fn queue_signals() -> u64 {
    0
}

pub(crate) fn prepare() {}

/// How many files, pipes and sockets are open.
pub(crate) fn open() -> usize {
    // SAFETY: only asks about a number.
    let is_open = |number: &i32| unsafe { libc::fcntl(*number, libc::F_GETFD) } != -1;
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

/// Ends another process, which the owner may.
pub(crate) fn reach(process: u64) -> io::Result<i64> {
    let process = i32::try_from(process).unwrap();
    // SAFETY: takes two numbers.
    result(unsafe { libc::kill(process, libc::SIGKILL) }.into())
}

pub(crate) fn new_code() -> io::Result<i64> {
    let all = libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC;
    let kind = libc::MAP_PRIVATE | libc::MAP_ANON;
    // SAFETY: new memory at a place the system chooses; nothing uses it.
    let place = unsafe { libc::mmap(std::ptr::null_mut(), 16_384, all, kind, -1, 0) };
    result(place.addr().cast_signed() as i64)
}

pub(crate) fn ignore_the_first_warning() {
    // SAFETY: a function of the right type that touches no memory of the program.
    let before = unsafe {
        libc::signal(
            libc::SIGXCPU,
            ignore as extern "C" fn(libc::c_int) as *const () as libc::sighandler_t,
        )
    };
    assert_ne!(before, libc::SIG_ERR);
}

pub(crate) fn close_all() {
    for number in 3..16 {
        // SAFETY: takes a number. What owned it is not used again: the prisoner only sleeps after this.
        unsafe { libc::close(number) };
    }
}
