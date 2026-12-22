//! my-mail's sync engine: keeps an account's folders and message lists in the local store current
//! with the server (milestone M2: reading only).
//!
//! One [`Engine`] runs per account. It reads the folder list and each folder's messages through
//! Microsoft Graph's delta rounds ([`my_mail_graph`]), maps them onto my-mail's types, and stores
//! every page together with the link the next one comes from ([`my_mail_store`]), so it can be
//! stopped at any moment and goes on where it was. The interface never waits for it: lists are
//! read from the store, and the engine's [`Notice`]s say what changed there and how the sync
//! stands ([`SyncStatus`]).
//!
//! `docs/ARCHITECTURE.md` §5, "The sync engine", has the design: the order folders are read in,
//! how often they are checked, and what each failure leads to. The parts:
//!
//! - `engine`: the task, its handle and its work;
//! - `agenda`: what to do next, when, and what the status is; every decision, no I/O;
//! - `folders` and `page`: the two kinds of rounds, from the server into the store;
//! - `map`: Microsoft Graph's records as my-mail's types;
//! - `config` and `status`: the timing, and what the owner is told.
//!
//! Nothing here logs a name, an address, a subject or a token.

mod agenda;
mod config;
mod engine;
mod folders;
mod map;
mod page;
mod status;

pub use config::{Backoff, SyncConfig};
pub use engine::{Engine, Notices, Parts};
pub use status::{
    Activity, Connectivity, FirstLoad, FolderChanges, MessageChanges, Notice, ProblemKind,
    SyncStatus,
};
