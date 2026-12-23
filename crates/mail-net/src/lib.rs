//! What the IMAP and the SMTP client share: the way to a server and the sign-in there.
//!
//! - [`tls`]: a TCP connection, then TLS from the first byte or after `STARTTLS`. Only a
//!   [`SecureStream`] comes out of it, and only that type signs in, so no password can travel
//!   before the server's certificate was verified.
//! - [`Reach`]: which addresses a server's name may lead to, looked at right before the connection.
//! - [`sasl`]: the mechanisms (`SCRAM-SHA-256`, `SCRAM-SHA-1`, `PLAIN`, `LOGIN`, `OAUTHBEARER`,
//!   `XOAUTH2`) as exchanges of bytes, without any protocol around them.
//! - [`ServerText`]: a server's own words, cleaned, and never in a log.
//!
//! Nothing here logs a host, a user name, a password or what a server said.

mod credential;
mod error;
mod host;
mod pace;
mod reach;
pub mod sasl;
mod text;
pub mod tls;

pub use credential::{Credential, UnusableCredential};
pub use error::{NetError, Untrusted};
pub use host::{Host, InvalidHost};
pub use pace::Pace;
pub use reach::Reach;
pub use text::ServerText;
pub use tls::{Fingerprint, PlainStream, SecureStream, TlsClient, Trust};
