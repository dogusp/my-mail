//! What an account can do. It is kept with the account, so the interface knows it without a connection, and offers
//! nothing that the provider lacks.

/// How my-mail reaches the mail of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MailAccess {
    /// Microsoft Graph.
    Graph,
    /// The Gmail API.
    Gmail,
    /// IMAP for reading and SMTP for sending.
    Imap,
}

impl MailAccess {
    /// Every one.
    pub const ALL: [Self; 3] = [Self::Graph, Self::Gmail, Self::Imap];

    /// The name it is stored under.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Graph => "graph",
            Self::Gmail => "gmail",
            Self::Imap => "imap",
        }
    }

    /// The one stored as `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|one| one.as_str() == name)
    }
}

/// What one cursor of the sync stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncScope {
    /// One folder.
    Folder,
    /// The whole mailbox: Gmail's, by its API, and by IMAP once the server has shown all that is needed to follow its labels.
    Mailbox,
}

/// What a message can be marked with, beside its flag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tags {
    /// Outlook's categories, with colours.
    Categories,
    /// Gmail's labels.
    Labels,
    /// Keywords of IMAP, on a server that keeps new ones.
    Keywords,
    /// Nothing.
    None,
}

/// How a message leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sending {
    /// The server has the draft and is told to send it.
    ServerDraft,
    /// my-mail makes the whole message, seals it, and hands over the same bytes at every attempt.
    Parcel,
}

/// Who puts a copy of what was sent into Sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SentCopy {
    /// The server.
    Server,
    /// my-mail.
    Ours,
}

/// What the mail of an account can do.
///
/// The calendar and the contacts of an account can be somewhere else than its mail (a `CalDAV` server beside IMAP), so what
/// they can do is said by [`CalendarAbilities`](crate::CalendarAbilities) and
/// [`ContactAbilities`](crate::ContactAbilities), and only whether there are any is said here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a question the interface asks by itself"
)]
pub struct Capabilities {
    /// What the sync follows with one cursor.
    pub sync_scope: SyncScope,
    /// Focused and Other, with rules for senders.
    pub focused: bool,
    /// Automatic replies can be read and changed.
    pub automatic_replies: bool,
    /// A flag can have a day it is due on, and can be marked as done.
    pub flag_dates: bool,
    /// What messages can be marked with.
    pub tags: Tags,
    /// Messages can be deleted for good, those named and no others.
    pub delete_forever: bool,
    /// The server searches its mail. Without it only what is on this computer is found.
    pub server_search: bool,
    /// How a message leaves.
    pub sending: Sending,
    /// Who keeps the copy in Sent.
    pub sent_copy: SentCopy,
    /// After a lost answer, looking at the server settles whether the message was sent, whichever it was. Without it a
    /// copy that is found proves that it was, and none proves nothing.
    pub send_lookup: bool,
    /// The server tells about new mail by itself.
    pub push: bool,
    /// Rules that run at the server can be read and changed.
    pub server_rules: bool,
    /// The account has a calendar.
    pub calendar: bool,
    /// The account has contacts.
    pub contacts: bool,
}

impl Capabilities {
    /// A mailbox at Microsoft.
    pub const MICROSOFT: Self = Self {
        sync_scope: SyncScope::Folder,
        focused: true,
        automatic_replies: true,
        flag_dates: true,
        tags: Tags::Categories,
        delete_forever: true,
        server_search: true,
        sending: Sending::ServerDraft,
        sent_copy: SentCopy::Server,
        send_lookup: true,
        push: false,
        server_rules: true,
        calendar: true,
        contacts: true,
    };

    /// A mailbox behind the Gmail API with every permission granted. What the user left out has to be taken away:
    /// automatic replies and rules without the settings, the calendar and the contacts without theirs.
    pub const GMAIL: Self = Self {
        sync_scope: SyncScope::Mailbox,
        focused: false,
        automatic_replies: true,
        flag_dates: false,
        tags: Tags::Labels,
        delete_forever: false,
        server_search: true,
        sending: Sending::Parcel,
        sent_copy: SentCopy::Server,
        send_lookup: true,
        push: false,
        server_rules: true,
        calendar: true,
        contacts: true,
    };

    /// The least a mail server does. What it announces beyond this (keywords, `UIDPLUS`, `IDLE`, Gmail's labels) is added once it was
    /// asked, and so are a calendar and contacts that were found beside it.
    pub const IMAP: Self = Self {
        sync_scope: SyncScope::Folder,
        focused: false,
        automatic_replies: false,
        flag_dates: false,
        tags: Tags::None,
        delete_forever: false,
        server_search: true,
        sending: Sending::Parcel,
        sent_copy: SentCopy::Ours,
        send_lookup: false,
        push: false,
        server_rules: false,
        calendar: false,
        contacts: false,
    };

    /// What an account reached this way can do as long as nothing more is known about it.
    #[must_use]
    pub const fn of(access: MailAccess) -> Self {
        match access {
            MailAccess::Graph => Self::MICROSOFT,
            MailAccess::Gmail => Self::GMAIL,
            MailAccess::Imap => Self::IMAP,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_names_come_back() {
        for access in MailAccess::ALL {
            assert_eq!(MailAccess::from_name(access.as_str()), Some(access));
        }
        assert_eq!(MailAccess::from_name("pop3"), None);
    }

    #[test]
    fn nobody_is_promised_what_only_one_has() {
        for access in [MailAccess::Gmail, MailAccess::Imap] {
            let can = Capabilities::of(access);
            assert!(
                !can.focused && !can.flag_dates && !can.delete_forever,
                "{access:?}"
            );
            assert_eq!(can.sending, Sending::Parcel);
        }
        assert!(!Capabilities::of(MailAccess::Imap).send_lookup);
        assert_eq!(Capabilities::of(MailAccess::Graph), Capabilities::MICROSOFT);
    }
}
