//! Which mail deserves a notification. Pure.

use my_mail_model::{
    Classification, FolderRole, ListScope, MessageSummary, Timestamp, address_key,
};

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
                // Under a label new mail is seen only when it has the label already, which hardly any has.
                Some(ListScope::Label(_) | ListScope::Drafts | ListScope::Flagged) | None => false,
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
        let from = from.address.key();
        own.iter().any(|own| address_key(own) == from)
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

#[cfg(test)]
mod tests {
    use my_mail_model::{
        AccountId, ClaimedAddress, DisplayName, FlagStatus, FolderId, Importance, Mailbox,
        MessageId, Preview, Subject,
    };

    use super::*;

    fn message(from: Mailbox) -> MessageSummary {
        MessageSummary {
            id: MessageId::from_raw(1).unwrap(),
            account: AccountId::random(),
            folder: FolderId::from_raw(1).unwrap(),
            server_id: "m".parse().unwrap(),
            conversation: None,
            from: Some(from),
            sender: None,
            to: Vec::new(),
            to_count: 0,
            subject: Subject::new("Budget"),
            preview: Preview::new(""),
            received_at: Timestamp::from_unix_millis(1),
            sent_at: None,
            read: false,
            draft: false,
            flag: FlagStatus::NotFlagged,
            flag_dates: None,
            categories: Vec::new(),
            importance: Importance::Normal,
            has_attachments: false,
            meeting: None,
            classification: Classification::Focused,
            size: None,
            snoozed_until: None,
            woken_at: None,
            protection: None,
            hides_subject: false,
        }
    }

    #[test]
    fn mail_from_the_user_is_no_news_however_the_address_is_written() {
        let own = ["me@m\u{fc}nchen.example".to_owned()];
        let told = |from: &str| {
            let from = Mailbox {
                name: DisplayName::default(),
                address: ClaimedAddress::new(from),
            };
            let message = message(from);
            let role = FolderRole::Inbox;
            deserves(
                &message,
                role,
                &own,
                message.received_at,
                false,
                &Looking::default(),
            )
        };
        assert!(!told("Me@xn--mnchen-3ya.example"));
        assert!(!told("me@M\u{dc}NCHEN.example"));
        assert!(told("me@munchen.example"));
    }
}
