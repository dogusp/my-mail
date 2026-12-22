//! A message being written.

use std::collections::HashSet;
use std::fmt;

use my_mail_model::{AccountId, Importance, MessageId, SafeFileName, Subject};

use crate::body::Body;
use crate::fragment::Fragment;
use crate::original::{AnswerKind, Original, OwnAddresses};
use crate::quote::Quote;
use crate::recipient::{Recipient, RecipientList};
use crate::thread::ThreadHeaders;

/// The account a message is sent through and the address it is from: the account's own or one of
/// its aliases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    /// The account.
    pub account: AccountId,
    /// The name and address in the message.
    pub address: Recipient,
}

/// Which signature it is, as whoever keeps them numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SignatureId(pub i64);

/// The signature in a draft, and whether it is still the one the account put there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum DraftSignature {
    /// None: the account has none.
    #[default]
    None,
    /// One of the user's signatures, as it is in the settings.
    Kept {
        /// Which.
        id: SignatureId,
        /// What it says.
        content: Fragment,
    },
    /// Changed by the user in this message.
    Changed(Fragment),
    /// Taken out of this message by the user.
    Removed,
}

impl DraftSignature {
    /// The signature of a draft that was saved, told apart from one the user changed by comparing
    /// it with the user's signatures.
    #[must_use]
    pub fn restored(content: Fragment, known: &[(SignatureId, Fragment)]) -> Self {
        match known.iter().find(|(_, own)| *own == content) {
            Some((id, _)) => Self::Kept { id: *id, content },
            None => Self::Changed(content),
        }
    }

    /// What it says, when there is one.
    #[must_use]
    pub const fn content(&self) -> Option<&Fragment> {
        match self {
            Self::Kept { content, .. } | Self::Changed(content) => Some(content),
            Self::None | Self::Removed => None,
        }
    }
}

/// The message a draft answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answering {
    /// How.
    pub kind: AnswerKind,
    /// The message, as my-mail holds it.
    pub message: MessageId,
    /// The headers that tie the answer to it.
    pub headers: ThreadHeaders,
}

/// A number for an attachment, given by whoever holds the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AttachmentId(pub i64);

/// A file or picture that goes with a message. Where its bytes are is the business of whoever
/// sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    /// Its number.
    pub id: AttachmentId,
    /// Its name. For a file on this computer it is made from the last part of the path only: where
    /// the file lies is nobody else's business.
    pub name: SafeFileName,
    /// Its size in bytes.
    pub size: u64,
    /// The Content-ID, for a picture in the text; `None` for a file.
    pub content_id: Option<String>,
}

/// A message being written.
///
/// The parts of the text are kept apart (see [`Body`]): the editor holds `written`, and the
/// interface shows the signature and the quote below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    /// Who it is from.
    pub from: Sender,
    /// To.
    pub to: RecipientList,
    /// Cc.
    pub cc: RecipientList,
    /// Bcc.
    pub bcc: RecipientList,
    /// The subject.
    pub subject: Subject,
    /// What the user wrote.
    pub written: Fragment,
    /// The signature.
    pub signature: DraftSignature,
    /// The original of an answer, until the user takes it out.
    pub quote: Option<Quote>,
    /// Files and pictures, in order.
    pub attachments: Vec<Attachment>,
    /// The importance.
    pub importance: Importance,
    /// What it answers.
    pub answering: Option<Answering>,
}

impl Draft {
    /// A new, empty message.
    #[must_use]
    pub fn new(from: Sender, signature: DraftSignature) -> Self {
        Self {
            from,
            to: RecipientList::new(),
            cc: RecipientList::new(),
            bcc: RecipientList::new(),
            subject: Subject::default(),
            written: Fragment::default(),
            signature,
            quote: None,
            attachments: Vec::new(),
            importance: Importance::Normal,
            answering: None,
        }
    }

    /// An answer to `original`, which my-mail holds as `message`: from the address it was sent to,
    /// to the people [`Original::answer_recipients`] gives.
    ///
    /// The quote is not in it yet: making it takes longer ([`Quote::new`]), and the editor opens at
    /// once. The files of a forwarded message are added by whoever holds them.
    #[must_use]
    pub fn answer(
        original: &Original<'_>,
        message: MessageId,
        kind: AnswerKind,
        account: AccountId,
        own: &OwnAddresses,
        signature: DraftSignature,
    ) -> Self {
        let from = Sender {
            account,
            address: original.answer_from(own).clone(),
        };
        let recipients = original.answer_recipients(kind, own);
        let headers = ThreadHeaders::answering(original.message_id.as_ref(), &original.references);
        Self {
            to: recipients.to,
            cc: recipients.cc,
            subject: original.answer_subject(kind),
            answering: Some(Answering {
                kind,
                message,
                headers,
            }),
            ..Self::new(from, signature)
        }
    }

    /// Sends it from another address, with the signature that belongs to it. One the user changed
    /// or took out of this message stays as they left it.
    pub fn set_from(&mut self, from: Sender, signature: DraftSignature) {
        self.from = from;
        if matches!(
            self.signature,
            DraftSignature::None | DraftSignature::Kept { .. }
        ) {
            self.signature = signature;
        }
    }

    /// The body as it is sent and saved.
    #[must_use]
    pub fn body(&self) -> Body {
        Body::new(&self.written, self.signature.content(), self.quote.as_ref())
    }

    /// The people the message goes to, everybody once: somebody in To is not repeated in Cc, and
    /// somebody in either not in Bcc.
    #[must_use]
    pub fn envelope(&self) -> Envelope {
        let mut seen = HashSet::new();
        Envelope {
            to: self.to.not_in(&mut seen),
            cc: self.cc.not_in(&mut seen),
            bcc: self.bcc.not_in(&mut seen),
        }
    }

    /// The attachments that go with `body`: every file, and the pictures the text still shows. (A
    /// picture deleted from the text leaves its attachment behind, so that undoing brings it back.)
    #[must_use]
    pub fn parts(&self, body: &Body) -> Parts<'_> {
        let shown = body.inline_parts.iter().collect::<HashSet<_>>();
        let attachments = self
            .attachments
            .iter()
            .filter(|attachment| match &attachment.content_id {
                Some(id) => shown.contains(id),
                None => true,
            })
            .collect::<Vec<_>>();
        let there = attachments
            .iter()
            .filter_map(|attachment| attachment.content_id.as_ref())
            .collect::<HashSet<_>>();
        let missing = body
            .inline_parts
            .iter()
            .filter(|id| !there.contains(id))
            .cloned()
            .collect();
        Parts {
            attachments,
            missing,
        }
    }

    /// Whether the user has put nothing into it: closing such a draft leaves nothing to keep.
    #[must_use]
    pub fn is_untouched(&self) -> bool {
        self.written.is_empty()
            && self.attachments.is_empty()
            && !matches!(self.signature, DraftSignature::Changed(_))
            && (self.answering.is_some()
                || (self.to.is_empty()
                    && self.cc.is_empty()
                    && self.bcc.is_empty()
                    && self.subject.is_empty()))
    }

    /// What is different from `saved`.
    #[must_use]
    pub fn changes_since(&self, saved: &Self) -> Changes {
        let ids = |draft: &Self| {
            draft
                .attachments
                .iter()
                .map(|attachment| attachment.id)
                .collect::<HashSet<_>>()
        };
        let (before, now) = (ids(saved), ids(self));
        let only_in = |draft: &Self, others: &HashSet<AttachmentId>| {
            draft
                .attachments
                .iter()
                .map(|attachment| attachment.id)
                .filter(|id| !others.contains(id))
                .collect()
        };
        Changes {
            from: self.from != saved.from,
            to: self.to != saved.to,
            cc: self.cc != saved.cc,
            bcc: self.bcc != saved.bcc,
            subject: self.subject != saved.subject,
            body: self.written != saved.written
                || self.signature.content() != saved.signature.content()
                || self.quote != saved.quote,
            importance: self.importance != saved.importance,
            attachments_added: only_in(self, &before),
            attachments_removed: only_in(saved, &now),
        }
    }
}

/// Who a message goes to, everybody once.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Envelope {
    /// To.
    pub to: Vec<Recipient>,
    /// Cc.
    pub cc: Vec<Recipient>,
    /// Bcc.
    pub bcc: Vec<Recipient>,
}

impl Envelope {
    /// How many people that is.
    #[must_use]
    pub fn len(&self) -> usize {
        self.to.len() + self.cc.len() + self.bcc.len()
    }

    /// Whether it is nobody.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The attachments of a message as it is sent.
#[derive(Clone, PartialEq, Eq)]
pub struct Parts<'a> {
    /// Those that go with it.
    pub attachments: Vec<&'a Attachment>,
    /// The Content-IDs of pictures the text shows without an attachment for them: parts of the
    /// original of an answer that have to be fetched first.
    pub missing: Vec<String>,
}

impl fmt::Debug for Parts<'_> {
    /// Numbers only.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Parts")
            .field("attachments", &self.attachments.len())
            .field("missing", &self.missing.len())
            .finish()
    }
}

/// What of a draft changed since it was saved.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // Independent facts, not a state.
pub struct Changes {
    /// The account or the address.
    pub from: bool,
    /// To.
    pub to: bool,
    /// Cc.
    pub cc: bool,
    /// Bcc.
    pub bcc: bool,
    /// The subject.
    pub subject: bool,
    /// The text, the signature or the quote.
    pub body: bool,
    /// The importance.
    pub importance: bool,
    /// Attachments that are new.
    pub attachments_added: Vec<AttachmentId>,
    /// Attachments that are gone.
    pub attachments_removed: Vec<AttachmentId>,
}

impl Changes {
    /// Whether anything changed.
    #[must_use]
    pub fn any(&self) -> bool {
        *self != Self::default()
    }
}

/// What is known to be saved of a draft while the user goes on writing.
///
/// Saving takes a while and can fail. What was typed meanwhile is still to be saved afterwards, and
/// after a failure so is everything the attempt was to save.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedState {
    saved: Option<Draft>,
    saving: Option<Draft>,
}

impl SavedState {
    /// A draft never saved.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            saved: None,
            saving: None,
        }
    }

    /// A draft opened from where it was saved.
    #[must_use]
    pub const fn opened(draft: Draft) -> Self {
        Self {
            saved: Some(draft),
            saving: None,
        }
    }

    /// Whether `draft` has something that is neither saved nor being saved.
    #[must_use]
    pub fn needs_saving(&self, draft: &Draft) -> bool {
        match self.saving.as_ref().or(self.saved.as_ref()) {
            Some(latest) => draft.changes_since(latest).any(),
            None => !draft.is_untouched(),
        }
    }

    /// Whether a save is under way. There is one at a time.
    #[must_use]
    pub const fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    /// Begins to save `draft` and says what to write: `None` when a save is under way or nothing
    /// changed. The first save writes everything, whatever the changes say.
    pub fn begin(&mut self, draft: &Draft) -> Option<Save> {
        if self.is_saving() || !self.needs_saving(draft) {
            return None;
        }
        let save = match &self.saved {
            Some(saved) => Save::Changes(draft.changes_since(saved)),
            None => Save::Everything,
        };
        self.saving = Some(draft.clone());
        Some(save)
    }

    /// The save that was under way succeeded.
    pub fn succeeded(&mut self) {
        if let Some(saving) = self.saving.take() {
            self.saved = Some(saving);
        }
    }

    /// The save that was under way failed; nothing of it counts as saved.
    pub fn failed(&mut self) {
        self.saving = None;
    }
}

/// What a save writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Save {
    /// The whole draft, for the first time.
    Everything,
    /// What changed.
    Changes(Changes),
}
