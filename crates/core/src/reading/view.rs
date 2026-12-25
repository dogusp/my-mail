//! What the interface sends to and hears from the reading hub (`docs/ARCHITECTURE.md` §9.8).
//!
//! Everything a message says is untrusted; `Debug` shows none of it.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use my_mail_graph::TimeSpan;
use my_mail_model::{
    AccountId, ClaimedAddress, ConversationKey, Day, DraftId, EmailAddress, EventId, FolderId,
    FolderRole, Mailbox, MessageId, MessageSummary, OccurrenceKey, SUMMARY_RECIPIENTS,
    SafeFileName, ServerId, Subject, Timestamp,
};
use my_mail_pictures::Picture;
use my_mail_sanitize::{Link, RemoteContent, Sanitized};
use my_mail_store::{InvitationAnswer, OwnKeyId, PictureSender as AllowedSender};

use super::sender;
use crate::ParentWindow;
use crate::protection::{Marked, ProtectionView};
use crate::search::ServerMessage;

/// One showing of a message or a conversation. The interface takes a new number each time it opens
/// something, so what is said of an earlier showing is recognised and ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PaneId(pub u64);

/// What is to be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadingTarget {
    /// One message.
    Message(MessageId),
    /// A conversation, whole: whatever the list's filter leaves out of it, and the user's own
    /// answers from Sent Items too.
    Conversation(ConversationKey),
}

/// What the interface asks for. Those with a `pane` are ignored once it is over.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReadingCommand {
    /// Show `target` in place of what was open. Answered with [`ReadingEvent::Shown`], or
    /// [`ReadingEvent::Gone`]; then with the bodies of the messages that are open.
    Open {
        /// The new showing.
        pane: PaneId,
        /// What to show.
        target: ReadingTarget,
    },
    /// Nothing is shown any more.
    Close {
        /// The showing that ends.
        pane: PaneId,
    },
    /// Show `target` in a window of its own, beside the pane and other windows. Answered as
    /// [`Open`](Self::Open) is.
    OpenWindow {
        /// The new showing.
        pane: PaneId,
        /// What to show.
        target: ReadingTarget,
    },
    /// A window was closed.
    CloseWindow {
        /// The showing that ends.
        pane: PaneId,
    },
    /// Read a message that is a file (`.eml`) and in none of the accounts. Answered with [`ReadingEvent::FromFile`] or
    /// [`ReadingEvent::NoMessage`]. It is there until its window is closed.
    TakeFile {
        /// The file.
        path: PathBuf,
        /// The system's token for its window; comes back with the answer.
        activation: Option<String>,
    },
    /// Unfold up to 100 messages of a long conversation, the newest of those that
    /// [`Folded`] stands for; answered with [`ReadingEvent::Shown`].
    ShowMore {
        /// The showing.
        pane: PaneId,
        /// [`Folded::position`].
        position: usize,
    },
    /// Folds or unfolds a message of a conversation; an unfolded one gets its body.
    SetOpen {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
        /// Whether it is unfolded.
        open: bool,
    },
    /// Ask for the body again.
    TryAgain {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
    },
    /// The messages the user is likely to open next, the likeliest first (the rows after the open
    /// one): the first [`MAX_AHEAD`](super::MAX_AHEAD) are fetched while nothing else is waited for.
    /// Replaces the ones before.
    FetchAhead {
        /// The messages.
        messages: Vec<MessageId>,
    },
    /// Load the remote pictures of the message in this showing ("Show once").
    ShowPictures {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
    },
    /// Always load the pictures of the message's sender, in its account ("Always for …"). Where the
    /// sender cannot be trusted to be who it says ([`ReadMessage::can_always_show_pictures`]) they load
    /// this once only.
    AlwaysShowPictures {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
    },
    /// "Try this key", where a message doesn't say which of one's keys it is for. The key is tried once and not another by itself.
    TryKey {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
        /// The part it is for, as [`ProtectedFrame::part`](crate::protection::ProtectedFrame::part) has it; empty for the message itself.
        part: String,
        /// One of the choices.
        key: OwnKeyId,
    },
    /// "Open it": an encrypted text that somebody wrote into the message.
    OpenPart {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
        /// [`ProtectedFrame::part`](crate::protection::ProtectedFrame::part).
        part: String,
    },
    /// "Look it up": ask the authority of the signature's certificate whether it was withdrawn. It is asked for nothing else.
    LookUp {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
    },
    /// No longer load the pictures of `sender` by themselves ("Block pictures from …").
    BlockPictures {
        /// The account.
        account: AccountId,
        /// The sender's address.
        sender: ClaimedAddress,
    },
    /// Open a link of the message in the browser. When its words name another place, or it is not a
    /// link of the message as it was given to the interface, [`ReadingEvent::LinkQuestion`] comes
    /// instead, unless `confirmed`.
    OpenLink {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
        /// The link's address.
        url: String,
        /// The user saw the question and said yes.
        confirmed: bool,
        /// The window it is opened for.
        window: ParentWindow,
    },
    /// Download an attachment and open it with the user's application for it. A program is
    /// refused.
    OpenAttachment {
        /// The attachment.
        file: FileId,
        /// The window it is opened for.
        window: ParentWindow,
    },
    /// Save an attachment as `to`, which the user chose in the portal's file chooser; what is there is
    /// replaced once the whole file has arrived.
    SaveAttachment {
        /// The attachment.
        file: FileId,
        /// The file to write.
        to: PathBuf,
    },
    /// Save every file of the message in `folder`, which the user chose. Nothing there is replaced:
    /// a name that is taken gets a number.
    SaveAllAttachments {
        /// The message.
        message: MessageId,
        /// The folder.
        folder: PathBuf,
    },
    /// Save a message as `to` (".eml"), which the user chose in the portal's file chooser; what is
    /// there is replaced once the whole message has arrived. Answered with
    /// [`ReadingEvent::MessageSaved`].
    SaveMessage {
        /// The message.
        message: MessageId,
        /// The file to write.
        to: PathBuf,
    },
    /// Fetch messages as files that can be dragged out of my-mail. Answered with [`ReadingEvent::DragOut`], unless other ones
    /// are asked for before, or [`EndDragOut`](Self::EndDragOut) comes.
    DragOut {
        /// The interface's number for the request, repeated in the answer.
        request: u64,
        /// The messages.
        messages: Vec<MessageId>,
    },
    /// The messages were let go.
    EndDragOut {
        /// Whether another program was given the files: it may still read them, so they stay for a day.
        taken: bool,
    },
    /// Read a message as it is on the wire. Answered with [`ReadingEvent::Source`], unless another
    /// one is asked for before, or [`CloseSource`](Self::CloseSource) comes.
    QuerySource {
        /// Comes back with the answer.
        request: u64,
        /// The message.
        message: MessageId,
    },
    /// Nobody waits for a source any more.
    CloseSource,
    /// Stop a download.
    CancelAttachment {
        /// The attachment.
        file: FileId,
    },
    /// Answer the message's invitation. It is sent after [`ANSWER_DELAY`](super::ANSWER_DELAY), until
    /// when [`UndoAnswer`](Self::UndoAnswer) takes it back for certain.
    AnswerInvitation {
        /// The message.
        message: MessageId,
        /// The answer.
        answer: InvitationAnswer,
        /// Another time, from and to; not with an acceptance, and only while
        /// [`can_propose`](Invitation::can_propose). Where it cannot be proposed nothing is sent.
        propose: Option<(Timestamp, Timestamp)>,
        /// A few words to the organiser; may be empty.
        comment: String,
    },
    /// The same, after the user said that the mail with it may go readable ([`ReadingEvent::AnswerAsks`]). It is asked again when it is
    /// somebody else by now.
    AnswerReadably {
        /// The message.
        message: MessageId,
        /// The answer.
        answer: InvitationAnswer,
        /// Another time, from and to.
        propose: Option<(Timestamp, Timestamp)>,
        /// A few words to the organiser; may be empty.
        comment: String,
        /// Whom the user was asked about.
        agreed: Marked,
    },
    /// Take the answer back.
    UndoAnswer {
        /// The message.
        message: MessageId,
    },
    /// Take a cancelled meeting out of the calendar.
    RemoveFromCalendar {
        /// The message.
        message: MessageId,
    },
    /// Do what the card's own button says ([`InvitationCalendar::offer`]): bring the calendar up to date, add the meeting, or write a
    /// guest's answer beside their name. [`UndoAnswer`](Self::UndoAnswer) takes it back while it waits.
    TakeIntoCalendar {
        /// The message.
        message: MessageId,
    },
    /// Try once more to write the user's answer into the calendar ([`CalendarTrouble::NotTaken`]). No second mail goes out.
    TryCalendarAgain {
        /// The message.
        message: MessageId,
    },
    /// What the user's calendar has between two moments, for choosing another time. Answered with
    /// [`ReadingEvent::Calendar`].
    QueryCalendar {
        /// Comes back with the answer.
        request: u64,
        /// The message with the invitation, whose own meeting is left out.
        message: MessageId,
        /// From when.
        from: Timestamp,
        /// Until when.
        until: Timestamp,
    },
    /// Report whose pictures always load; answered with [`ReadingEvent::AllowedSenders`], now and
    /// whenever it changes.
    QueryAllowedSenders,
    /// No longer load the pictures of `address` by themselves, in any account.
    BlockSender {
        /// The sender's address.
        address: ClaimedAddress,
    },
    /// Take that back.
    UndoBlockSender {
        /// The sender's address.
        address: ClaimedAddress,
    },
}

impl ReadingCommand {
    const fn kind(&self) -> &'static str {
        match self {
            Self::Open { .. } => "Open",
            Self::Close { .. } => "Close",
            Self::OpenWindow { .. } => "OpenWindow",
            Self::CloseWindow { .. } => "CloseWindow",
            Self::TakeFile { .. } => "TakeFile",
            Self::ShowMore { .. } => "ShowMore",
            Self::SetOpen { .. } => "SetOpen",
            Self::TryAgain { .. } => "TryAgain",
            Self::FetchAhead { .. } => "FetchAhead",
            Self::ShowPictures { .. } => "ShowPictures",
            Self::AlwaysShowPictures { .. } => "AlwaysShowPictures",
            Self::TryKey { .. } => "TryKey",
            Self::OpenPart { .. } => "OpenPart",
            Self::LookUp { .. } => "LookUp",
            Self::BlockPictures { .. } => "BlockPictures",
            Self::OpenLink { .. } => "OpenLink",
            Self::OpenAttachment { .. } => "OpenAttachment",
            Self::SaveAttachment { .. } => "SaveAttachment",
            Self::SaveAllAttachments { .. } => "SaveAllAttachments",
            Self::SaveMessage { .. } => "SaveMessage",
            Self::DragOut { .. } => "DragOut",
            Self::EndDragOut { .. } => "EndDragOut",
            Self::QuerySource { .. } => "QuerySource",
            Self::CloseSource => "CloseSource",
            Self::CancelAttachment { .. } => "CancelAttachment",
            Self::AnswerInvitation { .. } => "AnswerInvitation",
            Self::AnswerReadably { .. } => "AnswerReadably",
            Self::UndoAnswer { .. } => "UndoAnswer",
            Self::RemoveFromCalendar { .. } => "RemoveFromCalendar",
            Self::TakeIntoCalendar { .. } => "TakeIntoCalendar",
            Self::TryCalendarAgain { .. } => "TryCalendarAgain",
            Self::QueryCalendar { .. } => "QueryCalendar",
            Self::QueryAllowedSenders => "QueryAllowedSenders",
            Self::BlockSender { .. } => "BlockSender",
            Self::UndoBlockSender { .. } => "UndoBlockSender",
        }
    }
}

impl fmt::Debug for ReadingCommand {
    /// The command's name alone: links, paths and comments are the user's.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind())
    }
}

/// A message as it is on the wire.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageSource {
    /// Its first [`MAX_SOURCE_BYTES`](super::MAX_SOURCE_BYTES), as plain text: whatever could not be
    /// seen in it is U+FFFD.
    pub text: String,
    /// Whether that is all of it.
    pub whole: bool,
}

impl fmt::Debug for MessageSource {
    /// Without the text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageSource")
            .field("whole", &self.whole)
            .finish_non_exhaustive()
    }
}

/// An attachment of a message.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId {
    /// The message.
    pub message: MessageId,
    /// The server's id of the attachment.
    pub attachment: ServerId,
}

/// What the reading hub tells.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReadingEvent {
    /// The messages shown, first and whenever one came, went or changed (read, flagged, moved).
    Shown(Shown),
    /// What was opened does not exist (any more): it was moved or deleted elsewhere.
    Gone {
        /// The showing.
        pane: PaneId,
    },
    /// What of a message is signed or encrypted, before the body it is about, and again when that changes: when a key was compared, for one.
    /// Of a message in which nothing is, nothing is told.
    Protection {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
        /// What is said of it.
        protection: Box<ProtectionView>,
    },
    /// A message's body, or why there is none.
    Body {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
        /// The body.
        body: BodyState,
    },
    /// A message's attachments, once they are known, and again when that changes.
    Attachments {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
        /// The attachments.
        attachments: Attachments,
    },
    /// How a download goes, also after its message is no longer shown.
    File {
        /// The attachment.
        file: FileId,
        /// How it goes.
        state: FileState,
    },
    /// Nothing of a message could be saved with "Save all": its files are not known.
    SaveAllFailed {
        /// The message.
        message: MessageId,
        /// Why.
        problem: FileProblem,
    },
    /// A message was saved, or why not.
    MessageSaved {
        /// The message.
        message: MessageId,
        /// Where it is.
        result: Result<PathBuf, FileProblem>,
    },
    /// The files of messages that are dragged, one for each and all of them, or why not.
    DragOut {
        /// The request's number.
        request: u64,
        /// Where they are.
        result: Result<Vec<PathBuf>, FileProblem>,
    },
    /// A message as it is on the wire.
    Source {
        /// The request's number.
        request: u64,
        /// Its source.
        result: Result<MessageSource, Problem>,
    },
    /// The invitation in a message, first as it was kept and then as the calendar has it.
    Invitation {
        /// The message.
        message: MessageId,
        /// The invitation.
        invitation: Box<Invitation>,
    },
    /// A message has several different invitations, which have no card. They are among its files.
    SeveralInvitations {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
        /// How many.
        count: usize,
    },
    /// An answer reached the server.
    AnswerSent {
        /// The message with the invitation.
        message: MessageId,
        /// The answer.
        answer: InvitationAnswer,
    },
    /// An answer by mail did not go, and nothing was stored: the user always encrypts to `marked`, and mails about meetings can't be
    /// encrypted. With [`ReadingCommand::AnswerReadably`] it goes all the same.
    AnswerAsks {
        /// The message with the invitation.
        message: MessageId,
        /// The answer the user gave.
        answer: InvitationAnswer,
        /// The other time in it.
        propose: Option<(Timestamp, Timestamp)>,
        /// The words in it.
        comment: String,
        /// Who would get it.
        marked: Marked,
    },
    /// A meeting could not be taken out of the calendar.
    RemoveFromCalendarFailed {
        /// The message.
        message: MessageId,
        /// Why.
        problem: Problem,
    },
    /// What the calendar has.
    Calendar {
        /// The request's number.
        request: u64,
        /// What takes the user's time, the earliest first.
        busy: Result<Vec<BusyTime>, Problem>,
    },
    /// Ask before opening a link: its words name another place, or it is none of the message's.
    LinkQuestion {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
        /// Where it goes, in ASCII: a host with other letters is in its `xn--` form.
        url: String,
        /// The place its words name, or those of another link to the same host when this one is none
        /// of the message's.
        claims: Option<String>,
    },
    /// The browser could not be opened.
    LinkFailed {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
        /// The link, so that it can be copied.
        url: String,
    },
    /// An unread message was in sight as long as [`Settings::mark_read`](crate::Settings::mark_read)
    /// asks for: mark it as read. At most once for a message in a showing.
    Seen {
        /// The showing.
        pane: PaneId,
        /// The message.
        message: MessageId,
    },
    /// The message in a file can be shown: open a window for it ([`ReadingCommand::OpenWindow`]), or bring the one it has
    /// to the front.
    FromFile {
        /// Its number, as long as its window is open ([`is_from_file`](super::is_from_file)).
        message: MessageId,
        /// The file.
        path: PathBuf,
        /// Its name.
        name: SafeFileName,
        /// The system's token for the window.
        activation: Option<String>,
    },
    /// The file is no message, or can't be read.
    NoMessage {
        /// The file.
        path: PathBuf,
        /// The system's token for the window that says so.
        activation: Option<String>,
    },
    /// Whose pictures always load, the newest first.
    AllowedSenders(Vec<AllowedSender>),
}

impl ReadingEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Shown(_) => "Reading.Shown",
            Self::Gone { .. } => "Reading.Gone",
            Self::Protection { .. } => "Reading.Protection",
            Self::Body { .. } => "Reading.Body",
            Self::Attachments { .. } => "Reading.Attachments",
            Self::File { .. } => "Reading.File",
            Self::SaveAllFailed { .. } => "Reading.SaveAllFailed",
            Self::MessageSaved { .. } => "Reading.MessageSaved",
            Self::DragOut { .. } => "Reading.DragOut",
            Self::Source { .. } => "Reading.Source",
            Self::Invitation { .. } => "Reading.Invitation",
            Self::SeveralInvitations { .. } => "Reading.SeveralInvitations",
            Self::AnswerSent { .. } => "Reading.AnswerSent",
            Self::AnswerAsks { .. } => "Reading.AnswerAsks",
            Self::RemoveFromCalendarFailed { .. } => "Reading.RemoveFromCalendarFailed",
            Self::Calendar { .. } => "Reading.Calendar",
            Self::LinkQuestion { .. } => "Reading.LinkQuestion",
            Self::LinkFailed { .. } => "Reading.LinkFailed",
            Self::Seen { .. } => "Reading.Seen",
            Self::FromFile { .. } => "Reading.FromFile",
            Self::NoMessage { .. } => "Reading.NoMessage",
            Self::AllowedSenders(_) => "Reading.AllowedSenders",
        }
    }
}

impl fmt::Debug for ReadingEvent {
    /// The state's own `Debug` where it matters, and never a word of a message.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct(self.kind());
        match self {
            Self::Shown(shown) => debug.field("messages", &shown.messages.len()),
            Self::Body { message, body, .. } => debug.field("message", message).field("body", body),
            Self::Attachments { attachments, .. } => debug.field("attachments", attachments),
            Self::File { state, .. } => debug.field("state", state),
            Self::Invitation { invitation, .. } => debug.field("invitation", invitation),
            Self::SaveAllFailed { problem, .. } => debug.field("problem", problem),
            Self::RemoveFromCalendarFailed { problem, .. } => debug.field("problem", problem),
            _ => &mut debug,
        };
        debug.finish_non_exhaustive()
    }
}

/// The messages shown, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// The showing.
    pub pane: PaneId,
    /// The messages in view.
    pub messages: Vec<ReadMessage>,
    /// The lines that stand for messages that are not, from top to bottom; usually none or one.
    pub folded: Vec<Folded>,
    /// How many messages there are in all.
    pub total: u32,
    /// How many of them are not read.
    pub unread: u32,
    /// Who wrote them besides the user, the latest first: up to three.
    pub people: Vec<Mailbox>,
    /// How many more people there are.
    pub more_people: u32,
}

/// A line in a long conversation that stands for messages out of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Folded {
    /// The row of [`Shown::messages`] it stands before.
    pub position: usize,
    /// How many messages it stands for; at least one.
    pub count: u32,
    /// When the oldest of them came.
    pub from: Timestamp,
    /// When the newest of them came.
    pub until: Timestamp,
    /// How many of them are not on this computer.
    pub not_here: u32,
}

/// A message being read, without its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadMessage {
    /// The message as the list shows it.
    pub message: MessageSummary,
    /// Its To recipients.
    pub to: Vec<Mailbox>,
    /// Its Cc recipients.
    pub cc: Vec<Mailbox>,
    /// The role of the folder it is in.
    pub folder_role: FolderRole,
    /// Whether it is unfolded.
    pub open: bool,
    /// The account's own addresses in comparison form ([`ClaimedAddress::key`]): "to you".
    pub own: Vec<String>,
    /// The address the sender's name contains, when it is not the sender's.
    pub name_claims: Option<String>,
    /// Whether the pictures of its sender always load.
    pub pictures_allowed: bool,
    /// Whether "Always for …" can be offered: the sender is somebody in particular, and nothing
    /// about the message says that it may be somebody else.
    pub can_always_show_pictures: bool,
}

impl ReadMessage {
    /// A message that only the server has, as its search told it: what is shown while it is fetched, and when that
    /// fails. my-mail has no id for it yet, so it stands under the highest number there is, which no message
    /// gets: nothing can be done with it by that. `own_address` is its account's.
    #[must_use]
    pub fn on_server(found: &ServerMessage, own_address: &str) -> Option<Self> {
        let message = &found.message;
        let role = found.folder.as_ref().map(|(_, role)| *role);
        Some(Self {
            message: MessageSummary {
                id: MessageId::from_raw(i64::MAX)?,
                account: found.account,
                folder: FolderId::from_raw(i64::MAX)?,
                server_id: message.server_id.clone(),
                conversation: message.conversation.clone(),
                from: message.from.clone(),
                sender: message.sender.clone(),
                to: message
                    .to
                    .iter()
                    .take(SUMMARY_RECIPIENTS)
                    .cloned()
                    .collect(),
                to_count: u32::try_from(message.to.len()).unwrap_or(u32::MAX),
                subject: message.subject.clone(),
                preview: message.preview.clone(),
                received_at: message.received_at,
                sent_at: message.sent_at,
                read: message.read,
                draft: message.draft,
                flag: message.flag,
                flag_dates: message.flag_dates,
                categories: message.categories.clone(),
                importance: message.importance,
                has_attachments: message.has_attachments,
                meeting: message.meeting,
                classification: message.classification,
                size: message.size,
                snoozed_until: None,
                woken_at: None,
                protection: None,
                hides_subject: false,
            },
            to: message.to.clone(),
            cc: message.cc.clone(),
            folder_role: role.unwrap_or(FolderRole::Regular),
            open: true,
            own: vec![ClaimedAddress::new(own_address).key()],
            name_claims: message.from.as_ref().and_then(sender::name_claims),
            pictures_allowed: false,
            can_always_show_pictures: false,
        })
    }
}

/// A message's body, or what is there instead.
#[derive(Clone, PartialEq, Eq)]
pub enum BodyState {
    /// It is being fetched.
    Loading,
    /// A sanitised page.
    Html(HtmlBody),
    /// Plain text.
    Text(TextBody),
    /// It is not on this computer and there is no connection. It loads by itself when there is.
    Offline,
    /// It could not be loaded.
    Error(Problem),
    /// The message was moved or deleted elsewhere.
    Gone,
    /// It is encrypted and stays closed. Why, [`ReadingEvent::Protection`] says.
    Closed,
}

impl fmt::Debug for BodyState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Loading => f.write_str("Loading"),
            Self::Html(html) => html.fmt(f),
            Self::Text(text) => text.fmt(f),
            Self::Offline => f.write_str("Offline"),
            Self::Error(problem) => f.debug_tuple("Error").field(problem).finish(),
            Self::Gone => f.write_str("Gone"),
            Self::Closed => f.write_str("Closed"),
        }
    }
}

/// An HTML body, safe to show.
#[derive(Clone, PartialEq, Eq)]
pub struct HtmlBody {
    /// The message. Its report has the links and whether it sets colours of its own.
    pub message: Arc<Sanitized>,
    /// What it was sanitised with: whether its remote pictures may load.
    pub remote: RemoteContent,
    /// The pictures inside it by their Content-ID, checked. They are this message's only.
    pub parts: Arc<HashMap<String, Picture>>,
    /// What there is to say about remote pictures.
    pub pictures: RemotePictures,
    /// There was no room for all of the pictures inside it: the others are among its files.
    pub parts_left_out: bool,
}

impl fmt::Debug for HtmlBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Html")
            .field("pictures", &self.pictures)
            .field("parts", &self.parts.len())
            .field("parts_left_out", &self.parts_left_out)
            .finish_non_exhaustive()
    }
}

/// The remote pictures of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemotePictures {
    /// It has none worth a word. (Tracking pixels never load, whatever is allowed.)
    None,
    /// It has some, and they were not loaded.
    Blocked,
    /// They may load.
    Allowed,
    /// It has some, and they never load: an address can carry the text of an encrypted message away.
    Never,
}

/// A plain-text body.
#[derive(Clone, PartialEq, Eq)]
pub struct TextBody {
    /// The text, without the marks (`>`) of its quotes.
    pub text: String,
    /// The quoted parts, whole lines, in order.
    pub quotes: Vec<Quote>,
    /// The links, in order, at most [`MAX_LINKS`](super::plain::MAX_LINKS).
    pub links: Vec<TextLink>,
}

impl fmt::Debug for TextBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Text")
            .field("quotes", &self.quotes.len())
            .field("links", &self.links.len())
            .finish_non_exhaustive()
    }
}

/// Quoted lines of a plain text. Positions are in UTF-16 units, as the interface counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quote {
    /// Where it starts.
    pub start: usize,
    /// How long it is, without the last line's end.
    pub length: usize,
    /// 1 for a quote, 2 for one inside it, up to 5.
    pub depth: u8,
}

/// A link in a plain text. Positions are in UTF-16 units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLink {
    /// Where it starts.
    pub start: usize,
    /// How long it is.
    pub length: usize,
    /// Where it goes.
    pub link: Link,
}

/// The files that came with a message.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Attachments {
    /// The files, without the pictures shown inside the body.
    pub files: Vec<AttachedFile>,
    /// Why they are not known, when the message has some.
    pub problem: Option<Problem>,
}

/// A file that came with a message. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct AttachedFile {
    /// Which it is.
    pub id: FileId,
    /// Its name to show and to save it under.
    pub name: SafeFileName,
    /// About how many bytes it has.
    pub size: u64,
    /// What can be done with it.
    pub kind: FileKind,
    /// It came encrypted, and is written to the disk readable only when it is saved or opened.
    pub is_encrypted: bool,
    /// Of a [`FileKind::CloudLink`] where it leads: the host of the address that is opened, as the internet writes it (`xn--…` where it is
    /// not ASCII), so that no letter looks like another. The name of the file is a stranger's and says nothing of that.
    pub link_host: Option<String>,
}

impl fmt::Debug for AttachedFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttachedFile")
            .field("id", &self.id)
            .field("size", &self.size)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// What can be done with an attached file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// It can be opened and saved.
    File,
    /// A program: it can be saved, and is never opened.
    Program,
    /// A link to a file in the cloud: "open" shows the message in the browser, where the link is.
    /// There is nothing to save.
    CloudLink,
}

/// How a download goes.
#[derive(Clone, PartialEq, Eq)]
pub enum FileState {
    /// It is on its way.
    Downloading {
        /// The bytes that arrived.
        received: u64,
        /// About how many there are.
        total: u64,
    },
    /// It was opened.
    Opened,
    /// It was saved here.
    Saved(PathBuf),
    /// It was stopped.
    Cancelled,
    /// It failed.
    Failed(FileProblem),
}

impl fmt::Debug for FileState {
    /// Without the path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Downloading { received, total } => write!(f, "Downloading({received}/{total})"),
            Self::Opened => f.write_str("Opened"),
            Self::Saved(_) => f.write_str("Saved"),
            Self::Cancelled => f.write_str("Cancelled"),
            Self::Failed(problem) => f.debug_tuple("Failed").field(problem).finish(),
        }
    }
}

/// Why a file was not opened or saved.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileProblem {
    /// It could not be fetched.
    Fetch(Problem),
    /// The disk is full.
    DiskFull,
    /// It may not be written there.
    NotAllowed,
    /// The folder does not exist (any more).
    NoFolder,
    /// It could not be written for another reason; technical words.
    Write(String),
    /// It is much larger than the message said.
    TooLarge,
    /// It is a program: my-mail does not open programs.
    Program,
    /// It is a link: there is nothing to save.
    NothingToSave,
    /// No application opened it.
    NoApplication,
}

/// Why something could not be had from the server or from this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The reason.
    pub reason: ProblemReason,
    /// Technical words for "Details", without an address, a subject or a token.
    pub details: String,
}

/// The reasons the interface has words for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProblemReason {
    /// There is no connection.
    Offline,
    /// The account has to be signed in again.
    SignInAgain,
    /// The keyring with the sign-in is locked.
    KeyringLocked,
    /// Microsoft asks to wait.
    Busy,
    /// Microsoft did not answer as expected. Trying again usually helps.
    NoAnswer,
    /// It is not there (any more).
    NotFound,
    /// The organisation or the mailbox does not allow it.
    NotAllowed,
    /// The sign-in did not include the permission for it.
    PermissionMissing,
    /// The interface my-mail uses is switched off in the user's own project at the provider.
    ApiDisabled,
    /// The server's name leads into the network the computer is in. It is tried again as when offline.
    PrivateServer,
    /// No secure connection could be made. Nothing was sent.
    NotSecure,
    /// The organiser takes no other time for the meeting.
    NoProposals,
    /// The time that was proposed is over before it could be sent.
    ProposalPassed,
    /// The mailbox cannot be reached.
    MailboxUnavailable,
    /// The mail kept on this computer could not be read.
    Storage,
    /// Another program encrypted this draft, so it can't be written on here.
    EncryptedElsewhere,
    /// Anything else.
    Unexpected,
}

/// An invitation as the card shows it. `Debug` shows no words of it.
#[derive(Clone, PartialEq, Eq)]
pub struct Invitation {
    /// What it is now.
    pub state: InvitationState,
    /// The meeting's title.
    pub title: String,
    /// When it is, if that could be read.
    pub time: Option<InvitationTime>,
    /// Whether it is a series; the time is its first meeting's.
    pub repeats: bool,
    /// Where it is; may be empty.
    pub location: String,
    /// Whether an answer can be given now.
    pub can_answer: bool,
    /// Whether another time can be proposed now: the organiser takes proposals, the meeting is a single
    /// one with times, and the account is of work or school.
    pub can_propose: bool,
    /// The answer given, or on its way; with [`InvitationState::Proposal`] the sender's.
    pub answer: Option<InvitationAnswer>,
    /// The time the user proposed with it, from and to.
    pub proposed: Option<(Timestamp, Timestamp)>,
    /// The time the calendar has where `time` is another: with [`InvitationState::Proposal`] the one proposed, otherwise that of a
    /// change by mail that isn't in the calendar yet.
    pub instead_of: Option<InvitationTime>,
    /// How the answer on its way does.
    pub progress: AnswerProgress,
    /// What the calendar has at that time.
    pub availability: Availability,
    /// What the card says besides, in this order; only of an invitation that my-mail judged itself.
    pub notes: Vec<InvitationNote>,
    /// The answer goes to the organiser as a mail; `None` where the server tells them.
    pub by_mail: Option<AnswerByMail>,
    /// What is said of the user's calendar and can be done there; only of an invitation that my-mail judged itself.
    pub calendar: Option<InvitationCalendar>,
}

/// What the card of an invitation that my-mail judged itself says of the user's calendar.
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InvitationCalendar {
    /// Nobody can say yet whether the meeting is there. It is asked again by itself, and the buttons come then.
    pub is_looking: bool,
    /// The meeting there, or another one of the same number ([`InvitationNote::OtherMeetingThere`]).
    pub event: Option<EventThere>,
    /// What a button of its own does with [`ReadingCommand::TakeIntoCalendar`], or with [`ReadingCommand::RemoveFromCalendar`].
    pub offer: Option<CalendarOffer>,
    /// How that does, once it was pressed.
    pub progress: CalendarProgress,
    /// The user's press or answer is held, and [`ReadingCommand::UndoAnswer`] takes it back.
    pub can_undo: bool,
    /// It was pressed in this showing, and the calendar has it.
    pub is_up_to_date: bool,
    /// The user's answer, which holds although something else about the meeting changed.
    pub stays: Option<InvitationAnswer>,
    /// An answer is written into the calendar, and the mail with it goes out after that.
    pub takes_answer: bool,
    /// Something went wrong with the user's answer.
    pub trouble: Option<CalendarTrouble>,
    /// With [`InvitationState::Guest`]: who answered what.
    pub guest: Option<GuestAnswer>,
}

/// Where a meeting is in the user's calendar, for "Show in calendar".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventThere {
    /// Which event; of a series the whole.
    pub id: EventId,
    /// Which day of a series the mail is about; `None` for all of it.
    pub occurrence: Option<OccurrenceKey>,
    /// The day it is on there.
    pub day: Day,
}

/// What a button of a card does to the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarOffer {
    /// "Update my calendar": what the mail says is written there. Nobody gets a mail.
    Update,
    /// "Add to calendar": the organiser can't be told, so there is nothing to answer.
    Add,
    /// "Add to the guest list": what a guest answered is written beside their name.
    GuestList,
    /// "Remove from calendar", of a meeting that was cancelled.
    Remove,
}

/// How something does that a button of a card started.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum CalendarProgress {
    /// Nothing is on its way.
    #[default]
    None,
    /// It is stored and goes to the calendar's server; until then [`ReadingCommand::UndoAnswer`] takes it back.
    Waiting,
    /// The server is writing it.
    Saving,
    /// It could not be written.
    Failed(Problem),
}

/// What went wrong with an answer that was to go into the calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarTrouble {
    /// The organiser gets the answer, and the calendar didn't take it. [`ReadingCommand::TryCalendarAgain`] tries again.
    NotTaken,
    /// The same, and it can't be tried again: the server would tell the organiser a second time.
    NotTakenForGood,
    /// The meeting was changed before the answer went out, so nobody got it, and the user is asked again.
    OtherTime,
    /// The meeting was deleted from the calendar before the answer went out, so nobody got it, and the user is asked again.
    Gone,
}

/// What a guest answered to the user's own meeting. `Debug` shows no name and no words.
#[derive(Clone, PartialEq, Eq)]
pub struct GuestAnswer {
    /// The guest.
    pub person: Mailbox,
    /// Their answer.
    pub answer: InvitationAnswer,
    /// What they wrote with it; may be empty.
    pub note: String,
    /// The meeting has it already.
    pub is_on_list: bool,
}

impl fmt::Debug for GuestAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GuestAnswer")
            .field("answer", &self.answer)
            .field("is_on_list", &self.is_on_list)
            .finish_non_exhaustive()
    }
}

/// How an answer goes that my-mail sends by mail. The notices about it are [`Notice`](crate::writing::Notice)s. `Debug` shows no address.
#[derive(Clone, PartialEq, Eq)]
pub struct AnswerByMail {
    /// Whom it goes to.
    pub to: Option<Mailbox>,
    /// The address it comes from.
    pub from: Option<EmailAddress>,
    /// The mail, while it is not known to be out: [`WritingCommand::SendAgain`](crate::writing::WritingCommand::SendAgain) sends one that failed.
    pub draft: Option<DraftId>,
}

impl fmt::Debug for AnswerByMail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnswerByMail")
            .field("draft", &self.draft)
            .finish_non_exhaustive()
    }
}

/// Something the card of an invitation that came by mail says besides (DESIGN §3.1, "Invitations my-mail judges by itself").
/// `Debug` shows no address and no word of it.
///
/// `is_there`: the meeting is in the user's calendar. Without it nothing may be said about the calendar.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum InvitationNote {
    /// Nobody can tell whether the change or cancellation really came from the organiser, so the calendar has not changed:
    /// what the card says of it is only what the mail claims.
    SenderUncertain {
        /// Whoever holds the meeting.
        organiser: Option<Mailbox>,
        /// See above.
        is_there: bool,
    },
    /// What the calendar has where the mail says something else, beside [`Invitation::instead_of`]: "Room 2 instead of Room 4".
    InCalendar {
        /// Its title, when the mail has another.
        title: Option<Subject>,
        /// Its place, when the mail has another; empty when the calendar has none.
        location: Option<String>,
        /// It repeats in another way.
        repeats_otherwise: bool,
    },
    /// The mail speaks for `person`, and came from somebody else.
    FromSomebodyElse {
        /// Whoever holds the meeting; with [`InvitationState::Proposal`] the guest.
        person: Option<Mailbox>,
        /// Who the mail is from.
        from: Option<Mailbox>,
        /// It says that the meeting is cancelled.
        is_cancellation: bool,
        /// See above.
        is_there: bool,
    },
    /// Something speaks against the sender. The card has no buttons.
    SenderFailed {
        /// Who the mail speaks for, as above.
        person: Option<Mailbox>,
        /// See above.
        is_there: bool,
    },
    /// The calendar has another meeting of the same number, so this one can only be answered by mail.
    OtherMeetingThere {
        /// The title of that meeting.
        title: Subject,
        /// Who holds it.
        organiser: Option<Mailbox>,
    },
    /// The organiser left no mail address.
    OrganiserUnreachable,
    /// The user isn't on the guest list; the answer goes out as the account's address.
    NotNamed,
}

impl fmt::Debug for InvitationNote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SenderUncertain { .. } => "SenderUncertain",
            Self::InCalendar { .. } => "InCalendar",
            Self::FromSomebodyElse { .. } => "FromSomebodyElse",
            Self::SenderFailed { .. } => "SenderFailed",
            Self::OtherMeetingThere { .. } => "OtherMeetingThere",
            Self::OrganiserUnreachable => "OrganiserUnreachable",
            Self::NotNamed => "NotNamed",
        })
    }
}

impl fmt::Debug for Invitation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Invitation")
            .field("state", &self.state)
            .field("can_answer", &self.can_answer)
            .field("answer", &self.answer)
            .field("progress", &self.progress)
            .field("availability", &self.availability)
            .field("notes", &self.notes)
            .field("by_mail", &self.by_mail)
            .field("calendar", &self.calendar)
            .finish_non_exhaustive()
    }
}

/// What became of an invitation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvitationState {
    /// The meeting takes place.
    Open,
    /// The meeting was cancelled; `in_calendar` while it can be taken out of the calendar.
    Cancelled {
        /// Whether it is still there.
        in_calendar: bool,
    },
    /// A newer invitation replaced it.
    OutOfDate,
    /// It is not in the calendar: it was declined, or deleted there.
    NotInCalendar,
    /// The user's own meeting.
    Own,
    /// Somebody's answer to the user's own meeting that proposes another time.
    Proposal,
    /// Somebody's plain answer to it, which nobody can tell for certain to be theirs ([`InvitationCalendar::guest`]).
    Guest,
}

/// When a meeting is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvitationTime {
    /// From one moment to another.
    Timed {
        /// Its start.
        start: Timestamp,
        /// Its end.
        end: Timestamp,
    },
    /// On whole days, the same dates everywhere.
    AllDay {
        /// The first day.
        first: Day,
        /// The last day.
        last: Day,
    },
}

/// How an answer on its way does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerProgress {
    /// There is none on its way.
    None,
    /// It is sent at this moment, or once there is a connection; until then Undo is certain.
    Waiting {
        /// The moment.
        until: Timestamp,
        /// It would be out by now, and waits for the connection or for Microsoft.
        delayed: bool,
    },
    /// It is being sent, or my-mail is finding out whether it was: too late for Undo.
    Sending,
    /// It is not known whether it arrived, and asking the calendar did not tell. The user can
    /// answer again.
    Unknown,
    /// It was not given.
    Failed(Problem),
}

/// What the calendar has at the time of a meeting. `Debug` shows no title.
#[derive(Clone, PartialEq, Eq)]
pub enum Availability {
    /// Not known: offline, or not asked for.
    Unknown,
    /// Nothing: "You are free then".
    Free,
    /// This, what is certain first.
    Conflicts(Vec<BusyTime>),
}

impl Availability {
    /// Whether the user is free from `start` to `end`, going by what the calendar has around it
    /// ([`ReadingEvent::Calendar`]).
    #[must_use]
    pub fn among(busy: &[BusyTime], start: Timestamp, end: Timestamp) -> Self {
        let Some(span) = TimeSpan::new(start, end) else {
            return Self::Unknown;
        };
        let taken = |busy: &&BusyTime| {
            TimeSpan::new(busy.start, busy.end).is_some_and(|taken| taken.overlaps(span))
        };
        let mut with: Vec<BusyTime> = busy.iter().filter(taken).cloned().collect();
        with.sort_by_key(|busy| (busy.tentative, busy.start));
        if with.is_empty() {
            Self::Free
        } else {
            Self::Conflicts(with)
        }
    }
}

impl fmt::Debug for Availability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown => f.write_str("Unknown"),
            Self::Free => f.write_str("Free"),
            Self::Conflicts(with) => write!(f, "Conflicts({})", with.len()),
        }
    }
}

/// Something in the calendar.
#[derive(Clone, PartialEq, Eq)]
pub struct BusyTime {
    /// Its title.
    pub title: String,
    /// From when, where the user is.
    pub start: Timestamp,
    /// Until when.
    pub end: Timestamp,
    /// Whether it lasts whole days.
    pub all_day: bool,
    /// Whether it is not certain.
    pub tentative: bool,
}

impl fmt::Debug for BusyTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BusyTime")
            .field("all_day", &self.all_day)
            .field("tentative", &self.tentative)
            .finish_non_exhaustive()
    }
}
