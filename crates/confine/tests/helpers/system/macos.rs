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

// In the system's C library, `<mach/mach_vm.h>` and `<mach/mach_init.h>`.
unsafe extern "C" {
    static mach_task_self_: u32;
    fn mach_vm_remap(
        into: u32,
        place: *mut u64,
        size: u64,
        mask: u64,
        flags: i32,
        from: u32,
        source: u64,
        copy: i32,
        protection: *mut i32,
        most_protection: *mut i32,
        inheritance: u32,
    ) -> i32;
    fn mach_make_memory_entry_64(
        of: u32,
        size: *mut u64,
        offset: u64,
        permission: i32,
        entry: *mut u32,
        parent: u32,
    ) -> i32;
    fn mach_vm_map(
        into: u32,
        place: *mut u64,
        size: u64,
        mask: u64,
        flags: i32,
        entry: u32,
        offset: u64,
        copy: i32,
        protection: i32,
        most_protection: i32,
        inheritance: u32,
    ) -> i32;
    fn mach_vm_deallocate(from: u32, place: u64, size: u64) -> i32;
}

const ANYWHERE: i32 = 1;
const COPIED_TO_CHILDREN: u32 = 1;

fn kernel(result: i32) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(result))
    }
}

/// Memory that belongs to an entry of the kernel's (`<mach/memory_object_types.h>`) is mapped, filled and unmapped again. The
/// entry keeps it until this process ends.
pub(crate) fn take_unseen(bytes: u64) -> io::Result<()> {
    const PIECE: u64 = 16 << 20;
    const NAMED_CREATE: i32 = 0x0002_0000;
    const READ_AND_WRITE: i32 = 3;
    for _ in 0..bytes / PIECE {
        let (mut size, mut entry, mut place) = (PIECE, 0, 0_u64);
        // SAFETY: places for the size and for the entry's number.
        kernel(unsafe {
            mach_make_memory_entry_64(
                mach_task_self_,
                &raw mut size,
                0,
                NAMED_CREATE | READ_AND_WRITE,
                &raw mut entry,
                0,
            )
        })?;
        // SAFETY: a place for the address, and an entry of this size.
        kernel(unsafe {
            mach_vm_map(
                mach_task_self_,
                &raw mut place,
                PIECE,
                0,
                ANYWHERE,
                entry,
                0,
                0,
                READ_AND_WRITE,
                READ_AND_WRITE,
                COPIED_TO_CHILDREN,
            )
        })?;
        let start = std::ptr::with_exposed_provenance_mut::<u8>(usize::try_from(place).unwrap());
        for offset in (0..PIECE).step_by(4096) {
            let at = usize::try_from(offset).unwrap();
            // SAFETY: within what the system has just made, for us alone.
            unsafe { start.add(at).write_volatile(1) };
        }
        // SAFETY: made above in this size, and not used any more.
        kernel(unsafe { mach_vm_deallocate(mach_task_self_, place, PIECE) })?;
    }
    Ok(())
}

/// Copies of memory that is there already are not held against the limit. Each page becomes the helper's own as soon as it
/// is written to.
pub(crate) fn take_uncounted(bytes: u64) -> io::Result<()> {
    const PIECE: usize = 16 << 20;
    // The larger one of the two that Macs have.
    const PAGE: usize = 16_384;
    let mut source = vec![1_u8; PIECE + PAGE];
    let start = source.as_mut_ptr().align_offset(PAGE);
    let source = source[start..].as_ptr().expose_provenance() as u64;
    for _ in 0..bytes / PIECE as u64 {
        let (mut place, mut now, mut most) = (0_u64, 0, 0);
        // SAFETY: places for the three answers, and a source of the size that is said, at the start of a page.
        let result = unsafe {
            mach_vm_remap(
                mach_task_self_,
                &raw mut place,
                PIECE as u64,
                0,
                ANYWHERE,
                mach_task_self_,
                source,
                1,
                &raw mut now,
                &raw mut most,
                COPIED_TO_CHILDREN,
            )
        };
        kernel(result)?;
        let place = std::ptr::with_exposed_provenance_mut::<u8>(usize::try_from(place).unwrap());
        for offset in (0..PIECE).step_by(4096) {
            // SAFETY: within what the system has just made, for us alone.
            unsafe { place.add(offset).write_volatile(2) };
        }
    }
    Ok(())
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
