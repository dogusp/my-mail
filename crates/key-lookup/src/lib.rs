//! Looks for somebody's OpenPGP key: at the servers of his mail domain, on the public list keys.openpgp.org, and in the
//! mail he sent.
//!
//! **Nothing here happens by itself.** Every question tells a server whom somebody is about to write to, so each is asked
//! only after the person pressed "Look", for one address. The domain is asked first, which knows its own people, and
//! then the public list, always: a key that was taken back is so wherever that is known.
//!
//! **What is found is an [`Offer`].** Whoever runs a server can put any key there. An offer has a fingerprint to compare;
//! nothing in this crate stores a key, chooses one, or says that it is somebody's.
//!
//! | Module | What it owns |
//! |---|---|
//! | `domain` | Where a domain has its keys (Web Key Directory, draft-koch-openpgp-webkey-service-22) |
//! | `list` | keys.openpgp.org: looking there, and putting one's own key there |
//! | [`autocrypt`] | Keys in the headers of mail (Autocrypt, level 1). No network |
//! | `offer` | From an answer to what may be offered |
//! | `web`, `net` | HTTPS to servers of strangers, on the public internet only |
#![allow(clippy::doc_markdown, reason = "OpenPGP is a name")]

pub mod autocrypt;
mod domain;
mod list;
mod net;
mod offer;
mod web;

use crate::offer::Copies;
use std::time::{Duration, SystemTime};

use my_mail_seal::facts::Address;
use my_mail_seal::{Error, Seals};

pub use list::Publication;
#[cfg(feature = "test-endpoints")]
pub use net::TestNetwork;
pub use offer::{Offer, Over, Place, Search, offers, over};
pub use web::NoWebClient;

use net::Net;
use web::Web;

/// How long one place may take, redirects and all.
const LIMIT: Duration = Duration::from_secs(15);

/// Why a place told nothing. **Not** that it has no key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Problem {
    /// Nobody answered: no connection, no server, or none that is secure.
    #[error("the server did not answer")]
    NoAnswer,
    /// It was asked too often, and wants to be left alone for some minutes.
    #[error("the server was asked too often")]
    Busy,
    /// It answered something that is no answer to the question.
    #[error("the server did not answer as expected")]
    Unexpected,
}

/// Looks for keys. It is made once.
#[derive(Debug, Clone)]
pub struct KeyLookup {
    web: Web,
    net: Net,
}

impl KeyLookup {
    /// It reads the system's certificates, so it is called where blocking is allowed.
    ///
    /// # Errors
    /// [`NoWebClient`] if there is no way to make connections.
    pub fn new() -> Result<Self, NoWebClient> {
        Self::with(Net::default(), LIMIT, None)
    }

    /// One that asks a test's own servers, and never anybody else.
    ///
    /// # Errors
    /// [`NoWebClient`] if the test's certificate cannot be read.
    #[cfg(feature = "test-endpoints")]
    pub fn for_tests(network: TestNetwork, limit: Duration) -> Result<Self, NoWebClient> {
        let root = network.root.clone();
        Self::with(Net::for_tests(network), limit, Some(&root))
    }

    fn with(net: Net, limit: Duration, root: Option<&[u8]>) -> Result<Self, NoWebClient> {
        let web = Web::new(net.clone(), limit, root)?;
        Ok(Self { web, net })
    }

    /// Looks for the key of this address, at its domain and then on the public list. **Only after the person pressed for
    /// it.** An address that is none, or in a network of one's own, is nowhere.
    ///
    /// # Errors
    /// Only if the helper that looks at keys did not work. What a server did wrong is in [`Search::problems`]: with
    /// [`Place::PublicList`] there, a key from the domain is offered all the same, and it is said that the list told nothing.
    pub async fn find(
        &self,
        seals: &Seals,
        address: &str,
        now: SystemTime,
    ) -> Result<Search, Error> {
        let (mut search, mut copies) = (Search::default(), Copies::default());
        let Some(read) = Address::read(address) else {
            return Ok(search);
        };
        let Some(domain) = net::public_name(read.domain()) else {
            return Ok(search);
        };
        // Both, also when the domain has a key: only the list may know that it was taken back.
        for place in [Place::Domain, Place::PublicList] {
            let answer = match place {
                Place::Domain => self.at_domain(address, &read, &domain).await,
                _ => self.on_list(address).await,
            };
            match answer {
                Ok(Some(keys)) => copies.take(&keys, &read, place),
                Ok(None) => {}
                Err(problem) => {
                    tracing::debug!(?place, %problem, "a place for keys told nothing");
                    search.problems.push((place, problem));
                }
            }
        }
        search.judge(copies, &read, seals, now).await?;
        Ok(search)
    }
}
