//! One my-mail at a time: the running one owns its name on the session bus and serves
//! `org.freedesktop.Application` there (Desktop Entry Specification, "D-Bus Activation"); another start
//! hands over what it was started with and ends.
//!
//! What comes in is another program's: links are read as any other, and tokens are only passed on.

// The `interface` macro hands over what came on the bus by value, whether it is used or not.
#![allow(clippy::needless_pass_by_value, clippy::used_underscore_binding)]

use std::collections::HashMap;
use std::time::Duration;

use tokio::sync::mpsc;
use zbus::fdo::RequestNameFlags;
use zbus::{OwnedVariant, Variant};

use super::Input;
use crate::accounts::Bus;

/// The name on the bus, which is the application's id.
const NAME: &str = "io.github.dogusp.my-mail";

/// Its path, which the specification makes from the id.
const PATH: &str = "/io/github/dogusp/my_mail";

/// How long the bus, and a running my-mail, have to answer.
const PATIENCE: Duration = Duration::from_secs(5);

/// How often the name is asked for when its owner goes away meanwhile.
const TRIES: u32 = 5;

/// The most links taken from one call.
const MOST_LINKS: usize = 10;

/// The longest activation token passed on.
const LONGEST_TOKEN: usize = 1024;

/// What another start asked for.
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) struct Arrived {
    /// A link to write from.
    pub(super) link: Option<String>,
    /// The XDG activation token.
    pub(super) activation: Option<String>,
}

/// What became of the claim.
pub(crate) enum Claimed {
    /// This is the one.
    Ours(Instance),
    /// Another one runs and took over what this one was started with.
    HandedOver,
    /// Another one runs and does not answer.
    NotAnswering,
    /// There is no bus: every start is its own.
    NoBus,
}

/// The hold on the name.
pub(crate) struct Instance {
    connection: zbus::Connection,
}

impl Instance {
    /// Lets the name go, so that a start from now on is a new one.
    pub(super) async fn release(self) {
        if let Err(error) = self.connection.release_name(NAME).await {
            tracing::debug!(%error, "the application's name could not be released");
        }
    }
}

struct Application {
    inputs: mpsc::UnboundedSender<Input>,
}

impl Application {
    fn arrived(&self, link: Option<String>, data: &HashMap<String, OwnedVariant>) {
        let _ = self.inputs.send(Input::Arrived(Arrived {
            link,
            activation: token(data),
        }));
    }
}

/// The activation token among the platform data: Wayland's, or X11's startup id.
fn token(data: &HashMap<String, OwnedVariant>) -> Option<String> {
    ["activation-token", "desktop-startup-id"]
        .iter()
        .filter_map(|name| data.get(*name))
        .filter_map(|value| <&str>::try_from(value).ok())
        .find_map(usable_token)
}

/// `token`, if it can be one.
pub(super) fn usable_token(token: &str) -> Option<String> {
    let usable = !token.is_empty()
        && token.len() <= LONGEST_TOKEN
        && token.chars().all(|c| c.is_ascii_graphic() || c == ' ');
    usable.then(|| token.to_owned())
}

#[zbus::interface(name = "org.freedesktop.Application")]
impl Application {
    /// my-mail was started again.
    fn activate(&self, platform_data: HashMap<String, OwnedVariant>) {
        self.arrived(None, &platform_data);
    }

    /// my-mail was started again with links.
    fn open(&self, uris: Vec<String>, platform_data: HashMap<String, OwnedVariant>) {
        if uris.is_empty() {
            self.arrived(None, &platform_data);
        }
        for uri in uris.into_iter().take(MOST_LINKS) {
            self.arrived(Some(uri), &platform_data);
        }
    }

    /// The desktop file names no actions, so there is nothing to do but to come to the front.
    fn activate_action(
        &self,
        _action_name: String,
        _parameter: Vec<OwnedVariant>,
        platform_data: HashMap<String, OwnedVariant>,
    ) {
        self.arrived(None, &platform_data);
    }
}

/// Becomes the running my-mail on `bus`, or gives `started_with` to the one that is.
pub(crate) async fn claim(
    bus: &Bus,
    inputs: &mpsc::UnboundedSender<Input>,
    started_with: &Arrived,
) -> Claimed {
    for _ in 0..TRIES {
        let made = tokio::time::timeout(PATIENCE, take(bus, inputs)).await;
        match made {
            Ok(Ok(connection)) => return Claimed::Ours(Instance { connection }),
            Ok(Err(zbus::Error::NameTaken)) => {}
            Ok(Err(_)) => {
                // The error's text can name the bus's address.
                tracing::info!("there is no session bus; a second start is not noticed");
                return Claimed::NoBus;
            }
            Err(_) => {
                tracing::warn!("the session bus does not answer; a second start is not noticed");
                return Claimed::NoBus;
            }
        }
        match tokio::time::timeout(PATIENCE, hand_over(bus, started_with)).await {
            Ok(Ok(())) => return Claimed::HandedOver,
            // It went away meanwhile, or has just not started to serve.
            Ok(Err(error)) => {
                tracing::debug!(name = ?error.name(), "the running my-mail did not take over");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            Err(_) => return Claimed::NotAnswering,
        }
    }
    Claimed::NotAnswering
}

async fn connect(bus: &Bus) -> zbus::Result<zbus::Connection> {
    match bus {
        Bus::Session => zbus::Connection::session().await,
        Bus::Address(address) => {
            zbus::connection::Builder::address(address.as_str())
                .build()
                .await
        }
    }
}

async fn take(bus: &Bus, inputs: &mpsc::UnboundedSender<Input>) -> zbus::Result<zbus::Connection> {
    let connection = connect(bus).await?;
    let inputs = inputs.clone();
    // Served before the name is there: whoever sees the name can call.
    connection
        .object_server()
        .at(PATH, Application { inputs })
        .await?;
    let alone = RequestNameFlags::DO_NOT_QUEUE;
    connection.request_name_with_flags(NAME, alone).await?;
    Ok(connection)
}

/// The error of a call, without the text, which can hold what was sent.
struct CallError(zbus::Error);

impl CallError {
    fn name(&self) -> Option<String> {
        match &self.0 {
            zbus::Error::MethodError(name, ..) => Some(name.to_string()),
            _ => None,
        }
    }
}

async fn hand_over(bus: &Bus, started_with: &Arrived) -> Result<(), CallError> {
    let mut data: HashMap<&str, Variant<'_>> = HashMap::new();
    if let Some(token) = &started_with.activation {
        data.insert("activation-token", Variant::from(token.as_str()));
        data.insert("desktop-startup-id", Variant::from(token.as_str()));
    }
    let interface = Some("org.freedesktop.Application");
    let call = async {
        let connection = connect(bus).await?;
        match &started_with.link {
            Some(link) => {
                let body = (vec![link.as_str()], data);
                connection
                    .call_method(Some(NAME), PATH, interface, "Open", &body)
                    .await
            }
            None => {
                connection
                    .call_method(Some(NAME), PATH, interface, "Activate", &(data,))
                    .await
            }
        }
    };
    call.await.map(drop).map_err(CallError)
}
