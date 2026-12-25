//! What the message list shows: which messages, filtered and sorted how, grouped or not
//! (DESIGN §3.1, "Message list"). The store answers a [`ListView`] in windows of rows.

use crate::{Classification, ConversationId, FolderId, LabelId};

/// Where the list's messages come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListScope {
    /// One folder.
    Folder(FolderId),
    /// One label of an account (or category of its list): the messages that have it, in any folder but the bin and Spam, as at Gmail.
    Label(LabelId),
    /// The favourite "All inboxes": the Inbox of every account that is not being removed.
    AllInboxes,
    /// The favourite "Flagged": every flagged message of every account that is not being
    /// removed, in any folder but Deleted Items and Junk Email (a message the user threw away is
    /// not a task any more).
    Flagged,
    /// The favourite "Drafts": the Drafts folder of every account that is not being removed.
    Drafts,
}

/// The filter chip that is active (exactly one is, like Outlook's filter).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ListFilter {
    /// Every message.
    #[default]
    All,
    /// Unread messages.
    Unread,
    /// Messages flagged for follow-up (not those marked complete).
    Flagged,
    /// Messages with one of the account's own addresses on the To or Cc line: written to the
    /// user, not to a list they are on or with them in Bcc.
    ToMe,
    /// Messages with attachments.
    HasFiles,
}

/// What the list is sorted by. Each has a natural order; [`ListView::reversed`] turns the whole
/// list around.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SortBy {
    /// Newest first; the Flagged favourite: what is due first, and what has no day last.
    #[default]
    Date,
    /// By the sender's name (the first To recipient's in Sent Items and Drafts, where the row
    /// shows "To: …") from A to Z; each person's messages newest first.
    From,
    /// By subject without its reply and forward markers, from A to Z; messages with the same
    /// subject newest first.
    Subject,
}

/// Whether the list shows one row per conversation or one per message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Grouping {
    /// One row per conversation: its newest message, with what the others add (the default, as
    /// in Outlook).
    #[default]
    Conversations,
    /// One row per message.
    Messages,
}

/// What a list shows a conversation of: in a folder only its messages there, under a label those that have it, whichever folder each is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ConversationPlace {
    /// Its messages in this folder.
    Folder(FolderId),
    /// Its messages with this label.
    Label(LabelId),
}

impl From<FolderId> for ConversationPlace {
    fn from(folder: FolderId) -> Self {
        Self::Folder(folder)
    }
}

impl ListScope {
    /// Where the conversation of a row of this list is whose message is in `folder`.
    #[must_use]
    pub const fn place(self, folder: FolderId) -> ConversationPlace {
        match self {
            Self::Label(label) => ConversationPlace::Label(label),
            Self::Folder(_) | Self::AllInboxes | Self::Flagged | Self::Drafts => {
                ConversationPlace::Folder(folder)
            }
        }
    }
}

/// A conversation as a list shows it: its messages in one folder, or with one label. It names the conversation
/// however its messages come and go, while the message its row shows is always the newest one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConversationKey {
    /// Which of its messages.
    pub place: ConversationPlace,
    /// The conversation.
    pub conversation: ConversationId,
}

/// A message list, fully described: the store counts it and reads it in windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListView {
    /// Where the messages come from.
    pub scope: ListScope,
    /// The active filter.
    pub filter: ListFilter,
    /// Only the Focused or only the Other messages; `None` for both. The interface sets it only
    /// for an Inbox and All inboxes, while the account sorts mail into Focused and Other.
    pub focus: Option<Classification>,
    /// What it is sorted by.
    pub sort: SortBy,
    /// Whether the natural order of [`ListView::sort`] is turned around: oldest first or Z to A. The reversed list is exactly the natural one read from the end.
    pub reversed: bool,
    /// One row per conversation or per message, as the user chose; see
    /// [`ListView::groups_conversations`] for when it applies.
    pub grouping: Grouping,
}

impl ListView {
    /// The list of a folder as it first opens: every message, newest first, by conversation.
    #[must_use]
    pub fn new(scope: ListScope) -> Self {
        Self {
            scope,
            filter: ListFilter::All,
            focus: None,
            sort: SortBy::Date,
            reversed: false,
            grouping: Grouping::Conversations,
        }
    }

    /// Whether the rows are conversations. Only a list sorted by date is grouped, as in Outlook:
    /// a conversation has no single sender, subject or size to sort by. The Flagged and Drafts
    /// favourites always list messages: a flag and a draft belong to one message, not to its
    /// conversation.
    #[must_use]
    pub fn groups_conversations(&self) -> bool {
        self.grouping == Grouping::Conversations
            && self.sort == SortBy::Date
            && matches!(
                self.scope,
                ListScope::Folder(_) | ListScope::Label(_) | ListScope::AllInboxes
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_list_is_everything_newest_first_by_conversation() {
        let folder = FolderId::from_raw(3).unwrap();
        let view = ListView::new(ListScope::Folder(folder));
        assert_eq!(view.scope, ListScope::Folder(folder));
        assert_eq!(view.filter, ListFilter::All);
        assert_eq!(view.focus, None);
        assert_eq!(view.sort, SortBy::Date);
        assert!(!view.reversed);
        assert_eq!(view.grouping, Grouping::Conversations);
        assert!(view.groups_conversations());
        assert_eq!(ListFilter::default(), ListFilter::All);
        assert_eq!(SortBy::default(), SortBy::Date);
        assert_eq!(Grouping::default(), Grouping::Conversations);
    }

    #[test]
    fn only_date_sorted_folders_and_all_inboxes_are_grouped() {
        let folder = ListScope::Folder(FolderId::from_raw(1).unwrap());
        for (scope, sort, grouping, grouped) in [
            (folder, SortBy::Date, Grouping::Conversations, true),
            (
                ListScope::AllInboxes,
                SortBy::Date,
                Grouping::Conversations,
                true,
            ),
            (
                ListScope::Flagged,
                SortBy::Date,
                Grouping::Conversations,
                false,
            ),
            (
                ListScope::Drafts,
                SortBy::Date,
                Grouping::Conversations,
                false,
            ),
            (folder, SortBy::From, Grouping::Conversations, false),
            (folder, SortBy::Subject, Grouping::Conversations, false),
            (folder, SortBy::Date, Grouping::Messages, false),
            (
                ListScope::AllInboxes,
                SortBy::Date,
                Grouping::Messages,
                false,
            ),
        ] {
            let view = ListView {
                sort,
                grouping,
                reversed: true,
                ..ListView::new(scope)
            };
            assert_eq!(view.groups_conversations(), grouped, "{view:?}");
        }
    }
}
