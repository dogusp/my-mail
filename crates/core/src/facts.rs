//! What the application tells the core of the system, where no portal does: how the system looks, and whether there is
//! a network. On Windows and macOS Qt knows both and says when they change; the application hands them on.
//!
//! [`system_facts`] gives the two ends: the application keeps the [`SystemTeller`], and the [`SystemFacts`] go into the
//! core's configuration ([`AppearanceSource::Application`](crate::AppearanceSource) and
//! [`AccountsConfig::with_facts`](crate::AccountsConfig::with_facts)).

use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, watch};

use crate::appearance::SystemAppearance;

/// How far the network reaches, as far as the system knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reach {
    /// The system does not say.
    #[default]
    Unknown,
    /// Nowhere: there is no connection.
    Nowhere,
    /// The computers around. Whether there is more behind them the system found no way to see.
    Nearby,
    /// The internet.
    Internet,
}

/// What the system says of the network.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SystemNetwork {
    /// How far it reaches.
    pub reach: Reach,
    /// A page has to be answered first, in a hotel for example.
    pub captive: bool,
    /// What goes over it costs money or counts against a limit.
    pub metered: bool,
}

impl SystemNetwork {
    /// What it means for mail.
    ///
    /// "Nearby" is not offline: many companies forbid the question by which Windows finds the internet, and their mail
    /// arrives all the same. It is found out by trying then.
    fn connectivity(self) -> Connectivity {
        match (self.captive, self.reach) {
            (true, _) | (_, Reach::Nowhere) => Connectivity::Offline,
            (_, Reach::Internet) => Connectivity::Online,
            (_, Reach::Unknown | Reach::Nearby) => Connectivity::Unknown,
        }
    }
}

/// The application's end: says what the system says, from any thread.
#[derive(Debug)]
pub struct SystemTeller {
    look: watch::Sender<Option<SystemAppearance>>,
    network: watch::Sender<SystemNetwork>,
}

impl SystemTeller {
    /// The system looks like this now.
    pub fn look(&self, look: SystemAppearance) {
        self.look.send_replace(Some(look));
    }

    /// The network is like this now.
    pub fn network(&self, network: SystemNetwork) {
        self.network.send_replace(network);
    }
}

/// The core's end.
#[derive(Debug, Clone)]
pub struct SystemFacts {
    look: watch::Receiver<Option<SystemAppearance>>,
    network: watch::Receiver<SystemNetwork>,
}

/// The same when they have the same teller.
impl PartialEq for SystemFacts {
    fn eq(&self, other: &Self) -> bool {
        self.look.same_channel(&other.look)
    }
}

impl Eq for SystemFacts {}

/// The two ends. Nothing is known until the first is told.
#[must_use]
pub fn system_facts() -> (SystemTeller, SystemFacts) {
    let (look, looks) = watch::channel(None);
    let (network, networks) = watch::channel(SystemNetwork::default());
    (
        SystemTeller { look, network },
        SystemFacts {
            look: looks,
            network: networks,
        },
    )
}

impl SystemFacts {
    /// Passes the look on to `told` at each change, until there is no teller any more. Then what was last stays; when
    /// nothing ever was, the system has no preferences.
    pub(crate) async fn follow_look(mut self, told: &mpsc::UnboundedSender<SystemAppearance>) {
        let mut any = false;
        loop {
            let look = *self.look.borrow_and_update();
            if let Some(look) = look {
                any = true;
                // The receiver is gone only when the core stops.
                let _ = told.send(look);
            }
            if self.look.changed().await.is_err() {
                break;
            }
        }
        if !any {
            let _ = told.send(SystemAppearance::default());
        }
    }

    /// Passes the network on at each change, until nobody listens. Without a teller nothing is known any more.
    pub(crate) async fn follow_network(
        mut self,
        state: &watch::Sender<Connectivity>,
        metered: &watch::Sender<bool>,
    ) {
        let following = async {
            loop {
                let network = *self.network.borrow_and_update();
                metered.send_replace(network.metered);
                let now = network.connectivity();
                if state.send_replace(now) != now {
                    tracing::debug!(connectivity = ?now, "the network changed");
                }
                if self.network.changed().await.is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            () = following => {}
            () = state.closed() => {}
        }
        state.send_replace(Connectivity::Unknown);
        metered.send_replace(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::appearance::ColorScheme;

    fn network(reach: Reach) -> SystemNetwork {
        SystemNetwork {
            reach,
            ..SystemNetwork::default()
        }
    }

    #[test]
    fn a_network_without_a_known_way_out_is_tried() {
        for (reach, expected) in [
            (Reach::Unknown, Connectivity::Unknown),
            (Reach::Nowhere, Connectivity::Offline),
            (Reach::Nearby, Connectivity::Unknown),
            (Reach::Internet, Connectivity::Online),
        ] {
            assert_eq!(network(reach).connectivity(), expected, "{reach:?}");
            let captive = SystemNetwork {
                captive: true,
                ..network(reach)
            };
            assert_eq!(captive.connectivity(), Connectivity::Offline, "{reach:?}");
        }
    }

    #[tokio::test]
    async fn the_network_is_passed_on_until_the_teller_goes() {
        let (teller, facts) = system_facts();
        teller.network(network(Reach::Internet));
        let (state, mut states) = watch::channel(Connectivity::Unknown);
        let (metered, is_metered) = watch::channel(false);
        let following = tokio::spawn(async move { facts.follow_network(&state, &metered).await });
        states
            .wait_for(|now| *now == Connectivity::Online)
            .await
            .unwrap();
        assert!(!*is_metered.borrow());
        teller.network(SystemNetwork {
            metered: true,
            ..network(Reach::Nowhere)
        });
        states
            .wait_for(|now| *now == Connectivity::Offline)
            .await
            .unwrap();
        assert!(*is_metered.borrow());
        drop(teller);
        states.changed().await.unwrap();
        assert_eq!(*states.borrow(), Connectivity::Unknown);
        following.await.unwrap();
        assert!(!*is_metered.borrow());
    }

    #[tokio::test]
    async fn nobody_listening_ends_it() {
        let (_teller, facts) = system_facts();
        let (state, states) = watch::channel(Connectivity::Unknown);
        let (metered, _) = watch::channel(false);
        drop(states);
        facts.follow_network(&state, &metered).await;
    }

    #[tokio::test]
    async fn the_look_is_passed_on_and_the_last_one_stays() {
        let (teller, facts) = system_facts();
        let (told, mut looks) = mpsc::unbounded_channel();
        let following = tokio::spawn(async move { facts.follow_look(&told).await });
        let mut look = SystemAppearance {
            color_scheme: ColorScheme::PreferDark,
            ..SystemAppearance::default()
        };
        teller.look(look);
        assert_eq!(looks.recv().await, Some(look));
        look.color_scheme = ColorScheme::PreferLight;
        teller.look(look);
        assert_eq!(looks.recv().await, Some(look));
        drop(teller);
        following.await.unwrap();
        assert_eq!(looks.recv().await, None, "nothing after the last one");
    }

    #[tokio::test]
    async fn a_teller_that_never_spoke_leaves_the_defaults() {
        let (teller, facts) = system_facts();
        assert_eq!(facts, facts.clone());
        assert_ne!(facts, system_facts().1);
        drop(teller);
        let (told, mut looks) = mpsc::unbounded_channel();
        facts.follow_look(&told).await;
        assert_eq!(looks.recv().await, Some(SystemAppearance::default()));
    }
}
