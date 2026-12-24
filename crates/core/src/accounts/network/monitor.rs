//! Whether the computer is online, from the freedesktop `NetworkMonitor` portal
//! (`org.freedesktop.portal.NetworkMonitor`), which every desktop that follows the freedesktop
//! standards offers, inside Flatpak and outside.
//!
//! Two parts of the core use it. The account manager keeps a promise of `docs/DESIGN.md` §3.3,
//! state 6 ("You're offline"): a sign-in that could not reach Microsoft is tried again by itself
//! when the connection is back. The sync engines stop asking while there is no network and go on
//! when it is back. The follower here reads the portal's connectivity once, then again at each
//! `changed` signal, and publishes it on a [`watch`] channel. Without a bus or a portal (or once
//! it goes away) the state is [`Connectivity::Unknown`]: a sign-in is not retried by itself, which
//! the interface says, and the engines find out by trying.
//!
//! Only "full network" counts as online: a captive portal, a limited or a local-only network
//! cannot reach Microsoft either.

use futures_util::StreamExt as _;
use my_mail_sync::Connectivity;
use tokio::sync::watch;

use super::super::Bus;

#[zbus::proxy(
    interface = "org.freedesktop.portal.NetworkMonitor",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait NetworkMonitor {
    /// The connectivity (since version 2): 1 local only, 2 limited, 3 behind a captive portal,
    /// 4 full network.
    fn get_connectivity(&self) -> zbus::Result<u32>;

    /// Whether the network is available (since version 2).
    fn get_available(&self) -> zbus::Result<bool>;

    /// Whether the connection is metered (since version 2).
    fn get_metered(&self) -> zbus::Result<bool>;
}

/// The portal's value for "full network".
const FULL_NETWORK: u32 = 4;

/// What the portal's connectivity value means.
fn from_portal(value: u32) -> Connectivity {
    if value == FULL_NETWORK {
        Connectivity::Online
    } else {
        Connectivity::Offline
    }
}

/// Follows the portal on `bus` and publishes the connectivity on `state` until the portal goes
/// away or nobody listens any more; then it is [`Connectivity::Unknown`].
/// (`metered` says whether what goes over the connection costs money or counts against a limit; without
/// an answer it does not.)
pub(super) async fn follow(
    bus: Bus,
    state: watch::Sender<Connectivity>,
    metered: watch::Sender<bool>,
) {
    let connection = match &bus {
        Bus::Session => zbus::Connection::session().await,
        Bus::Address(address) => {
            zbus::connection::Builder::address(address.as_str())
                .build()
                .await
        }
    };
    let result = match connection {
        Ok(connection) => {
            tokio::select! {
                result = follow_on(&connection, &state, &metered) => result,
                () = state.closed() => Ok(()),
            }
        }
        Err(error) => Err(error),
    };
    if let Err(error) = result {
        // The error's kind only: its text can name the bus's address.
        tracing::debug!(
            error = error_kind(&error),
            "no network monitor portal; a sign-in offline is not retried by itself"
        );
    }
    state.send_replace(Connectivity::Unknown);
    metered.send_replace(false);
}

/// Reads the connectivity, publishes it, and again at each change, until the portal goes away.
async fn follow_on(
    connection: &zbus::Connection,
    state: &watch::Sender<Connectivity>,
    metered: &watch::Sender<bool>,
) -> zbus::Result<()> {
    let portal = NetworkMonitorProxy::new(connection).await?;
    // Subscribe first, so that no change between the reading and the subscription is lost. The
    // signal is taken as it comes: version 1 of the portal sent an argument, later ones none.
    let mut changes = portal.inner().receive_signal("changed").await?;
    metered.send_replace(read_metered(&portal).await?);
    state.send_replace(read(&portal).await?);
    while changes.next().await.is_some() {
        metered.send_replace(read_metered(&portal).await?);
        let now = read(&portal).await?;
        if state.send_replace(now) != now {
            tracing::debug!(connectivity = ?now, "the network changed");
        }
    }
    tracing::debug!("the network monitor portal went away");
    Ok(())
}

/// The portal's connectivity, or its availability where it has no connectivity.
async fn read(portal: &NetworkMonitorProxy<'_>) -> zbus::Result<Connectivity> {
    match portal.get_connectivity().await {
        Ok(value) => Ok(from_portal(value)),
        Err(zbus::Error::MethodError(..) | zbus::Error::FDO(_)) => {
            Ok(if portal.get_available().await? {
                Connectivity::Online
            } else {
                Connectivity::Offline
            })
        }
        Err(error) => Err(error),
    }
}

/// Whether the connection is metered; not where the portal cannot say.
async fn read_metered(portal: &NetworkMonitorProxy<'_>) -> zbus::Result<bool> {
    match portal.get_metered().await {
        Ok(metered) => Ok(metered),
        Err(zbus::Error::MethodError(..) | zbus::Error::FDO(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

/// A name for a D-Bus error, without its text.
fn error_kind(error: &zbus::Error) -> &'static str {
    match error {
        zbus::Error::Address(_) => "address",
        zbus::Error::InputOutput(_) => "input/output",
        zbus::Error::MethodError(..) | zbus::Error::FDO(_) => "method error",
        zbus::Error::Handshake(_) => "handshake",
        _ => "other",
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{BufRead as _, BufReader};
    use std::process::{Child, Command as Process, Stdio};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::Duration;

    use zbus::object_server::SignalEmitter;

    use super::*;

    const PATH: &str = "/org/freedesktop/portal/desktop";

    #[test]
    fn only_a_full_network_is_online() {
        for (value, expected) in [
            (0, Connectivity::Offline),
            (1, Connectivity::Offline),
            (2, Connectivity::Offline),
            (3, Connectivity::Offline),
            (4, Connectivity::Online),
            (5, Connectivity::Offline),
            (u32::MAX, Connectivity::Offline),
        ] {
            assert_eq!(from_portal(value), expected, "{value}");
        }
    }

    #[test]
    fn error_kinds_name_no_text() {
        let kinds = [
            error_kind(&zbus::Error::Address("unix:path=/secret".into())),
            error_kind(&zbus::Error::InputOutput(Arc::new(std::io::Error::other(
                "/secret",
            )))),
            error_kind(&zbus::Error::Handshake("/secret".into())),
            error_kind(&zbus::Error::Failure("/secret".into())),
        ];
        assert_eq!(kinds, ["address", "input/output", "handshake", "other"]);
    }

    /// A private session bus: its own `dbus-daemon`, stopped when dropped.
    pub(crate) struct PrivateBus {
        daemon: Child,
        pub(crate) address: String,
        _dir: tempfile::TempDir,
    }

    impl PrivateBus {
        pub(crate) fn start() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let config = dir.path().join("bus.conf");
            std::fs::write(
                &config,
                format!(
                    r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
                    dir.path().display()
                ),
            )
            .unwrap();
            let mut daemon = Process::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .args(["--nofork", "--nopidfile", "--print-address=1"])
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .expect("dbus-daemon runs (package dbus-daemon)");
            let mut line = String::new();
            BufReader::new(daemon.stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            let address = line.trim().to_owned();
            assert!(address.starts_with("unix:"), "the bus printed {address:?}");
            Self {
                daemon,
                address,
                _dir: dir,
            }
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.daemon.kill();
            let _ = self.daemon.wait();
        }
    }

    /// The fake portal: its connectivity, and whether it is an old one without
    /// `GetConnectivity`.
    struct FakeMonitor {
        connectivity: Arc<AtomicU32>,
        old: bool,
    }

    #[zbus::interface(name = "org.freedesktop.portal.NetworkMonitor")]
    impl FakeMonitor {
        fn get_connectivity(&self) -> zbus::fdo::Result<u32> {
            if self.old {
                return Err(zbus::fdo::Error::UnknownMethod("GetConnectivity".into()));
            }
            Ok(self.connectivity.load(Ordering::SeqCst))
        }

        fn get_available(&self) -> bool {
            self.connectivity.load(Ordering::SeqCst) == FULL_NETWORK
        }

        /// The portal's signal is named in lower case, unlike its methods.
        #[zbus(signal, name = "changed")]
        async fn changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
    }

    struct Portal {
        connection: zbus::Connection,
        connectivity: Arc<AtomicU32>,
    }

    impl Portal {
        async fn serve(bus: &PrivateBus, connectivity: u32, old: bool) -> Self {
            let connectivity = Arc::new(AtomicU32::new(connectivity));
            let monitor = FakeMonitor {
                connectivity: Arc::clone(&connectivity),
                old,
            };
            let connection = zbus::connection::Builder::address(bus.address.as_str())
                .name("org.freedesktop.portal.Desktop")
                .serve_at(PATH, monitor)
                .build()
                .await
                .unwrap();
            Self {
                connection,
                connectivity,
            }
        }

        async fn change(&self, connectivity: u32) {
            self.connectivity.store(connectivity, Ordering::SeqCst);
            let emitter = SignalEmitter::new(&self.connection, PATH).unwrap();
            FakeMonitor::changed(&emitter).await.unwrap();
        }
    }

    async fn becomes(state: &mut watch::Receiver<Connectivity>, expected: Connectivity) {
        tokio::time::timeout(
            Duration::from_secs(5),
            state.wait_for(|now| *now == expected),
        )
        .await
        .unwrap_or_else(|_| panic!("the connectivity became {expected:?} in time"))
        .unwrap();
    }

    #[tokio::test]
    async fn the_portal_is_read_and_followed_until_it_goes_away() {
        let bus = PrivateBus::start();
        let portal = Portal::serve(&bus, 1, false).await;
        let (sender, mut state) = watch::channel(Connectivity::Unknown);
        let follower = tokio::spawn(follow(
            Bus::Address(bus.address.clone()),
            sender,
            watch::Sender::default(),
        ));
        becomes(&mut state, Connectivity::Offline).await;
        portal.change(3).await;
        portal.change(4).await;
        becomes(&mut state, Connectivity::Online).await;
        portal.change(2).await;
        becomes(&mut state, Connectivity::Offline).await;
        // The bus goes away (the session ends): nothing tells any more.
        drop(bus);
        becomes(&mut state, Connectivity::Unknown).await;
        tokio::time::timeout(Duration::from_secs(5), follower)
            .await
            .unwrap()
            .unwrap();
        drop(portal);
    }

    #[tokio::test]
    async fn an_old_portal_without_connectivity_is_read_by_availability() {
        let bus = PrivateBus::start();
        let portal = Portal::serve(&bus, 4, true).await;
        let (sender, mut state) = watch::channel(Connectivity::Unknown);
        let follower = tokio::spawn(follow(
            Bus::Address(bus.address.clone()),
            sender,
            watch::Sender::default(),
        ));
        becomes(&mut state, Connectivity::Online).await;
        portal.change(1).await;
        becomes(&mut state, Connectivity::Offline).await;
        follower.abort();
    }

    #[tokio::test]
    async fn no_portal_and_no_bus_are_unknown() {
        // A bus without the portal.
        let bus = PrivateBus::start();
        let (sender, state) = watch::channel(Connectivity::Online);
        follow(
            Bus::Address(bus.address.clone()),
            sender,
            watch::Sender::default(),
        )
        .await;
        assert_eq!(*state.borrow(), Connectivity::Unknown);
        // No bus at all.
        let (sender, state) = watch::channel(Connectivity::Online);
        follow(
            Bus::Address("unix:path=/nonexistent/my-mail-bus".into()),
            sender,
            watch::Sender::default(),
        )
        .await;
        assert_eq!(*state.borrow(), Connectivity::Unknown);
    }

    #[tokio::test]
    async fn the_follower_stops_when_nobody_listens() {
        let bus = PrivateBus::start();
        let _portal = Portal::serve(&bus, 4, false).await;
        let (sender, state) = watch::channel(Connectivity::Unknown);
        let stopped = Arc::new(AtomicBool::new(false));
        let done = Arc::clone(&stopped);
        let address = bus.address.clone();
        let follower = tokio::spawn(async move {
            follow(Bus::Address(address), sender, watch::Sender::default()).await;
            done.store(true, Ordering::SeqCst);
        });
        let mut watching = state.clone();
        becomes(&mut watching, Connectivity::Online).await;
        drop(watching);
        drop(state);
        tokio::time::timeout(Duration::from_secs(5), follower)
            .await
            .unwrap()
            .unwrap();
        assert!(stopped.load(Ordering::SeqCst));
    }
}
