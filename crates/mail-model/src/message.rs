//! Messages as the message list knows them: who, what, when and their state, without a body.
//!
//! Everything here comes from a stranger's message by way of the server, so every text is cleaned
//! for showing on one line ([`Subject`], [`Preview`], [`ClaimedAddress`] and the
//! [`DisplayName`] of a [`Mailbox`]): invisible characters that reorder text or hide in it are
//! removed, controls and line breaks become single spaces, and each is cut to a length limit. The
//! texts say who wrote to whom about what, so none of them shows in `Debug` output.

use std::fmt;

use crate::address::address_key;
use crate::text::clean_line;
use crate::{
    AccountId, CategoryName, ConversationId, DisplayName, DraftId, EmailAddress, FlagDates,
    FolderId, MessageId, ServerId, Timestamp,
};

/// The longest subject kept, in characters (RFC 5322's longest line); a longer one is cut.
pub const MAX_SUBJECT_CHARS: usize = 998;

/// The longest preview kept, in characters (Microsoft Graph's `bodyPreview` is at most 255).
pub const MAX_PREVIEW_CHARS: usize = 255;

/// The longest address kept as a message claims it, in characters. A deliverable address is at
/// most 254 bytes; the margin keeps what a broken header says readable.
pub const MAX_CLAIMED_ADDRESS_CHARS: usize = 320;

/// The most recipients of each kind (To, Cc) kept for a message: Exchange Online's own maximum per
/// message. A message claiming more keeps the first ones.
pub const MAX_RECIPIENTS: usize = 1000;

/// How many To recipients a [`MessageSummary`] carries: enough for the list's "To: …" line.
pub const SUMMARY_RECIPIENTS: usize = 3;

/// Defines a cleaned, redacted line of text.
macro_rules! text_line {
    ($(#[$meta:meta])* $name:ident, $max:ident) => {
        $(#[$meta])*
        #[derive(Clone, PartialEq, Eq, Hash, Default)]
        pub struct $name(String);

        impl $name {
            /// Cleans `text` for one line and cuts it to the limit.
            #[must_use]
            pub fn new(text: &str) -> Self {
                Self(clean_line(text, $max))
            }

            /// The text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Whether it is empty.
            #[must_use]
            pub fn is_empty(&self) -> bool {
                self.0.is_empty()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl fmt::Debug for $name {
            /// Redacted: it is a stranger's text about someone.
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(concat!(stringify!($name), "(<redacted>)"))
            }
        }
    };
}

text_line! {
    /// A message's subject, cleaned for one line and cut to [`MAX_SUBJECT_CHARS`].
    Subject, MAX_SUBJECT_CHARS
}

text_line! {
    /// The start of a message's text as the server gives it, on one line (its line breaks become
    /// spaces) and cut to [`MAX_PREVIEW_CHARS`].
    Preview, MAX_PREVIEW_CHARS
}

text_line! {
    /// An address as a message claims it: shown as written, not checked against the address
    /// grammar (a header can say anything), but cleaned for one line and cut to
    /// [`MAX_CLAIMED_ADDRESS_CHARS`]. [`ClaimedAddress::parsed`] says whether it is a deliverable
    /// address.
    ClaimedAddress, MAX_CLAIMED_ADDRESS_CHARS
}

/// Reply and forward markers that lead subjects in the languages mail commonly arrives in: the
/// English ones Outlook writes and the ones other mail programs write in German, Dutch, the Nordic
/// languages, Finnish, French, Italian, Spanish, Portuguese and Turkish, and Chinese (simplified
/// and traditional). Compared in lower case, before a colon (ASCII or full-width).
const SUBJECT_MARKERS: &[&str] = &[
    "re",
    "fw",
    "fwd",
    "aw",
    "wg",
    "sv",
    "vs",
    "antw",
    "doorst",
    "tr",
    "rif",
    "rv",
    "enc",
    "res",
    "ynt",
    "ilt",
    "i\u{307}lt",
    "回复",
    "答复",
    "转发",
    "回覆",
    "轉寄",
];

/// `text` without one leading reply or forward marker (`Re:`, `FW:`, `Re[2]:`, `回复：`), or `None`
/// when it does not start with one.
fn strip_marker(text: &str) -> Option<&str> {
    let colon = text.find([':', '\u{FF1A}'])?;
    let colon_len = text[colon..].chars().next().map_or(1, char::len_utf8);
    let (head, rest) = (&text[..colon], &text[colon + colon_len..]);
    // A count after the marker: `Re[2]`, `Re(2)`.
    let word = match head.find(['[', '(']) {
        Some(open) => {
            let close = if head.as_bytes()[open] == b'[' {
                ']'
            } else {
                ')'
            };
            let count = head[open + 1..].strip_suffix(close)?;
            if count.is_empty() || !count.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            &head[..open]
        }
        None => head,
    };
    let word = word.trim_end().to_lowercase();
    SUBJECT_MARKERS.contains(&word.as_str()).then_some(rest)
}

impl Subject {
    /// The subject without its leading reply and forward markers (any number of them:
    /// `RE: Fwd: Re[2]: Plans` is `Plans`), for the subject of an answer.
    #[must_use]
    pub fn without_markers(&self) -> &str {
        let mut rest = self.0.as_str();
        while let Some(stripped) = strip_marker(rest.trim_start()) {
            rest = stripped;
        }
        rest.trim()
    }

    /// The key messages are put in subject order by: the subject
    /// [without its markers](Subject::without_markers), in lower case.
    #[must_use]
    pub fn sort_key(&self) -> String {
        self.without_markers().to_lowercase()
    }
}

impl ClaimedAddress {
    /// The address in the form it is compared in ([`address_key`]).
    #[must_use]
    pub fn key(&self) -> String {
        address_key(&self.0)
    }

    /// The address checked against the address grammar, or `None` when it is not deliverable.
    #[must_use]
    pub fn parsed(&self) -> Option<EmailAddress> {
        self.0.parse().ok()
    }
}

impl From<&EmailAddress> for ClaimedAddress {
    fn from(address: &EmailAddress) -> Self {
        Self::new(address.as_str())
    }
}

/// Someone a message is from or to: a name and an address, both as the message claims them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Mailbox {
    /// The name, possibly empty.
    pub name: DisplayName,
    /// The address, possibly empty.
    pub address: ClaimedAddress,
}

impl Mailbox {
    /// The name; the address when there is no name, or when the name
    /// [looks like an address](DisplayName::looks_like_address): `ceo@example.com` as the name of
    /// somebody else's address is how a forged message pretends to be from there. A name like that
    /// stays only when there is no address to show in its place.
    #[must_use]
    pub fn label(&self) -> &str {
        let says_nothing = self.name.is_empty() || self.name.looks_like_address();
        if says_nothing && !self.address.as_str().is_empty() {
            self.address.as_str()
        } else {
            self.name.as_str()
        }
    }

    /// The key messages are put in "From" order by: the [label](Mailbox::label) in lower case.
    #[must_use]
    pub fn sort_key(&self) -> String {
        self.label().to_lowercase()
    }
}

/// A message's follow-up flag (Microsoft Graph's `flag.flagStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FlagStatus {
    /// Not flagged.
    #[default]
    NotFlagged,
    /// Flagged for follow-up.
    Flagged,
    /// Flagged, and marked complete.
    Complete,
}

/// How important the sender says a message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Importance {
    /// Low.
    Low,
    /// Normal, the default.
    #[default]
    Normal,
    /// High: the list shows a mark.
    High,
}

/// Where the server's sorting put an Inbox message (Microsoft's `inferenceClassification`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Classification {
    /// Focused: the mail that matters to the user.
    #[default]
    Focused,
    /// Other: everything else.
    Other,
}

/// What kind of calendar message it is, as far as the list knows: Microsoft Graph's
/// `@odata.type` of the item (`eventMessageRequest`, `eventMessageResponse`, `eventMessage`).
/// Which answer a response carries, or that a notice is a cancellation, is in the message
/// itself (`meetingMessageType`), which the list does not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MeetingMessage {
    /// An invitation, which can be answered.
    Request,
    /// An attendee's answer to an invitation.
    Response,
    /// Another calendar message, such as a cancellation.
    Notice,
}

/// What of a message is signed or encrypted.
///
/// From the list it is what the server says about its parts, which is only a sign. Once somebody read its bytes, it is what
/// they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageProtection {
    /// Nothing.
    None,
    /// It is signed, and everybody on the way can read it.
    Signed,
    /// All of it is encrypted.
    Encrypted,
    /// A part of it is encrypted.
    Partly,
}

/// A message as a server describes it for the list, before my-mail has filed it.
///
/// The recipients are kept in full up to [`MAX_RECIPIENTS`] of each kind (the "To me" filter
/// looks for the account's addresses among them); the store drops any beyond.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMessage {
    /// The server's id for it.
    pub server_id: ServerId,
    /// The conversation it belongs to; `None` makes it a conversation of its own.
    pub conversation: Option<ConversationId>,
    /// Who it says it is from (the `From` header).
    pub from: Option<Mailbox>,
    /// Who sent it, when someone sent it for the `from` person (a delegate).
    pub sender: Option<Mailbox>,
    /// Its To recipients, in order.
    pub to: Vec<Mailbox>,
    /// Its Cc recipients, in order.
    pub cc: Vec<Mailbox>,
    /// Its subject.
    pub subject: Subject,
    /// The start of its text.
    pub preview: Preview,
    /// When the server received it (for a draft, when it was saved): the list's date.
    pub received_at: Timestamp,
    /// When it was sent, if it was.
    pub sent_at: Option<Timestamp>,
    /// Whether it has been read.
    pub read: bool,
    /// Whether it is a draft.
    pub draft: bool,
    /// Its follow-up flag.
    pub flag: FlagStatus,
    /// The flag's days, when it has some.
    pub flag_dates: Option<FlagDates>,
    /// Its categories, in the server's order.
    pub categories: Vec<CategoryName>,
    /// Its importance.
    pub importance: Importance,
    /// Whether it has attachments that are shown as files (not pictures inside its text).
    pub has_attachments: bool,
    /// What it is about, if it is a calendar message.
    pub meeting: Option<MeetingMessage>,
    /// Focused or Other.
    pub classification: Classification,
    /// Its size in bytes, when the server says.
    pub size: Option<u64>,
    /// What of it is signed or encrypted, when the server says.
    pub protection: Option<MessageProtection>,
}

/// A change to a message my-mail already holds, as a server reports it: only the fields it sent.
///
/// Microsoft Graph reports an updated message "by its id with at least the updated properties",
/// so an update can carry only `isRead`. A field left `None` keeps the stored value; an inner
/// `None` (as in `from: Some(None)`) is a value: no sender. A patch is never stored as a whole
/// message: one for a message my-mail does not hold is skipped.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MessagePatch {
    /// The conversation, when sent.
    pub conversation: Option<Option<ConversationId>>,
    /// Who it is from, when sent.
    pub from: Option<Option<Mailbox>>,
    /// Who sent it, when sent.
    pub sender: Option<Option<Mailbox>>,
    /// The To line, when sent.
    pub to: Option<Vec<Mailbox>>,
    /// The Cc line, when sent.
    pub cc: Option<Vec<Mailbox>>,
    /// The subject, when sent.
    pub subject: Option<Subject>,
    /// The preview, when sent.
    pub preview: Option<Preview>,
    /// When it was received, when sent.
    pub received_at: Option<Timestamp>,
    /// When it was sent, when sent.
    pub sent_at: Option<Option<Timestamp>>,
    /// Whether it was read, when sent.
    pub read: Option<bool>,
    /// Whether it is a draft, when sent.
    pub draft: Option<bool>,
    /// Its follow-up flag, when sent.
    pub flag: Option<FlagStatus>,
    /// The flag's days, when sent (with the flag: `Some(None)` is a flag without days).
    pub flag_dates: Option<Option<FlagDates>>,
    /// Its categories, when sent.
    pub categories: Option<Vec<CategoryName>>,
    /// Its importance, when sent.
    pub importance: Option<Importance>,
    /// Whether it has attachments, when sent.
    pub has_attachments: Option<bool>,
    /// What kind of calendar message it is, when sent.
    pub meeting: Option<Option<MeetingMessage>>,
    /// Focused or Other, when sent.
    pub classification: Option<Classification>,
}

impl MessagePatch {
    /// Writes the fields this patch carries over `message`.
    pub fn apply_to(&self, message: &mut RemoteMessage) {
        fn set<T: Clone>(target: &mut T, value: Option<&T>) {
            if let Some(value) = value {
                target.clone_from(value);
            }
        }
        set(&mut message.conversation, self.conversation.as_ref());
        set(&mut message.from, self.from.as_ref());
        set(&mut message.sender, self.sender.as_ref());
        set(&mut message.to, self.to.as_ref());
        set(&mut message.cc, self.cc.as_ref());
        set(&mut message.subject, self.subject.as_ref());
        set(&mut message.preview, self.preview.as_ref());
        set(&mut message.received_at, self.received_at.as_ref());
        set(&mut message.sent_at, self.sent_at.as_ref());
        set(&mut message.read, self.read.as_ref());
        set(&mut message.draft, self.draft.as_ref());
        set(&mut message.flag, self.flag.as_ref());
        set(&mut message.flag_dates, self.flag_dates.as_ref());
        set(&mut message.categories, self.categories.as_ref());
        set(&mut message.importance, self.importance.as_ref());
        set(&mut message.has_attachments, self.has_attachments.as_ref());
        set(&mut message.meeting, self.meeting.as_ref());
        set(&mut message.classification, self.classification.as_ref());
    }
}

/// A message as the message list shows it.
///
/// It carries what a row needs: the first [`SUMMARY_RECIPIENTS`] To recipients and how many there
/// are, but no Cc recipients (the reading pane loads every recipient with the message itself).
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub struct MessageSummary {
    /// my-mail's own id for it.
    pub id: MessageId,
    /// The account it belongs to.
    pub account: AccountId,
    /// The folder it is in.
    pub folder: FolderId,
    /// The server's id for it.
    pub server_id: ServerId,
    /// The conversation it belongs to.
    pub conversation: Option<ConversationId>,
    /// Who it says it is from.
    pub from: Option<Mailbox>,
    /// Who sent it for the `from` person, if someone did.
    pub sender: Option<Mailbox>,
    /// Its first To recipients, at most [`SUMMARY_RECIPIENTS`]: Sent Items and Drafts show
    /// "To: …" in place of the sender.
    pub to: Vec<Mailbox>,
    /// How many To recipients it has in all.
    pub to_count: u32,
    /// Its subject.
    pub subject: Subject,
    /// The start of its text.
    pub preview: Preview,
    /// When the server received it.
    pub received_at: Timestamp,
    /// When it was sent, if it was.
    pub sent_at: Option<Timestamp>,
    /// Whether it has been read.
    pub read: bool,
    /// Whether it is a draft.
    pub draft: bool,
    /// Its follow-up flag.
    pub flag: FlagStatus,
    /// The flag's days, when it has some.
    pub flag_dates: Option<FlagDates>,
    /// Its categories, in the server's order.
    pub categories: Vec<CategoryName>,
    /// Its importance.
    pub importance: Importance,
    /// Whether it has attachments.
    pub has_attachments: bool,
    /// What it is about, if it is a calendar message.
    pub meeting: Option<MeetingMessage>,
    /// Focused or Other.
    pub classification: Classification,
    /// Its size in bytes, when the server said.
    pub size: Option<u64>,
    /// What of it is signed or encrypted, as far as anybody knows.
    pub protection: Option<MessageProtection>,
    /// Whether its subject stands only inside of what is encrypted: [`subject`](Self::subject) is then known only because it was opened
    /// here, and goes nowhere where others can read it ([`subject_outside`](Self::subject_outside)).
    pub hides_subject: bool,
    /// In the Snoozed folder, when it comes back.
    pub snoozed_until: Option<Timestamp>,
    /// When it came back from there: it stands in the list as if it had come in then.
    pub woken_at: Option<Timestamp>,
}

impl RemoteMessage {
    /// As [`MessageSummary::is_invitation`].
    #[must_use]
    pub fn is_invitation(&self) -> bool {
        self.meeting == Some(MeetingMessage::Request)
    }
}

/// What stands in place of a subject that is hidden inside, where others can read it.
pub const HIDDEN_SUBJECT: &str = "Encrypted message";

impl MessageSummary {
    /// Its subject for what isn't encrypted and may leave this computer: the name of a file, or a mail that is about it. Of one that
    /// hides its subject it is [`HIDDEN_SUBJECT`].
    #[must_use]
    pub fn subject_outside(&self) -> &str {
        if self.hides_subject {
            HIDDEN_SUBJECT
        } else {
            self.subject.as_str()
        }
    }

    /// The draft it stands for while only this computer has that: the list says so, and it is opened and
    /// thrown away as the draft, never as a message.
    #[must_use]
    pub fn draft_here(&self) -> Option<DraftId> {
        self.server_id.as_draft()
    }

    /// The time it stands at in a list sorted by date: when it comes back while it is snoozed, when
    /// it came back after that, and when it was received otherwise.
    #[must_use]
    pub fn listed_at(&self) -> Timestamp {
        self.snoozed_until
            .or(self.woken_at)
            .unwrap_or(self.received_at)
    }

    /// Whether it is an invitation that can be answered (the list shows the calendar mark).
    #[must_use]
    pub fn is_invitation(&self) -> bool {
        self.meeting == Some(MeetingMessage::Request)
    }
}

/// How many people a [`ConversationSummary`] names.
pub const CONVERSATION_PARTICIPANTS: usize = 4;

/// What a conversation's row shows about all of its messages in the list (the row itself is its
/// newest message).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationSummary {
    /// How many of its messages the list holds (the count badge shows it when more than one).
    pub count: u32,
    /// How many of them are unread.
    pub unread: u32,
    /// Who wrote them, newest first, each person once (by address), at most
    /// [`CONVERSATION_PARTICIPANTS`]: "Mara, Jonas".
    pub participants: Vec<Mailbox>,
    /// Whether any of them is flagged.
    pub flagged: bool,
    /// Whether any of them has attachments.
    pub has_attachments: bool,
    /// Whether any of them is of high importance.
    pub high_importance: bool,
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::Day;

    #[test]
    fn subjects_previews_and_addresses_are_one_clean_line() {
        assert_eq!(
            Subject::new("  Invoice\r\n\u{202E}fdp.exe\u{202C} ").as_str(),
            "Invoice fdp.exe"
        );
        assert_eq!(
            Preview::new("Hi,\n\nsee below.\u{200B}").as_str(),
            "Hi, see below."
        );
        assert_eq!(
            ClaimedAddress::new(" Someone@Example.COM\u{2066} ").as_str(),
            "Someone@Example.COM"
        );
        assert_eq!(
            Subject::new(&"s".repeat(MAX_SUBJECT_CHARS + 5))
                .as_str()
                .len(),
            MAX_SUBJECT_CHARS
        );
        assert_eq!(
            Preview::new(&"p".repeat(MAX_PREVIEW_CHARS + 5))
                .as_str()
                .len(),
            MAX_PREVIEW_CHARS
        );
        assert_eq!(
            ClaimedAddress::new(&"a".repeat(MAX_CLAIMED_ADDRESS_CHARS + 5))
                .as_str()
                .len(),
            MAX_CLAIMED_ADDRESS_CHARS
        );
        assert!(Subject::default().is_empty());
        assert!(!Subject::new("x").is_empty());
        assert_eq!(Subject::new("x").to_string(), "x");
    }

    #[test]
    fn personal_text_never_shows_in_debug() {
        let mailbox = Mailbox {
            name: DisplayName::new("Private Person"),
            address: ClaimedAddress::new("private@example.com"),
        };
        let summary = MessageSummary {
            id: MessageId::from_raw(1).unwrap(),
            account: AccountId::from_bytes([1; 16]).unwrap(),
            folder: FolderId::from_raw(1).unwrap(),
            server_id: "server".parse().unwrap(),
            conversation: None,
            from: Some(mailbox.clone()),
            sender: Some(mailbox.clone()),
            to: vec![mailbox.clone()],
            to_count: 1,
            subject: Subject::new("Private subject"),
            preview: Preview::new("Private preview"),
            received_at: Timestamp::from_unix_millis(0),
            sent_at: None,
            read: false,
            draft: false,
            flag: FlagStatus::Flagged,
            flag_dates: None,
            categories: Vec::new(),
            importance: Importance::High,
            has_attachments: true,
            meeting: Some(MeetingMessage::Request),
            classification: Classification::Other,
            size: Some(10),
            snoozed_until: None,
            woken_at: None,
            protection: None,
            hides_subject: false,
        };
        let shown = format!("{summary:#?}");
        assert!(!shown.contains("Private"), "{shown}");
        assert!(!shown.contains("private"), "{shown}");
        assert!(shown.contains("Flagged"));
        assert!(summary.is_invitation());
        let conversation = ConversationSummary {
            count: 2,
            unread: 1,
            participants: vec![mailbox],
            flagged: false,
            has_attachments: false,
            high_importance: false,
        };
        assert!(!format!("{conversation:?}").contains("rivate"));
    }

    #[test]
    fn only_requests_are_invitations() {
        for (meeting, invitation) in [
            (None, false),
            (Some(MeetingMessage::Request), true),
            (Some(MeetingMessage::Response), false),
            (Some(MeetingMessage::Notice), false),
        ] {
            let summary = MessageSummary {
                meeting,
                ..summary_stub()
            };
            assert_eq!(summary.is_invitation(), invitation, "{meeting:?}");
        }
    }

    fn summary_stub() -> MessageSummary {
        MessageSummary {
            id: MessageId::from_raw(1).unwrap(),
            account: AccountId::from_bytes([1; 16]).unwrap(),
            folder: FolderId::from_raw(1).unwrap(),
            server_id: "server".parse().unwrap(),
            conversation: None,
            from: None,
            sender: None,
            to: Vec::new(),
            to_count: 0,
            subject: Subject::default(),
            preview: Preview::default(),
            received_at: Timestamp::from_unix_millis(0),
            sent_at: None,
            read: true,
            draft: false,
            flag: FlagStatus::default(),
            flag_dates: None,
            categories: Vec::new(),
            importance: Importance::default(),
            has_attachments: false,
            meeting: None,
            classification: Classification::default(),
            size: None,
            snoozed_until: None,
            woken_at: None,
            protection: None,
            hides_subject: false,
        }
    }

    #[test]
    fn a_hidden_subject_stays_inside() {
        let mut summary = summary_stub();
        summary.subject = Subject::new("Board minutes");
        assert_eq!(summary.subject_outside(), "Board minutes");
        summary.hides_subject = true;
        assert_eq!(summary.subject_outside(), "Encrypted message");
    }

    #[test]
    fn a_snoozed_message_stands_where_it_comes_back() {
        let at = Timestamp::from_unix_millis;
        let mut summary = summary_stub();
        assert_eq!(summary.listed_at(), at(0));
        summary.woken_at = Some(at(5));
        assert_eq!(summary.listed_at(), at(5));
        summary.snoozed_until = Some(at(9));
        assert_eq!(summary.listed_at(), at(9));
    }

    #[test]
    fn subject_keys_drop_reply_and_forward_markers() {
        let cases = [
            ("Plans", "plans"),
            ("Re: Plans", "plans"),
            ("RE: FW: Fwd: Plans", "plans"),
            ("re[2]: Plans", "plans"),
            ("Re(12):Plans", "plans"),
            ("AW: WG: Pläne", "pläne"),
            (
                "SV: VS: Antw: Doorst: TR: RIF: RV: ENC: RES: YNT: Plans",
                "plans",
            ),
            ("İLT: Plans", "plans"),
            ("回复：计划", "计划"),
            ("轉寄: 計劃", "計劃"),
            // Not markers.
            ("Re: ", ""),
            ("Re[]: Plans", "re[]: plans"),
            ("Re[x]: Plans", "re[x]: plans"),
            ("Re[2: Plans", "re[2: plans"),
            ("Note: Plans", "note: plans"),
            ("Reply: Plans", "reply: plans"),
            ("Plans: Re: later", "plans: re: later"),
            ("", ""),
        ];
        for (subject, key) in cases {
            assert_eq!(Subject::new(subject).sort_key(), key, "{subject:?}");
        }
    }

    #[test]
    fn a_subject_without_its_markers_keeps_its_letters() {
        for (subject, bare) in [
            ("RE: Fwd: Re[2]: Plans", "Plans"),
            ("Plans: re: x", "Plans: re: x"),
            ("Re:", ""),
        ] {
            assert_eq!(Subject::new(subject).without_markers(), bare);
        }
    }

    #[test]
    fn mailboxes_are_labelled_and_keyed() {
        let named = Mailbox {
            name: DisplayName::new("Mara Weber"),
            address: ClaimedAddress::new("Mara@Example.com"),
        };
        assert_eq!(named.label(), "Mara Weber");
        assert_eq!(named.sort_key(), "mara weber");
        assert_eq!(named.address.key(), "mara@example.com");
        let bare = Mailbox {
            name: DisplayName::default(),
            address: ClaimedAddress::new("Ünïcode@Example.com"),
        };
        assert_eq!(bare.label(), "Ünïcode@Example.com");
        assert_eq!(bare.sort_key(), "ünïcode@example.com");
        assert_eq!(bare.address.key(), "ünïcode@example.com");
        let sent = ClaimedAddress::new("mara@xn--mnchen-3ya.example");
        assert_eq!(
            ClaimedAddress::new("Mara@MÜNCHEN.example").key(),
            sent.key()
        );
        assert_ne!(
            ClaimedAddress::new("mara@munchen.example").key(),
            sent.key()
        );
        assert_eq!(Mailbox::default().label(), "");
    }

    #[test]
    fn a_name_that_looks_like_an_address_never_stands_in_for_the_real_one() {
        for name in [
            "ceo@example.com",
            "The CEO <ceo@example.com>",
            "ceo\u{ff20}example.com",
            "ceo\u{fe6b}example.com",
            // Its own address too: nothing is lost.
            "x@evil.example",
        ] {
            let mailbox = Mailbox {
                name: DisplayName::new(name),
                address: ClaimedAddress::new("X@evil.example"),
            };
            assert!(mailbox.name.looks_like_address(), "{name}");
            assert_eq!(mailbox.label(), "X@evil.example", "{name}");
            assert_eq!(mailbox.sort_key(), "x@evil.example", "{name}");
        }
        // Without an address it is all there is.
        let nameless = Mailbox {
            name: DisplayName::new("ceo@example.com"),
            address: ClaimedAddress::default(),
        };
        assert_eq!(nameless.label(), "ceo@example.com");
        assert!(!DisplayName::new("Mara at Work").looks_like_address());
        assert!(!DisplayName::default().looks_like_address());
    }

    #[test]
    fn claimed_addresses_parse_when_deliverable() {
        assert!(
            ClaimedAddress::new("someone@example.com")
                .parsed()
                .is_some()
        );
        assert!(ClaimedAddress::new("not an address").parsed().is_none());
        let address: EmailAddress = "Someone@Example.com".parse().unwrap();
        assert_eq!(
            ClaimedAddress::from(&address).as_str(),
            "Someone@example.com"
        );
    }

    fn plain_message() -> RemoteMessage {
        RemoteMessage {
            server_id: "m".parse().unwrap(),
            conversation: Some("c".parse().unwrap()),
            from: Some(Mailbox {
                name: DisplayName::new("From"),
                address: ClaimedAddress::new("from@example.com"),
            }),
            sender: None,
            to: Vec::new(),
            cc: Vec::new(),
            subject: Subject::new("Subject"),
            preview: Preview::new("Preview"),
            received_at: crate::Timestamp::from_unix_millis(1),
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
            size: Some(10),
            protection: None,
        }
    }

    #[test]
    fn a_patch_changes_only_what_it_carries() {
        let original = plain_message();
        let mut message = original.clone();
        MessagePatch::default().apply_to(&mut message);
        assert_eq!(message, original, "an empty patch changes nothing");
        let patch = MessagePatch {
            read: Some(true),
            from: Some(None),
            flag: Some(FlagStatus::Flagged),
            meeting: Some(Some(MeetingMessage::Notice)),
            sent_at: Some(Some(crate::Timestamp::from_unix_millis(5))),
            ..MessagePatch::default()
        };
        patch.apply_to(&mut message);
        assert!(message.read);
        assert_eq!(message.from, None, "an inner None is a value");
        assert_eq!(message.flag, FlagStatus::Flagged);
        assert_eq!(message.meeting, Some(MeetingMessage::Notice));
        assert_eq!(message.sent_at, Some(crate::Timestamp::from_unix_millis(5)));
        assert_eq!(message.subject, original.subject);
        assert_eq!(message.conversation, original.conversation);
        assert_eq!(message.size, original.size, "a patch never carries a size");
        let day = Day::new(2026, 12, 22).unwrap();
        let dates = FlagDates {
            start: day,
            due: day,
        };
        let full = MessagePatch {
            conversation: Some(None),
            from: Some(original.from.clone()),
            sender: Some(original.from.clone()),
            to: Some(vec![original.from.clone().unwrap()]),
            cc: Some(vec![original.from.clone().unwrap()]),
            subject: Some(Subject::new("Other")),
            preview: Some(Preview::new("Other")),
            received_at: Some(crate::Timestamp::from_unix_millis(9)),
            sent_at: Some(None),
            read: Some(false),
            draft: Some(true),
            flag: Some(FlagStatus::Complete),
            flag_dates: Some(Some(dates)),
            categories: Some(vec![CategoryName::new("Travel").unwrap()]),
            importance: Some(Importance::High),
            has_attachments: Some(true),
            meeting: Some(None),
            classification: Some(Classification::Other),
        };
        full.apply_to(&mut message);
        assert_eq!(message.conversation, None);
        assert_eq!(message.sender, original.from);
        assert_eq!((message.to.len(), message.cc.len()), (1, 1));
        assert_eq!(message.subject.as_str(), "Other");
        assert_eq!(message.preview.as_str(), "Other");
        assert_eq!(message.received_at, crate::Timestamp::from_unix_millis(9));
        assert_eq!(message.sent_at, None);
        assert!(!message.read && message.draft && message.has_attachments);
        assert_eq!(message.flag_dates, Some(dates));
        assert_eq!(message.categories[0].as_str(), "Travel");
        assert_eq!(message.importance, Importance::High);
        assert_eq!(message.meeting, None);
        assert_eq!(message.classification, Classification::Other);
    }

    #[test]
    fn defaults_are_the_servers_defaults() {
        assert_eq!(FlagStatus::default(), FlagStatus::NotFlagged);
        assert_eq!(Importance::default(), Importance::Normal);
        assert_eq!(Classification::default(), Classification::Focused);
    }

    proptest! {
        #[test]
        fn subject_keys_are_stable_and_never_longer(subject in ".{0,80}") {
            let subject = Subject::new(&subject);
            let key = subject.sort_key();
            prop_assert!(key.chars().count() <= subject.as_str().chars().count() * 3);
            // Taking the key of a key changes nothing more than lower-casing already did.
            prop_assert_eq!(Subject::new(&key).sort_key(), key.clone());
        }

        #[test]
        fn markers_are_dropped_whatever_follows(
            markers in proptest::collection::vec(proptest::sample::select(vec!["Re: ", "FW: ", "Fwd:", "re[3]: ", "AW: "]), 0..5),
            rest in "[a-z]{1,6}( [a-z]{1,6}){0,3}",
        ) {
            let subject = Subject::new(&format!("{}{rest}", markers.concat()));
            prop_assert_eq!(subject.sort_key(), rest.trim().to_lowercase());
        }

        #[test]
        fn texts_are_clean_lines(text in any::<String>()) {
            for cleaned in [
                Subject::new(&text).as_str().to_owned(),
                Preview::new(&text).as_str().to_owned(),
                ClaimedAddress::new(&text).as_str().to_owned(),
            ] {
                prop_assert!(!cleaned.chars().any(|c| c.is_control() || crate::is_default_ignorable(c)));
                prop_assert!(!cleaned.contains("  "));
                prop_assert_eq!(cleaned.trim(), cleaned.as_str());
            }
        }
    }
}
