//! An account's own page in the settings (`docs/DESIGN.md` §3.35): what works with it, and where it is signed in to.

use my_mail_model::{Capabilities, SentCopy};
use my_mail_store::SentCopies;

/// What the page shows beside the account's row. The folders it names are in
/// [`MailEvent::Folders`](crate::MailEvent::Folders) with their roles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountPage {
    /// "What works with this account". What a mail server offers beyond the least is known once it was signed in to.
    pub can: Capabilities,
    /// "Servers and password", for an account at a mail server.
    pub servers: Option<PageServers>,
    /// "A copy of what you send": what was found out about its server, and what the user chose. Who puts it there in the end
    /// is in `can`.
    pub sent_copies: SentCopies,
    /// The server doesn't say which folder is which, and nobody has looked at my-mail's guesses.
    pub folders_guessed: bool,
    /// The change before this page could not be written down: everything is as it was. For "Details".
    pub not_saved: Option<String>,
}

/// The names in "imap and smtp at mail.example.org, encrypted".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageServers {
    /// Where mail is read.
    pub incoming: String,
    /// Where it is sent from.
    pub outgoing: String,
}

/// What the user changes on the page itself, which holds at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountChange {
    /// "Your name", as typed: what others see as the sender, and what the account is called here. Empty for none.
    Name(String),
    /// "Put one into Sent" is on ([`SentCopy::Ours`]) or off.
    SentCopy(SentCopy),
}
