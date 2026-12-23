//! What can go wrong.

/// Why a file is not read.
///
/// Anything that is only odd or broken is read as far as it goes; these are the limits, and files that are
/// something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReadError {
    /// More than [`MAX_BYTES`](crate::MAX_BYTES).
    #[error("the file is too large")]
    TooLarge,
    /// More components inside one another than [`MAX_DEPTH`](crate::MAX_DEPTH).
    #[error("the file has too many components inside one another")]
    TooDeep,
    /// More properties, parameters and components than [`MAX_PIECES`](crate::MAX_PIECES).
    #[error("the file has too many properties")]
    TooManyPieces,
    /// There is no calendar in it.
    #[error("this is not an iCalendar file")]
    NoCalendar,
    /// There is no contact in it.
    #[error("this is not a vCard file")]
    NoCard,
}
