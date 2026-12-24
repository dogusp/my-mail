//! Linux: a session bus of its own.

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command as Process, Stdio};

use my_mail_core::Bus;

/// Its own `dbus-daemon`, stopped when dropped.
pub(crate) struct Place {
    daemon: Child,
    address: String,
}

impl Place {
    /// Whether the running one hears of an activation token.
    pub(crate) const HEARS_ACTIVATION: bool = true;

    pub(crate) fn new() -> Self {
        // `--session` listens on an address of its own, and activates nothing that is asked here.
        let mut daemon = Process::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon runs (package dbus-daemon)");
        let mut line = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let address = line.trim().to_owned();
        Self { daemon, address }
    }

    pub(crate) fn bus(&self) -> Bus {
        Bus::Address(self.address.clone())
    }

    /// Where no my-mail can be found.
    pub(crate) fn nowhere() -> Bus {
        Bus::Address("unix:path=/nonexistent/bus".to_owned())
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}
