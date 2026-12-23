//! What finding and checking share: the ways to the network, and how long each may take.

use std::time::Duration;

use my_mail_net::{NetError, TlsClient};

use crate::look::Looker;
use crate::net::Net;
#[cfg(feature = "test-endpoints")]
use crate::net::TestNetwork;
use crate::web::{NoWebClient, Web};

/// What the desktop says about the network. On Linux it is the `NetworkMonitor` portal's answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Network {
    /// Nothing is known.
    #[default]
    Unknown,
    /// The internet is there.
    Online,
    /// There is no network.
    Offline,
    /// The network asks for a sign-in of its own first.
    AsksForSignIn,
}

/// How long the steps may take: a person is waiting.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Limits {
    /// One settings file, redirects included.
    pub file: Duration,
    /// One look at a server under a usual name.
    pub look: Duration,
    /// Reaching a server up to its greeting, encryption included.
    pub open: Duration,
    /// One sign-in. Servers answer a wrong password late on purpose.
    pub sign_in: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            file: Duration::from_secs(6),
            look: Duration::from_secs(6),
            open: Duration::from_secs(12),
            sign_in: Duration::from_secs(25),
        }
    }
}

/// Finding and checking could not be made ready.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NotReady {
    /// This computer's list of trusted certificates could not be read.
    #[error(transparent)]
    Certificates(#[from] NetError),
    /// The web client could not be made.
    #[error(transparent)]
    Web(#[from] NoWebClient),
}

/// Finds the servers of a mail address ([`Discoverer::look_up`]) and checks that they let the user in
/// ([`Discoverer::sign_in`]). Every step can be cancelled by dropping its future.
#[derive(Debug, Clone)]
pub struct Discoverer {
    pub(crate) net: Net,
    pub(crate) web: Web,
    pub(crate) looker: Looker,
    pub(crate) tls: TlsClient,
    pub(crate) limits: Limits,
}

impl Discoverer {
    /// Reads the certificates this computer trusts. Nobody is asked anything yet.
    ///
    /// # Errors
    ///
    /// [`NotReady`] when there are none.
    pub async fn load() -> Result<Self, NotReady> {
        let tls = TlsClient::load().await?;
        Self::with(Net::default(), tls, None, Limits::default()).await
    }

    /// One that sees only the network a test made.
    ///
    /// # Errors
    ///
    /// [`NotReady`] when the test's certificate is none.
    #[cfg(feature = "test-endpoints")]
    pub async fn for_tests(network: TestNetwork, limits: Limits) -> Result<Self, NotReady> {
        let tls = TlsClient::trusting(&network.root)?;
        let root = Some(network.root.clone());
        Self::with(Net::for_tests(network), tls, root, limits).await
    }

    async fn with(
        net: Net,
        tls: TlsClient,
        root: Option<Vec<u8>>,
        limits: Limits,
    ) -> Result<Self, NotReady> {
        let made = {
            let net = net.clone();
            // Both read the system's certificates from files.
            tokio::task::spawn_blocking(move || {
                let looker = Looker::new(root.as_deref()).map_err(NetError::NoRoots)?;
                let web = Web::new(net, limits.file, root.as_deref())?;
                Ok::<_, NotReady>((looker, web))
            })
            .await
        };
        // The task is not cancelled, so only a runtime that ends leaves it undone.
        let (looker, web) = made.map_err(|_| NoWebClient)??;
        Ok(Self {
            net,
            web,
            looker,
            tls,
            limits,
        })
    }
}
