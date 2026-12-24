//! An account's own page in the settings (`docs/DESIGN.md` §3.35): what works with it, and where it is signed in to.

use my_mail_model::Capabilities;

/// What the page shows beside the account's row. The folders it names are in
/// [`MailEvent::Folders`](crate::MailEvent::Folders) with their roles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountPage {
    /// "What works with this account". What a mail server offers beyond the least is known once it was signed in to.
    pub can: Capabilities,
    /// "Servers and password", for an account at a mail server.
    pub servers: Option<PageServers>,
}

/// The names in "imap and smtp at mail.example.org, encrypted".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageServers {
    /// Where mail is read.
    pub incoming: String,
    /// Where it is sent from.
    pub outgoing: String,
}
