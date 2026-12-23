//! Handing a message to a mail server (SMTP submission, RFC 6409), and knowing for certain what
//! became of it.
//!
//! [`Connection::open`] reaches a [`Server`] over verified TLS, [`Connection::sign_in`] signs in,
//! and [`Sender::send`] hands over one sealed message. Its result is one of three, and they are
//! different types:
//!
//! | Result | Meaning |
//! | --- | --- |
//! | [`Accepted`] | The server took the message and answers for it. |
//! | [`NotSent`] | Nobody gets it: refused, or the connection broke before the message's end left. |
//! | [`Unknown`] | The end may have left and no answer came back (RFC 1047). Only a look into Sent, or the user, can tell. |
//!
//! - **The end is a write of its own.** A server takes a message only with the line that ends it, so
//!   everything before that is certainly not sent. Right before it leaves, the caller's `mark` is
//!   called to write that down durably; after a crash, no mark means not sent.
//! - **Nothing is repeated here**, neither a message nor a password.
//! - **All or nobody.** When one recipient is refused, nobody gets the message.
//! - **The bytes are the caller's.** The message leaves as it was sealed, with only the dots doubled
//!   that the protocol wants doubled, streamed, never whole in memory. Bytes that are no sound
//!   message ([`BadMessage`]) do not leave.
//! - **The server is not trusted.** Its answers have limits, and one that comes unasked, does not fit
//!   or contradicts itself is never taken for a yes. What was said before the encryption is forgotten.
//! - **Privacy.** The server does not learn the computer's name. No log and no error text holds an
//!   address, a password, the message or the server's words.
//!
//! ```no_run
//! use my_mail_net::{Credential, TlsClient};
//! use my_mail_smtp::{Connection, Envelope, MessageFacts, SendError, Server};
//!
//! # async fn example(server: Server, credential: Credential, envelope: Envelope, sealed: Vec<u8>)
//! # -> Result<(), Box<dyn std::error::Error>> {
//! let facts = MessageFacts::read(&sealed[..])?;
//! let connection = Connection::open(&TlsClient::load().await?, &server).await?;
//! let mut sender = connection.sign_in(credential).await?;
//! let mark = || async { /* write "the end may leave now" to the disk */ Ok(()) };
//! match sender.send(&envelope, facts, &sealed[..], mark, std::future::pending()).await {
//!     Ok(accepted) => println!("sent ({})", accepted.reply),
//!     Err(SendError::NotSent(why)) => println!("not sent: {why}"),
//!     Err(SendError::Unknown(_)) => println!("look into Sent, or ask the user"),
//! }
//! sender.quit().await;
//! # Ok(())
//! # }
//! ```

mod capabilities;
mod command;
mod connection;
mod content;
mod envelope;
mod error;
mod reply;
mod session;
mod wire;

#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
#[cfg(test)]
mod tests;

pub use capabilities::Capabilities;
pub use connection::{Connection, Security, Sender, Server};
pub use content::{BadMessage, MessageFacts};
pub use envelope::{Envelope, EnvelopeError};
pub use error::{
    BadAnswer, Broken, NotSent, OpenError, RefusedRecipient, SendError, SignInError, Step, Unknown,
};
pub use reply::{EnhancedCode, Reply};
pub use session::Accepted;
