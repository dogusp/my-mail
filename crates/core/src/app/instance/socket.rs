//! macOS: the running my-mail holds a lock in its folder, which is the user's alone, and listens at a socket beside it.
//!
//! The system itself starts a program in a bundle once and gives it links as events, which the application hands on
//! ([`AppCommand::LinkArrived`](crate::AppCommand::LinkArrived)). This is for the starts it does not see: from a
//! terminal, or a second copy of the bundle. Two of them would write to one database.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::Duration;

use my_mail_system::folders;
use my_mail_system::private::{self, Readers};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::super::Input;
use super::{Arrived, Claimed, words};
use crate::accounts::Bus;

/// How long the running my-mail has to answer, and a caller to speak.
const PATIENCE: Duration = Duration::from_secs(5);

/// How long one that is just starting or ending is waited for.
const PAUSE: Duration = Duration::from_millis(100);

/// How often the lock is tried when the other one goes away meanwhile.
const TRIES: u32 = 20;

/// Held as long as my-mail runs; the system lets it go however that ends.
const LOCK: &str = "running.lock";

/// Where the running one listens. A name in a socket's address is short on macOS: with the folder's, 103 bytes.
const SOCKET: &str = "running";

/// The hold on the place.
pub(crate) struct Instance {
    listening: Option<JoinHandle<()>>,
    socket: PathBuf,
    _lock: File,
}

impl Instance {
    /// Lets the place go, so that a start from now on is a new one.
    pub(in crate::app) async fn release(self) {
        if let Some(listening) = self.listening {
            listening.abort();
            let _ = listening.await;
        }
        // While the lock is still held: the next one's is not to be taken away.
        let _ = fs::remove_file(&self.socket);
    }
}

/// Becomes the running my-mail, or gives `started_with` to the one that is. The tests give their own folder as `bus`.
pub(crate) async fn claim(
    bus: &Bus,
    inputs: &mpsc::UnboundedSender<Input>,
    started_with: &Arrived,
) -> Claimed<Instance> {
    let Some(folder) = place(bus) else {
        tracing::warn!("there is no folder for it; a second start is not noticed");
        return Claimed::NoBus;
    };
    let socket = folder.join(SOCKET);
    for _ in 0..TRIES {
        match lock(&folder) {
            Ok(Some(lock)) => {
                return Claimed::Ours(Instance {
                    listening: listen_at(&socket, inputs),
                    socket,
                    _lock: lock,
                });
            }
            // Somebody has it.
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(kind = ?error.kind(), "a second start is not noticed");
                return Claimed::NoBus;
            }
        }
        match tokio::time::timeout(PATIENCE, hand_over(&socket, started_with)).await {
            Ok(Ok(())) => return Claimed::HandedOver,
            // It went away meanwhile, or has just not started to listen.
            Ok(Err(error)) => {
                tracing::debug!(kind = ?error.kind(), "the running my-mail did not take over");
            }
            Err(_) => return Claimed::NotAnswering,
        }
        tokio::time::sleep(PAUSE).await;
    }
    Claimed::NotAnswering
}

/// Whether another one has the place. It can go away or come right afterwards, so only [`claim`] decides.
pub(crate) fn another_runs(bus: &Bus) -> bool {
    place(bus).is_some_and(|folder| matches!(lock(&folder), Ok(None)))
}

fn place(bus: &Bus) -> Option<PathBuf> {
    match bus {
        Bus::Session => folders::state(),
        Bus::Address(folder) => Some(PathBuf::from(folder)),
    }
}

/// The lock, or `None` when another one has it.
fn lock(folder: &Path) -> io::Result<Option<File>> {
    private::create_folder(folder)?;
    // Who may go in may speak to the running one.
    private::close_folder(folder)?;
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    let file = private::open(&folder.join(LOCK), &mut options, Readers::User)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Listens at `socket`, which only who holds the lock does. Without it another start still finds the lock taken, and ends.
fn listen_at(socket: &Path, inputs: &mpsc::UnboundedSender<Input>) -> Option<JoinHandle<()>> {
    // One that crashed left its own.
    let bound = match fs::remove_file(socket) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => UnixListener::bind(socket),
    };
    match bound {
        Ok(listener) => Some(tokio::spawn(listen(listener, inputs.clone()))),
        Err(error) => {
            tracing::warn!(kind = ?error.kind(), "a second start cannot hand anything over");
            None
        }
    }
}

async fn hand_over(socket: &Path, started_with: &Arrived) -> io::Result<()> {
    let mut stream = UnixStream::connect(socket).await?;
    words::say(&mut stream, started_with).await
}

/// Hears one start after another.
async fn listen(listener: UnixListener, inputs: mpsc::UnboundedSender<Input>) {
    loop {
        let mut stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                // Too many open files, for example: that passes.
                tracing::debug!(kind = ?error.kind(), "a start of my-mail was not heard");
                tokio::time::sleep(PAUSE).await;
                continue;
            }
        };
        let served = tokio::time::timeout(PATIENCE, async {
            let arrived = words::hear(&mut stream).await?;
            let _ = inputs.send(Input::Arrived(arrived));
            words::heard(&mut stream).await
        });
        if !matches!(served.await, Ok(Ok(()))) {
            tracing::debug!("a start of my-mail did not say what it wants");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(folder: &Path) -> Bus {
        Bus::Address(folder.to_str().unwrap().to_owned())
    }

    fn with(link: Option<&str>) -> Arrived {
        Arrived {
            link: link.map(str::to_owned),
            activation: None,
        }
    }

    async fn first(place: &Bus, inputs: &mpsc::UnboundedSender<Input>) -> Instance {
        match claim(place, inputs, &with(None)).await {
            Claimed::Ours(instance) => instance,
            _ => panic!("somebody has it"),
        }
    }

    #[tokio::test]
    async fn the_second_hands_over_and_a_later_one_is_new() {
        let folder = tempfile::tempdir().unwrap();
        let place = at(&folder.path().join("state"));
        let (inputs, mut heard) = mpsc::unbounded_channel();
        let running = first(&place, &inputs).await;
        for link in [None, Some("mailto:ann@example.com")] {
            let started_with = with(link);
            let second = claim(&place, &inputs, &started_with).await;
            assert!(matches!(second, Claimed::HandedOver));
            let Some(Input::Arrived(arrived)) = heard.recv().await else {
                panic!("nothing was heard");
            };
            assert!(arrived == started_with);
        }
        running.release().await;
        assert!(!folder.path().join("state").join(SOCKET).exists());
        first(&place, &inputs).await;
    }

    /// The order a start by a link on macOS needs: it sees that it will hand over, gets its link, and then hands over once.
    #[tokio::test]
    async fn a_link_that_comes_late_is_handed_over_with_the_start() {
        let folder = tempfile::tempdir().unwrap();
        let place = at(&folder.path().join("state"));
        // The first one starts at once, and looking took nothing from it.
        assert!(!another_runs(&place));
        let (inputs, mut heard) = mpsc::unbounded_channel();
        let running = first(&place, &inputs).await;
        assert!(another_runs(&place));
        assert!(heard.try_recv().is_err(), "nothing was said yet");
        let started_with = with(Some("mailto:ann@example.com"));
        let second = claim(&place, &inputs, &started_with).await;
        assert!(matches!(second, Claimed::HandedOver));
        assert!(
            matches!(heard.recv().await, Some(Input::Arrived(arrived)) if arrived == started_with)
        );
        assert!(heard.try_recv().is_err(), "once");
        running.release().await;
        assert!(!another_runs(&place));
    }

    /// Who may go in may speak to the running one, also when the folder was there before.
    #[tokio::test]
    async fn a_place_that_was_open_to_others_is_closed() {
        use std::os::unix::fs::PermissionsExt as _;

        let folder = tempfile::tempdir().unwrap();
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o777)).unwrap();
        let (inputs, _heard) = mpsc::unbounded_channel();
        let _running = first(&at(folder.path()), &inputs).await;
        let mode = fs::metadata(folder.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[tokio::test]
    async fn what_a_crash_left_is_no_running_one() {
        let folder = tempfile::tempdir().unwrap();
        // A socket nobody listens at, and a lock nobody holds.
        drop(UnixListener::bind(folder.path().join(SOCKET)).unwrap());
        fs::write(folder.path().join(LOCK), "").unwrap();
        let (inputs, mut heard) = mpsc::unbounded_channel();
        let place = at(folder.path());
        let _running = first(&place, &inputs).await;
        let second = claim(&place, &inputs, &with(None)).await;
        assert!(matches!(second, Claimed::HandedOver));
        assert!(heard.recv().await.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_does_not_answer_is_not_joined() {
        let folder = tempfile::tempdir().unwrap();
        let place = at(folder.path());
        let (inputs, _heard) = mpsc::unbounded_channel();
        let lock = lock(folder.path()).unwrap().unwrap();
        // It has the lock and does not listen.
        let second = claim(&place, &inputs, &with(None)).await;
        assert!(matches!(second, Claimed::NotAnswering));
        // It takes the call and says nothing.
        let deaf = UnixListener::bind(folder.path().join(SOCKET)).unwrap();
        let second = claim(&place, &inputs, &with(None)).await;
        assert!(matches!(second, Claimed::NotAnswering));
        drop((deaf, lock));
    }

    #[tokio::test]
    async fn a_place_that_cannot_be_used_makes_every_start_its_own() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("file");
        fs::write(&file, "").unwrap();
        let (inputs, _heard) = mpsc::unbounded_channel();
        let started = claim(&at(&file), &inputs, &with(None)).await;
        assert!(matches!(started, Claimed::NoBus));
        // An address too long for a socket: this is the one, and the next one ends.
        let deep = folder.path().join("a".repeat(120));
        let running = first(&at(&deep), &inputs).await;
        assert!(running.listening.is_none());
    }
}
