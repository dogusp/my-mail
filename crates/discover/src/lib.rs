//! From a mail address to its servers and its way to sign in, and whether they let the user in.
//!
//! ```no_run
//! use my_mail_discover::{Address, Discoverer, Network, Outcome, Secret};
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let address = Address::new("alex@example.org")?;
//! let discoverer = Discoverer::load().await?;
//! match discoverer.look_up(&address, Network::Unknown).await {
//!     Outcome::Microsoft => println!("sign in in the browser"),
//!     Outcome::NotFound(_) => println!("ask Thunderbird's list, or type the servers"),
//!     Outcome::Found(settings) => {
//!         let settings = settings.ready(address.domain()).unwrap_or_else(|unconfirmed| {
//!             println!("are these yours? {:?}", unconfirmed.confirm().places);
//!             // Only when the user says yes.
//!             unconfirmed.confirmed()
//!         });
//!         let password = Secret::Password("from the field".to_owned().into());
//!         let signed_in = discoverer
//!             .sign_in(&settings, &password, None, Network::Unknown, |step| println!("{step:?}"))
//!             .await?;
//!         println!("add the account of {}", signed_in.incoming_user);
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! - [`Address`] is what the user typed; its domain is what is looked up, never the address.
//! - [`Discoverer::look_up`] asks the table inside the app, then only the domain itself.
//!   [`Discoverer::ask_thunderbird`] asks a third party and belongs to a button.
//! - [`Settings::ready`]: what anybody but my-mail or the user said is confirmed before a password is
//!   typed. [`Ready`] settings are the only ones that can be signed in with.
//! - [`Discoverer::sign_in`] checks both servers; a [`Problem`] is what the card says.
//! - [`Provider`] knows how one signs in at the large providers, and what their cards say.
//!
//! **Everything that arrives is a stranger's.** Answers have limits, a settings file has no DTD and no
//! entities, only HTTPS is asked, and nothing on the user's own network is reached because a stranger
//! names it. **No password leaves without verified encryption**, and there is no way around that.
//! **Nothing personal is logged**: no address, domain, server or word of a server; `Debug` leaves
//! them out too.

mod account;
mod address;
mod autoconfig;
mod check;
mod discoverer;
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
mod look;
mod lookup;
mod net;
mod problem;
mod provider;
mod settings;
mod table;
#[cfg(test)]
mod tests;
mod web;

pub use account::NotKept;
pub use address::{Address, AddressProblem, Domain, split_host};
pub use check::{Progress, Secret, SignedIn};
pub use discoverer::{Discoverer, Limits, Network, NotReady};
pub use lookup::{NotFound, Obstacle, Outcome, Private};
#[cfg(feature = "test-endpoints")]
pub use net::TestNetwork;
pub use problem::{Failure, Problem, Trouble};
pub use provider::{Help, Provider, SignIn, Step};
pub use settings::{Confirm, Encryption, Origin, Ready, Server, Settings, Side, Unconfirmed, Way};
#[cfg(feature = "table-tool")]
#[doc(hidden)]
pub use table::tool as table_tool;
pub use web::{NoFile, NoWebClient, SmallFile};
