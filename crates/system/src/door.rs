//! The one my-mail that runs, on Windows: it has a named pipe, and another start finds it there and says what it was
//! started with.
//!
//! Pipes have one namespace for the whole computer. So the name has the user's id and the session's in it, only this user
//! may open the pipe, and **whoever knocks makes sure that the pipe belongs to this user** before a word is said: another
//! user could have made one of that name first, to hear whom somebody writes to. (Such a one keeps this user's my-mail from
//! being found, and nothing else: each start is then its own.)
#![allow(unsafe_code)] // Rights, owners and processes are bare pointers and numbers to Windows.

use std::io;
use std::os::windows::io::AsRawHandle as _;
use std::ptr;

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows::Win32::Foundation::{ERROR_PIPE_BUSY, HANDLE};
use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_KERNEL_OBJECT};
use windows::Win32::Security::{OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
use windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow;

use crate::rights::{Freed, Rights, text_of, this_user};

/// Where the running my-mail of this user, in this session, is found.
#[derive(Debug, Clone)]
pub struct Door {
    name: String,
    /// The user's security identifier, as text.
    user: String,
}

impl Door {
    /// This user's. `apart` keeps one from another (the tests').
    ///
    /// # Errors
    ///
    /// When Windows does not say who the user is.
    pub fn new(apart: &str) -> io::Result<Self> {
        let user = this_user()?;
        let mut session = 0;
        // SAFETY: the number outlives the call.
        unsafe { ProcessIdToSessionId(std::process::id(), &raw mut session) }?;
        let name = format!(r"\\.\pipe\io.github.dogusp.my-mail-{user}-{session}{apart}");
        Ok(Self { name, user })
    }

    /// Makes the pipe, for one caller. The `first` must be the only one there is; each caller needs another one after it.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::PermissionDenied`] when it was to be the first and somebody has the name. Any other when it
    /// cannot be made.
    pub fn open(&self, first: bool) -> io::Result<NamedPipeServer> {
        // The owner is the user, also for an administrator, whose things are otherwise the administrators'. All rights for
        // the user, and none for anybody else (P: nothing is handed down either).
        let rights = Rights::new(&format!("O:{0}D:P(A;;GA;;;{0})", self.user))?;
        let mut attributes = rights.attributes();
        let mut options = ServerOptions::new();
        options
            .first_pipe_instance(first)
            .reject_remote_clients(true);
        // SAFETY: the attributes are whole, and they and the descriptor they name outlive the call, which copies them.
        unsafe {
            options.create_with_security_attributes_raw(&self.name, (&raw mut attributes).cast())
        }
    }

    /// Goes to the pipe of the running my-mail.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::NotFound`] when there is none, [`io::ErrorKind::ResourceBusy`] while another one is at the door,
    /// and [`io::ErrorKind::PermissionDenied`] when it is somebody else's.
    pub fn knock(&self) -> io::Result<NamedPipeClient> {
        // Tokio lets the other side ask who we are, and no more.
        let pipe = ClientOptions::new().open(&self.name).map_err(|error| {
            if error.raw_os_error() == i32::try_from(ERROR_PIPE_BUSY.0).ok() {
                io::ErrorKind::ResourceBusy.into()
            } else {
                error
            }
        })?;
        if owner(&pipe)? == self.user {
            Ok(pipe)
        } else {
            Err(io::ErrorKind::PermissionDenied.into())
        }
    }
}

/// Lets the my-mail behind `pipe` bring its window to the front, which Windows allows only by whom the user has just
/// started.
pub fn let_come_forward(pipe: &NamedPipeClient) {
    let mut process = 0;
    // SAFETY: the pipe is open as long as it is borrowed, and the number outlives the call.
    let known =
        unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &raw mut process) };
    let allowed = known.and_then(|()| {
        // SAFETY: it takes a number.
        unsafe { AllowSetForegroundWindow(process) }
    });
    if allowed.is_err() {
        tracing::debug!("the running my-mail may only blink in the taskbar");
    }
}

/// Whose `pipe` is.
fn owner(pipe: &NamedPipeClient) -> io::Result<String> {
    let mut owner = PSID(ptr::null_mut());
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the pipe is open as long as it is borrowed, and both places outlive the call.
    unsafe {
        GetSecurityInfo(
            HANDLE(pipe.as_raw_handle()),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            Some(&raw mut owner),
            None,
            None,
            None,
            Some(&raw mut descriptor),
        )
    }
    .ok()?;
    let _freed = Freed(descriptor.0);
    if owner.0.is_null() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    // SAFETY: the call succeeded, and the identifier is in the descriptor, which is freed only after this.
    unsafe { text_of(owner) }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    #[tokio::test]
    async fn one_has_the_door_and_another_finds_it() {
        let door = Door::new(&format!("-test-{}", std::process::id())).unwrap();
        assert_eq!(door.knock().unwrap_err().kind(), io::ErrorKind::NotFound);
        let mut inside = door.open(true).unwrap();
        let taken = door.open(true).unwrap_err();
        assert_eq!(taken.kind(), io::ErrorKind::PermissionDenied);

        let mut outside = door.knock().unwrap();
        inside.connect().await.unwrap();
        let_come_forward(&outside);
        outside.write_all(b"hello").await.unwrap();
        let mut heard = [0; 5];
        inside.read_exact(&mut heard).await.unwrap();
        assert_eq!(&heard, b"hello");

        // The next caller has to wait until there is another one.
        assert_eq!(
            door.knock().unwrap_err().kind(),
            io::ErrorKind::ResourceBusy
        );
        let next = door.open(false).unwrap();
        drop(door.knock().unwrap());
        drop((inside, outside, next));
        // The last of it goes when Windows has ended what was still going on.
        let gone = async {
            while door.knock().unwrap_err().kind() != io::ErrorKind::NotFound {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        let patience = std::time::Duration::from_secs(10);
        tokio::time::timeout(patience, gone).await.unwrap();
    }

    #[test]
    fn the_name_has_the_user_in_it() {
        let door = Door::new("").unwrap();
        assert!(door.user.starts_with("S-1-"));
        assert!(door.name.contains(&door.user));
    }
}
