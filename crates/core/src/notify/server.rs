//! The way to the desktop's notifications, over D-Bus.
//!
//! There are two, both freedesktop standards. Inside Flatpak only the portal can be reached
//! (`org.freedesktop.portal.Notification`): it knows the application by its id and shows the text as
//! it is. Outside, the notification server is asked directly (`org.freedesktop.Notifications`),
//! which every desktop has, while a portal often cannot tell which application asks. Where the first
//! is not there the other is tried. When neither is there, nothing is shown and nothing is wrong: the
//! mail is in the list. It is tried again with the next one, as a desktop may start its server late.
//!
//! What comes back (a click, a button, a notification dismissed) is matched to what was shown here:
//! the server's signals reach every program on the bus, with anybody's numbers.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt as _;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use zbus::{OwnedVariant, Variant};

use super::text::escape_markup;
use crate::accounts::Bus;

/// The application's id, which the server finds its name and icon with.
const APP_ID: &str = "io.github.dogusp.my-mail";
/// How long a server may take. One that hangs costs a notification, and nothing else.
const PATIENCE: Duration = Duration::from_secs(3);
/// The server's name for a click on the notification itself.
const DEFAULT: &str = "default";

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
    /// What the server can do.
    fn get_capabilities(&self) -> zbus::Result<Vec<String>>;

    /// Shows a notification; its number.
    #[allow(clippy::too_many_arguments, reason = "the standard has them")]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, Variant<'_>>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;

    /// Takes one away.
    fn close_notification(&self, id: u32) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.portal.Notification",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait PortalNotification {
    /// Shows a notification under the application's own id for it.
    fn add_notification(
        &self,
        id: &str,
        notification: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<()>;

    /// Takes one away.
    fn remove_notification(&self, id: &str) -> zbus::Result<()>;
}

/// What a click or a button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    /// The notification itself.
    Open,
    Archive,
    MarkAsRead,
    ShowOutbox,
}

impl Button {
    const ALL: [Self; 4] = [
        Self::Open,
        Self::Archive,
        Self::MarkAsRead,
        Self::ShowOutbox,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Open => DEFAULT,
            Self::Archive => "archive",
            Self::MarkAsRead => "mark-as-read",
            Self::ShowOutbox => "show-outbox",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Archive => "Archive",
            Self::MarkAsRead => "Mark as read",
            Self::ShowOutbox => "Show",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|button| button.name() == name)
    }
}

/// A notification to show.
#[derive(Clone)]
pub(super) struct Note {
    /// Ours for it, never used twice.
    pub(super) key: u64,
    pub(super) title: String,
    /// Plain text.
    pub(super) body: String,
    /// The buttons, beside the click on the notification itself.
    pub(super) buttons: &'static [Button],
    /// The freedesktop category.
    pub(super) category: &'static str,
}

/// What came back from the desktop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Reaction {
    /// The user clicked it or one of its buttons.
    Pressed {
        key: u64,
        button: Button,
        /// The permission to bring the window to the front.
        token: Option<String>,
    },
    /// The user dismissed it.
    Dismissed { key: u64 },
    /// The server ended, and what it showed with it.
    Restarted,
}

/// Why a notification was not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Problem {
    /// There is no such service.
    Absent,
    /// It is there and did not do it.
    Failed,
}

impl From<zbus::Error> for Problem {
    fn from(error: zbus::Error) -> Self {
        let absent = match &error {
            zbus::Error::MethodError(name, _, _) => matches!(
                name.as_str(),
                "org.freedesktop.DBus.Error.ServiceUnknown"
                    | "org.freedesktop.DBus.Error.NameHasNoOwner"
                    | "org.freedesktop.DBus.Error.UnknownMethod"
                    | "org.freedesktop.DBus.Error.UnknownInterface"
                    | "org.freedesktop.DBus.Error.UnknownObject"
            ),
            zbus::Error::FDO(error) => matches!(
                **error,
                zbus::fdo::Error::ServiceUnknown(_)
                    | zbus::fdo::Error::NameHasNoOwner(_)
                    | zbus::fdo::Error::UnknownMethod(_)
                    | zbus::fdo::Error::UnknownInterface(_)
                    | zbus::fdo::Error::UnknownObject(_)
            ),
            _ => false,
        };
        if absent { Self::Absent } else { Self::Failed }
    }
}

/// Which of the two ways.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    Direct,
    Portal,
}

/// What a signal said, in the server's own numbers.
#[derive(Debug)]
enum Raw {
    Direct {
        id: u32,
        said: Said,
    },
    Portal {
        id: String,
        action: String,
        token: Option<String>,
    },
    Gone,
}

#[derive(Debug)]
enum Said {
    Token(String),
    Action(String),
    Closed(u32),
}

/// A bus with a listener on it.
struct Link {
    connection: zbus::Connection,
    signals: mpsc::UnboundedReceiver<Raw>,
    listener: JoinHandle<()>,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

/// The desktop's notifications, connected to when the first is shown.
pub(super) struct Desk {
    /// `None` shows nothing, ever.
    bus: Option<Bus>,
    ways: [Way; 2],
    /// Sets the portal's ids of this run apart from an earlier one's, whose buttons may still be on the
    /// screen.
    run: i64,
    link: Option<Link>,
    /// The server's numbers of what it shows for us.
    numbers: HashMap<u32, u64>,
    /// The token that came for a number, before its action does.
    tokens: HashMap<u32, String>,
}

impl Desk {
    /// The desktop on `bus`; `run` is different for every run of my-mail.
    pub(super) fn new(bus: Option<Bus>, run: i64) -> Self {
        Self::with_ways(bus, run, Path::new("/.flatpak-info").exists())
    }

    pub(super) fn with_ways(bus: Option<Bus>, run: i64, sandboxed: bool) -> Self {
        Self {
            bus,
            ways: if sandboxed {
                [Way::Portal, Way::Direct]
            } else {
                [Way::Direct, Way::Portal]
            },
            run,
            link: None,
            numbers: HashMap::new(),
            tokens: HashMap::new(),
        }
    }

    /// Shows `note`; whether it is there now.
    pub(super) async fn show(&mut self, note: &Note) -> bool {
        let Some(bus) = self.bus.clone() else {
            return false;
        };
        let shown = tokio::time::timeout(PATIENCE, async {
            let connection = self.connect(&bus).await?;
            for way in self.ways {
                match self.show_on(way, &connection, note).await {
                    Err(Problem::Absent) => {}
                    shown => return shown,
                }
            }
            Err(Problem::Absent)
        })
        .await;
        match shown {
            Ok(Ok(())) => return true,
            Ok(Err(Problem::Absent)) => {
                tracing::debug!("nothing here shows notifications; new mail is only in the list");
            }
            Ok(Err(Problem::Failed)) => tracing::warn!("a notification was not shown"),
            Err(_) => tracing::warn!("the notification server does not answer"),
        }
        false
    }

    async fn show_on(
        &mut self,
        way: Way,
        connection: &zbus::Connection,
        note: &Note,
    ) -> Result<(), Problem> {
        match way {
            Way::Direct => {
                let server = NotificationsProxy::new(connection).await?;
                let can = server.get_capabilities().await?;
                let can = |name: &str| can.iter().any(|capability| capability == name);
                let body = if can("body-markup") {
                    escape_markup(&note.body)
                } else {
                    note.body.clone()
                };
                let mut actions = Vec::new();
                if can("actions") {
                    for button in [Button::Open].iter().chain(note.buttons) {
                        actions.extend([button.name(), button.label()]);
                    }
                }
                let hints = HashMap::from([
                    ("desktop-entry", Variant::from(APP_ID)),
                    ("category", Variant::from(note.category)),
                ]);
                let number = server
                    .notify(
                        crate::APP_NAME,
                        0,
                        APP_ID,
                        &note.title,
                        &body,
                        &actions,
                        hints,
                        -1,
                    )
                    .await?;
                self.numbers.insert(number, note.key);
            }
            Way::Portal => {
                let buttons: Vec<HashMap<&str, Variant<'_>>> = note
                    .buttons
                    .iter()
                    .map(|button| {
                        HashMap::from([
                            ("label", Variant::from(button.label())),
                            ("action", Variant::from(button.name())),
                        ])
                    })
                    .collect();
                let mut notification = HashMap::from([
                    ("title", Variant::from(note.title.as_str())),
                    ("body", Variant::from(note.body.as_str())),
                    ("default-action", Variant::from(DEFAULT)),
                ]);
                if !buttons.is_empty() {
                    notification.insert("buttons", Variant::from(buttons));
                }
                PortalNotificationProxy::new(connection)
                    .await?
                    .add_notification(&self.portal_id(note.key), notification)
                    .await?;
            }
        }
        Ok(())
    }

    /// Takes a notification away, if it is still there.
    pub(super) async fn withdraw(&mut self, key: u64) {
        let number = self
            .numbers
            .iter()
            .find(|(_, known)| **known == key)
            .map(|(number, _)| *number);
        let Some(connection) = self.link.as_ref().map(|link| link.connection.clone()) else {
            return;
        };
        let id = self.portal_id(key);
        let gone = tokio::time::timeout(PATIENCE, async {
            match number {
                Some(number) => {
                    NotificationsProxy::new(&connection)
                        .await?
                        .close_notification(number)
                        .await
                }
                None => {
                    PortalNotificationProxy::new(&connection)
                        .await?
                        .remove_notification(&id)
                        .await
                }
            }
        })
        .await;
        if !matches!(gone, Ok(Ok(()))) {
            // The server is gone, or closed it by itself.
            tracing::debug!("a notification could not be withdrawn");
        }
        self.forget(key);
    }

    /// `key` is over: nothing that still comes for it counts.
    pub(super) fn forget(&mut self, key: u64) {
        let tokens = &mut self.tokens;
        self.numbers.retain(|number, known| {
            if *known == key {
                tokens.remove(number);
            }
            *known != key
        });
    }

    /// The next thing the user did with one of ours. Waits for ever while nothing was shown.
    /// Cancelling it loses nothing.
    pub(super) async fn reaction(&mut self) -> Reaction {
        loop {
            let Some(link) = &mut self.link else {
                return std::future::pending().await;
            };
            let Some(raw) = link.signals.recv().await else {
                // The bus is gone. The next notification tries it again.
                self.link = None;
                self.numbers.clear();
                self.tokens.clear();
                return Reaction::Restarted;
            };
            if let Some(reaction) = self.understand(raw) {
                return reaction;
            }
        }
    }

    fn understand(&mut self, raw: Raw) -> Option<Reaction> {
        match raw {
            Raw::Gone => {
                self.numbers.clear();
                self.tokens.clear();
                Some(Reaction::Restarted)
            }
            Raw::Direct { id, said } => {
                let key = *self.numbers.get(&id)?;
                match said {
                    Said::Token(token) => {
                        self.tokens.insert(id, token);
                        None
                    }
                    Said::Action(name) => Some(Reaction::Pressed {
                        key,
                        button: Button::from_name(&name)?,
                        token: self.tokens.remove(&id),
                    }),
                    // 1 is "expired": many servers keep it in a list, where it can still be
                    // pressed and should go away once the mail is read.
                    Said::Closed(1) => None,
                    Said::Closed(_) => {
                        self.forget(key);
                        Some(Reaction::Dismissed { key })
                    }
                }
            }
            Raw::Portal { id, action, token } => Some(Reaction::Pressed {
                key: self.portal_key(&id)?,
                button: Button::from_name(&action)?,
                token,
            }),
        }
    }

    fn portal_id(&self, key: u64) -> String {
        format!("mail-{}-{key}", self.run)
    }

    fn portal_key(&self, id: &str) -> Option<u64> {
        id.strip_prefix(&format!("mail-{}-", self.run))?
            .parse()
            .ok()
    }

    async fn connect(&mut self, bus: &Bus) -> Result<zbus::Connection, Problem> {
        if let Some(link) = &self.link {
            return Ok(link.connection.clone());
        }
        let connection = match bus {
            Bus::Session => zbus::Connection::session().await,
            Bus::Address(address) => {
                zbus::connection::Builder::address(address.as_str())
                    .build()
                    .await
            }
        }
        // No bus: a session without a desktop.
        .map_err(|_| Problem::Absent)?;
        let (said, signals) = mpsc::unbounded_channel();
        // Listening before anything is shown, so that no click is missed.
        let listening = listen(&connection).await?;
        self.link = Some(Link {
            connection: connection.clone(),
            signals,
            listener: tokio::spawn(listening.forward(said)),
        });
        Ok(connection)
    }
}

/// The signals of both ways.
struct Listening {
    direct: zbus::proxy::SignalStream<'static>,
    portal: zbus::proxy::SignalStream<'static>,
    owner: zbus::proxy::OwnerChangedStream<'static>,
}

async fn listen(connection: &zbus::Connection) -> zbus::Result<Listening> {
    let server = NotificationsProxy::new(connection).await?;
    let portal = PortalNotificationProxy::new(connection).await?;
    Ok(Listening {
        // One stream for all of its signals: the token comes before the action it is for.
        direct: server.inner().receive_all_signals().await?,
        portal: portal.inner().receive_signal("ActionInvoked").await?,
        owner: server.inner().receive_owner_changed().await?,
    })
}

impl Listening {
    async fn forward(mut self, said: mpsc::UnboundedSender<Raw>) {
        loop {
            let raw = tokio::select! {
                Some(message) = self.direct.next() => direct(&message),
                Some(message) = self.portal.next() => portal(&message),
                Some(owner) = self.owner.next() => owner.is_none().then_some(Raw::Gone),
                else => return,
            };
            if let Some(raw) = raw
                && said.send(raw).is_err()
            {
                return;
            }
        }
    }
}

/// Reads a signal of the notification server; `None` for one that is not known or makes no sense.
fn direct(message: &zbus::Message) -> Option<Raw> {
    let header = message.header();
    let body = message.body();
    let said = |(id, said)| Raw::Direct { id, said };
    match header.member()?.as_str() {
        "ActivationToken" => body
            .deserialize::<(u32, String)>()
            .ok()
            .map(|(id, token)| said((id, Said::Token(token)))),
        "ActionInvoked" => body
            .deserialize::<(u32, String)>()
            .ok()
            .map(|(id, action)| said((id, Said::Action(action)))),
        "NotificationClosed" => body
            .deserialize::<(u32, u32)>()
            .ok()
            .map(|(id, reason)| said((id, Said::Closed(reason)))),
        _ => None,
    }
}

/// Reads the portal's signal: the id, the action, and among its parameters the platform's data with
/// the token (since version 2 of the portal).
fn portal(message: &zbus::Message) -> Option<Raw> {
    let (id, action, parameters) = message
        .body()
        .deserialize::<(String, String, Vec<OwnedVariant>)>()
        .ok()?;
    let token = parameters.into_iter().find_map(|parameter| {
        let mut data = HashMap::<String, OwnedVariant>::try_from(parameter).ok()?;
        String::try_from(data.remove("activation-token")?).ok()
    });
    Some(Raw::Portal { id, action, token })
}

#[cfg(test)]
pub(super) mod tests;
