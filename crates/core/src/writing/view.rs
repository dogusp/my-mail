//! What the interface sends to and hears from the writing hub (`docs/ARCHITECTURE.md` §9.12).
//!
//! `Debug` shows nothing of what the user writes, nor to whom.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use my_mail_compose::{
    AnswerKind, FailureReason, Field, Recipient, RecipientEntry, RecipientGroup, RecipientList,
    SignatureId,
};
use my_mail_confine::Secret;
use my_mail_model::{
    AccountId, ContactGroupId, DraftId, EmailAddress, Mailbox, MessageId, SafeFileName, Timestamp,
};
use my_mail_pictures::Picture;

use my_mail_store::{HiddenPeople, InvitationAnswer};
use secrecy::ExposeSecret as _;

use crate::accounts::TypedPassword;
use crate::contacts::SuggestedDirectory;
use crate::keys::{KeyOver, OwnKeyId};
use crate::reading::Problem;

/// One opening of a mail to write. The interface takes a new number each time, so what is said of an
/// earlier one is recognised and ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComposeId(pub u64);

/// What is to be written.
#[derive(Clone, PartialEq, Eq)]
pub enum Start {
    /// A new mail from `account`; without one from the first.
    New {
        /// The account of the folder on screen.
        account: Option<AccountId>,
    },
    /// A new mail that is filled in already (a mail link).
    Filled {
        /// The account of the folder on screen.
        account: Option<AccountId>,
        /// To.
        to: Vec<Recipient>,
        /// Cc.
        cc: Vec<Recipient>,
        /// Bcc.
        bcc: Vec<Recipient>,
        /// The subject.
        subject: String,
        /// The text, plain.
        text: String,
    },
    /// An answer to a message, or forwarding it.
    Answer {
        /// The message.
        message: MessageId,
        /// How.
        kind: AnswerKind,
    },
    /// A message in Drafts.
    Message(MessageId),
    /// A draft of this computer: after a crash, or a toast's "Open". One in the outbox is not opened;
    /// that is [`WritingCommand::TakeBack`].
    Draft(DraftId),
    /// What another device made of this draft ([`Notice::ChangedElsewhere`]).
    OtherVersion(DraftId),
}

impl fmt::Debug for Start {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::New { account } => f.debug_struct("New").field("account", account).finish(),
            Self::Filled { account, .. } => f
                .debug_struct("Filled")
                .field("account", account)
                .finish_non_exhaustive(),
            Self::Answer { message, kind } => f
                .debug_struct("Answer")
                .field("message", message)
                .field("kind", kind)
                .finish(),
            Self::Message(message) => f.debug_tuple("Message").field(message).finish(),
            Self::Draft(draft) => f.debug_tuple("Draft").field(draft).finish(),
            Self::OtherVersion(draft) => f.debug_tuple("OtherVersion").field(draft).finish(),
        }
    }
}

/// Where a picture comes from.
#[derive(Clone, PartialEq, Eq)]
pub enum PictureFrom {
    /// A file of this computer.
    File(PathBuf),
    /// Its bytes, from the clipboard.
    Bytes(Vec<u8>),
}

/// What the interface asks for. Those with a `compose` are ignored once it is closed.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum WritingCommand {
    /// Open a mail to write. Answered with [`WritingEvent::Opened`] or [`WritingEvent::NotOpened`].
    Open {
        /// The new opening.
        compose: ComposeId,
        /// What to write.
        start: Start,
    },
    /// The user changed the text in an editor. Two seconds after the last one
    /// [`WritingEvent::ContentWanted`] asks for it.
    Edited {
        /// The mail.
        compose: ComposeId,
    },
    /// The text as the editors have it. Send it when it is wanted, and before
    /// [`Send`](Self::Send), [`Save`](Self::Save) and [`Close`](Self::Close).
    Content {
        /// The mail.
        compose: ComposeId,
        /// What the user wrote, as Qt writes it.
        body: String,
        /// The signature; `None` when the user did not touch it.
        signature: Option<String>,
        /// The quote; `None` when the user did not touch it.
        quote: Option<String>,
    },
    /// The subject.
    SetSubject {
        /// The mail.
        compose: ComposeId,
        /// The subject.
        subject: String,
    },
    /// Whom it is from.
    SetAccount {
        /// The mail.
        compose: ComposeId,
        /// The account.
        account: AccountId,
    },
    /// The signature in it.
    SetSignature {
        /// The mail.
        compose: ComposeId,
        /// Which; `None` takes it out.
        signature: Option<SignatureId>,
    },
    /// Takes the quote out of an answer.
    RemoveQuote {
        /// The mail.
        compose: ComposeId,
    },
    /// How it is to go out: a decision of the user's. [`MailProtection::Encrypted`] signs too.
    SetProtection {
        /// The mail.
        compose: ComposeId,
        /// How.
        protection: MailProtection,
    },
    /// "Send without encryption": the only thing that has a mail go readable that was to be encrypted.
    SendReadable {
        /// The mail.
        compose: ComposeId,
    },
    /// "Don't encrypt this message": it isn't offered for this mail any more.
    DontOffer {
        /// The mail.
        compose: ComposeId,
    },
    /// Marks everybody it goes to as "Always encrypt", or no longer.
    AlwaysEncrypt {
        /// The mail.
        compose: ComposeId,
        /// Whether they are.
        is_on: bool,
    },
    /// "Keep it": the quote of a message that nobody signed stays.
    KeepQuote {
        /// The mail.
        compose: ComposeId,
    },
    /// "Encrypt with it anyway": the keys nobody compared are used for this mail.
    UseNewKeys {
        /// The mail.
        compose: ComposeId,
        /// Those the bar named ([`NewKey::key`]). Another one that came since is not agreed to.
        keys: Vec<String>,
    },
    /// Has our own key opened. Without words the system is asked for its credential store.
    UnlockForWriting {
        /// The mail.
        compose: ComposeId,
        /// The passphrase that was typed.
        words: Option<TypedPassphrase>,
    },
    /// Looks once more whether it can be encrypted, and saves it.
    TryProtectionAgain {
        /// The mail.
        compose: ComposeId,
    },
    /// Adds what was typed or pasted into a field: any number of addresses.
    AddRecipients {
        /// The mail.
        compose: ComposeId,
        /// The field.
        field: Field,
        /// The text.
        text: String,
    },
    /// Takes a recipient out, also to edit it ([`RecipientEntry`] as text is what goes back into the
    /// field).
    RemoveRecipient {
        /// The mail.
        compose: ComposeId,
        /// The field.
        field: Field,
        /// Its place.
        index: usize,
    },
    /// Adds a group that was suggested, as one entry.
    AddGroup {
        /// The mail.
        compose: ComposeId,
        /// The field.
        field: Field,
        /// The group, as it was suggested.
        group: RecipientGroup,
    },
    /// "Leave somebody out…" of a group in a field: these don't get the mail, and everybody else of the group does. Leaving out everybody
    /// changes nothing.
    LeaveOut {
        /// The mail.
        compose: ComposeId,
        /// The field.
        field: Field,
        /// The group.
        group: ContactGroupId,
        /// Who.
        left_out: Vec<EmailAddress>,
    },
    /// "Reply only to Priya": the recipients of a plain reply.
    ReplyToSenderOnly {
        /// The mail.
        compose: ComposeId,
    },
    /// Attach files of this computer. With `in_text`, pictures go into the text
    /// ([`WritingEvent::Picture`]).
    AttachFiles {
        /// The mail.
        compose: ComposeId,
        /// Where they are.
        files: Vec<PathBuf>,
        /// Whether pictures are meant for the text.
        in_text: bool,
    },
    /// Put a picture into the text that is no file (from the clipboard).
    AttachPicture {
        /// The mail.
        compose: ComposeId,
        /// Its bytes.
        bytes: Vec<u8>,
    },
    /// A picture taken out of the text goes as a file.
    PictureAsFile {
        /// The mail.
        compose: ComposeId,
        /// Its Content-ID.
        content_id: String,
    },
    /// Take a file out. One on its way is stopped.
    RemoveFile {
        /// The mail.
        compose: ComposeId,
        /// The file.
        file: i64,
    },
    /// Take the people out of the Bcc of the attached messages that are asked about ([`FileRow::hidden`]), but for signed ones.
    TakeHiddenOut {
        /// The mail.
        compose: ComposeId,
        /// Send it after that.
        send: bool,
    },
    /// Leave them in: in those that aren't signed, or in the signed ones when there are no others.
    LeaveHiddenIn {
        /// The mail.
        compose: ComposeId,
        /// Send it after that.
        send: bool,
    },
    /// Say who they are; answered with [`WritingEvent::Hidden`].
    ShowHidden {
        /// The mail.
        compose: ComposeId,
    },
    /// Upload a file again that could not be.
    TryFileAgain {
        /// The mail.
        compose: ComposeId,
        /// The file.
        file: i64,
    },
    /// Send it. Answered with [`WritingEvent::Closed`], [`WritingEvent::Blocked`] or
    /// [`WritingEvent::Asked`].
    Send {
        /// The mail.
        compose: ComposeId,
        /// Whether what would be asked about is meant so ("Send anyway").
        anyway: bool,
    },
    /// Save it now.
    Save {
        /// The mail.
        compose: ComposeId,
    },
    /// Throw it away, with Undo.
    Discard {
        /// The mail.
        compose: ComposeId,
    },
    /// Bring back what was thrown away: a draft, or a message of the outbox to where it was. With an opening
    /// it is answered as [`Self::Open`] is, or with [`Closed::Nothing`] when it is a message that is back in the
    /// outbox, which has no window; without one with [`WritingEvent::Answered`]. There is exactly one answer.
    UndoDiscard {
        /// The draft.
        draft: DraftId,
        /// The opening to show it in; `None` for a message of the outbox.
        compose: Option<ComposeId>,
    },
    /// Close it and keep the draft. Answered with [`WritingEvent::Closed`], or
    /// [`WritingEvent::CannotKeep`] when it can be kept nowhere.
    Close {
        /// The mail.
        compose: ComposeId,
        /// Close it whatever is lost: the answer to [`WritingEvent::CannotKeep`].
        lose: bool,
    },
    /// Whom to write to: contacts, groups, and people of the user's mail. Answered with
    /// [`WritingEvent::Suggestions`].
    Suggest {
        /// The mail.
        compose: ComposeId,
        /// The field.
        field: Field,
        /// What was typed.
        text: String,
    },
    /// Whom to invite, or to name anywhere outside a mail. Answered with [`WritingEvent::PeopleFound`].
    FindPeople {
        /// The caller's number for it.
        request: u64,
        /// What was typed.
        text: String,
        /// Who is there already.
        there: Vec<EmailAddress>,
    },

    /// Ask for the outbox; answered with [`WritingEvent::Outbox`].
    QueryOutbox,
    /// Ask for a message's text; answered with [`WritingEvent::OutboxText`], or [`WritingEvent::Answered`]
    /// when it cannot be had.
    QueryOutboxText {
        /// The message.
        draft: DraftId,
    },
    /// "Undo" on Send, and "Open draft": it is a draft again and opens, answered as [`Self::Open`] is. When it is
    /// on its way already [`Notice::TooLate`] is the only answer, and the opening is over.
    TakeBack {
        /// The message.
        draft: DraftId,
        /// The opening to show it in.
        compose: ComposeId,
    },
    /// "Undo" on a mail about a meeting: it is taken out of the outbox for good, and [`Notice::MeetingOver`] follows. When it is on its way
    /// already [`Notice::TooLate`] is the only answer.
    TakeMeetingBack {
        /// The mail.
        draft: DraftId,
    },
    /// Keep the draft as it is here, and delete what another device made of it
    /// ([`Notice::ChangedElsewhere`]). Answered with [`WritingEvent::Answered`] when it is done.
    DropOtherVersion {
        /// The draft.
        draft: DraftId,
    },
    /// Look once more whether a message was sent. Answered with [`WritingEvent::Answered`], as the next four
    /// are.
    Look {
        /// The message.
        draft: DraftId,
    },
    /// Send it again: after a failure, or although it may have been sent.
    SendAgain {
        /// The message.
        draft: DraftId,
    },
    /// The user found it among the sent messages.
    WasSent {
        /// The message.
        draft: DraftId,
    },
    /// Puts the copy of a mail that was sent into Sent once more ([`OutboxState::CopyMissing`]).
    CopyAgain {
        /// The message.
        draft: DraftId,
    },
    /// Opens our own key for a message that waits for it ([`FailureReason::KeyringLocked`], [`FailureReason::KeyLocked`]). Without words
    /// the system is asked for its credential store. [`WritingEvent::UnlockedToSend`] answers, and the message goes by itself.
    UnlockToSend {
        /// The message.
        draft: DraftId,
        /// The passphrase that was typed.
        words: Option<TypedPassphrase>,
    },
    /// Send it without its files: all of them while they are uploaded ([`OutboxState::Files`]); after a failure
    /// the ones [`OutboxState::Failed`] names, or all of them when it names none. They are taken off the draft at
    /// the server first; when that cannot be done nothing is sent and it fails. [`Notice::TooLate`] when it is on
    /// its way already.
    SendWithoutFiles {
        /// The message.
        draft: DraftId,
        /// Those that the user was shown ([`OutboxState::named_files`]): the message may have failed since, or
        /// go on. None: all of them.
        files: Vec<SafeFileName>,
    },
    /// Take it out of the outbox and throw it away, with Undo ([`Self::UndoDiscard`]).
    DeleteUnsent {
        /// The message.
        draft: DraftId,
    },
    /// Throw a draft away from the list, with Undo ([`Self::UndoDiscard`]). Answered with
    /// [`WritingEvent::DraftDiscarded`] or [`WritingEvent::DraftNotDiscarded`]. For one that is open this is
    /// [`Self::Discard`] of its window, and [`WritingEvent::Closed`] answers it.
    DiscardDraft {
        /// The draft.
        draft: DraftId,
    },

    /// Whoever shows every [`Notice`] hears them from now on. Said once, when it is there: what was to be said before that comes then.
    Listen,

    /// Ask for the signatures; answered with [`WritingEvent::Signatures`].
    QuerySignatures,
    /// Add an empty signature.
    AddSignature {
        /// Its name.
        name: String,
    },
    /// Give it another name. An empty one is not taken.
    RenameSignature {
        /// Which.
        signature: SignatureId,
        /// The name.
        name: String,
    },
    /// What it says.
    ChangeSignature {
        /// Which.
        signature: SignatureId,
        /// The text as Qt writes it.
        html: String,
    },
    /// Put a picture into it, where the cursor is; answered with
    /// [`WritingEvent::SignaturePicture`], or [`WritingEvent::SignaturePictureRefused`] when it is none.
    AttachSignaturePicture {
        /// Which.
        signature: SignatureId,
        /// The picture.
        picture: PictureFrom,
    },
    /// Remove it, with Undo.
    RemoveSignature {
        /// Which.
        signature: SignatureId,
    },
    /// Bring back the one removed last.
    UndoRemoveSignature,
    /// Which one an account starts with.
    ChooseSignature {
        /// The account.
        account: AccountId,
        /// For replies and forwards, or for new mail.
        replies: bool,
        /// Which; `None` for none.
        signature: Option<SignatureId>,
    },
}

impl WritingCommand {
    /// The command's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Open { .. } => "Open",
            Self::Edited { .. } => "Edited",
            Self::Content { .. } => "Content",
            Self::SetSubject { .. } => "SetSubject",
            Self::SetAccount { .. } => "SetAccount",
            Self::SetSignature { .. } => "SetSignature",
            Self::RemoveQuote { .. } => "RemoveQuote",
            Self::SetProtection { .. } => "SetProtection",
            Self::SendReadable { .. } => "SendReadable",
            Self::DontOffer { .. } => "DontOffer",
            Self::KeepQuote { .. } => "KeepQuote",
            Self::AlwaysEncrypt { .. } => "AlwaysEncrypt",
            Self::UseNewKeys { .. } => "UseNewKeys",
            Self::UnlockForWriting { .. } => "UnlockForWriting",
            Self::TryProtectionAgain { .. } => "TryProtectionAgain",
            Self::AddRecipients { .. } => "AddRecipients",
            Self::RemoveRecipient { .. } => "RemoveRecipient",
            Self::AddGroup { .. } => "AddGroup",
            Self::LeaveOut { .. } => "LeaveOut",
            Self::ReplyToSenderOnly { .. } => "ReplyToSenderOnly",
            Self::AttachFiles { .. } => "AttachFiles",
            Self::AttachPicture { .. } => "AttachPicture",
            Self::PictureAsFile { .. } => "PictureAsFile",
            Self::RemoveFile { .. } => "RemoveFile",
            Self::TryFileAgain { .. } => "TryFileAgain",
            Self::TakeHiddenOut { .. } => "TakeHiddenOut",
            Self::LeaveHiddenIn { .. } => "LeaveHiddenIn",
            Self::ShowHidden { .. } => "ShowHidden",
            Self::Send { .. } => "Send",
            Self::Save { .. } => "Save",
            Self::Discard { .. } => "Discard",
            Self::UndoDiscard { .. } => "UndoDiscard",
            Self::Close { .. } => "Close",
            Self::Suggest { .. } => "Suggest",
            Self::FindPeople { .. } => "FindPeople",
            Self::QueryOutbox => "QueryOutbox",
            Self::QueryOutboxText { .. } => "QueryOutboxText",
            Self::TakeBack { .. } => "TakeBack",
            Self::TakeMeetingBack { .. } => "TakeMeetingBack",
            Self::DropOtherVersion { .. } => "DropOtherVersion",
            Self::Look { .. } => "Look",
            Self::SendAgain { .. } => "SendAgain",
            Self::WasSent { .. } => "WasSent",
            Self::CopyAgain { .. } => "CopyAgain",
            Self::UnlockToSend { .. } => "UnlockToSend",
            Self::SendWithoutFiles { .. } => "SendWithoutFiles",
            Self::DeleteUnsent { .. } => "DeleteUnsent",
            Self::DiscardDraft { .. } => "DiscardDraft",
            Self::Listen => "Listen",
            Self::QuerySignatures => "QuerySignatures",
            Self::AddSignature { .. } => "AddSignature",
            Self::RenameSignature { .. } => "RenameSignature",
            Self::ChangeSignature { .. } => "ChangeSignature",
            Self::AttachSignaturePicture { .. } => "AttachSignaturePicture",
            Self::RemoveSignature { .. } => "RemoveSignature",
            Self::UndoRemoveSignature => "UndoRemoveSignature",
            Self::ChooseSignature { .. } => "ChooseSignature",
        }
    }
}

impl fmt::Debug for WritingCommand {
    /// Its name only: nearly all of them carry what the user writes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}(..)", self.kind())
    }
}

/// A change of the signatures that failed ([`WritingEvent::SignaturesFailed`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureChange {
    /// A new one with this name is not there.
    Added(String),
    /// It has its old name.
    Renamed(SignatureId),
    /// It has its old text.
    Changed(SignatureId),
    /// Another one, or none: they could not be read, or a text is too long ever to be kept.
    Other,
}

/// What the writing hub tells the interface.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum WritingEvent {
    /// The mail is open: load these texts into the editors. Followed by [`Self::State`] and the
    /// pictures of the texts.
    Opened(Box<Content>),
    /// It could not be opened.
    NotOpened {
        /// The opening.
        compose: ComposeId,
        /// Why.
        problem: Problem,
    },
    /// It is open already: bring that window to the front.
    Raise {
        /// The opening that was asked for, which is over.
        compose: ComposeId,
        /// The one that shows it.
        open: ComposeId,
    },
    /// The signature is another one now: load it.
    SignatureReplaced {
        /// The mail.
        compose: ComposeId,
        /// Its HTML for the editor, empty for none.
        html: String,
    },
    /// Everything of a mail but its texts, whenever some of it changed.
    State(Box<DraftState>),
    /// Send [`WritingCommand::Content`].
    ContentWanted {
        /// The mail.
        compose: ComposeId,
    },
    /// The words that speak of a file while there is none, to be underlined; `None` for none.
    Mention {
        /// The mail.
        compose: ComposeId,
        /// The words.
        words: Option<String>,
    },
    /// A picture of the text, by its Content-ID.
    Picture {
        /// The mail.
        compose: ComposeId,
        /// The name the text calls it by.
        content_id: String,
        /// The picture.
        picture: Picture,
        /// Whether it is new and goes where the cursor is.
        place: bool,
    },
    /// A picture for the text is none that can be shown.
    PictureRefused {
        /// The mail.
        compose: ComposeId,
    },
    /// It cannot be sent like this.
    Blocked {
        /// The mail.
        compose: ComposeId,
        /// What has to be put right.
        blocker: SendBlocker,
    },
    /// Something is asked before it is sent.
    Asked {
        /// The mail.
        compose: ComposeId,
        /// What.
        question: Question,
    },
    /// It can be kept nowhere: the disk refuses it and Microsoft cannot be reached. The window stays,
    /// unless my-mail is being closed.
    CannotKeep {
        /// The mail.
        compose: ComposeId,
        /// Why not on this computer.
        problem: Problem,
    },
    /// The mail is closed: take its window away.
    Closed {
        /// The mail.
        compose: ComposeId,
        /// What became of it.
        how: Closed,
    },
    /// A draft was thrown away from the list; [`WritingCommand::UndoDiscard`] brings it back for a while.
    DraftDiscarded {
        /// The draft.
        draft: DraftId,
    },
    /// It could not be: it waits in the outbox, is gone already, or could not be written down.
    DraftNotDiscarded {
        /// The draft.
        draft: DraftId,
        /// Why.
        problem: Problem,
    },
    /// Answers [`WritingCommand::Suggest`]: at most six, the best first.
    Suggestions {
        /// The mail.
        compose: ComposeId,
        /// The field.
        field: Field,
        /// What was typed.
        text: String,
        /// Whom it may mean.
        whom: Whom,
    },
    /// Answers [`WritingCommand::FindPeople`]: at most six, the best first.
    PeopleFound {
        /// The number it was asked with.
        request: u64,
        /// Whom it may mean.
        whom: Whom,
    },
    /// What waits to go out, those that need the user first; whenever it changed.
    Outbox(Vec<OutboxMessage>),
    /// Answers [`WritingCommand::QueryOutboxText`].
    OutboxText {
        /// The message.
        draft: DraftId,
        /// The plain text it is sent with.
        text: String,
    },
    /// Something to say in a toast.
    Notice(Notice),
    /// The user's signatures, whenever they changed.
    Signatures(Signatures),
    /// A picture of the signatures, by its Content-ID. Those that were there before come after
    /// [`Self::Signatures`].
    SignaturePicture {
        /// The name the text calls it by.
        content_id: String,
        /// The picture.
        picture: Picture,
        /// The signature it is new in, where the cursor is.
        place: Option<SignatureId>,
    },
    /// The signatures could not be read, or a change of them could not be written down.
    SignaturesFailed {
        /// What was not done. Whoever shows the signatures still has it, and may ask again.
        change: SignatureChange,
        /// Why.
        problem: Problem,
    },
    /// A picture for a signature is none that can be shown.
    SignaturePictureRefused {
        /// The signature.
        signature: SignatureId,
    },
    /// What became of a command about a message of the outbox or a draft that is in no window: it is written
    /// down, or it could not be done and all is as before. What follows of it, as that it is sent, is said by
    /// [`Self::Outbox`] and [`Self::Notice`]. When it was too late, [`Notice::TooLate`] is the answer instead,
    /// and [`Notice::Failed`] when the files of a message that waits could not be left out.
    Answered {
        /// The message or draft.
        draft: DraftId,
        /// What was asked for.
        to: OutboxTask,
        /// Whether it is so.
        result: Result<(), Problem>,
    },
    /// [`WritingCommand::UnlockForWriting`] is over.
    Unlocked {
        /// The mail.
        compose: ComposeId,
        /// Whether the key is open. Otherwise the passphrase was another one, or the system did not open its credential store.
        is_done: bool,
    },
    /// [`WritingCommand::UnlockToSend`] is over.
    UnlockedToSend {
        /// The message.
        draft: DraftId,
        /// Whether the key is open, as in [`Self::Unlocked`].
        is_done: bool,
    },
    /// The people in the Bcc of its attached messages are not in the copies any more.
    HiddenTakenOut {
        /// The mail.
        compose: ComposeId,
        /// Of how many of them.
        files: usize,
    },
    /// Who is in the Bcc of the attached messages that are asked about.
    Hidden {
        /// The mail.
        compose: ComposeId,
        /// The messages, in their order.
        files: Vec<HiddenIn>,
    },
    /// Something in a mail that is open could not be done; it is as before.
    NotDone {
        /// The mail.
        compose: ComposeId,
        /// What.
        task: MailTask,
        /// Why.
        problem: Problem,
    },
}

/// The commands that [`WritingEvent::Answered`] answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum OutboxTask {
    /// [`WritingCommand::UndoDiscard`] without an opening.
    UndoDiscard,
    /// [`WritingCommand::DeleteUnsent`].
    DeleteUnsent,
    /// [`WritingCommand::WasSent`].
    WasSent,
    /// [`WritingCommand::SendAgain`].
    SendAgain,
    /// [`WritingCommand::TakeMeetingBack`], only when it failed: the mail goes all the same.
    TakeMeetingBack,
    /// [`WritingCommand::CopyAgain`].
    CopyAgain,
    /// [`WritingCommand::SendWithoutFiles`].
    SendWithoutFiles,
    /// [`WritingCommand::Look`].
    Look,
    /// [`WritingCommand::QueryOutboxText`], only when it failed: [`WritingEvent::OutboxText`] is the text.
    Text,
    /// [`WritingCommand::DropOtherVersion`], only when it is done: [`Notice::OtherNotDeleted`],
    /// [`Notice::ChangedElsewhere`] and [`Notice::OtherKept`] say that it is not.
    DropOtherVersion,
}

/// What [`WritingEvent::NotDone`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MailTask {
    /// [`WritingCommand::SetAccount`]: it is still from the account it was from.
    SetAccount,
    /// [`WritingCommand::AttachPicture`]: this computer had no room for it.
    AttachPicture,
    /// [`WritingCommand::PictureAsFile`].
    PictureAsFile,
    /// [`WritingCommand::RemoveFile`]: the file is still in the mail.
    RemoveFile,
    /// [`WritingCommand::TryFileAgain`].
    TryFileAgain,
    /// [`WritingCommand::AlwaysEncrypt`]: some of them, or all, are marked as they were.
    AlwaysEncrypt,
    /// [`WritingCommand::TakeHiddenOut`]: they are still in, and it is still asked about them.
    TakeHiddenOut,
    /// [`WritingCommand::LeaveHiddenIn`]: it is still asked about them.
    LeaveHiddenIn,
    /// [`WritingCommand::ShowHidden`].
    ShowHidden,
}

/// Whom an attached message names in its Bcc.
#[derive(Clone, PartialEq, Eq)]
pub struct HiddenIn {
    /// The name of the file.
    pub name: SafeFileName,
    /// The people.
    pub people: Vec<Mailbox>,
}

impl fmt::Debug for HiddenIn {
    /// Without who they are.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HiddenIn")
            .field("people", &self.people.len())
            .finish_non_exhaustive()
    }
}

impl WritingEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Opened(_) => "Writing.Opened",
            Self::NotOpened { .. } => "Writing.NotOpened",
            Self::Unlocked { .. } => "Writing.Unlocked",
            Self::UnlockedToSend { .. } => "Writing.UnlockedToSend",
            Self::Raise { .. } => "Writing.Raise",
            Self::SignatureReplaced { .. } => "Writing.SignatureReplaced",
            Self::State(_) => "Writing.State",
            Self::ContentWanted { .. } => "Writing.ContentWanted",
            Self::Mention { .. } => "Writing.Mention",
            Self::Picture { .. } => "Writing.Picture",
            Self::PictureRefused { .. } => "Writing.PictureRefused",
            Self::Blocked { .. } => "Writing.Blocked",
            Self::Asked { .. } => "Writing.Asked",
            Self::CannotKeep { .. } => "Writing.CannotKeep",
            Self::Closed { .. } => "Writing.Closed",
            Self::DraftDiscarded { .. } => "Writing.DraftDiscarded",
            Self::DraftNotDiscarded { .. } => "Writing.DraftNotDiscarded",
            Self::Suggestions { .. } => "Writing.Suggestions",
            Self::PeopleFound { .. } => "Writing.PeopleFound",
            Self::Outbox(_) => "Writing.Outbox",
            Self::OutboxText { .. } => "Writing.OutboxText",
            Self::Notice(_) => "Writing.Notice",
            Self::Signatures(_) => "Writing.Signatures",
            Self::SignaturePicture { .. } => "Writing.SignaturePicture",
            Self::SignaturesFailed { .. } => "Writing.SignaturesFailed",
            Self::SignaturePictureRefused { .. } => "Writing.SignaturePictureRefused",
            Self::Answered { .. } => "Writing.Answered",
            Self::NotDone { .. } => "Writing.NotDone",
            Self::HiddenTakenOut { .. } => "Writing.HiddenTakenOut",
            Self::Hidden { .. } => "Writing.Hidden",
        }
    }
}

impl fmt::Debug for WritingEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::State(state) => state.fmt(f),
            Self::Notice(notice) => notice.fmt(f),
            Self::Outbox(messages) => f.debug_tuple("Outbox").field(messages).finish(),
            Self::Closed { compose, how } => f
                .debug_struct("Closed")
                .field("compose", compose)
                .field("how", how)
                .finish(),
            Self::NotOpened { compose, problem } => f
                .debug_struct("NotOpened")
                .field("compose", compose)
                .field("reason", &problem.reason)
                .finish(),
            Self::Blocked { compose, blocker } => f
                .debug_struct("Blocked")
                .field("compose", compose)
                .field("blocker", blocker)
                .finish(),
            Self::Answered { draft, to, result } => {
                let result = result.as_ref().map_err(|problem| problem.reason);
                write!(f, "Answered({draft}, {to:?}, {result:?})")
            }
            Self::NotDone { task, problem, .. } => {
                write!(f, "NotDone({task:?}, {:?})", problem.reason)
            }
            other => write!(f, "{}(..)", other.kind()),
        }
    }
}

/// What a mail is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DraftKind {
    /// New mail.
    New,
    /// An answer to the sender.
    Reply,
    /// An answer to everybody.
    ReplyAll,
    /// Forwarding.
    Forward,
}

/// Of which texts of a mail a part is missing, because they were too long to be read whole. It stays so when they are changed and
/// saved: what is missing does not come back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Missing {
    /// What was written: the mail is a copy of a longer one.
    pub text: bool,
    /// The quote as the editor has it. As long as the user does not change it, the one that goes out has all that was read of the
    /// original.
    pub quote: bool,
    /// The quote that goes out, or the plain text beside it: the original was longer than can be read, or the user changed what the
    /// editor had of it.
    pub sent_quote: bool,
}

/// The texts of a mail, for the editors: safe HTML, with pictures named by
/// [`picture_name`](super::picture_name).
#[derive(Clone, PartialEq, Eq)]
pub struct Content {
    /// The mail.
    pub compose: ComposeId,
    /// What it is.
    pub kind: DraftKind,
    /// What was written.
    pub body: String,
    /// The signature, empty for none.
    pub signature: String,
    /// The quote as an editor can hold it, empty for none. It is shown folded; the original goes out as
    /// it was unless the user changes it here.
    pub quote: String,
    /// Who wrote what is quoted, for the line above it.
    pub quote_from: String,
    /// When they wrote it.
    pub quote_at: Option<Timestamp>,
    /// It is a copy of a draft that is too long to be written over.
    pub is_copy: bool,
    /// Of which of them a part is missing.
    pub missing: Missing,
}

/// A mail being written, without its texts.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftState {
    /// The mail.
    pub compose: ComposeId,
    /// Its number once something of it is kept, for bringing it back after a crash.
    pub draft: Option<DraftId>,
    /// What it is.
    pub kind: DraftKind,
    /// The account it is sent from.
    pub account: AccountId,
    /// The subject.
    pub subject: String,
    /// To.
    pub to: RecipientList,
    /// Cc.
    pub cc: RecipientList,
    /// Bcc.
    pub bcc: RecipientList,
    /// The signature in it.
    pub signature: ShownSignature,
    /// Whether it has a quote.
    pub has_quote: bool,
    /// Its files, without the pictures of the text.
    pub files: Vec<FileRow>,
    /// The names of those that are still being copied here. [`WritingCommand::Send`] and
    /// [`WritingCommand::Close`] wait for them, and the mail can be written on meanwhile.
    pub copying: Vec<SafeFileName>,
    /// Where it is saved.
    pub save: SaveState,
    /// An answer to everybody that goes to so many people that it is said: how many.
    pub audience: Option<usize>,
    /// The server of its account is known not to take letters outside ASCII before the `@`.
    pub is_ascii_only: bool,
    /// Whether it is signed and encrypted, and what there is to say of that.
    pub protection: WritingProtection,
}

/// A passphrase the user typed while writing. It is wiped with the last of its owners.
#[derive(Debug, Clone)]
pub struct TypedPassphrase {
    words: Arc<Secret>,
    until_the_end: bool,
}

impl TypedPassphrase {
    /// `until_the_end`: whether the key stays open until my-mail closes.
    #[must_use]
    pub fn new(words: TypedPassword, until_the_end: bool) -> Self {
        let words = Secret::from(words.into_secret().expose_secret().as_bytes());
        Self {
            words: Arc::new(words),
            until_the_end,
        }
    }

    pub(super) fn into_parts(self) -> (Secret, bool) {
        let words = Arc::try_unwrap(self.words);
        (
            words.unwrap_or_else(|shared| Secret::from(&**shared)),
            self.until_the_end,
        )
    }
}

impl PartialEq for TypedPassphrase {
    /// Whether it is the same one, and not only the same words.
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.words, &other.words) && self.until_the_end == other.until_the_end
    }
}

impl Eq for TypedPassphrase {}

/// How a mail is to go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MailProtection {
    /// As it is written, for everybody on the way.
    #[default]
    None,
    /// Signed, and readable by everybody.
    Signed,
    /// Signed and encrypted.
    Encrypted,
}

/// What there is to say of the encryption of a mail that is written.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct WritingProtection {
    /// Whether the account has a key. Without one nothing about encryption is shown.
    pub can: bool,
    /// How it is to go out.
    pub wanted: MailProtection,
    /// Whether it is signed though nobody chose that for it: "Sign every message" is on, and the account can.
    pub signs: bool,
    /// What is said under the tools.
    pub bar: ProtectionBar,
    /// Each address it goes to, and whether whoever has it can read it encrypted. Empty while that isn't known, or it isn't encrypted.
    pub people: Vec<(String, bool)>,
    /// Whether everybody is marked "Always encrypt".
    pub always: bool,
    /// What stands above the quote of an encrypted message.
    pub quote: QuoteNotice,
}

impl WritingProtection {
    /// How it goes after "Send without encryption" or "Send without signing". Whoever signs every message still does without the first.
    #[must_use]
    pub fn without(&self) -> MailProtection {
        if self.signs && self.wanted == MailProtection::Encrypted {
            MailProtection::Signed
        } else {
            MailProtection::None
        }
    }
}

/// What is said of the quote in an answer to an encrypted message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum QuoteNotice {
    /// Nothing.
    #[default]
    Nothing,
    /// Nobody signed it, and the answer shows its text to whoever sent it.
    IsItFrom,
    /// It was left out, as it isn't certain who wrote it.
    LeftOutUncertain,
    /// It was left out, as the account has no key and the answer goes out readable.
    LeftOutNoKey,
    /// It was left out, as it could not be opened.
    LeftOutClosed,
}

impl fmt::Debug for WritingProtection {
    /// Without who it goes to.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WritingProtection")
            .field("can", &self.can)
            .field("wanted", &self.wanted)
            .field("signs", &self.signs)
            .field("people", &self.people.len())
            .finish_non_exhaustive()
    }
}

/// What the bar says. The names are of [`Recipient`]s of the mail.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum ProtectionBar {
    /// Nothing.
    #[default]
    Nothing,
    /// It is encrypted, and everybody can read it.
    Everybody {
        /// Those in To and Cc.
        readers: Vec<Recipient>,
        /// Those in Bcc, who get a separate copy each.
        separate: Vec<Recipient>,
        /// Whether the subject can be read on the way.
        is_subject_readable: bool,
    },
    /// It isn't encrypted, and could be.
    Offer(Vec<Recipient>),
    /// It quotes an encrypted message, and isn't encrypted. Send stops.
    AnswerGoesReadable,
    /// These have no key. Send stops.
    Missing(Vec<Recipient>),
    /// These have a new key that nobody compared. Send stops.
    AskFirst(Vec<NewKey>),
    /// Some have only certificates and others only keys. With an empty side it is the account that has the other. Send stops.
    NoCommonWay {
        /// Those with a certificate.
        certificate: Vec<Recipient>,
        /// Those with a key.
        key: Vec<Recipient>,
    },
    /// Our own key can't be used now. Send stops.
    OwnKey(OwnKeyTrouble),
    /// Encryption doesn't work on this computer. Send stops.
    NotHere,
    /// It is to be signed, and our keys can't be asked now. Its text is kept as any other. Send stops.
    KeysSilent,
    /// It is larger than what is encrypted. Send stops.
    TooLarge,
    /// The newest changes could not be saved encrypted, and are not saved readable. Send stops.
    NotSaved,
    /// A version that isn't encrypted is still at the server.
    ReadableStillThere,
}

/// A key that nobody compared, in the place of one that was.
#[derive(Clone, PartialEq, Eq)]
pub struct NewKey {
    /// Whose it is said to be.
    pub person: Recipient,
    /// What it is called ([`crate::writing::key_name`]).
    pub key: String,
}

impl fmt::Debug for NewKey {
    /// Without either: by its name everybody can find out whose it is.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NewKey")
    }
}

/// Why our own key can't be used for a mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnKeyTrouble {
    /// The account has none (any more).
    None,
    /// The system's credential store is locked.
    StoreLocked,
    /// There is none.
    NoStore,
    /// The user keeps the passphrase of this key.
    Ask(OwnKeyId),
    /// Its passphrase is gone, or it is damaged.
    Broken,
    /// It ended or was withdrawn.
    Over {
        /// How.
        over: KeyOver,
        /// Whether it is a certificate.
        is_certificate: bool,
    },
}

impl fmt::Debug for DraftState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DraftState")
            .field("compose", &self.compose)
            .field("draft", &self.draft)
            .field("kind", &self.kind)
            .field("files", &self.files)
            .field("save", &self.save)
            .finish_non_exhaustive()
    }
}

/// The signature in a mail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShownSignature {
    /// None.
    None,
    /// One of the user's.
    Kept(SignatureId),
    /// Changed in this mail.
    Changed,
}

/// Where a mail is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveState {
    /// Nothing is written yet.
    Nothing,
    /// It is being saved, or will be in a moment.
    Saving,
    /// On this computer and with Microsoft.
    Saved {
        /// When.
        at: Timestamp,
        /// How many files are still on their way.
        uploading: usize,
        /// How many stay on this computer until the user has answered ([`FileProgress::Held`]).
        held: usize,
    },
    /// On this computer and at the account's server, which is not Microsoft's. What was written since then is on this computer, and goes
    /// there a little later.
    SavedThere {
        /// When it was saved there.
        at: Timestamp,
        /// How many files stay on this computer until the user has answered ([`FileProgress::Held`]).
        held: usize,
    },
    /// On this computer. It goes to the server later: when the window is closed, or when that takes drafts.
    Here {
        /// When.
        at: Timestamp,
    },
    /// On this computer: there is no connection.
    Local {
        /// When.
        at: Timestamp,
    },
    /// On this computer; Microsoft did not take it. It is tried again.
    Warning(Problem),
    /// Not on this computer: the text is only in the window. It is tried again.
    Error(Problem),
    /// The text is longer than a mail can be, so it is only in the window.
    TooLong,
}

/// A file of a mail.
#[derive(Clone, PartialEq, Eq)]
pub struct FileRow {
    /// Its number in this mail.
    pub id: i64,
    /// Its name.
    pub name: SafeFileName,
    /// Its size in bytes.
    pub size: u64,
    /// How it stands.
    pub progress: FileProgress,
    /// It is a message that names people in Bcc, or did.
    pub hidden: Option<HiddenPeople>,
}

impl fmt::Debug for FileRow {
    /// Without its name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileRow")
            .field("id", &self.id)
            .field("size", &self.size)
            .field("progress", &self.progress)
            .finish_non_exhaustive()
    }
}

/// How a file stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileProgress {
    /// It waits for the connection, or for its turn.
    Waiting,
    /// On its way: so many bytes are there.
    Uploading {
        /// The bytes.
        sent: u64,
    },
    /// With Microsoft.
    Ready,
    /// It names people in Bcc ([`FileRow::hidden`]) and stays on this computer until the user has said what becomes of them. It goes on by itself
    /// after that.
    Held,
    /// It could not be uploaded; [`WritingCommand::TryFileAgain`].
    Failed(FileFault),
    /// Too large; it does not go with the mail.
    Refused {
        /// The largest size in bytes.
        limit: u64,
    },
}

/// Why a file could not be uploaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileFault {
    /// It cannot be read (any more).
    Unreadable,
    /// The mailbox takes no file of this size.
    TooLarge,
    /// This computer has no room for it.
    DiskFull,
    /// The message it comes from is gone.
    Gone,
    /// Microsoft refused it.
    Refused,
    /// my-mail was closed before it was copied: it has to be attached again.
    CutOff,
    /// my-mail's copy of it is gone, or has other bytes than when it was attached: it has to be attached again.
    Damaged,
}

/// What stops the sending.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SendBlocker {
    /// Nobody to send it to.
    NoRecipient,
    /// This recipient is no address.
    InvalidRecipient {
        /// The field.
        field: Field,
        /// Its place in the field.
        index: usize,
    },
    /// More people than a message can have.
    TooManyRecipients {
        /// How many.
        count: usize,
    },
    /// The account's server is known not to take letters outside ASCII before the `@`, and somebody has one there
    /// ([`RecipientList::international`], in To, Cc and Bcc in turn).
    International,
    /// A file is refused or could not be uploaded: take it out or try again.
    File {
        /// The file.
        file: i64,
    },
    /// An attached message names people in Bcc, and the user hasn't said what becomes of them ([`FileRow::hidden`]).
    Hidden,
    /// The text is too long.
    TooLong,
    /// It can't go out as it is to be protected; the [bar](ProtectionBar) says why.
    Protection,
    /// It cannot be written down on this computer, and nothing is sent that is not.
    NotKept(Problem),
    /// Another device sent this draft, which became known only after Send was pressed: nobody gets it twice unasked. What is written here is
    /// a draft of its own now, as [`Notice::ChangedElsewhere`], [`Notice::OtherKept`] or [`Notice::CopyKept`] has said before this, and
    /// goes when Send is pressed again.
    SentElsewhere,
}

/// What is asked before a mail is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// The text speaks of a file and there is none.
    Files,
    /// There is no subject.
    Subject,
    /// Both.
    Both,
}

/// What became of a mail that was closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    /// Nothing was written or changed: there is nothing to say.
    Nothing,
    /// It is in the outbox.
    Sending(DraftId),
    /// It is a draft.
    Kept {
        /// Which; `None` when only Microsoft has it.
        draft: Option<DraftId>,
        /// Whether Microsoft has it or gets it now: it is in Drafts. Otherwise it waits on this computer
        /// for the connection.
        online: bool,
    },
    /// It was thrown away; [`WritingCommand::UndoDiscard`] brings it back.
    Discarded(DraftId),
    /// It was closed and what was not kept is lost, as the user wanted.
    Lost,
    /// Its account is gone and there is no other.
    NoAccount,
}

/// Whom what was typed may mean.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Whom {
    /// People and groups, the best first: contacts and groups, then people who are only known from mail.
    pub candidates: Vec<Candidate>,
    /// The directories that can be searched for it when the user wants it, in the order of the accounts.
    pub directories: Vec<SuggestedDirectory>,
}

impl Whom {
    /// The people among them, without the groups.
    pub fn people(&self) -> impl Iterator<Item = &Suggestion> {
        self.candidates.iter().filter_map(|one| match one {
            Candidate::Person(person) => Some(person),
            Candidate::Group(_) => None,
        })
    }
}

/// Somebody, or a group, to write to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Candidate {
    /// One address.
    Person(Suggestion),
    /// A group of contacts.
    Group(SuggestedGroup),
}

/// A group to write to.
#[derive(Clone, PartialEq, Eq)]
pub struct SuggestedGroup {
    /// The group with everybody in it whom mail reaches; at least one.
    pub group: RecipientGroup,
    /// The account it belongs to.
    pub account: AccountId,
    /// What of the name matched: starts and lengths, in bytes.
    pub name_marks: Vec<(usize, usize)>,
}

impl fmt::Debug for SuggestedGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.group.fmt(f)
    }
}

/// Somebody to write to.
#[derive(Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// The recipient.
    pub person: Recipient,
    /// What of the name matched: starts and lengths, in bytes.
    pub name_marks: Vec<(usize, usize)>,
    /// What of the address matched.
    pub address_marks: Vec<(usize, usize)>,
}

impl fmt::Debug for Suggestion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Suggestion(<redacted>)")
    }
}

/// A message on its way out.
#[derive(Clone, PartialEq, Eq)]
pub struct OutboxMessage {
    /// The message.
    pub draft: DraftId,
    /// Its account.
    pub account: AccountId,
    /// To, Cc and Bcc, everybody once.
    pub people: Vec<RecipientEntry>,
    /// The subject.
    pub subject: String,
    /// When the user pressed Send.
    pub queued_at: Timestamp,
    /// Where it is.
    pub state: OutboxState,
    /// It is a mail about a meeting, which nobody wrote: it can't be opened, and is here only when it needs the user.
    pub is_about_meeting: bool,
}

impl OutboxState {
    /// The files that "Send without the files" leaves out here; none when that is all of them: while they go
    /// up, or when it failed for something else.
    #[must_use]
    pub fn named_files(&self) -> &[SafeFileName] {
        match self {
            Self::Failed { files, .. } => files,
            _ => &[],
        }
    }
}

impl OutboxMessage {
    /// Whether it needs the user.
    #[must_use]
    pub const fn needs_you(&self) -> bool {
        matches!(
            self.state,
            OutboxState::Unsure
                | OutboxState::Failed { .. }
                | OutboxState::PartlySent { .. }
                | OutboxState::NotSentAgain { .. }
                | OutboxState::SignIn
                | OutboxState::AlreadySent
                | OutboxState::DeletedElsewhere
                | OutboxState::GoneFromServer
                | OutboxState::CopyMissing
        )
    }

    /// Whether it needs the user as a mail that could not be sent. One that lacks only its copy in Sent was sent, and must not be
    /// announced as if it was not.
    #[must_use]
    pub const fn is_unsent(&self) -> bool {
        self.needs_you() && !matches!(self.state, OutboxState::CopyMissing)
    }
}

impl fmt::Debug for OutboxMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutboxMessage")
            .field("draft", &self.draft)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// Where a message of the outbox is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum OutboxState {
    /// "Undo" is offered.
    Held,
    /// Its files are on their way.
    Files {
        /// The bytes that are there.
        sent: u64,
        /// The bytes in all.
        total: u64,
    },
    /// There is no connection.
    Offline,
    /// It is next, or being prepared.
    Waiting,
    /// Microsoft asked to wait, or did not take it; it is tried again then.
    Later {
        /// When.
        at: Timestamp,
    },
    /// It is being sent.
    Sending,
    /// No answer came; my-mail is looking whether it was sent.
    Checking,
    /// Nobody knows whether it was sent. Needs the user.
    Unsure,
    /// The account has to be signed in again. Needs the user.
    SignIn,
    /// It was not sent. Needs the user.
    Failed {
        /// Why. [`FailureReason::SentElsewhere`], [`FailureReason::DeletedElsewhere`] and [`FailureReason::GoneFromServer`] are states
        /// of their own below.
        reason: FailureReason,
        /// With [`FailureReason::FileDamaged`] the damaged ones, as far as they are known. Else those that are not with Microsoft, or that the user did not want to go along any more: what
        /// [`WritingCommand::SendWithoutFiles`] leaves out.
        files: Vec<SafeFileName>,
    },
    /// Some have it, and the others don't get it: who is in Bcc of an encrypted mail gets a letter of their own, and a server can refuse one of
    /// them. Needs the user: [`WritingCommand::SendAgain`] sends to those who didn't get it, and to nobody else.
    PartlySent {
        /// Why the others don't get it.
        reason: FailureReason,
        /// Who has it.
        got: Vec<Recipient>,
        /// Who doesn't; the first is the one the server refused, and the others were not tried after that.
        missed: Vec<Recipient>,
        /// Those who don't are all in Bcc.
        is_bcc: bool,
    },
    /// It was refused when it was sent again, and nobody knows whether an earlier attempt came through. Needs the user:
    /// [`WritingCommand::SendAgain`] tries it once more, unless what was sealed is damaged ([`FailureReason::NotAsAgreed`]), and
    /// [`WritingCommand::WasSent`] takes it out.
    NotSentAgain {
        /// Why it was refused.
        reason: FailureReason,
    },
    /// It was sent from another device before this one came to it, perhaps with another text. Needs the
    /// user: [`WritingCommand::WasSent`] takes it out, [`WritingCommand::TakeBack`] opens what is
    /// written here as a new draft. [`WritingCommand::SendAgain`] does nothing.
    AlreadySent,
    /// It was deleted on another device while it waited, so it was not sent. Needs the user:
    /// [`WritingCommand::SendAgain`] sends it all the same, [`WritingCommand::TakeBack`] and
    /// [`WritingCommand::DeleteUnsent`] are the other two ways.
    DeletedElsewhere,
    /// Its draft is no longer on the server, and nobody can say whether it was sent or deleted on another device. Needs the user, with the
    /// same ways as [`Self::DeletedElsewhere`].
    GoneFromServer,
    /// It was sent, but the server did not take the copy for Sent: the only one is here. Needs the user:
    /// [`WritingCommand::CopyAgain`] tries it again, and [`WritingCommand::DeleteUnsent`] deletes it.
    CopyMissing,
}

/// What a mail about a meeting says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MeetingMailKind {
    /// The user's answer to an invitation.
    Answer(InvitationAnswer),
    /// The user invites.
    Invitation,
    /// The user changed their meeting.
    Change,
    /// The user called it off, or uninvited somebody.
    Cancellation,
}

/// What is said of a mail about a meeting. `Debug` shows no words and no people.
#[derive(Clone, PartialEq, Eq)]
pub struct AboutMeeting {
    /// What it says.
    pub kind: MeetingMailKind,
    /// The title of the meeting; may be empty.
    pub title: String,
    /// Whom it tells, by the names the meeting has for them.
    pub to: Vec<Mailbox>,
}

impl fmt::Debug for AboutMeeting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} to {}", self.kind, self.to.len())
    }
}

/// Something to say in a toast. Those of a `draft` replace what was said of it before.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// "Sending “…” in 10 s", with Undo; again each second. At 0 the time is over.
    Sending {
        /// The message.
        draft: DraftId,
        /// Its subject.
        subject: String,
        /// The seconds left.
        left: u64,
    },
    /// "Will send when photos.zip is uploaded", with Undo. The time to undo starts after that.
    WaitsForFiles {
        /// The message.
        draft: DraftId,
        /// The files.
        files: Vec<SafeFileName>,
    },
    /// "Will send when you're back online", with Undo.
    WaitsForConnection {
        /// The message.
        draft: DraftId,
    },
    /// "Sent".
    Sent {
        /// The message.
        draft: DraftId,
    },
    /// It was sent, and another device changed it in the moment before: what the recipients get is not all of
    /// what was written here, or more. Sent Items has it. Comes after [`Notice::Sent`].
    SentChanged {
        /// The message.
        draft: DraftId,
        /// Its subject.
        subject: String,
    },
    /// It was not sent.
    Failed {
        /// The message.
        draft: DraftId,
        /// Its subject.
        subject: String,
        /// Its account.
        account: AccountId,
        /// Why.
        reason: FailureReason,
        /// The same as in [`OutboxState::Failed`].
        files: Vec<SafeFileName>,
        /// Who didn't get it, while others have it ([`OutboxState::PartlySent`]). Nobody has it when this is empty.
        missed: Vec<Recipient>,
    },
    /// "my-mail isn't sure “…” was sent."
    Unsure {
        /// The message.
        draft: DraftId,
        /// Its subject.
        subject: String,
    },
    /// "Declined “Q1 planning”. Priya Raman is told in 7 s", with Undo ([`WritingCommand::TakeMeetingBack`]).
    MeetingSending {
        /// The mail.
        draft: DraftId,
        /// What it is about.
        about: AboutMeeting,
        /// The seconds left; 0 when it is on its way.
        left: u64,
    },
    /// The same as [`Self::WaitsForConnection`] for a mail about a meeting.
    MeetingWaits {
        /// The mail.
        draft: DraftId,
    },
    /// Nothing more follows about a mail about a meeting: it was sent, taken back or deleted.
    MeetingOver {
        /// The mail.
        draft: DraftId,
    },
    /// "Couldn't send your answer “Q1 planning”: …": a mail about a meeting was not sent, and waits in the Outbox.
    MeetingFailed {
        /// The mail.
        draft: DraftId,
        /// What it is about.
        about: AboutMeeting,
        /// Its account.
        account: AccountId,
        /// Why.
        reason: FailureReason,
    },
    /// "my-mail isn't sure your answer to “Q1 planning” was sent." The Outbox asks what to do.
    MeetingUnsure {
        /// The mail.
        draft: DraftId,
        /// What it is about.
        about: AboutMeeting,
    },
    /// "“…” was already sent from another device.": see [`OutboxState::AlreadySent`].
    AlreadySent {
        /// The message.
        draft: DraftId,
        /// Its subject.
        subject: String,
    },
    /// "“…” was deleted on another device, so it wasn't sent.": see
    /// [`OutboxState::DeletedElsewhere`].
    DeletedElsewhere {
        /// The message.
        draft: DraftId,
        /// Its subject.
        subject: String,
    },
    /// It could not be taken back, or be sent without its files: it is on its way.
    TooLate {
        /// The message.
        draft: DraftId,
    },
    /// The draft was changed on another device meanwhile. Both are kept; what is written here is a draft of
    /// its own now.
    ChangedElsewhere {
        /// The draft.
        draft: DraftId,
        /// Its subject.
        subject: String,
        /// The other version is a draft, too, and one of the two can be chosen
        /// ([`Start::OtherVersion`], [`WritingCommand::DropOtherVersion`]). Otherwise it was sent.
        still_draft: bool,
        /// When it was changed there.
        changed_at: Option<Timestamp>,
    },
    /// A draft that was thrown away here or from the outbox, left behind by moving it to another account, or the
    /// other version of one, had been changed or sent on another device meanwhile. That version was not deleted:
    /// it is in Drafts, or in Sent Items.
    OtherKept {
        /// The draft that is gone.
        draft: DraftId,
        /// Its subject.
        subject: String,
        /// It was sent.
        was_sent: bool,
        /// When it was changed there.
        changed_at: Option<Timestamp>,
    },
    /// This computer had no room for a mail, so it was saved with Microsoft alone. Another device changed or sent
    /// that copy meanwhile: it stays as it is, in Drafts or in Sent Items, and what is written here is saved
    /// beside it, unless it was thrown away. There is no draft of this computer to name.
    CopyKept {
        /// Its subject.
        subject: String,
        /// It was sent.
        was_sent: bool,
        /// When it was changed there.
        changed_at: Option<Timestamp>,
    },
    /// Another device changed or sent an earlier version of a mail, nobody can say which, and the mail itself is out by now, may be, or was
    /// thrown away. That version may still be in Drafts.
    EarlierGone {
        /// The mail.
        draft: DraftId,
        /// Its subject.
        subject: String,
    },
    /// The other version could not be deleted; both are still there.
    OtherNotDeleted {
        /// The draft.
        draft: DraftId,
        /// Why.
        problem: Problem,
    },
    /// "“…” wasn't sent: my-mail was closed before it knew whether to encrypt it.": said once, at the start after that.
    HeldBack {
        /// The draft it is again.
        draft: DraftId,
        /// Its subject.
        subject: String,
    },
}

impl Notice {
    /// The countdown to Undo at its end, while the mail is still to leave.
    pub(super) fn at_the_end(&self) -> Option<Self> {
        match self {
            Self::Sending {
                draft,
                subject,
                left: 1..,
            } => Some(Self::Sending {
                draft: *draft,
                subject: subject.clone(),
                left: 0,
            }),
            Self::MeetingSending {
                draft,
                about,
                left: 1..,
            } => Some(Self::MeetingSending {
                draft: *draft,
                about: about.clone(),
                left: 0,
            }),
            _ => None,
        }
    }

    /// Whether it says that another device sent what may be on its way here, too.
    pub(super) const fn says_it_was_sent(&self) -> bool {
        matches!(
            self,
            Self::ChangedElsewhere {
                still_draft: false,
                ..
            } | Self::OtherKept { was_sent: true, .. }
                | Self::CopyKept { was_sent: true, .. }
        )
    }
}

impl fmt::Debug for Notice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sending { draft, left, .. } => write!(f, "Sending({draft}, {left})"),
            Self::WaitsForFiles { draft, .. } => write!(f, "WaitsForFiles({draft})"),
            Self::WaitsForConnection { draft } => write!(f, "WaitsForConnection({draft})"),
            Self::Sent { draft } => write!(f, "Sent({draft})"),
            Self::SentChanged { draft, .. } => write!(f, "SentChanged({draft})"),
            Self::Failed { draft, reason, .. } => write!(f, "Failed({draft}, {reason:?})"),
            Self::Unsure { draft, .. } => write!(f, "Unsure({draft})"),
            Self::MeetingSending { draft, about, left } => {
                write!(f, "MeetingSending({draft}, {about:?}, {left} s)")
            }
            Self::MeetingWaits { draft } => write!(f, "MeetingWaits({draft})"),
            Self::MeetingOver { draft } => write!(f, "MeetingOver({draft})"),
            Self::MeetingFailed {
                draft,
                about,
                reason,
                ..
            } => write!(f, "MeetingFailed({draft}, {about:?}, {reason:?})"),
            Self::MeetingUnsure { draft, about } => write!(f, "MeetingUnsure({draft}, {about:?})"),
            Self::AlreadySent { draft, .. } => write!(f, "AlreadySent({draft})"),
            Self::DeletedElsewhere { draft, .. } => write!(f, "DeletedElsewhere({draft})"),
            Self::TooLate { draft } => write!(f, "TooLate({draft})"),
            Self::ChangedElsewhere { draft, .. } => write!(f, "ChangedElsewhere({draft})"),
            Self::OtherKept { draft, .. } => write!(f, "OtherKept({draft})"),
            Self::CopyKept { was_sent, .. } => write!(f, "CopyKept(was_sent: {was_sent})"),
            Self::EarlierGone { draft, .. } => write!(f, "EarlierGone({draft})"),
            Self::OtherNotDeleted { draft, .. } => write!(f, "OtherNotDeleted({draft})"),
            Self::HeldBack { draft, .. } => write!(f, "HeldBack({draft})"),
        }
    }
}

/// The user's signatures.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Signatures {
    /// Every one, in order.
    pub all: Vec<SignatureRow>,
    /// The ones each account starts with, for every account in order.
    pub choices: Vec<AccountSignatures>,
}

impl fmt::Debug for Signatures {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signatures({})", self.all.len())
    }
}

/// One signature.
#[derive(Clone, PartialEq, Eq)]
pub struct SignatureRow {
    /// Its number.
    pub id: SignatureId,
    /// Its name.
    pub name: String,
    /// What it says, for the editor.
    pub html: String,
    /// Whether a part of it is missing there, because it was too long to be read whole. It stays so when it is changed: what is
    /// missing does not come back.
    pub is_missing: bool,
}

/// The signatures an account starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountSignatures {
    /// The account.
    pub account: AccountId,
    /// For new mail.
    pub for_new: Option<SignatureId>,
    /// For replies and forwards.
    pub for_replies: Option<SignatureId>,
}
