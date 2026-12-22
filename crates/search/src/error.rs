//! What can go wrong.

/// Why the index could not be read or changed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SearchError {
    /// SQLite reported an error. Its text can name tables, never what was searched for.
    #[error("the search index could not be used")]
    Sqlite(#[from] rusqlite::Error),
    /// No place is left in the index for a message received at this time.
    #[error("too many messages were received at the same time")]
    TimeIsFull,
}
