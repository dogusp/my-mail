//! The small parts of a lock that are the same on Linux and macOS.

use std::io;

use rustix::io::Errno;
use rustix::process::{Resource, Rlimit};

use crate::{Refusal, Step};

/// A step that failed with this error.
pub(super) fn at(step: Step) -> impl Fn(Errno) -> Refusal {
    move |error| Refusal {
        step,
        code: error.raw_os_error(),
    }
}

/// The same for an error of the standard library.
pub(super) fn failed(step: Step, error: &io::Error) -> Refusal {
    Refusal {
        step,
        code: error.raw_os_error().unwrap_or(0),
    }
}

/// Sets a limit so that it cannot be raised again.
pub(super) fn limit(resource: Resource, value: u64) -> Result<(), Errno> {
    rustix::process::setrlimit(
        resource,
        Rlimit {
            current: Some(value),
            maximum: Some(value),
        },
    )
}

/// Whether something failed, and with this error: any other would mean that something else stood in the way.
pub(super) fn denied<T>(attempt: io::Result<T>, by: Errno) -> Result<(), Refusal> {
    match attempt {
        Err(error) if error.raw_os_error() == Some(by.raw_os_error()) => Ok(()),
        Err(error) => Err(failed(Step::Proof, &error)),
        Ok(_) => Err(Refusal {
            step: Step::Proof,
            code: 0,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One lock must not be taken for another.
    #[test]
    fn a_lock_is_proven_only_by_its_own_error() {
        let fails = |with: Errno| Err::<(), _>(io::Error::from(with));
        assert_eq!(denied(fails(Errno::NOSYS), Errno::NOSYS), Ok(()));
        for (attempt, code) in [
            (fails(Errno::ACCESS), Errno::ACCESS.raw_os_error()),
            (fails(Errno::MFILE), Errno::MFILE.raw_os_error()),
            (Err(io::ErrorKind::Other.into()), 0),
            (Ok(()), 0),
        ] {
            let step = Step::Proof;
            assert_eq!(denied(attempt, Errno::NOSYS), Err(Refusal { step, code }));
        }
    }
}
