//! The system calls a helper has left.
//!
//! A list of what is allowed; everything else fails as if the kernel did not know it (`ENOSYS`), which is what
//! libraries are written to cope with. Calls that no honest helper makes, not even to try, end the process.

use std::collections::BTreeMap;

use seccompiler::{
    BpfProgram, Error, SeccompAction, SeccompCmpArgLen, SeccompCmpOp, SeccompCondition,
    SeccompFilter, SeccompRule, TargetArch,
};

type Rules = BTreeMap<i64, Vec<SeccompRule>>;

/// What may be called with any arguments: reading and writing what is open, memory, signals, the end.
const ALLOWED: &[i64] = &[
    libc::SYS_read,
    libc::SYS_readv,
    libc::SYS_pread64,
    libc::SYS_write,
    libc::SYS_writev,
    libc::SYS_lseek,
    libc::SYS_fstat,
    libc::SYS_close,
    libc::SYS_ppoll,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_poll,
    libc::SYS_brk,
    libc::SYS_munmap,
    libc::SYS_mremap,
    // Keys stay out of the swap space.
    libc::SYS_mlock,
    libc::SYS_mlock2,
    libc::SYS_munlock,
    libc::SYS_rt_sigaction,
    libc::SYS_rt_sigprocmask,
    libc::SYS_rt_sigreturn,
    libc::SYS_sigaltstack,
    libc::SYS_restart_syscall,
    libc::SYS_getpid,
    libc::SYS_gettid,
    libc::SYS_getrandom,
    libc::SYS_nanosleep,
    libc::SYS_gettimeofday,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_time,
    libc::SYS_sched_yield,
    libc::SYS_exit,
    libc::SYS_exit_group,
];

/// What ends the process: other programs, other processes, connections, and the kernel's side doors.
const FATAL: &[i64] = &[
    libc::SYS_execve,
    libc::SYS_execveat,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_fork,
    #[cfg(target_arch = "x86_64")]
    libc::SYS_vfork,
    libc::SYS_ptrace,
    libc::SYS_process_vm_readv,
    libc::SYS_process_vm_writev,
    libc::SYS_pidfd_getfd,
    libc::SYS_kill,
    libc::SYS_tkill,
    libc::SYS_pidfd_send_signal,
    libc::SYS_socket,
    libc::SYS_socketpair,
    libc::SYS_connect,
    libc::SYS_bind,
    libc::SYS_listen,
    libc::SYS_accept,
    libc::SYS_accept4,
    libc::SYS_sendto,
    libc::SYS_sendmsg,
    libc::SYS_sendmmsg,
    libc::SYS_recvmsg,
    libc::SYS_io_uring_setup,
    libc::SYS_bpf,
    libc::SYS_perf_event_open,
    libc::SYS_userfaultfd,
    libc::SYS_add_key,
    libc::SYS_request_key,
    libc::SYS_keyctl,
    libc::SYS_mount,
    libc::SYS_umount2,
    libc::SYS_unshare,
    libc::SYS_setns,
    libc::SYS_chroot,
    libc::SYS_pivot_root,
    libc::SYS_init_module,
    libc::SYS_finit_module,
    libc::SYS_kexec_load,
];

/// One argument, by its place, compared in its lower 32 bits: that is how wide these are.
fn condition(place: u8, how: SeccompCmpOp, value: u64) -> Result<SeccompCondition, Error> {
    Ok(SeccompCondition::new(
        place,
        SeccompCmpArgLen::Dword,
        how,
        value,
    )?)
}

/// The same as the only condition.
fn argument(place: u8, how: SeccompCmpOp, value: u64) -> Result<SeccompRule, Error> {
    Ok(SeccompRule::new(vec![condition(place, how, value)?])?)
}

/// Allowed with some arguments only.
#[allow(clippy::cast_sign_loss)] // All these numbers are positive.
fn conditions(process: u32) -> Result<Rules, Error> {
    // Memory is never made executable: no new code.
    let no_code = || argument(2, SeccompCmpOp::MaskedEq(libc::PROT_EXEC as u64), 0);
    let one_of = |place, numbers: &[i32]| -> Result<Vec<_>, Error> {
        numbers
            .iter()
            .map(|number| argument(place, SeccompCmpOp::Eq, *number as u64))
            .collect()
    };
    // What is behind a handle stays as it is, since others may have the same: no `F_SETFL`, no locks.
    let files = one_of(
        1,
        &[
            libc::F_GETFD,
            libc::F_SETFD,
            libc::F_GETFL,
            libc::F_DUPFD_CLOEXEC,
        ],
    )?;
    // Giving memory back, and keeping keys out of a dump. Not the advice that costs others something: merging
    // pages, huge ones, taking them out of use.
    let advice = one_of(
        2,
        &[libc::MADV_DONTNEED, libc::MADV_FREE, libc::MADV_DONTDUMP],
    )?;
    // Waiting and waking, as locks, `Once` and condition variables do it. Not the locks that lend their holder
    // priority, a part of the kernel with many old faults.
    let flags = libc::FUTEX_PRIVATE_FLAG | libc::FUTEX_CLOCK_REALTIME;
    let locks = [
        libc::FUTEX_WAIT,
        libc::FUTEX_WAKE,
        libc::FUTEX_WAIT_BITSET,
        libc::FUTEX_WAKE_BITSET,
    ]
    .into_iter()
    .map(|what| {
        argument(
            1,
            SeccompCmpOp::MaskedEq(u64::from(!flags as u32)),
            what as u64,
        )
    })
    .collect::<Result<Vec<_>, _>>()?;
    // The time, and the time this process has used. A negative number is the clock of another process; compared
    // without a sign it is a large one.
    let clocks = || argument(0, SeccompCmpOp::Le, libc::CLOCK_BOOTTIME as u64);
    Ok(BTreeMap::from([
        (libc::SYS_mmap, vec![no_code()?]),
        (libc::SYS_mprotect, vec![no_code()?]),
        (libc::SYS_fcntl, files),
        (libc::SYS_madvise, advice),
        (libc::SYS_futex, locks),
        (libc::SYS_clock_gettime, vec![clocks()?]),
        (libc::SYS_clock_getres, vec![clocks()?]),
        (
            libc::SYS_clock_nanosleep,
            one_of(0, &[libc::CLOCK_REALTIME, libc::CLOCK_MONOTONIC])?,
        ),
        // How many processors it may use itself, not whether another process is there.
        (libc::SYS_sched_getaffinity, one_of(0, &[0])?),
        // One signal, and only to itself: that is how a program aborts.
        (
            libc::SYS_tgkill,
            vec![SeccompRule::new(vec![
                condition(0, SeccompCmpOp::Eq, process.into())?,
                condition(2, SeccompCmpOp::Eq, libc::SIGABRT as u64)?,
            ])?],
        ),
    ]))
}

/// Both filters, in the order they have to be put in place: the second one forbids putting in any other.
#[allow(clippy::cast_sign_loss)] // Error numbers are positive.
pub(super) fn filters(process: u32) -> Result<[BpfProgram; 2], Error> {
    let system: TargetArch = std::env::consts::ARCH.try_into()?;
    let any = |calls: &[i64]| -> Rules { calls.iter().map(|call| (*call, Vec::new())).collect() };
    let fatal = SeccompFilter::new(
        any(FATAL),
        SeccompAction::Allow,
        SeccompAction::KillProcess,
        system,
    )?;
    let mut allowed = any(ALLOWED);
    allowed.extend(conditions(process)?);
    let allowed = SeccompFilter::new(
        allowed,
        SeccompAction::Errno(libc::ENOSYS as u32),
        SeccompAction::Allow,
        system,
    )?;
    Ok([fatal.try_into()?, allowed.try_into()?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_filters_can_be_built_and_fit_into_the_kernel() {
        for filter in filters(4711).unwrap() {
            assert!((10..=4096).contains(&filter.len()), "{}", filter.len());
        }
    }

    #[test]
    fn no_call_is_allowed_and_fatal_at_once() {
        for call in ALLOWED {
            assert!(!FATAL.contains(call), "{call}");
        }
        for call in conditions(1).unwrap().keys() {
            assert!(!FATAL.contains(call) && !ALLOWED.contains(call), "{call}");
        }
    }

    #[test]
    fn nothing_that_opens_a_file_or_makes_a_process_is_allowed() {
        for call in [
            libc::SYS_openat,
            libc::SYS_openat2,
            libc::SYS_clone,
            libc::SYS_clone3,
            libc::SYS_prctl,
            libc::SYS_prlimit64,
            libc::SYS_seccomp,
            libc::SYS_ioctl,
            libc::SYS_memfd_create,
        ] {
            assert!(!ALLOWED.contains(&call), "{call}");
        }
    }
}
