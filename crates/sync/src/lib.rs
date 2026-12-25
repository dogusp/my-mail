//! my-mail's sync engine: keeps an account's folders and message lists in the local store current
//! with the server, and sends the server what the user changed.
//!
//! One [`Engine`] runs per account. It reads the folder list and each folder's messages through
//! its provider's client ([`my_mail_provider::Client`]), which speaks in my-mail's types, and stores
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
//! - `begun`: where a mail server's adapter writes down the moves it begins;
//! - `config` and `status`: the timing, and what the owner is told;
//! - `calendars`: the same for the account's calendars, with an engine of their own ([`CalendarEngine`]).
//!
//! Nothing here logs a name, an address, a subject or a token.

mod agenda;
mod at_rest;
mod begun;
mod calendars;
mod config;
mod contacts;
mod engine;
mod folders;
mod listen;
mod mailbox;
mod page;
mod status;

pub use begun::BegunMoves;
pub use calendars::{
    Afterwards, CalendarConfig, CalendarEngine, CalendarNotice, CalendarNotices, CalendarParts,
    CalendarStatus, Clock, GuestMails, HeldBack, INVITATIONS_UNDECIDED, LOSES_SOMETHING,
    OtherAccounts, SERVER_MAY_TELL, WHOLE_SERIES, WOULD_TELL, WhyNot, Writing, Written,
};
pub use config::{Backoff, SyncConfig};
pub use contacts::{ContactEngine, ContactNotice, ContactNotices, ContactParts};
pub use engine::{Engine, Notices, Parts};
pub use status::{
    Activity, Connectivity, FirstLoad, FolderChanges, MessageChanges, Notice, ProblemKind,
    SyncStatus,
};
