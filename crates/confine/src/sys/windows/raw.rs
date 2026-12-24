//! What Windows offers only as calls without a safe function anywhere: tokens, containers, jobs, and a process with
//! all of them. Everything here owns what it holds and gives it back, so `mod.rs` needs no `unsafe`.
#![allow(unsafe_code)]

use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io;
use std::mem::{size_of, size_of_val};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Wdk::Foundation::{NtQueryObject, ObjectBasicInformation};
use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_NO_TOKEN, GENERIC_READ, HANDLE, HANDLE_FLAG_INHERIT,
    INVALID_HANDLE_VALUE, SetHandleInformation, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows_sys::Win32::Security::{
    CreateRestrictedToken, CreateWellKnownSid, DACL_SECURITY_INFORMATION, DISABLE_MAX_PRIVILEGE,
    DuplicateTokenEx, FreeSid, GetKernelObjectSecurity, GetTokenInformation, IsTokenRestricted,
    PSID, RevertToSelf, SECURITY_ATTRIBUTES, SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES,
    SecurityImpersonation, TOKEN_ALL_ACCESS, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_GROUPS,
    TOKEN_INFORMATION_CLASS, TOKEN_QUERY, TOKEN_USER, TokenCapabilities, TokenGroups,
    TokenImpersonation, TokenImpersonationLevel, TokenIsAppContainer, TokenUser, WinNullSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK, GetFileType, ReOpenFile,
};
use windows_sys::Win32::System::Console::{
    STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode,
};
#[cfg(test)]
use windows_sys::Win32::System::ErrorReporting::WerGetFlags;
use windows_sys::Win32::System::ErrorReporting::{
    WER_FAULT_REPORTING_FLAG_NOHEAP, WerAddExcludedApplication, WerSetFlags,
};
use windows_sys::Win32::System::JobObjects::{
    CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    JOB_OBJECT_LIMIT_PROCESS_TIME, JOB_OBJECT_UILIMIT_DESKTOP, JOB_OBJECT_UILIMIT_DISPLAYSETTINGS,
    JOB_OBJECT_UILIMIT_EXITWINDOWS, JOB_OBJECT_UILIMIT_GLOBALATOMS, JOB_OBJECT_UILIMIT_HANDLES,
    JOB_OBJECT_UILIMIT_READCLIPBOARD, JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS,
    JOB_OBJECT_UILIMIT_WRITECLIPBOARD, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JOBOBJECT_BASIC_LIMIT_INFORMATION, JOBOBJECT_BASIC_UI_RESTRICTIONS,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOBOBJECTINFOCLASS, JobObjectBasicAccountingInformation,
    JobObjectBasicUIRestrictions, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_EXECUTE_READWRITE, VirtualAlloc, VirtualFree,
    VirtualLock, VirtualUnlock,
};
use windows_sys::Win32::System::SystemServices::{SE_GROUP_INTEGRITY, SE_GROUP_LOGON_ID};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, DETACHED_PROCESS,
    DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
    GetCurrentThread, GetExitCodeProcess, GetProcessMitigationPolicy,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcessToken,
    OpenThreadToken, PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, PROCESS_MITIGATION_POLICY,
    ProcessChildProcessPolicy, ProcessDynamicCodePolicy, ProcessSystemCallDisablePolicy,
    ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOEXW, SetThreadToken, TerminateProcess,
    UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows_sys::Win32::System::WindowsProgramming::{
    PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT, PROCESS_CREATION_CHILD_PROCESS_RESTRICTED,
    PUBLIC_OBJECT_BASIC_INFORMATION,
};
use windows_sys::core::HRESULT;

/// The size of a structure as Windows wants it. All of them are small.
#[allow(clippy::cast_possible_truncation)]
const fn size<T>() -> u32 {
    size_of::<T>() as u32
}

fn check(done: i32) -> io::Result<()> {
    if done == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// The same for calls that give an error itself and not only a no.
fn fine(result: HRESULT) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::from_raw_os_error(result))
    } else {
        Ok(())
    }
}

/// Takes a handle a call has just made.
fn own(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the callers give what a call made for them a moment ago: it is open, and nobody else has it.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Text as Windows takes it, with a zero at the end.
fn wide(text: impl AsRef<OsStr>) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = text.as_ref().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    wide.push(0);
    Ok(wide)
}

/// The name of a container: what Windows gives access to, or does not.
pub(super) struct Container(PSID);

// SAFETY: it is memory that is only read after it was made, and freed once.
unsafe impl Send for Container {}

impl Drop for Container {
    fn drop(&mut self) {
        // SAFETY: made by one of the two calls below, which say to free it with this one, and used by nobody any more.
        unsafe { FreeSid(self.0) };
    }
}

impl Container {
    /// The container of this name, made for this user if there is none yet. Without any capability.
    pub(super) fn of(name: &str, about: &str) -> io::Result<Self> {
        let (name, about) = (wide(name)?, wide(about)?);
        let mut sid: PSID = null_mut();
        // SAFETY: three texts that end with a zero, no list of capabilities, and a place for the answer.
        let made = unsafe {
            let about = about.as_ptr();
            CreateAppContainerProfile(name.as_ptr(), about, about, null(), 0, &raw mut sid)
        };
        let result = if win32(made) == ERROR_ALREADY_EXISTS.cast_signed() {
            // SAFETY: a text that ends with a zero, and a place for the answer.
            unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &raw mut sid) }
        } else {
            made
        };
        if result < 0 || sid.is_null() {
            return Err(io::Error::from_raw_os_error(win32(result)));
        }
        Ok(Self(sid))
    }
}

/// The number of an error in the form it has everywhere else, if it is one of those.
fn win32(result: i32) -> i32 {
    const FROM_WIN32: u32 = 0x8007_0000;
    let bits = result.cast_unsigned();
    if bits & 0xffff_0000 == FROM_WIN32 {
        (bits & 0xffff).cast_signed()
    } else {
        result
    }
}

/// What a token says of itself, for the classes whose answer begins with a structure and may be longer than it. The
/// memory is aligned for all of them.
fn told(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut length = 0;
    // SAFETY: with no room it only says how much it needs.
    unsafe { GetTokenInformation(token.as_raw_handle(), class, null_mut(), 0, &raw mut length) };
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut room = vec![0_u64; (length as usize).div_ceil(8)];
    // SAFETY: the room is at least as long as is said.
    check(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            room.as_mut_ptr().cast(),
            length,
            &raw mut length,
        )
    })?;
    Ok(room)
}

/// The groups in an answer of [`told`]. They point into it.
fn groups(told: &[u64]) -> &[SID_AND_ATTRIBUTES] {
    if size_of_val(told) < size_of::<TOKEN_GROUPS>() {
        return &[];
    }
    // SAFETY: Windows wrote this structure there, with as many groups behind it as its first field says; the memory is
    // aligned for it, and lives as long as what is given back.
    unsafe {
        let all = told.as_ptr().cast::<TOKEN_GROUPS>();
        let first = (&raw const (*all).Groups).cast::<SID_AND_ATTRIBUTES>();
        std::slice::from_raw_parts(first, (*all).GroupCount as usize)
    }
}

/// One number a token says of itself.
fn number(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<u32> {
    let (mut number, mut length) = (0_u32, 0);
    // SAFETY: a place of the size that is said.
    check(unsafe {
        let place = (&raw mut number).cast();
        GetTokenInformation(token.as_raw_handle(), class, place, 4, &raw mut length)
    })?;
    Ok(number)
}

fn process_token(process: HANDLE, access: u32) -> io::Result<OwnedHandle> {
    let mut token = null_mut();
    // SAFETY: the handle is a process of ours or stands for this one, and there is a place for the answer.
    check(unsafe { OpenProcessToken(process, access, &raw mut token) })?;
    own(token)
}

/// Which of the two tokens of a helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rights {
    /// Those it starts with, in its first thread alone: all of the user's. The container takes away what matters.
    ToStart,
    /// Those of the process: none. Every group and the user himself count only where they are denied something, and
    /// beside that each access has to be allowed to nobody as well, which no object does.
    None,
}

/// A copy of my-mail's own token with fewer rights.
pub(super) fn token(rights: Rights) -> io::Result<OwnedHandle> {
    let access = TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY;
    // SAFETY: takes nothing, and gives a number that stands for this process.
    let own_token = process_token(unsafe { GetCurrentProcess() }, access)?;
    let user = told(&own_token, TokenUser)?;
    // SAFETY: Windows wrote this structure there, and the memory is aligned for it.
    let user = unsafe { (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let all = told(&own_token, TokenGroups)?;
    let has = |group: &SID_AND_ATTRIBUTES, what: i32| {
        group.Attributes & what.cast_unsigned() == what.cast_unsigned()
    };
    let named = |sid| SID_AND_ATTRIBUTES {
        Sid: sid,
        Attributes: 0,
    };
    let groups = groups(&all)
        .iter()
        .filter(|group| !has(group, SE_GROUP_INTEGRITY));

    // The longest there is has 68 bytes.
    let (mut nobody, mut length) = ([0_u64; 9], 72);
    // SAFETY: a place of the size that is said.
    check(unsafe {
        let place = nobody.as_mut_ptr().cast();
        CreateWellKnownSid(WinNullSid, null_mut(), place, &raw mut length)
    })?;

    let (flags, denied, needed): (_, Vec<_>, Vec<_>) = match rights {
        // It has to be a restricted one too: a process with a restricted token may not act with any other.
        Rights::ToStart => {
            let groups = groups.map(|group| named(group.Sid));
            (0, vec![], groups.chain([named(user)]).collect())
        }
        Rights::None => {
            let groups = groups.filter(|group| !has(group, SE_GROUP_LOGON_ID));
            let groups = groups.map(|group| named(group.Sid));
            (
                DISABLE_MAX_PRIVILEGE,
                groups.chain([named(user)]).collect(),
                vec![named(nobody.as_mut_ptr().cast())],
            )
        }
    };
    let count = |list: &[_]| u32::try_from(list.len()).map_err(io::Error::other);
    let mut token = null_mut();
    // SAFETY: two lists of the lengths that are said, whose names lie in `user`, `all` and `nobody`, all still there.
    check(unsafe {
        CreateRestrictedToken(
            own_token.as_raw_handle(),
            flags,
            count(&denied)?,
            denied.as_ptr(),
            0,
            null(),
            count(&needed)?,
            needed.as_ptr(),
            &raw mut token,
        )
    })?;
    own(token)
}

/// A job: the limits of a helper, which ends when my-mail has closed its last handle to it.
pub(super) struct Job(OwnedHandle);

const LIMITS: u32 = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
    | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
    | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    | JOB_OBJECT_LIMIT_PROCESS_MEMORY
    | JOB_OBJECT_LIMIT_PROCESS_TIME;
const WINDOWS: u32 = JOB_OBJECT_UILIMIT_DESKTOP
    | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
    | JOB_OBJECT_UILIMIT_EXITWINDOWS
    | JOB_OBJECT_UILIMIT_GLOBALATOMS
    | JOB_OBJECT_UILIMIT_HANDLES
    | JOB_OBJECT_UILIMIT_READCLIPBOARD
    | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
    | JOB_OBJECT_UILIMIT_WRITECLIPBOARD;

/// So many of Windows' ticks are a second.
const TICKS: i64 = 10_000_000;

fn limits(memory: u64, seconds: u32) -> JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
            PerProcessUserTimeLimit: i64::from(seconds) * TICKS,
            LimitFlags: LIMITS,
            ActiveProcessLimit: 1,
            ..Default::default()
        },
        ProcessMemoryLimit: usize::try_from(memory).unwrap_or(usize::MAX),
        ..Default::default()
    }
}

/// What a job says of itself: of `None`, the innermost one this process is in.
fn asked<T: Default>(job: Option<&OwnedHandle>, class: JOBOBJECTINFOCLASS) -> io::Result<T> {
    let job = job.map_or(null_mut(), AsRawHandle::as_raw_handle);
    let mut answer = T::default();
    // SAFETY: the callers name the structure that belongs to the class, and its size is said.
    check(unsafe {
        let place = (&raw mut answer).cast();
        QueryInformationJobObject(job, class, place, size::<T>(), null_mut())
    })?;
    Ok(answer)
}

impl Job {
    pub(super) fn new(memory: u64, seconds: u32) -> io::Result<Self> {
        // SAFETY: without a name and with the usual rights, which leave it to this user.
        let job = own(unsafe { CreateJobObjectW(null(), null()) })?;
        let limits = limits(memory, seconds);
        let windows = JOBOBJECT_BASIC_UI_RESTRICTIONS {
            UIRestrictionsClass: WINDOWS,
        };
        // SAFETY: each structure is the one that belongs to the class, and its size is said.
        unsafe {
            let limits = (&raw const limits).cast();
            let length = size::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>();
            check(SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                limits,
                length,
            ))?;
            let windows = (&raw const windows).cast();
            let length = size::<JOBOBJECT_BASIC_UI_RESTRICTIONS>();
            check(SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectBasicUIRestrictions,
                windows,
                length,
            ))?;
        }
        Ok(Self(job))
    }

    /// Ends all that is in it.
    pub(super) fn end(&self) {
        // SAFETY: a job of ours. It fails only if there is nothing in it any more.
        unsafe { TerminateJobObject(self.0.as_raw_handle(), 1) };
    }

    /// The processor time used in it: by the program, and by Windows for it. In seconds, rounded down.
    pub(super) fn used(&self) -> io::Result<(u64, u64)> {
        let class = JobObjectBasicAccountingInformation;
        let all: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = asked(Some(&self.0), class)?;
        let seconds = |ticks: i64| u64::try_from(ticks / TICKS).unwrap_or(0);
        let whole = all.TotalUserTime.saturating_add(all.TotalKernelTime);
        Ok((seconds(all.TotalUserTime), seconds(whole)))
    }
}

/// Whether this process is in a job with these limits, by its own word.
pub(super) fn is_limited(memory: u64, seconds: u32) -> io::Result<bool> {
    let class = JobObjectExtendedLimitInformation;
    let is: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = asked(None, class)?;
    let class = JobObjectBasicUIRestrictions;
    let windows: JOBOBJECT_BASIC_UI_RESTRICTIONS = asked(None, class)?;
    let should = limits(memory, seconds);
    let (basic, right) = (is.BasicLimitInformation, should.BasicLimitInformation);
    // Windows counts memory in whole pages.
    let pages = |bytes: usize| bytes / super::PAGE;
    Ok(basic.LimitFlags & LIMITS == LIMITS
        && basic.ActiveProcessLimit == right.ActiveProcessLimit
        && basic.PerProcessUserTimeLimit == right.PerProcessUserTimeLimit
        && pages(is.ProcessMemoryLimit) == pages(should.ProcessMemoryLimit)
        && windows.UIRestrictionsClass & WINDOWS == WINDOWS)
}

/// What a process is made with besides its program.
pub(super) struct With<'a> {
    /// The token of the process.
    pub(super) token: &'a OwnedHandle,
    pub(super) container: &'a Container,
    pub(super) job: &'a Job,
    /// The three standard handles: read from, written to, and the file. Nothing else goes into the process.
    pub(super) handles: Option<[&'a File; 3]>,
    /// The bits of `PROCESS_CREATION_MITIGATION_POLICY`.
    pub(super) mitigations: u64,
    /// Whether what Windows gives to all containers is taken away from this one.
    pub(super) is_strict: bool,
    /// The environment, names and values.
    pub(super) environment: &'a [(&'a str, &'a OsStr)],
}

/// The list of what a process is made with. It points to values that have to outlive it.
struct Attributes(Vec<u64>);

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut length = 0;
        // SAFETY: with no room it only says how much it needs.
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &raw mut length) };
        if length == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut room = vec![0_u64; length.div_ceil(8)];
        let list = room.as_mut_ptr().cast();
        // SAFETY: the room is at least as long as is said.
        check(unsafe { InitializeProcThreadAttributeList(list, count, 0, &raw mut length) })?;
        Ok(Self(room))
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.0.as_mut_ptr().cast()
    }

    /// Adds one.
    ///
    /// # Safety
    /// The value is of the type that belongs to this attribute, and is there, unmoved, until the process is made.
    unsafe fn add<T: ?Sized>(&mut self, attribute: u32, value: &T) -> io::Result<()> {
        let list = self.list();
        // SAFETY: the list was made ready in `new`; the value is as the caller promises, and its size is said.
        check(unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                attribute as usize,
                (&raw const *value).cast(),
                size_of_val(value),
                null_mut(),
                null(),
            )
        })
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was made ready in `new`, and its memory is freed after this.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

/// Lets a handle be given to a process that is started.
fn may_go(file: &File, may: bool) -> io::Result<()> {
    let flag = if may { HANDLE_FLAG_INHERIT } else { 0 };
    // SAFETY: an open handle of ours.
    check(unsafe { SetHandleInformation(file.as_raw_handle(), HANDLE_FLAG_INHERIT, flag) })
}

/// A process that has not run yet. Dropped, it is ended.
pub(super) struct Held {
    process: Option<OwnedHandle>,
    thread: OwnedHandle,
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(process) = &self.process {
            // SAFETY: a process of ours.
            unsafe { TerminateProcess(process.as_raw_handle(), 1) };
        }
    }
}

/// Makes a process that waits for [`Held::go`].
pub(super) fn make(program: &Path, with: &With<'_>) -> io::Result<Held> {
    let name = wide(program)?;
    // The call may write into it. A path has no quotes.
    let mut line = wide(format!("\"{}\"", program.display()))?;
    let mut environment = Vec::new();
    for (key, value) in with.environment {
        let mut one = std::ffi::OsString::from(key);
        one.push("=");
        one.push(value);
        environment.extend(wide(one)?);
    }
    environment.push(0);
    let folder = wide(super::folder())?;

    // Everything the list points to, first: it has to be there longer than the list.
    let capabilities = SECURITY_CAPABILITIES {
        AppContainerSid: with.container.0,
        ..Default::default()
    };
    let strict = PROCESS_CREATION_ALL_APPLICATION_PACKAGES_OPT_OUT;
    let children = PROCESS_CREATION_CHILD_PROCESS_RESTRICTED;
    let jobs = [with.job.0.as_raw_handle()];
    let handles: Vec<HANDLE> = with
        .handles
        .iter()
        .flatten()
        .map(|file| file.as_raw_handle())
        .collect();
    let mut attributes = Attributes::new(6)?;
    // SAFETY: each value is of the type Windows' documentation names for its attribute, and is a variable of this function,
    // which `attributes` does not outlive.
    unsafe {
        attributes.add(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, &capabilities)?;
        attributes.add(PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, &children)?;
        attributes.add(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
        if with.is_strict {
            let policy = PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY;
            attributes.add(policy, &strict)?;
        }
        if with.mitigations != 0 {
            let policy = PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY;
            attributes.add(policy, &with.mitigations)?;
        }
        if !handles.is_empty() {
            attributes.add(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles[..])?;
        }
    }
    let mut start = STARTUPINFOEXW::default();
    start.StartupInfo.cb = size::<STARTUPINFOEXW>();
    start.lpAttributeList = attributes.list();
    if let [input, output, file] = handles[..] {
        start.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        start.StartupInfo.hStdInput = input;
        start.StartupInfo.hStdOutput = output;
        start.StartupInfo.hStdError = file;
    }

    let flags = CREATE_SUSPENDED
        | CREATE_UNICODE_ENVIRONMENT
        | DETACHED_PROCESS
        | EXTENDED_STARTUPINFO_PRESENT;
    let mut made = PROCESS_INFORMATION::default();
    // Any other process that my-mail starts at this very moment, and that takes all it can get, would have them as well.
    // That is why they can be given away for this moment only.
    for file in with.handles.iter().flatten() {
        may_go(file, true)?;
    }
    // SAFETY: the texts end with a zero, the environment with two; the larger structure is announced by its size and by
    // a flag; the handles are open, and there is a place for the answer.
    let result = check(unsafe {
        CreateProcessAsUserW(
            with.token.as_raw_handle(),
            name.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            i32::from(with.handles.is_some()),
            flags,
            environment.as_ptr().cast::<c_void>(),
            folder.as_ptr(),
            &raw const start.StartupInfo,
            &raw mut made,
        )
    });
    for file in with.handles.iter().flatten() {
        let _ = may_go(file, false);
    }
    result?;
    Ok(Held {
        process: Some(own(made.hProcess)?),
        thread: own(made.hThread)?,
    })
}

impl Held {
    fn process(&self) -> io::Result<HANDLE> {
        let process = self.process.as_ref().map(AsRawHandle::as_raw_handle);
        process.ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    /// A copy of this process's token that a thread can act with.
    pub(super) fn token_to_act_with(&self) -> io::Result<OwnedHandle> {
        let token = process_token(self.process()?, TOKEN_ALL_ACCESS)?;
        // With the same access to it as Windows gave to the one it made for the container.
        let mut length = 0;
        // SAFETY: with no room it only says how much it needs.
        unsafe {
            let token = token.as_raw_handle();
            let what = DACL_SECURITY_INFORMATION;
            GetKernelObjectSecurity(token, what, null_mut(), 0, &raw mut length);
        }
        let mut access = vec![0_u64; (length as usize).div_ceil(8)];
        // SAFETY: the room is at least as long as is said.
        check(unsafe {
            let (token, room) = (token.as_raw_handle(), access.as_mut_ptr().cast());
            let what = DACL_SECURITY_INFORMATION;
            GetKernelObjectSecurity(token, what, room, length, &raw mut length)
        })?;
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size::<SECURITY_ATTRIBUTES>(),
            lpSecurityDescriptor: access.as_mut_ptr().cast(),
            bInheritHandle: 0,
        };
        let mut copy = null_mut();
        // SAFETY: the attributes and what they point to are there, and there is a place for the answer.
        check(unsafe {
            DuplicateTokenEx(
                token.as_raw_handle(),
                TOKEN_ALL_ACCESS,
                &raw const attributes,
                SecurityImpersonation,
                TokenImpersonation,
                &raw mut copy,
            )
        })?;
        own(copy)
    }

    /// Lets its first thread act with this token until it gives it up.
    pub(super) fn act_with(&self, token: &OwnedHandle) -> io::Result<()> {
        let thread = self.thread.as_raw_handle();
        // SAFETY: a thread of ours that has not run yet, and an open token.
        check(unsafe { SetThreadToken(&raw const thread, token.as_raw_handle()) })?;
        // Windows gives a lesser one without a word if the process may not have this one.
        let mut given = null_mut();
        // SAFETY: a thread of ours, and a place for the answer.
        check(unsafe { OpenThreadToken(thread, TOKEN_QUERY, 1, &raw mut given) })?;
        let level = number(&own(given)?, TokenImpersonationLevel)?;
        if level == SecurityImpersonation.cast_unsigned() {
            Ok(())
        } else {
            Err(io::Error::from_raw_os_error(
                windows_sys::Win32::Foundation::ERROR_BAD_IMPERSONATION_LEVEL.cast_signed(),
            ))
        }
    }

    /// Lets it run.
    pub(super) fn go(mut self) -> io::Result<Running> {
        // SAFETY: a thread of ours. It was stopped once, when it was made.
        if unsafe { ResumeThread(self.thread.as_raw_handle()) } == u32::MAX {
            return Err(io::Error::last_os_error());
        }
        let process = self.process.take();
        process
            .map(Running)
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }
}

/// A process that runs, or did.
pub(super) struct Running(OwnedHandle);

impl Running {
    /// Its code, if it has ended.
    pub(super) fn code(&self) -> io::Result<Option<i32>> {
        // SAFETY: a process of ours; it is only looked at.
        if unsafe { WaitForSingleObject(self.0.as_raw_handle(), 0) } != WAIT_OBJECT_0 {
            return Ok(None);
        }
        let mut code = 0;
        // SAFETY: a process of ours, and a place for the answer.
        check(unsafe { GetExitCodeProcess(self.0.as_raw_handle(), &raw mut code) })?;
        Ok(Some(code.cast_signed()))
    }
}

/// What a handle to a file may be used for (`FILE_…` and the general rights).
pub(super) fn access_of(file: &File) -> io::Result<u32> {
    let mut known = PUBLIC_OBJECT_BASIC_INFORMATION::default();
    // SAFETY: an open handle, and the structure that belongs to this question with its size.
    let status = unsafe {
        NtQueryObject(
            file.as_raw_handle(),
            ObjectBasicInformation,
            (&raw mut known).cast(),
            size::<PUBLIC_OBJECT_BASIC_INFORMATION>(),
            null_mut(),
        )
    };
    if status < 0 {
        return Err(io::Error::other(
            "the system does not say how a file is open",
        ));
    }
    Ok(known.GrantedAccess)
}

/// Whether it is a file or a folder, and not a pipe or a device.
pub(super) fn is_on_a_disk(file: &File) -> bool {
    // SAFETY: an open handle, which is only looked at.
    unsafe { GetFileType(file.as_raw_handle()) == FILE_TYPE_DISK }
}

/// The same file once more, for reading alone and with a reading place of its own.
pub(super) fn open_again(file: &File) -> io::Result<File> {
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    // SAFETY: an open handle of a file; the call gives a new one or none.
    let again = unsafe { ReOpenFile(file.as_raw_handle(), GENERIC_READ, share, 0) };
    own(again).map(File::from)
}

/// Keeps these pages out of the swap space, if the system allows it. They have to be whole.
pub(crate) fn keep(pages: &[u8]) -> bool {
    // SAFETY: the range is that of a slice. The call reads and changes nothing in it.
    unsafe { VirtualLock(pages.as_ptr().cast(), pages.len()) != 0 }
}

/// The opposite of [`keep`], for the same pages.
pub(crate) fn let_go(pages: &[u8]) {
    // SAFETY: as above.
    unsafe { VirtualUnlock(pages.as_ptr().cast(), pages.len()) };
}

/// A crash of this process opens no window, and if Windows writes a report about it, what was on the heap is not in it. A
/// damaged heap and `abort` end a program in a way that doesn't look at the first of the two, so it needs the second.
pub(super) fn crash_quietly() -> io::Result<()> {
    // SAFETY: takes a number.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    }
    // SAFETY: takes a number.
    fine(unsafe { WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP) })
}

/// What Windows says of the second of the two.
#[cfg(test)]
pub(super) fn reports_leave_the_heap_out() -> io::Result<bool> {
    let mut flags = 0;
    // SAFETY: this process, and a place for a number.
    fine(unsafe { WerGetFlags(GetCurrentProcess(), &raw mut flags) })?;
    Ok(flags & WER_FAULT_REPORTING_FLAG_NOHEAP != 0)
}

/// Has Windows write no reports about programs with the name of this one, for this user. No administrator is needed for
/// that. It stays in the user's registry until the uninstaller takes it out.
pub(super) fn no_reports_about(program: &Path) -> io::Result<()> {
    let name = wide(program.file_name().ok_or(io::ErrorKind::InvalidInput)?)?;
    // SAFETY: a text that ends with a zero, and a yes or no.
    fine(unsafe { WerAddExcludedApplication(name.as_ptr(), 0) })
}

/// Closes the three standard handles, for C and for Windows, so that what a library prints goes nowhere.
///
/// Only [`begin`](super::begin) calls it, which has its own copies by then.
pub(super) fn close_standard_handles() -> io::Result<()> {
    for (number, handle) in [
        (0, STD_INPUT_HANDLE),
        (1, STD_OUTPUT_HANDLE),
        (2, STD_ERROR_HANDLE),
    ] {
        // SAFETY: C opened these three for the handles my-mail gave. Rust's own streams look for the handle each time and
        // do without one.
        if unsafe { libc::close(number) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: takes a number and no handle.
        check(unsafe { SetStdHandle(handle, null_mut()) })?;
    }
    Ok(())
}

/// What this process is, by the word of its own token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Me {
    pub(super) is_in_a_container: bool,
    pub(super) is_restricted: bool,
    pub(super) capabilities: usize,
}

pub(super) fn me() -> io::Result<Me> {
    // SAFETY: takes nothing, and gives a number that stands for this process.
    let token = process_token(unsafe { GetCurrentProcess() }, TOKEN_QUERY)?;
    let capabilities = told(&token, TokenCapabilities)?;
    Ok(Me {
        is_in_a_container: number(&token, TokenIsAppContainer)? != 0,
        // SAFETY: an open token.
        is_restricted: unsafe { IsTokenRestricted(token.as_raw_handle()) != 0 },
        capabilities: groups(&capabilities).len(),
    })
}

/// Gives up the rights this thread started with, for good: nothing here holds that token any more.
pub(super) fn give_up() -> io::Result<()> {
    // SAFETY: takes nothing.
    check(unsafe { RevertToSelf() })?;
    let mut token = null_mut();
    // SAFETY: a number that stands for this thread, and a place for the answer.
    if unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &raw mut token) } != 0 {
        drop(own(token));
        return Err(io::Error::from_raw_os_error(0));
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_NO_TOKEN.cast_signed()) {
        Ok(())
    } else {
        Err(error)
    }
}

/// What a process does without from its start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Without {
    NewCode,
    Windows,
    Children,
}

/// Whether this process does without something, by Windows' own word.
pub(super) fn is_without(what: Without) -> io::Result<bool> {
    let policy: PROCESS_MITIGATION_POLICY = match what {
        Without::NewCode => ProcessDynamicCodePolicy,
        Without::Windows => ProcessSystemCallDisablePolicy,
        Without::Children => ProcessChildProcessPolicy,
    };
    let mut flags = 0_u32;
    // SAFETY: the structures of all three are one number of this size, whose lowest bit says yes.
    check(unsafe {
        GetProcessMitigationPolicy(GetCurrentProcess(), policy, (&raw mut flags).cast(), 4)
    })?;
    Ok(flags & 1 == 1)
}

/// Tries to have memory that is written and run.
pub(super) fn new_code() -> io::Result<()> {
    // SAFETY: a page of its own, which nobody uses, and which is given back.
    unsafe {
        let kind = MEM_COMMIT | MEM_RESERVE;
        let page = VirtualAlloc(null(), super::PAGE, kind, PAGE_EXECUTE_READWRITE);
        if page.is_null() {
            return Err(io::Error::last_os_error());
        }
        VirtualFree(page, 0, MEM_RELEASE);
    }
    Ok(())
}
