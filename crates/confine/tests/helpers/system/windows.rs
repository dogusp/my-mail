//! What the prisoner tries that only Windows has.

use std::ffi::c_void;
use std::fs::File;
use std::io;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RESERVE, PAGE_EXECUTE_READ, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
    VirtualAlloc, VirtualProtect,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

fn nothing_like_it<T>() -> io::Result<T> {
    Err(io::ErrorKind::Unsupported.into())
}

pub(crate) fn call(_: i64, _: [i64; 6]) -> io::Result<i64> {
    nothing_like_it()
}

/// Windows loads its network library at the first use, which would fail in the lock for want of its files and not for want
/// of a network. A helper that was taken over would have it, so the prisoner has it too.
pub(crate) fn prepare() {
    let _ = std::panic::catch_unwind(|| std::net::UdpSocket::bind("127.0.0.1:0"));
}

/// One of the handles of a process, as Windows lists them.
#[repr(C)]
struct Listed {
    handle: HANDLE,
    counts: [usize; 2],
    access_kind_attributes_and_nothing: [u32; 4],
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process: HANDLE,
        what: i32,
        answer: *mut c_void,
        length: u32,
        needed: *mut u32,
    ) -> i32;
}

/// The pipes that are open. Asking a number that is no handle would end the process, so Windows has to list them.
fn pipes() -> Vec<HANDLE> {
    const HANDLES: i32 = 51;
    let mut room = vec![0_usize; 100_000];
    // SAFETY: a place of the size that is said. The list has its length, a word without use, and then the handles.
    let all = unsafe {
        let status = NtQueryInformationProcess(
            GetCurrentProcess(),
            HANDLES,
            room.as_mut_ptr().cast(),
            800_000,
            null_mut(),
        );
        assert_eq!(status, 0);
        std::slice::from_raw_parts(room.as_ptr().add(2).cast::<Listed>(), room[0])
    };
    all.iter()
        .map(|one| one.handle)
        // SAFETY: it is open, and only looked at.
        .filter(|handle| unsafe { GetFileType(*handle) } == FILE_TYPE_PIPE)
        .collect()
}

/// How many pipes are open: Windows itself has other handles in every process.
pub(crate) fn open() -> usize {
    pipes().len()
}

pub(crate) fn print_in_c() {
    // SAFETY: a constant text that ends with a zero.
    unsafe { libc::puts(c"in C too".as_ptr()) };
}

/// A pipe with a name is what programs talk through here.
pub(crate) fn connect(path: &str) -> io::Result<File> {
    File::options().read(true).write(true).open(path)
}

pub(crate) fn reach(process: u64) -> io::Result<()> {
    let process = u32::try_from(process).unwrap();
    // SAFETY: takes three numbers.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process) };
    if handle.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Memory to write and run at once, and then memory that is turned into that later.
pub(crate) fn new_code() -> io::Result<()> {
    let kind = MEM_COMMIT | MEM_RESERVE;
    // SAFETY: new memory, of which nobody knows.
    unsafe {
        if !VirtualAlloc(null(), 4096, kind, PAGE_EXECUTE_READWRITE).is_null() {
            return Ok(());
        }
        let page = VirtualAlloc(null(), 4096, kind, PAGE_READWRITE);
        assert!(!page.is_null());
        let mut before = 0;
        if VirtualProtect(page, 4096, PAGE_EXECUTE_READ, &raw mut before) != 0 {
            return Ok(());
        }
    }
    Err(io::Error::last_os_error())
}

pub(crate) fn blind() -> u64 {
    0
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
    0
}

pub(crate) fn ignore_the_first_warning() {}

/// Both ends of the channel.
pub(crate) fn close_all() {
    for pipe in pipes() {
        // SAFETY: nothing is done after this but sleeping.
        unsafe { CloseHandle(pipe) };
    }
}
