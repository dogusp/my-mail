//! The account manager's tests: every command, every sign-in state and every failure, with a
//! fake identity platform, a keyring in memory and the real store in a temporary folder
//! ([`support`]). The real keyring, the real portal and a whole core are in
//! `crates/core/tests/accounts.rs`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod adding;
mod beside;
mod changing;
mod gmail_imap;
mod google;
#[path = "../../../../imap/tests/common/mod.rs"]
pub(crate) mod imap_server;
#[path = "../../../../discover/tests/common/mod.rs"]
mod internet;
mod keyring;
mod list;
mod live;
mod model;
mod offline;
mod old_mail;
mod own_client;
mod page;
mod permission;
mod races;
mod sign_in;
pub(crate) mod support;
mod syncing;
mod tokens;
