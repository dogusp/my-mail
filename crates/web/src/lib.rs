//! What every client that speaks to a web service has in common, whoever the provider is.
//!
//! - **Signing in** with the user's browser as a public client (RFC 8252): [`Pkce`] and [`State`], and the [`Loopback`]
//!   listener that takes the browser's one [`Answer`]. The provider's own words (addresses, scopes, errors) stay in its
//!   client.
//! - **Trying again**: [`RetryPolicy`], the [`Jitter`] of its back-off, and [`retry_after`]. Which answers are worth it
//!   differs between services and stays in their clients too.
//!
//! Nothing here sends a request, and nothing logs a code, a `state` or what an answer said.

mod answer;
mod loopback;
mod pkce;
mod retry;

pub use answer::{Answer, AnswerError};
pub use loopback::{Loopback, LoopbackHost};
pub use pkce::{Pkce, State};
pub use retry::{Jitter, RetryPolicy, retry_after};

/// The readers of untrusted input for the fuzz targets. Not for the app.
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing {
    use crate::{Answer, State, answer};

    /// A request to the listener whose sign-in has this `state`: the answer it is taken for, if any.
    #[must_use]
    pub fn answer(path: &str, query: Option<&str>, state: &str) -> Option<Answer> {
        answer::parse(path, query, &State::from_value(state)).ok()
    }
}
