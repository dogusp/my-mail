//! Putting a file in the place of another, or where no other is.
//!
//! On Windows a file that somebody has open can be neither moved nor replaced, and a virus scanner opens every file that
//! was just written, for a moment. So it is tried again there, for about a second. The other systems never refuse for that.

use std::io;
use std::path::Path;
use std::time::Duration;

#[cfg(unix)]
#[path = "replace/unix.rs"]
mod new;
#[cfg(windows)]
#[path = "replace/windows.rs"]
mod new;

/// How long is waited between the tries: about a second in all.
const PAUSES: [Duration; 7] = [
    Duration::from_millis(10),
    Duration::from_millis(20),
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(300),
    Duration::from_millis(320),
];

/// Gives the file at `from` the name `to`, in place of a file that is there. It can wait for a second: not for a thread
/// that draws or serves others.
///
/// # Errors
///
/// When it cannot be done, on Windows also after waiting.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    while_held(to, || std::fs::rename(from, to))
}

/// Gives the file at `from` the name `to` in one step, unless something has that name. Whoever looks finds either nothing there or the
/// whole file. It can wait as [`rename`] does.
///
/// A few disks cannot do both in one step, such as some that a program of the user's serves. There it is looked first, and what
/// somebody puts there in that moment is replaced.
///
/// # Errors
///
/// [`AlreadyExists`](io::ErrorKind::AlreadyExists) when something has the name, also a folder or a link that leads nowhere; or why it
/// cannot be done.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    while_held(to, || new::rename(from, to))
}

/// Does `replace`, which puts a file in the place of `to`, opens or removes it, and again while somebody has the file open.
///
/// # Errors
///
/// The last one of `replace`.
pub fn while_held<T>(to: &Path, replace: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    tried(replace, |error| is_held(to, error), std::thread::sleep)
}

fn tried<T>(
    mut replace: impl FnMut() -> io::Result<T>,
    is_held: impl Fn(&io::Error) -> bool,
    wait: impl Fn(Duration),
) -> io::Result<T> {
    for pause in PAUSES {
        match replace() {
            Err(error) if is_held(&error) => wait(pause),
            done => return done,
        }
    }
    replace()
}

#[cfg(not(windows))]
fn is_held(_to: &Path, _error: &io::Error) -> bool {
    false
}

#[cfg(windows)]
fn is_held(to: &Path, error: &io::Error) -> bool {
    use windows::Win32::Foundation::{
        ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
    };
    let is = |code: windows::Win32::Foundation::WIN32_ERROR| {
        error.raw_os_error() == Some(code.0.cast_signed())
    };
    // Windows says "access denied" of a file that is open, and also of a folder and a file that is read-only: these stay so.
    let stays = || {
        std::fs::metadata(to).is_ok_and(|there| there.is_dir() || there.permissions().readonly())
    };
    is(ERROR_SHARING_VIOLATION) || is(ERROR_LOCK_VIOLATION) || (is(ERROR_ACCESS_DENIED) && !stays())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::fs;

    use super::*;

    #[test]
    fn it_is_tried_again_only_while_the_file_is_held_and_not_for_ever() {
        let run = |held: usize, last: io::ErrorKind| {
            let (waited, mut calls) = (RefCell::new(Duration::ZERO), 0);
            let done = tried(
                || {
                    calls += 1;
                    if calls <= held {
                        Err(io::ErrorKind::ResourceBusy.into())
                    } else if last == io::ErrorKind::Other {
                        Ok(())
                    } else {
                        Err(last.into())
                    }
                },
                |error| error.kind() == io::ErrorKind::ResourceBusy,
                |pause| *waited.borrow_mut() += pause,
            );
            (done.map_err(|error| error.kind()), calls, waited.take())
        };
        assert_eq!(run(0, io::ErrorKind::Other), (Ok(()), 1, Duration::ZERO));
        assert_eq!(
            run(2, io::ErrorKind::Other),
            (Ok(()), 3, Duration::from_millis(30))
        );
        assert_eq!(
            run(1, io::ErrorKind::NotFound),
            (Err(io::ErrorKind::NotFound), 2, Duration::from_millis(10))
        );
        assert_eq!(
            run(100, io::ErrorKind::Other),
            (Err(io::ErrorKind::ResourceBusy), 8, Duration::from_secs(1))
        );
    }

    #[test]
    fn a_file_takes_the_place_of_another() {
        let place = tempfile::tempdir().unwrap();
        let (new, old) = (place.path().join("new"), place.path().join("old"));
        fs::write(&new, "new").unwrap();
        fs::write(&old, "old").unwrap();
        rename(&new, &old).unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"new");
        assert!(!new.exists());
        assert!(rename(&new, &old).is_err(), "it is not there any more");
    }

    #[test]
    fn a_name_that_is_taken_is_left_alone() {
        let place = tempfile::tempdir().unwrap();
        let at = |name: &str| place.path().join(name);
        let (new, old, folder) = (at("new"), at("old"), at("folder"));
        fs::write(&new, "new").unwrap();
        fs::write(&old, "old").unwrap();
        fs::create_dir(&folder).unwrap();
        for taken in [&old, &folder] {
            let refused = rename_new(&new, taken).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        }
        assert_eq!(fs::read(&old).unwrap(), b"old");
        assert_eq!(fs::read(&new).unwrap(), b"new");
        rename_new(&new, &at("free")).unwrap();
        assert_eq!(fs::read(at("free")).unwrap(), b"new");
        assert!(!new.exists());
        let gone = rename_new(&new, &at("other")).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_somebody_holds_is_waited_for() {
        use std::os::windows::fs::OpenOptionsExt as _;

        let place = tempfile::tempdir().unwrap();
        let (new, old) = (place.path().join("new"), place.path().join("old"));
        fs::write(&new, "new").unwrap();
        fs::write(&old, "old").unwrap();
        // As a scanner opens it: others may read, and nobody may remove it.
        let scan = |path| {
            let mut options = fs::OpenOptions::new();
            options.read(true).share_mode(1).open(path).unwrap()
        };
        for path in [&new, &old] {
            let held = scan(path);
            let refused = rename(&new, &old).unwrap_err();
            assert!(is_held(&old, &refused), "{refused:?}");
            drop(held);
        }
        let held = scan(&old);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(150));
                drop(held);
            });
            rename(&new, &old).unwrap();
        });
        assert_eq!(fs::read(&old).unwrap(), b"new");
        // A folder does not go away by waiting.
        fs::write(&new, "new").unwrap();
        fs::create_dir(place.path().join("folder")).unwrap();
        let started = std::time::Instant::now();
        assert!(rename(&new, &place.path().join("folder")).is_err());
        assert!(started.elapsed() < Duration::from_millis(500));
    }
}
