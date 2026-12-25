//! The way to the desktop, against a fake notification server and a fake portal on a private bus:
//! nothing here can reach the screen of whoever runs the tests.

use std::sync::{Arc, Mutex};

use zbus::object_server::SignalEmitter;

use super::*;
use crate::accounts::network::tests::PrivateBus;

const SERVER: &str = "/org/freedesktop/Notifications";
const PORTAL: &str = "/org/freedesktop/portal/desktop";

/// What a fake was asked to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::notify) struct OnScreen {
    /// Its number, or the portal's id.
    pub(in crate::notify) id: String,
    pub(in crate::notify) title: String,
    pub(in crate::notify) body: String,
    /// Names and labels, in turn.
    pub(in crate::notify) actions: Vec<String>,
    /// The hints, sorted; at the portal the priority, when it is said.
    pub(in crate::notify) hints: Vec<String>,
}

#[derive(Debug, Default)]
struct Screen {
    shown: Vec<OnScreen>,
    closed: Vec<String>,
    count: u32,
    /// Refuses everything.
    broken: bool,
}

struct FakeServer {
    screen: Arc<Mutex<Screen>>,
    capabilities: Vec<String>,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl FakeServer {
    fn get_capabilities(&self) -> Vec<String> {
        self.capabilities.clone()
    }

    #[allow(clippy::too_many_arguments, reason = "the standard has them")]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedVariant>,
        expire_timeout: i32,
    ) -> zbus::fdo::Result<u32> {
        let mut screen = self.screen.lock().unwrap();
        if screen.broken {
            return Err(zbus::fdo::Error::Failed("no".into()));
        }
        assert_eq!(app_name, "my-mail");
        assert_eq!((app_icon, expire_timeout), (APP_ID, -1));
        let id = if replaces_id == 0 {
            // As if other programs had shown some.
            screen.count += 7;
            screen.count
        } else {
            let replaced = replaces_id.to_string();
            assert!(screen.shown.iter().any(|one| one.id == replaced));
            replaces_id
        };
        let mut hints: Vec<String> = hints
            .into_iter()
            .map(|(name, value)| format!("{name}={}", words(&value)))
            .collect();
        hints.sort();
        screen.shown.push(OnScreen {
            id: id.to_string(),
            title: summary,
            body,
            actions,
            hints,
        });
        Ok(id)
    }

    fn close_notification(&self, id: u32) {
        self.screen.lock().unwrap().closed.push(id.to_string());
    }

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, key: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn activation_token(
        emitter: &SignalEmitter<'_>,
        id: u32,
        token: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;
}

/// A hint as text.
fn words(value: &Variant<'_>) -> String {
    match value {
        Variant::Str(text) => text.to_string(),
        Variant::Bool(is_so) => is_so.to_string(),
        Variant::U8(number) => number.to_string(),
        other => panic!("another kind of hint: {other:?}"),
    }
}

struct FakePortal(Arc<Mutex<Screen>>);

#[zbus::interface(name = "org.freedesktop.portal.Notification")]
impl FakePortal {
    fn add_notification(&self, id: String, mut notification: HashMap<String, OwnedVariant>) {
        let mut text = |name: &str| {
            notification
                .remove(name)
                .map(|value| String::try_from(value).unwrap())
                .unwrap_or_default()
        };
        let (title, body, priority) = (text("title"), text("body"), text("priority"));
        let mut actions = vec![text("default-action"), String::new()];
        if let Some(buttons) = notification.remove("buttons") {
            let buttons = Vec::<HashMap<String, OwnedVariant>>::try_from(buttons).unwrap();
            for mut button in buttons {
                for name in ["action", "label"] {
                    actions.push(String::try_from(button.remove(name).unwrap()).unwrap());
                }
            }
        }
        self.0.lock().unwrap().shown.push(OnScreen {
            id,
            title,
            body,
            actions,
            hints: Some(priority)
                .filter(|priority| !priority.is_empty())
                .into_iter()
                .collect(),
        });
    }

    fn remove_notification(&self, id: String) {
        self.0.lock().unwrap().closed.push(id);
    }

    #[zbus(signal)]
    async fn action_invoked(
        emitter: &SignalEmitter<'_>,
        id: &str,
        action: &str,
        parameter: Vec<Variant<'_>>,
    ) -> zbus::Result<()>;
}

/// A desktop of its own: a private bus with a server or a portal.
pub(in crate::notify) struct FakeDesktop {
    bus: PrivateBus,
    connection: Option<zbus::Connection>,
    screen: Arc<Mutex<Screen>>,
}

impl FakeDesktop {
    /// Nobody shows notifications here.
    pub(in crate::notify) fn empty() -> Self {
        Self {
            bus: PrivateBus::start(),
            connection: None,
            screen: Arc::default(),
        }
    }

    pub(in crate::notify) async fn with_server(capabilities: &[&str]) -> Self {
        let mut desktop = Self::empty();
        desktop.start_server(capabilities).await;
        desktop
    }

    async fn start_server(&mut self, capabilities: &[&str]) {
        let server = FakeServer {
            screen: Arc::clone(&self.screen),
            capabilities: capabilities.iter().map(ToString::to_string).collect(),
        };
        let connection = zbus::connection::Builder::address(self.bus.address.as_str())
            .name("org.freedesktop.Notifications")
            .serve_at(SERVER, server)
            .build()
            .await
            .unwrap();
        self.connection = Some(connection);
    }

    async fn with_portal() -> Self {
        let mut desktop = Self::empty();
        let connection = zbus::connection::Builder::address(desktop.bus.address.as_str())
            .name("org.freedesktop.portal.Desktop")
            .serve_at(PORTAL, FakePortal(Arc::clone(&desktop.screen)))
            .build()
            .await
            .unwrap();
        desktop.connection = Some(connection);
        desktop
    }

    pub(in crate::notify) fn bus(&self) -> Bus {
        Bus::Address(self.bus.address.clone())
    }

    pub(in crate::notify) fn shown(&self) -> Vec<OnScreen> {
        self.screen.lock().unwrap().shown.clone()
    }

    pub(in crate::notify) fn closed(&self) -> Vec<String> {
        self.screen.lock().unwrap().closed.clone()
    }

    fn emitter(&self, path: &'static str) -> SignalEmitter<'static> {
        SignalEmitter::new(self.connection.as_ref().unwrap(), path).unwrap()
    }

    /// The user presses a button of notification `id`, as Plasma and GNOME tell it.
    pub(in crate::notify) async fn press(&self, id: &str, action: &str, token: Option<&str>) {
        let (emitter, id) = (self.emitter(SERVER), id.parse().unwrap());
        if let Some(token) = token {
            FakeServer::activation_token(&emitter, id, token)
                .await
                .unwrap();
        }
        FakeServer::action_invoked(&emitter, id, action)
            .await
            .unwrap();
        self.close(&id.to_string(), 2).await;
    }

    pub(in crate::notify) async fn close(&self, id: &str, reason: u32) {
        FakeServer::notification_closed(&self.emitter(SERVER), id.parse().unwrap(), reason)
            .await
            .unwrap();
    }
}

fn note(key: u64) -> Note {
    Note {
        key,
        title: "Mara & Co".to_owned(),
        body: "<b>Budget</b>\nHere & now".to_owned(),
        buttons: &[Button::Archive, Button::MarkAsRead],
        category: "email.arrived",
        is_quiet: false,
    }
}

async fn next(desk: &mut Desk) -> Reaction {
    tokio::time::timeout(Duration::from_secs(10), desk.reaction())
        .await
        .expect("a reaction in time")
}

#[tokio::test]
async fn the_server_gets_what_it_can_show() {
    let desktop = FakeDesktop::with_server(&["actions", "body", "body-markup"]).await;
    let mut desk = Desk::with_ways(Some(desktop.bus()), 1, false);
    assert!(desk.show(&note(1)).await);
    assert_eq!(
        desktop.shown(),
        [OnScreen {
            id: "7".to_owned(),
            title: "Mara & Co".to_owned(),
            body: "&lt;b&gt;Budget&lt;/b&gt;\nHere &amp; now".to_owned(),
            actions: [
                "default",
                "Open",
                "archive",
                "Archive",
                "mark-as-read",
                "Mark as read"
            ]
            .map(str::to_owned)
            .to_vec(),
            hints: vec![
                "category=email.arrived".to_owned(),
                format!("desktop-entry={APP_ID}")
            ],
        }]
    );
    desk.withdraw(1).await;
    assert_eq!(desktop.closed(), ["7"]);

    // One that reads no markup gets none, and one without buttons no buttons.
    let desktop = FakeDesktop::with_server(&["body"]).await;
    let mut desk = Desk::with_ways(Some(desktop.bus()), 1, false);
    assert!(desk.show(&note(1)).await);
    let shown = desktop.shown().remove(0);
    assert_eq!(shown.body, "<b>Budget</b>\nHere & now");
    assert_eq!(shown.actions, [""; 0]);
}

/// What is no news takes the place of what is there, and is still the same to whoever clicks it.
#[tokio::test]
async fn a_quiet_one_takes_the_place_of_the_one_before() {
    let quiet = |key| Note {
        is_quiet: true,
        ..note(key)
    };
    let desktop = FakeDesktop::with_server(&["actions"]).await;
    let mut desk = Desk::with_ways(Some(desktop.bus()), 1, false);
    assert!(desk.show(&note(1)).await);
    assert!(desk.show(&quiet(1)).await);
    let shown = desktop.shown();
    assert_eq!(shown[0].id, shown[1].id);
    assert_eq!(
        shown[1].hints,
        [
            "category=email.arrived".to_owned(),
            format!("desktop-entry={APP_ID}"),
            "suppress-sound=true".to_owned(),
            "urgency=0".to_owned()
        ]
    );
    desktop.press(&shown[1].id, "default", None).await;
    assert_eq!(
        next(&mut desk).await,
        Reaction::Pressed {
            key: 1,
            button: Button::Open,
            token: None
        }
    );
    assert_eq!(desktop.closed(), [""; 0]);

    let desktop = FakeDesktop::with_portal().await;
    let mut desk = Desk::with_ways(Some(desktop.bus()), 9, true);
    assert!(desk.show(&note(1)).await);
    assert!(desk.show(&quiet(1)).await);
    let shown = desktop.shown();
    assert!(shown.iter().all(|one| one.id == "mail-9-1"));
    assert_eq!(
        (shown[0].hints.len(), &shown[1].hints[..]),
        (0, &["low".to_owned()][..])
    );
}

#[tokio::test]
async fn what_the_user_does_comes_back() {
    let desktop = FakeDesktop::with_server(&["actions"]).await;
    let mut desk = Desk::with_ways(Some(desktop.bus()), 1, false);
    for key in 1..=3 {
        assert!(desk.show(&note(key)).await);
    }
    // Another program's, an action nobody offered, and one that only expired.
    desktop.press("5", "default", None).await;
    desktop.close("14", 1).await;
    desktop.press("7", "nonsense", None).await;
    assert_eq!(next(&mut desk).await, Reaction::Dismissed { key: 1 });
    desktop.press("14", "archive", Some("FAKE-token")).await;
    assert_eq!(
        next(&mut desk).await,
        Reaction::Pressed {
            key: 2,
            button: Button::Archive,
            token: Some("FAKE-token".to_owned())
        }
    );
    assert_eq!(next(&mut desk).await, Reaction::Dismissed { key: 2 });
    // The server goes, and another one comes later.
    let mut desktop = desktop;
    desktop.connection.take().unwrap().close().await.unwrap();
    assert_eq!(next(&mut desk).await, Reaction::Restarted);
    assert!(!desk.show(&note(4)).await, "nobody is there");
    desktop.start_server(&["actions"]).await;
    assert!(desk.show(&note(5)).await);
    let id = desktop.shown().pop().unwrap().id;
    desktop.press(&id, "default", None).await;
    assert_eq!(
        next(&mut desk).await,
        Reaction::Pressed {
            key: 5,
            button: Button::Open,
            token: None
        }
    );
}

#[tokio::test]
async fn inside_flatpak_the_portal_shows_them() {
    let desktop = FakeDesktop::with_portal().await;
    // Also outside, where there is only a portal.
    for sandboxed in [true, false] {
        let mut desk = Desk::with_ways(Some(desktop.bus()), 9, sandboxed);
        assert!(desk.show(&note(1)).await);
        let shown = desktop.shown().pop().unwrap();
        assert_eq!(shown.id, "mail-9-1");
        // The portal takes plain text.
        assert_eq!(shown.body, "<b>Budget</b>\nHere & now");
        assert_eq!(
            shown.actions,
            [
                "default",
                "",
                "archive",
                "Archive",
                "mark-as-read",
                "Mark as read"
            ]
        );
        let emitter = desktop.emitter(PORTAL);
        let press = |id: &'static str, parameter| {
            FakePortal::action_invoked(&emitter, id, "mark-as-read", parameter)
        };
        // A button of an earlier run says nothing about a message of this one.
        press("mail-8-1", Vec::new()).await.unwrap();
        press("mail-9-1", Vec::new()).await.unwrap();
        let platform = HashMap::from([("activation-token", Variant::from("FAKE-token"))]);
        press(
            "mail-9-1",
            vec![Variant::from("target"), Variant::from(platform)],
        )
        .await
        .unwrap();
        for token in [None, Some("FAKE-token".to_owned())] {
            assert_eq!(
                next(&mut desk).await,
                Reaction::Pressed {
                    key: 1,
                    button: Button::MarkAsRead,
                    token
                }
            );
        }
        desk.withdraw(1).await;
    }
    assert_eq!(desktop.closed(), ["mail-9-1", "mail-9-1"]);
}

#[tokio::test]
async fn without_a_server_nothing_is_wrong() {
    let empty = FakeDesktop::empty();
    let nowhere = Bus::Address("unix:path=/nonexistent/my-mail-bus".to_owned());
    for bus in [Some(empty.bus()), Some(nowhere), None] {
        let mut desk = Desk::with_ways(bus, 1, false);
        assert!(!desk.show(&note(1)).await);
        desk.withdraw(1).await;
        let waits = tokio::time::timeout(Duration::from_millis(50), desk.reaction()).await;
        assert!(waits.is_err(), "nothing comes back");
    }
    // One that refuses is not asked in another way: it would be shown twice.
    let broken = FakeDesktop::with_server(&[]).await;
    broken.screen.lock().unwrap().broken = true;
    let mut desk = Desk::with_ways(Some(broken.bus()), 1, false);
    assert!(!desk.show(&note(1)).await);
}
