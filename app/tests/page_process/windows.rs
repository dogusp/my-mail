//! A token that is asked twice, the second time for somebody who has no rights; the lowest integrity, below everything the
//! user has; and a job.
#![allow(unsafe_code)]

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, IsTokenRestricted,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TokenIntegrityLevel,
};
use windows::Win32::System::JobObjects::IsProcessInJob;
use windows::Win32::System::SystemServices::SECURITY_MANDATORY_UNTRUSTED_RID;
use windows::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows::core::{BOOL, PWSTR};

pub(super) fn end(pid: u32) {
    // SAFETY: a plain system call.
    let process = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
            false,
            pid,
        )
    }
    .expect("the process runs");
    let name = name(process);
    assert!(
        name.ends_with("QtWebEngineProcess.exe") || name.ends_with("QtWebEngineProcessd.exe"),
        "not the engine's: {name}"
    );
    let mut token = HANDLE::default();
    // SAFETY: the process is open, and the place outlives the call.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) }.unwrap();
    // SAFETY: the token is open.
    let is_restricted = unsafe { IsTokenRestricted(token) };
    assert!(is_restricted.is_ok(), "has the user's rights");
    // Only a page's process is that low; the engine's others are not.
    assert_eq!(
        integrity(token),
        SECURITY_MANDATORY_UNTRUSTED_RID.cast_unsigned(),
        "reaches what the user has"
    );
    let mut is_in_job = BOOL::default();
    // SAFETY: the process is open, and the place outlives the call.
    unsafe { IsProcessInJob(process, None, &raw mut is_in_job) }.unwrap();
    assert!(is_in_job.as_bool(), "in no job");
    // SAFETY: the process is the engine's own, as just checked, and both handles are ours.
    unsafe {
        TerminateProcess(process, 1).unwrap();
        CloseHandle(token).unwrap();
        CloseHandle(process).unwrap();
    }
}

fn name(process: HANDLE) -> String {
    let mut name = vec![0; 32_768];
    let mut length = u32::try_from(name.len()).unwrap();
    // SAFETY: the place is as long as said and outlives the call.
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(name.as_mut_ptr()),
            &raw mut length,
        )
    }
    .unwrap();
    String::from_utf16_lossy(&name[..usize::try_from(length).unwrap()])
}

/// The integrity level of the token's process.
fn integrity(token: HANDLE) -> u32 {
    // Of u64, for the pointer in it.
    let mut label = [0_u64; 16];
    let mut length = 0;
    // SAFETY: the place is as long as said, aligned for the label, and outlives all that points into it.
    unsafe {
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(label.as_mut_ptr().cast()),
            u32::try_from(size_of_val(&label)).unwrap(),
            &raw mut length,
        )
        .unwrap();
        let level = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let last = *GetSidSubAuthorityCount(level) - 1;
        *GetSidSubAuthority(level, u32::from(last))
    }
}
