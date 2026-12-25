//! my-mail's search (ARCHITECTURE §6).
//!
//! It owns three things and no state:
//!
//! - **The language of the search box**: [`Query::parse`] reads whatever is typed, says where each
//!   part stands and what can be offered next ([`Query::complete`]).
//! - **The local index**: the tables ([`SCHEMA`]), putting messages in ([`index`]), and finding them
//!   ([`LocalQuery`], [`search`]), all on a connection of the caller's; [`Highlighter`] says where a
//!   result matches.
//! - **The server's search**: [`Kql`] says the same query for Microsoft Graph's `$search`.
//!
//! What neither side can express is reported ([`Unexpressed`]), never dropped in silence. There is no
//! network here and no thread: the functions that index and search are SQLite calls and block, and
//! belong on the store's thread.
//!
//! What someone searches for is private, and so is what is found: `Debug` output has neither.

mod check;
mod dates;
mod error;
mod highlight;
mod index;
mod kql;
mod local;
mod query;
mod tokens;

pub use check::{Facts, Headers, admits, has_unwanted, names};
pub use dates::{Calendar, DateOrder, Unit, When};
pub use error::SearchError;
pub use highlight::{Field, Highlighter, Snippet};
pub use index::{
    Body, Document, Hit, Indexed, MAX_BODY_BYTES, Position, SCHEMA, Span, THREE_LETTERS, Weighed,
    best_of, count, index, indexed, missing, remove, search, search_best, set_categories, spans,
    tidy, weigh,
};
/// The first day of the week, for [`Calendar`].
pub use jiff::civil::Weekday;
pub use kql::{Kql, MAX_KQL_CHARS, quotable};
pub use local::{LocalQuery, Places, Reason, Unexpressed};
pub use query::{
    Completion, CompletionKind, Filter, FilterKey, Item, Query, State, Term, Text, Unfinished,
};
pub use tokens::fold;
