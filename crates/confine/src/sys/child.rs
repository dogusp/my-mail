//! Starting a helper on Linux and macOS, where it takes its rights away itself. On macOS my-mail counts its processor
//! time as well, so `macos/child.rs` puts something around the process made here.

use std::fs::File;
use std::io;
use std::path::Path;
use std::process::Stdio;

use tokio::process::{Child as TokioChild, ChildStdin, ChildStdout, Command};

#[cfg(not(target_os = "macos"))]
use super::NotStarted;
use super::{Ended, Started, ended};
#[cfg(not(target_os = "macos"))]
use crate::wire::Hello;

/// The way to a helper.
pub(crate) type ToHelper = ChildStdin;
/// The way from a helper.
pub(crate) type FromHelper = ChildStdout;

/// A process. Dropped, it is ended.
pub(crate) struct Child(TokioChild);

/// Makes a process and the two ends of its channel.
pub(super) fn make(
    program: &Path,
    file: Option<File>,
) -> io::Result<(Child, ToHelper, FromHelper)> {
    let mut child = Command::new(program)
        .env_clear()
        // One that always exists.
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(file.map_or_else(Stdio::null, Stdio::from))
        .kill_on_drop(true)
        .spawn()?;
    // Both were asked for just above.
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        return Err(io::ErrorKind::BrokenPipe.into());
    };
    Ok((Child(child), input, output))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn start(program: &Path, file: Option<File>, _: &Hello) -> Result<Started, NotStarted> {
    let (child, input, output) = make(program, file)?;
    Ok(Started {
        child,
        input,
        output,
    })
}

/// Waits until both ends of the channel are joined: here they are from the beginning.
#[allow(clippy::unused_async)] // Windows has to wait.
pub(crate) async fn joined(_: &mut Started) -> io::Result<()> {
    Ok(())
}

impl Child {
    /// Its number, as long as it is its own: once the process is collected another one may get it.
    #[cfg(target_os = "macos")]
    pub(super) fn number(&self) -> Option<u32> {
        self.0.id()
    }

    /// Ends it, without waiting.
    pub(crate) fn kill(&mut self) {
        // It fails only if the process is gone already.
        let _ = self.0.start_kill();
    }

    /// Waits until it is gone.
    pub(crate) async fn wait(&mut self) -> io::Result<Ended> {
        self.0.wait().await.map(ended)
    }
}
