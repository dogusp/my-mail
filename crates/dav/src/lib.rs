//! Calendars and contacts at servers that speak `CalDAV` and `CardDAV`: iCloud, Fastmail, Yahoo, GMX, Zoho, Nextcloud and any
//! other one.
//!
//! ```no_run
//! use std::collections::HashMap;
//!
//! use my_mail_dav::{Dav, Finder, Found, Kind, Limits, Outcome, Telling};
//! use my_mail_ical::Calendar;
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let found = Finder::load().await?.find(Kind::Calendars, "example.org", None).await?;
//! let service = match found {
//!     Found::Ready(service) => service,
//!     // Only when the user says that these hosts are theirs.
//!     Found::Confirm(unconfirmed) => unconfirmed.confirmed(),
//! };
//! let password = my_mail_net::Credential::password("ann@example.org", "from the field".to_owned().into())?;
//! let dav = Dav::new(service, password, Limits::default()).await?;
//! let homes = dav.homes().await?;
//! for calendar in dav.collections(&homes, &[]).await?.list {
//!     // Everything the first time; later with the mark and the versions that were stored.
//!     let changes = dav.changes(&calendar, None, &HashMap::new()).await?;
//!     let fetched = dav.fetch::<Calendar>(&calendar, &changes.changed, &[], jiff::Timestamp::now()).await?;
//!     for item in &fetched.items {
//!         let mut changed = item.file.clone();
//!         if let Some(event) = changed.series.first_mut().and_then(|series| series.master_mut()) {
//!             event.set_summary("Lunch");
//!         }
//!         match dav.change(&homes, &calendar, item, &changed, Telling::Nobody).await? {
//!             Outcome::Saved(_) => println!("done"),
//!             Outcome::ChangedElsewhere(_) => println!("somebody else was faster; look at it"),
//!             Outcome::Gone => println!("it was deleted"),
//!         }
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! - [`Finder`] goes from a domain, or from what the user typed, to a [`Service`]. What a stranger says about where it is has to
//!   be confirmed by the user before a password goes there ([`Unconfirmed`]).
//! - [`Dav`] is one account at one service. [`Dav::homes`] says what the server can do ([`Abilities`]), [`Dav::collections`]
//!   lists its calendars or address books with colours and [`Rights`].
//! - [`Dav::changes`] and [`Dav::fetch`] are a round: what changed since the [`Mark`], and what it says now. The mark is
//!   stored when everything of the round is.
//! - [`Dav::create`], [`Dav::change`], [`Dav::delete`], [`Dav::move_to`] and [`Dav::split`] write.
//! - [`Telling`] is the user's word on whether people hear of it, [`Told`] what came of that.
//!
//! **No password goes to a host the user did not confirm**, whatever a server, a redirect or DNS says
//! ([`DavError::OtherHost`]), and none without verified encryption.
//! **Missing is not gone**: something is only taken for deleted when the server says so about it, and its calendar is there
//! without it.
//! **A stranger's answer is none**: a page to sign in at, in front of the server, saves, deletes and marks nothing.
//! **Nothing is written over**: a change goes over the version it was made from, or not at all. Every call that writes can be
//! made again and does nothing twice ([`DavError::OutcomeUnknown`]).
//! **Nobody hears of anything the user did not send** ([`DavError::WouldTell`]), and
//! nobody is invited on a guess: where a server doesn't say who invites people, the user decides
//! ([`DavError::InvitationsUndecided`]).
//! **Everything that arrives is a stranger's**: answers have limits, XML has no DTD and no entities. Nothing personal is
//! logged, and `Debug` leaves it out.

mod answer;
mod changes;
mod client;
mod collections;
mod digest;
mod error;
#[cfg(feature = "test-endpoints")]
pub mod fake;
mod fetch;
mod file;
mod finder;
mod free_busy;
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
mod genuine;
mod homes;
mod href;
mod http;
mod net;
mod service;
mod tell;
mod write;
mod xml;

pub use changes::{Changes, Entry, InvalidMark, Known, Mark};
pub use client::Dav;
pub use collections::{CardVersions, Collection, Collections, Following, Look, Rights};
pub use error::{BadAnswer, Certificate, DavError, Network, OtherHost, Result};
pub use fetch::{Fetched, Unreadable, Waiting};
pub use file::{File, Item, Problem, is_same};
pub use finder::{Finder, Found, NotFound};
pub use free_busy::Availability;
pub use homes::{Abilities, Homes, Invitations};
pub use href::{Href, InvalidHref};
pub use http::Limits;
#[cfg(feature = "test-endpoints")]
pub use net::TestNetwork;
pub use service::{Kind, Origin, Service, Unconfirmed};
pub use tell::{Choice, Telling, Told};
pub use write::{Deleted, Outcome, Saved, Second, Split, name_for};
