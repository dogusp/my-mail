//! Which mail deserves a notification. Pure.

use my_mail_model::{Classification, FolderRole, ListScope, MessageSummary, Timestamp};

/// How long before my-mail started mail may have come and still be new: what the server's clock and
/// this computer's may differ.
const TOLERANCE: i64 = 5 * 60_000;

/// What the user looks at.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Looking {
    /// my-mail's window is the active one.
    pub(super) active: bool,
    /// The agenda is on the screen in place of the list.
    pub(super) agenda: bool,
    /// The list that is open.
    pub(super) list: Option<ListScope>,
}

impl Looking {
    /// Whether the user sees what comes into the Inbox `message` is in.
    fn sees(&self, message: &MessageSummary) -> bool {
        self.active
            && !self.agenda
            && match self.list {
                Some(ListScope::Folder(folder)) => folder == message.folder,
                Some(ListScope::AllInboxes) => true,
                Some(ListScope::Drafts | ListScope::Flagged) | None => false,
            }
    }
}

/// Whether `message`, new in a folder with `role`, is told of. `own` are the addresses of the user's
/// accounts, `since` is when my-mail started; `sorted` says that its account sorts mail into Focused and
/// Other, where only Focused is told of.
pub(super) fn deserves(
    message: &MessageSummary,
    role: FolderRole,
    own: &[String],
    since: Timestamp,
    sorted: bool,
    looking: &Looking,
) -> bool {
    let from_user = |from: &my_mail_model::Mailbox| {
        own.iter()
            .any(|own| own.eq_ignore_ascii_case(from.address.as_str()))
    };
    still_new(message, role)
        && (!sorted || message.classification == Classification::Focused)
        && !message.draft
        && !message.from.as_ref().is_some_and(from_user)
        && message.received_at.unix_millis() >= since.unix_millis().saturating_sub(TOLERANCE)
        && !looking.sees(message)
}

/// Whether a message that was told of is still news: unread, and in the Inbox.
pub(super) fn still_new(message: &MessageSummary, role: FolderRole) -> bool {
    role == FolderRole::Inbox && !message.read && message.snoozed_until.is_none()
}
