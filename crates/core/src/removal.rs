//! What a removal of my-mail with everything it kept needs to know (`app/src/uninstall.rs`): by which names my-mail made
//! things in its folder, and that nobody is using them.

use my_mail_system::folders;
use my_mail_system::ours::Ours;

use crate::app::Remembered;
use crate::settings::InSettings;

/// Which of them a my-mail that runs holds: the last to go.
pub const HELD_WHILE_IT_RUNS: &str = Remembered::Lock.name();

/// All that the core makes in my-mail's folder where data, settings, what is remembered and what can go at any time are
/// in one, on Windows; but for the database itself. The application adds its own.
pub fn made_in_the_folder() -> impl Iterator<Item = Ours> {
    [
        my_mail_store::BESIDE_THE_DATABASE,
        InSettings::ALL,
        Remembered::ALL,
        folders::IN_DATA,
    ]
    .into_iter()
    .flatten()
    .copied()
}

#[cfg(windows)]
pub use here::Alone;

#[cfg(windows)]
mod here {
    use std::fs::File;
    use std::io::{self, ErrorKind};
    use std::path::Path;

    use my_mail_system::door::Door;
    use tokio::net::windows::named_pipe::NamedPipeServer;
    use tokio::runtime::{Builder, Runtime};

    /// The hold on what a my-mail that runs holds, so that none does and none starts meanwhile. Windows lets a file go by its
    /// name while it is held like this.
    #[derive(Debug)]
    pub struct Alone {
        /// In a session of its own, a my-mail of this user is known by this only. `None` where there is no folder yet.
        _lock: Option<File>,
        /// `None` when somebody else has the name, whose it is not.
        _door: Option<NamedPipeServer>,
        /// The pipe lives in it.
        _runtime: Runtime,
    }

    impl Alone {
        /// Takes the place of the one my-mail that may run and keeps its things in `folder`; `None` when one runs. One
        /// that is just ending is waited for.
        ///
        /// # Errors
        ///
        /// When Windows does not let that be found out.
        pub fn take(folder: &Path) -> io::Result<Option<Self>> {
            let runtime = Builder::new_current_thread().enable_io().build()?;
            let door = {
                let _entered = runtime.enter();
                let door = Door::new("")?;
                match door.open(true) {
                    Ok(pipe) => Some(pipe),
                    Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                        match door.knock() {
                            // The name is another user's: no my-mail of this one can have it.
                            Err(error) if error.kind() == ErrorKind::PermissionDenied => None,
                            // Also one that went away meanwhile: the user is asked, and it is tried again.
                            _ => return Ok(None),
                        }
                    }
                    Err(error) => return Err(error),
                }
            };
            let lock = if folder.is_dir() {
                match crate::app::hold_the_lock(folder)? {
                    Some(lock) => Some(lock),
                    None => return Ok(None),
                }
            } else {
                None
            };
            Ok(Some(Self {
                _lock: lock,
                _door: door,
                _runtime: runtime,
            }))
        }
    }
}
