//! What the `Reading` model shows: the message or the conversation the list has selected
//! (ARCHITECTURE §9.5, §9.8). Plain Rust, tested without Qt.
//!
//! **Showings.** Each thing to be read is asked for with a [`PaneId`] of its own. What is on screen
//! stays until the core answers, then the new rows take its place in one step; what comes for an
//! earlier showing is dropped. While the arrow keys run through the list the core gets the
//! openings, and only the last one is ever answered with a body.
//!
//! **What the core does not say** is remembered here, for as long as something of it is on its way:
//! how downloads go (their events name no showing), what the user asked to do with a file (to try
//! it again), what a path is being chosen for, and which invitations were answered.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;

use my_mail_core::calendar::Key;
use my_mail_core::keys::{KeysCommand, KeysDone, KeysEvent, KeysTask};
use my_mail_core::protection::{FrameState, Marked, ProtectionNotice, ProtectionView};
use my_mail_core::writing::WritingCommand;
use my_mail_core::{
    AccountId, ActionCommand, Activity, AnswerProgress, AttachedFile, Attachments, BodyState,
    Chosen, Command, Day, FileChoice, FileId, FileKind, FileState, FlagStatus, Folded, FolderRole,
    HtmlBody, Invitation, InvitationAnswer, InvitationState, InvitationTime, KeyringState,
    MailAction, MailCommand, Mailbox, MessageId, PaneId, ParentWindow, ReadMessage, ReadingCommand,
    ReadingEvent, ReadingTarget, RemotePictures, Shown, Timestamp, TypedPassword,
};
use my_mail_sanitize::ReadAloud;

use super::calendar_change_text::would_be_readable;
use super::invitation_text;
use super::keys_text::{self, trouble};
use super::list_rows::common;
use super::mail_data::{MailData, SERVER};
use super::mail_page::{Missing, Page, PublishedPage, SharedRoom, publish};
use super::meeting_proposal_view::{About, Proposal};
use super::message_text::{first_name, subject_outside};
use super::people_keys_view::KeyHelp;
use super::protection_text::{Act, Around, NoticeFace, Protected, protected, signed_key};
use super::reading_aloud::{self, ReadingAloud, Wanted};
use super::reading_text as words;
use super::when::Calendar;

/// What the list has selected, and what the user is likely to read next.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Selection {
    pub(crate) target: Option<ReadingTarget>,
    pub(crate) ahead: Vec<MessageId>,
    /// While there is no target: a message that is on its way from the server, or couldn't be had.
    pub(crate) fetching: Option<Fetching>,
}

/// A result that only the server has, as its search told it, and how it goes with fetching it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fetching {
    pub(crate) message: Box<ReadMessage>,
    /// Loading, or why it isn't there.
    pub(crate) body: BodyState,
}

/// A value in a row of one of the lists inside a message.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Cell {
    Text(String),
    Number(i32),
    Real(f64),
    Flag(bool),
}

impl From<&str> for Cell {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Cell {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

/// The rows of a list inside a message, each with a value for each of its roles.
pub(crate) type Cells = Vec<Vec<Cell>>;

pub(crate) const PEOPLE: &[&str] = &["label", "who", "address"];
pub(crate) const INVITATION: &[&str] = &[
    "title",
    "when",
    "month",
    "day",
    "weekday",
    "availability",
    "availabilityText",
    "canAnswer",
    "answer",
    "answerText",
    "canPropose",
    "cancelled",
    "canRemove",
    "differences",
    "doubt",
    "doubtText",
    "canSendAgain",
    // Those of the calendar, in the order of `invitation_text::cells`.
    "stays",
    "guest",
    "guestText",
    "calendarDone",
    "calendarFailed",
    "timeChanged",
    "offer",
    "show",
    "canTryCalendar",
    "calendarRefused",
];
pub(crate) const ATTACHMENTS: &[&str] = &["name", "note", "status", "progress"];
pub(crate) const QUOTES: &[&str] = &["start", "length", "depth"];
pub(crate) const LINKS: &[&str] = &["start", "length", "url"];

/// The lists inside a message, in the order of [`Row::parts`].
pub(crate) const PARTS: [&[&str]; 5] = [PEOPLE, INVITATION, ATTACHMENTS, QUOTES, LINKS];

/// What a row is, within its showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum RowId {
    Message(MessageId),
    /// The line in place of folded messages, by the time of the oldest: it stays while more and more
    /// of the newer ones are shown.
    More(Timestamp),
}

/// A row: a message of a showing, or the line in place of those that are folded away. The same
/// message shown again is another row.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::struct_excessive_bools)] // one flag per role
pub(crate) struct Row {
    id: (PaneId, RowId),
    /// The words of the line; empty for a message, and all else is empty for the line.
    pub(crate) more: String,
    /// The date heading above it; empty for none.
    pub(crate) heading: String,
    pub(crate) open: bool,
    pub(crate) unread: bool,
    pub(crate) sender: String,
    pub(crate) address: String,
    pub(crate) initials: String,
    pub(crate) summary: String,
    pub(crate) time: String,
    pub(crate) preview: String,
    pub(crate) spoken_name: String,
    pub(crate) name_mismatch: bool,
    pub(crate) pictures_blocked: bool,
    /// Pictures left out for lack of room, while none are blocked: "askable" when they come on demand, "full"
    /// when the message has too many itself, "files" when those are among its files. Empty for none.
    pub(crate) pictures_missing: &'static str,
    /// Empty when "Always for …" cannot be offered.
    pub(crate) pictures_from: String,
    pub(crate) body_state: &'static str,
    pub(crate) body_text: Rc<str>,
    pub(crate) page: String,
    pub(crate) paper: bool,
    /// It is wanted darkened in the dark theme.
    pub(crate) darkened: bool,
    pub(crate) error_reason: String,
    pub(crate) error_details: String,
    /// Pictures from the internet are never shown in it, and it has some.
    pub(crate) pictures_never: bool,
    /// What of it is signed or encrypted.
    pub(crate) protection: Protected,
    /// That it has several invitations, which have no card; empty otherwise.
    pub(crate) invitations_text: String,
    /// People, invitation, attachments, quotes, links.
    pub(crate) parts: [Cells; 5],
}

/// What is on screen, for the debug log and the tests that read it: nothing of what a message says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Gist {
    pub(crate) pane: u64,
    pub(crate) messages: usize,
    pub(crate) open: usize,
    /// Of the first open message.
    pub(crate) body: &'static str,
    pub(crate) pictures_blocked: bool,
    /// Of each open message: what of its pictures is missing for lack of room.
    pub(crate) pictures_missing: String,
    pub(crate) answer: String,
    /// The files' states.
    pub(crate) files: String,
    /// The signs of its marks of what is signed or encrypted, never their words: these have names.
    pub(crate) marks: String,
}

pub(crate) fn gist(rows: &[Rc<Row>]) -> Gist {
    let text = |row: Option<&Vec<Cell>>, names: &[&str], name: &str| {
        let at = names.iter().position(|one| *one == name);
        match at.and_then(|at| row?.get(at)) {
            Some(Cell::Text(text)) => text.clone(),
            _ => String::new(),
        }
    };
    let Some(row) = rows.iter().find(|row| row.open) else {
        return Gist {
            messages: rows.len(),
            ..Gist::default()
        };
    };
    let files = row.parts[2].iter();
    Gist {
        pane: row.id.0.0,
        messages: rows.len(),
        open: rows.iter().filter(|row| row.open).count(),
        body: row.body_state,
        pictures_blocked: row.pictures_blocked,
        pictures_missing: rows
            .iter()
            .filter(|row| row.open)
            .map(|row| row.pictures_missing)
            .collect::<Vec<_>>()
            .join(","),
        answer: text(row.parts[1].first(), INVITATION, "answer"),
        files: files
            .map(|file| text(Some(file), ATTACHMENTS, "status"))
            .collect::<Vec<_>>()
            .join(","),
        marks: row
            .protection
            .marks
            .iter()
            .map(|mark| mark.icon)
            .collect::<Vec<_>>()
            .join(","),
    }
}

/// One change of the rows, to be made in order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Edit {
    Remove { at: usize, count: usize },
    Insert { at: usize, rows: Vec<Rc<Row>> },
    Change { at: usize, row: Rc<Row> },
}

/// How `old` becomes `new`: rows that stay keep their place, and only those that show something else
/// change.
pub(crate) fn edits(old: &[Rc<Row>], new: &[Rc<Row>]) -> Vec<Edit> {
    let ids = |rows: &[Rc<Row>]| rows.iter().map(|row| row.id).collect::<Vec<_>>();
    let stay = common(&ids(old), &ids(new));
    let mut edits = Vec::new();
    // From the end, so that the places before stay what they were.
    let mut end = (old.len(), new.len());
    for &(from, to) in stay.iter().rev().chain([&(usize::MAX, usize::MAX)]) {
        let (after_old, after_new) = (from.wrapping_add(1), to.wrapping_add(1));
        if after_old < end.0 {
            let count = end.0 - after_old;
            edits.push(Edit::Remove {
                at: after_old,
                count,
            });
        }
        if after_new < end.1 {
            edits.push(Edit::Insert {
                at: after_old,
                rows: new[after_new..end.1].to_vec(),
            });
        }
        end = (from, to);
    }
    for (from, to) in stay {
        if old[from] != new[to] {
            edits.push(Edit::Change {
                at: to,
                row: Rc::clone(&new[to]),
            });
        }
    }
    edits
}

/// The object's properties.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) folder_text: String,
    pub(crate) count_text: String,
    pub(crate) order_text: &'static str,
    pub(crate) missing_text: String,
    pub(crate) subject: String,
    pub(crate) unread: bool,
    pub(crate) flagged: bool,
    /// It is not on this computer yet: nothing can be done with it.
    pub(crate) only_on_server: bool,
    pub(crate) allowed_senders: Vec<String>,
}

/// What a toast's button does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Offer {
    Send(Command),
    /// All of these, in this order.
    SendAll(Vec<Command>),
    Copy(String),
    /// Opens the rule editor again with what was written.
    RuleEditor,
    /// Shows this message in the outbox.
    Outbox(my_mail_core::writing::DraftId),
    /// Opens these drafts again, which were open when my-mail stopped, then.
    OpenDrafts(Vec<my_mail_core::writing::DraftId>, Timestamp),
    /// Settings → Accounts, at the page of this account.
    AccountPage(my_mail_core::AccountId),
    /// Settings → Writing has changes of signatures that could not be written down: it asks for them again.
    SaveSignatures,
    /// The form of a contact, with what was typed when it was closed.
    ContactForm(Box<super::contact_form_view::ClosedForm>),
    /// The form of this contact.
    EditContact(my_mail_core::contacts::ContactId),
    /// The page of this one.
    ShowContact(my_mail_core::contacts::ContactId),
    /// This event in the calendar, on this day.
    ShowEvent(my_mail_core::calendar::Key, my_mail_core::Day),
    /// A new mail to these people of a meeting.
    WriteTo {
        account: my_mail_core::AccountId,
        to: Vec<my_mail_core::Recipient>,
        subject: my_mail_core::Subject,
    },
    /// The window of this event.
    EventWindow(my_mail_core::calendar::Key),
    /// Goes on with this change of the calendar that stopped, with what has to be asked about it first.
    GoOnWith(Box<my_mail_core::calendar::WaitingChange>),
    /// Makes a copy of this event in the calendar for new events.
    CopyEvent {
        key: my_mail_core::calendar::Key,
        title: String,
    },
    /// The form of an event that was kept or thrown away.
    EventForm(super::event_desk::Opening),
    /// The small panel of a new event, with what was typed when it was closed.
    QuickEvent(super::quick_event::Thrown),
}

/// Something to say in the toast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) text: String,
    /// Its button: the words, and what it does.
    pub(crate) offer: Option<(&'static str, Offer)>,
    pub(crate) error: bool,
    pub(crate) undoable: bool,
}

/// One line of what is shown.
#[derive(Clone, Copy)]
enum Line<'a> {
    Message(&'a Message),
    More(Folded),
}

impl Notice {
    pub(crate) fn error(text: String) -> Self {
        Self {
            text,
            offer: None,
            error: true,
            undoable: false,
        }
    }
}

/// What the object does after a call, besides replaying the edits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    /// Something else is shown: from its top.
    Reveal,
    /// This message was read.
    Seen(Option<ReadingTarget>, MessageId),
    /// What was read is gone altogether, and nothing came in its place.
    Gone,
    Announce(String),
    Tell(Notice),
    Copy(String),
    /// Collects what these messages say, away from the interface; the answers go to
    /// [`ReadingView::collected`].
    Collect(Vec<Wanted>),
    /// The result that couldn't be fetched is asked for again.
    FetchAgain,
    /// "Bring in a key…" (DESIGN §3.41).
    BringIn,
    /// "Compare the key…", "Show the key", "Add a key from a file…" (§3.41).
    Key(KeyHelp),
    /// "Show both keys": this person, in Settings.
    ShowPerson(String),
    /// Settings → Encryption.
    KeySettings,
    /// "Find a key for…" (§3.40): the address and the name.
    FindKey(String, String),
    /// "Save as file…": the message as it came, with its subject.
    SaveMessage(MessageId, String),
    /// "Ask … to send it again": a mail to them, with this subject.
    Write(AccountId, Mailbox, String),
    /// "Show in calendar": this event, on this day.
    ShowEvent(Key, Day),
    /// An answer would go readable to people the user always encrypts to: these words say so, and
    /// [`ReadingView::settle_answer`] hears what the user says.
    AskAnswer(String),
}

/// A message on screen.
struct Message {
    read: ReadMessage,
    body: BodyState,
    page: Option<PublishedPage>,
    /// What its view was shown without when it last said so: it holds while the view is gone.
    missing: Missing,
    /// What an HTML body says to a screen reader. While another body of the same message is looked at, it
    /// is still that of the one before.
    aloud: Option<ReadAloud>,
    /// It was asked for the body that is shown now.
    aloud_asked: bool,
    attachments: Attachments,
    invitation: Option<Invitation>,
    /// How many different ones it has, when there are several: they have no card.
    invitations: usize,
    protection: ProtectionView,
    /// "Later" was pressed.
    is_put_off: bool,
    /// The keyring was to be unlocked for it, and is locked still.
    is_still_locked: bool,
}

/// The notice over a message, or in one of its parts.
fn notice_at<'a>(protected: &'a mut Protected, part: &str) -> Option<&'a mut NoticeFace> {
    if part.is_empty() {
        return protected.notice.as_mut();
    }
    let mut frames = protected.frames.iter_mut();
    frames.find(|frame| frame.part == part)?.notice.as_mut()
}

/// An answer to an invitation: with another time, and with a few words.
type Given = (InvitationAnswer, Option<(Timestamp, Timestamp)>, String);

/// An answer that waits for a yes of its own.
struct AnswerQuestion {
    message: MessageId,
    /// Of the invitation.
    title: String,
    given: Given,
    marked: Marked,
    /// What was to be said once it is held on its way into the calendar.
    to_tell: Option<String>,
}

/// The passphrase of a key was given for a message, or for one of its parts.
struct Unlocking {
    message: MessageId,
    part: String,
    /// Which answer is waited for. `None` when it came and was a no.
    task: Option<KeysTask>,
    problem: String,
}

impl Message {
    fn new(read: ReadMessage) -> Self {
        Self {
            read,
            body: BodyState::Loading,
            page: None,
            missing: Missing::Nothing,
            aloud: None,
            aloud_asked: false,
            attachments: Attachments::default(),
            invitation: None,
            invitations: 0,
            protection: ProtectionView::default(),
            is_put_off: false,
            is_still_locked: false,
        }
    }

    /// The files as they are listed: its own, then those of its protected parts.
    fn files(&self) -> impl Iterator<Item = &AttachedFile> {
        let framed = self.protection.frames.iter();
        let framed = framed.flat_map(|frame| &frame.files);
        self.attachments.files.iter().chain(framed)
    }

    /// The notices of it and of its parts, each with the part.
    fn notices(&self) -> impl Iterator<Item = (&str, &ProtectionNotice)> {
        let own = self.protection.notice.iter().map(|notice| ("", notice));
        let framed = self
            .protection
            .frames
            .iter()
            .filter_map(|frame| match &frame.state {
                FrameState::Closed(notice) => Some((frame.part.as_str(), notice)),
                FrameState::Asks | FrameState::Text(_) => None,
            });
        own.chain(framed)
    }

    fn waits_for_the_keyring(&self) -> bool {
        self.notices().any(|(_, notice)| {
            matches!(
                notice,
                ProtectionNotice::KeyringLocked | ProtectionNotice::KeyringMissing
            )
        })
    }

    fn id(&self) -> MessageId {
        self.read.message.id
    }

    /// Takes a body; an HTML one becomes a page for the view, with its pictures in `room`.
    fn set_body(&mut self, body: BodyState, room: &SharedRoom) {
        if body == self.body {
            return;
        }
        self.page = match &body {
            BodyState::Html(html) => Some(publish(Page::new(
                html.message.clone(),
                html.remote,
                html.parts.clone(),
                room,
            ))),
            _ => None,
        };
        self.missing = Missing::Nothing;
        if !matches!(body, BodyState::Html(_)) {
            self.aloud = None;
        }
        self.aloud_asked = false;
        self.body = body;
    }

    /// What an HTML body says to a screen reader.
    fn aloud(&self) -> reading_aloud::Body<'_> {
        match (&self.body, &self.aloud) {
            (BodyState::Html(_), Some(aloud)) => reading_aloud::Body::Here(aloud),
            (BodyState::Html(_), None) => reading_aloud::Body::Coming,
            _ => reading_aloud::Body::None,
        }
    }
}

/// What the user wanted of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Asked {
    Open,
    Save(PathBuf),
}

/// What a path is chosen for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Purpose {
    One(FileId),
    All(MessageId),
}

/// A window has this many bits of its own to number what it asks the file chooser.
const REQUESTS_OF_A_WINDOW: u32 = 16;

/// Whether messages with colours of their own are darkened: the setting, and what the user chose for single ones since.
#[derive(Default)]
struct Darkening {
    usual: bool,
    chosen: HashMap<MessageId, bool>,
}

impl Darkening {
    fn of(&self, message: MessageId) -> bool {
        self.chosen.get(&message).copied().unwrap_or(self.usual)
    }
}

/// The reading pane.
#[derive(Default)]
pub(crate) struct ReadingView {
    /// The showing asked for last; its answer is waited for while it is not `shown`.
    wanted: Option<PaneId>,
    shown: Option<PaneId>,
    panes: u64,
    target: Option<ReadingTarget>,
    /// The showing of a message that is not on this computer yet: the core knows nothing of it.
    fetching: Option<PaneId>,
    /// Nobody was told yet that a message of it was seen.
    unseen: bool,
    ahead: Vec<MessageId>,
    messages: Vec<Message>,
    /// What the pictures of all of them share: each showing has its own, since the views of the one
    /// before are not gone yet when it begins.
    room: SharedRoom,
    /// The lines in place of messages, each before the message at its `position`, in order.
    lines: Vec<Folded>,
    /// The oldest is at the top. Of this showing: each conversation begins with its newest.
    reversed: bool,
    total: u32,
    unread: u32,
    people: (Vec<Mailbox>, u32),
    /// The accounts without a connection.
    offline: HashSet<AccountId>,
    /// What the user folded and unfolded in this showing.
    folded: HashMap<MessageId, bool>,
    darkening: Darkening,
    folder_text: String,
    downloads: HashMap<FileId, FileState>,
    asked: HashMap<FileId, Asked>,
    requests: u64,
    choosing: HashMap<u64, Purpose>,
    /// It is a window's own.
    in_window: bool,
    /// The answers on their way, whichever window or run of my-mail gave them, by the titles of their
    /// invitations, and how they did when last heard of. The reading pane's alone says how they end.
    answered: HashMap<MessageId, (String, AnswerProgress)>,
    /// What is said, with Undo, once something from the card of a message is held on its way into the calendar.
    to_tell: HashMap<MessageId, String>,
    /// The answers given in this view, until they are sent: what is asked about them is asked here, not in the other views.
    given: HashMap<MessageId, (String, Given)>,
    /// What has to be asked about them. The first one is on screen.
    answer_questions: VecDeque<AnswerQuestion>,
    /// The passphrase that was given last, until what it was for opens.
    unlocking: Option<Unlocking>,
    /// How many passphrases were given: each is good for one try.
    uses: u64,
    /// The names of the user's accounts and their addresses.
    accounts: Vec<(String, String)>,
    /// The accounts alone, for whose server didn't answer.
    data: MailData,
    effects: Vec<Effect>,
    /// Chooses the word that marks where messages begin and end for a screen reader.
    seed: usize,
}

impl ReadingView {
    /// Lets nobody know the word before.
    pub(crate) const fn seeded(mut self, seed: usize) -> Self {
        self.seed = seed;
        self
    }

    /// What a window of its own shows, for as long as that is open.
    pub(crate) fn of_window(pane: PaneId, message: MessageId) -> Self {
        let target = ReadingTarget::Message(message);
        let mut view = Self {
            wanted: Some(pane),
            target: Some(target.clone()),
            unseen: true,
            in_window: true,
            // The answers of the file chooser go to every `Reading`, so the numbers differ.
            requests: pane.0 << REQUESTS_OF_A_WINDOW,
            ..Self::default()
        };
        view.send(ReadingCommand::OpenWindow { pane, target });
        view
    }

    // ----- What the object reads -----

    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub(crate) fn face(&self) -> Face {
        let mut face = Face {
            state: "none",
            folder_text: self.folder_text.clone(),
            ..Face::default()
        };
        let Some(first) = self.messages.first() else {
            return face;
        };
        let subject = &first.read.message.subject;
        face.subject = if subject.is_empty() {
            "(No subject)".to_owned()
        } else {
            subject.as_str().to_owned()
        };
        if self.single() {
            face.state = "message";
        } else {
            face.state = "conversation";
            face.count_text = words::conversation(self.total, self.unread, &self.people);
            if self.long() {
                face.order_text = words::order(self.reversed);
            }
            let missing: u32 = self.lines.iter().map(|line| line.not_here).sum();
            if missing > 0 && self.offline.contains(&first.read.message.account) {
                face.missing_text = words::missing(missing);
            }
        }
        let messages = || self.messages.iter().map(|message| &message.read.message);
        face.unread = self.unread > 0 || messages().any(|message| !message.read);
        face.flagged = messages().any(|message| message.flag == FlagStatus::Flagged);
        face.only_on_server = self.shown.is_some() && self.shown == self.fetching;
        face.allowed_senders = self.allowed().map(|(_, name)| name).collect();
        face
    }

    /// Whether what is shown is one message, not a conversation.
    fn single(&self) -> bool {
        self.messages.len() == 1 && self.total <= 1
    }

    /// Whether it is a conversation that folds (DESIGN §3.25).
    fn long(&self) -> bool {
        self.total >= words::LONG
    }

    /// The messages whose senders' pictures always load, one for each sender, with the names.
    fn allowed(&self) -> impl Iterator<Item = (&ReadMessage, String)> {
        let mut known: Vec<(AccountId, String)> = Vec::new();
        self.messages.iter().filter_map(move |message| {
            let from = message.read.message.from.as_ref()?;
            let key = (message.read.message.account, from.address.key());
            if !message.read.pictures_allowed || known.contains(&key) {
                return None;
            }
            known.push(key);
            Some((&message.read, first_name(from).to_owned()))
        })
    }

    /// The rows as they are to be drawn.
    pub(crate) fn rows(&self, calendar: &Calendar) -> Vec<Rc<Row>> {
        let Some(pane) = self.shown else {
            return Vec::new();
        };
        // While messages are folded, their line says which days are left out.
        let headed = self.long() && self.lines.is_empty();
        let mut section = None;
        self.lines()
            .into_iter()
            .map(|line| match line {
                Line::Message(message) => {
                    let mut row = self.row(pane, message, calendar);
                    if headed {
                        let time = message.read.message.received_at;
                        // The rows of this week say their day themselves, until a heading stands above them.
                        let here = match &section {
                            None => calendar.older_section(time),
                            Some(_) => Some(calendar.section(time)),
                        };
                        if here != section {
                            row.heading = here.clone().unwrap_or_default();
                            section = here;
                        }
                    }
                    row
                }
                Line::More(folded) => more(pane, &folded, calendar),
            })
            .map(Rc::new)
            .collect()
    }

    /// Everything that is shown as one text for a screen reader; `rows` are what is drawn.
    pub(crate) fn aloud(&self, rows: &[Rc<Row>]) -> ReadingAloud {
        let bodies = self.lines().into_iter().map(|line| match line {
            Line::Message(message) if self.is_open(message) => message.aloud(),
            _ => reading_aloud::Body::None,
        });
        ReadingAloud::new(
            self.shown,
            rows.iter().map(Rc::as_ref).zip(bodies),
            self.seed,
        )
    }

    /// Asks for what the open messages say, each once: only while a screen reader runs.
    pub(crate) fn collect_aloud(&mut self) {
        let wanted: Vec<bool> = self
            .messages
            .iter()
            .map(|message| !message.aloud_asked && self.is_open(message))
            .collect();
        let mut all = Vec::new();
        for (message, wanted) in self.messages.iter_mut().zip(wanted) {
            if let BodyState::Html(html) = &message.body
                && wanted
            {
                all.push(Wanted::new(message.read.message.id, &html.message));
                message.aloud_asked = true;
            }
        }
        if !all.is_empty() {
            self.effects.push(Effect::Collect(all));
        }
    }

    /// What a message says is known. It comes late when another one is shown, or this one has another body.
    pub(crate) fn collected(&mut self, wanted: &Wanted, aloud: ReadAloud) {
        let mut messages = self.messages.iter_mut();
        if let Some(message) = messages.find(|message| message.id() == wanted.message)
            && let BodyState::Html(html) = &message.body
            && wanted.is_of(&html.message)
        {
            message.aloud = Some(aloud);
        }
    }

    /// The view of a page says what it is shown without.
    pub(crate) fn pictures_missing(&mut self, page: &str, missing: Missing) {
        let is_it = |message: &&mut Message| {
            let own = message.page.as_ref();
            own.is_some_and(|own| own.name() == page)
        };
        if let Some(message) = self.messages.iter_mut().find(is_it) {
            message.missing = missing;
        }
    }

    /// The rows from top to bottom.
    fn lines(&self) -> Vec<Line<'_>> {
        let here = |at: usize| {
            let lines = self.lines.iter().filter(move |line| line.position == at);
            lines.map(|line| Line::More(*line))
        };
        let messages = self.messages.iter().enumerate();
        let mut lines: Vec<Line<'_>> = messages
            .flat_map(move |(at, message)| here(at).chain([Line::Message(message)]))
            .chain(here(self.messages.len()))
            .collect();
        if self.reversed {
            lines.reverse();
        }
        lines
    }

    fn row(&self, pane: PaneId, message: &Message, calendar: &Calendar) -> Row {
        let summary = &message.read.message;
        let from = summary.from.as_ref();
        let own = words::is_own(&message.read, from);
        let (body, error) = {
            let whose = self.data.server_name(Some(summary.account));
            (&message.body, words::body_error(&message.body, whose))
        };
        let mut row = Row {
            id: (pane, RowId::Message(summary.id)),
            more: String::new(),
            heading: String::new(),
            open: self.is_open(message),
            unread: !summary.read,
            sender: words::sender(from, own),
            address: from.map_or_else(String::new, |who| words::address_beside(who, own)),
            initials: from.map_or_else(String::new, super::message_text::letters),
            summary: words::summary(&message.read, calendar),
            time: calendar.time(summary.received_at),
            preview: summary.preview.as_str().to_owned(),
            spoken_name: String::new(),
            name_mismatch: message.read.name_claims.is_some(),
            pictures_blocked: false,
            pictures_missing: "",
            pictures_from: from
                .filter(|_| message.read.can_always_show_pictures)
                .map_or_else(String::new, |who| first_name(who).to_owned()),
            body_state: words::body_state(body),
            body_text: "".into(),
            page: message
                .page
                .as_ref()
                .map_or_else(String::new, |page| page.name().to_owned()),
            paper: false,
            darkened: self.darkening.of(summary.id),
            error_reason: error.0,
            error_details: error.1,
            pictures_never: false,
            protection: self.protection(message, calendar),
            invitations_text: words::several_invitations(message.invitations),
            parts: [
                words::people(&message.read, calendar),
                message
                    .invitation
                    .iter()
                    .map(|invitation| {
                        let is_offline = self.offline.contains(&message.read.message.account);
                        words::invitation(invitation, is_offline, calendar)
                    })
                    .collect(),
                self.files(message),
                Vec::new(),
                Vec::new(),
            ],
        };
        row.spoken_name = words::folded(&row);
        match body {
            BodyState::Html(html) => {
                row.pictures_blocked = html.pictures == RemotePictures::Blocked;
                row.pictures_never = html.pictures == RemotePictures::Never;
                if !row.pictures_blocked {
                    row.pictures_missing = missing(html, message.missing);
                }
                row.paper = html.message.report().wants_paper();
            }
            BodyState::Text(text) => {
                row.body_text = text.text.as_str().into();
                row.parts[3] = words::quotes(text);
                row.parts[4] = words::links(text);
            }
            _ => {}
        }
        row
    }

    /// What is said of what is signed or encrypted in it.
    fn protection(&self, message: &Message, calendar: &Calendar) -> Protected {
        let has_pictures = |html: &HtmlBody| html.pictures == RemotePictures::Allowed;
        let mut protected = protected(
            &message.protection,
            &Around {
                read: &message.read,
                calendar,
                has_pictures: matches!(&message.body, BodyState::Html(html) if has_pictures(html)),
                is_later: message.is_put_off,
                is_still_locked: message.is_still_locked,
                offline: self.offline.contains(&message.read.message.account),
                accounts: &self.accounts,
            },
        );
        for (part, notice) in message.notices() {
            if let ProtectionNotice::Unlock { key, .. } = notice
                && let Some(shown) = notice_at(&mut protected, part)
            {
                shown.piece = format!("{:?} {part} {key} {}", message.id(), self.uses);
            }
        }
        let unlocking = self.unlocking.as_ref();
        if let Some(unlocking) = unlocking.filter(|one| one.message == message.id()) {
            let notice = notice_at(&mut protected, &unlocking.part);
            if let Some(notice) = notice.filter(|notice| notice.asks) {
                notice.is_busy = unlocking.task.is_some();
                if notice.is_busy {
                    notice.problem.clear();
                } else {
                    notice.problem.clone_from(&unlocking.problem);
                }
            }
        }
        protected
    }

    fn is_open(&self, message: &Message) -> bool {
        self.single()
            || self
                .folded
                .get(&message.id())
                .copied()
                .unwrap_or(message.read.open)
    }

    /// The files of a message; in place of files that are not known, a line that says so.
    fn files(&self, message: &Message) -> Cells {
        let mut files: Cells = message
            .files()
            .map(|file| words::file(file, self.downloads.get(&file.id)))
            .collect();
        if message.attachments.problem.is_some() {
            files.push(words::unknown_files());
        }
        files
    }

    // ----- What the list says -----

    /// The list has something else selected, or something else comes after it.
    pub(crate) fn select(&mut self, selection: Selection) {
        let is_fetched = self.wanted.is_some() && self.wanted == self.fetching;
        if let (None, Some(fetching)) = (&selection.target, selection.fetching) {
            self.fetch(fetching, is_fetched);
        } else if selection.target != self.target || is_fetched {
            self.target.clone_from(&selection.target);
            self.unseen = self.target.is_some();
            if let Some(target) = selection.target {
                let pane = self.next_pane();
                self.wanted = Some(pane);
                self.send(ReadingCommand::Open { pane, target });
            } else {
                self.close();
                self.clear();
            }
        }
        if selection.ahead != self.ahead {
            self.ahead.clone_from(&selection.ahead);
            self.send(ReadingCommand::FetchAhead {
                messages: selection.ahead,
            });
        }
    }

    /// Shows a message that is not on this computer yet, with what is there in place of its text.
    fn fetch(&mut self, fetching: Fetching, is_fetched: bool) {
        let Fetching { message, body } = fetching;
        let is_shown = is_fetched
            && self
                .messages
                .first()
                .is_some_and(|shown| shown.read.message == message.message);
        if !is_shown {
            self.close();
            self.clear();
            self.target = None;
            let pane = self.next_pane();
            (self.wanted, self.shown, self.fetching) = (Some(pane), Some(pane), Some(pane));
            self.total = 1;
            self.messages.push(Message::new(*message));
            self.effects.push(Effect::Reveal);
        }
        let room = self.room.clone();
        if let Some(message) = self.messages.first_mut() {
            message.set_body(body, &room);
        }
    }

    fn next_pane(&mut self) -> PaneId {
        self.panes += 1;
        PaneId(self.panes)
    }

    /// Nothing is waited for any more; the core hears so of what it knows.
    fn close(&mut self) {
        if let Some(pane) = self.wanted.take()
            && self.fetching != Some(pane)
        {
            self.send(ReadingCommand::Close { pane });
        }
    }

    /// Whether an account has a connection, by what its sync does.
    pub(crate) fn synced(&mut self, account: AccountId, activity: &Activity) {
        if matches!(activity, Activity::Offline { .. }) {
            self.offline.insert(account);
        } else {
            self.offline.remove(&account);
        }
    }

    /// What the open folder holds: "214 messages, 7 unread".
    pub(crate) fn set_folder_text(&mut self, text: String) {
        self.folder_text = text;
    }

    fn clear(&mut self) {
        self.shown = None;
        self.messages.clear();
        self.room = SharedRoom::default();
        self.lines.clear();
        self.reversed = false;
        self.total = 0;
        self.unread = 0;
        self.people = Default::default();
        self.folded.clear();
        self.unlocking = None;
    }

    fn send(&mut self, command: ReadingCommand) {
        self.effects.push(Effect::Send(Command::Reading(command)));
    }

    /// Whether this showing is, or was, one of this object: every `Reading` hears of all of them.
    fn is_own(&self, pane: PaneId) -> bool {
        self.wanted == Some(pane) || (!self.in_window && pane.0 <= self.panes)
    }

    pub(crate) const fn target(&self) -> Option<&ReadingTarget> {
        self.target.as_ref()
    }

    /// Whether a message of what is read may still be seen for the first time.
    pub(crate) const fn unseen(&self) -> bool {
        self.unseen
    }

    // ----- What the core says -----

    pub(crate) fn apply(&mut self, event: ReadingEvent) {
        match event {
            ReadingEvent::Shown(shown) if self.wanted == Some(shown.pane) => self.show(shown),
            ReadingEvent::Gone { pane } if self.wanted == Some(pane) => {
                self.clear();
                self.effects.push(Effect::Gone);
            }
            ReadingEvent::Body {
                pane,
                message,
                body,
            } => {
                let room = self.room.clone();
                if let Some(message) = self.message(pane, message) {
                    message.set_body(body, &room);
                }
            }
            ReadingEvent::Protection {
                pane,
                message,
                protection,
            } => {
                if let Some(message) = self.message(pane, message) {
                    // What was put off stays so only as long as it is the same.
                    message.is_put_off &= message.protection.notice == protection.notice;
                    message.is_still_locked &=
                        protection.notice.as_ref() == Some(&ProtectionNotice::KeyringLocked);
                    message.protection = *protection;
                }
            }
            ReadingEvent::Attachments {
                pane,
                message,
                attachments,
            } => {
                if let Some(message) = self.message(pane, message) {
                    message.attachments = attachments;
                }
            }
            ReadingEvent::Invitation {
                message,
                invitation,
            } => self.invited(message, *invitation),
            ReadingEvent::SeveralInvitations {
                pane,
                message,
                count,
            } => {
                if let Some(message) = self.message(pane, message) {
                    message.invitations = count;
                }
            }
            ReadingEvent::File { file, state } => self.file_told(file, state),
            ReadingEvent::SaveAllFailed { message, problem } => {
                let whose = self.data.server_name(self.account_with(message));
                let why = words::file_reason(&problem, whose);
                let text = format!("Couldn't save the files. {why}");
                self.effects.push(Effect::Tell(Notice::error(text)));
            }
            ReadingEvent::RemoveFromCalendarFailed { message, problem } => {
                let text = format!(
                    "Couldn't remove the meeting from your calendar. {}",
                    words::reason(problem.reason, self.calendar_server(message))
                );
                self.effects.push(Effect::Tell(Notice::error(text)));
            }
            ReadingEvent::AnswerSent { message, .. } => {
                self.answered.remove(&message);
                self.given.remove(&message);
            }
            ReadingEvent::AnswerAsks {
                message,
                answer,
                propose,
                comment,
                marked,
            } => self.ask_about_answer(message, (answer, propose, comment), marked),
            ReadingEvent::LinkQuestion {
                pane,
                message,
                url,
                claims,
            } if self.shown == Some(pane) => self.ask_about(pane, message, url, claims.as_deref()),
            // Whether it is marked is the user's (`Settings::mark_read`); when it counts as seen, and
            // that it is told once, is the core's.
            ReadingEvent::Seen { pane, message } if self.is_own(pane) => {
                let target = if self.wanted == Some(pane) {
                    self.unseen = false;
                    self.target.clone()
                } else {
                    None
                };
                self.effects.push(Effect::Seen(target, message));
            }
            ReadingEvent::LinkFailed { pane, url, .. } if self.shown == Some(pane) => {
                self.effects.push(Effect::Tell(Notice {
                    text: "Couldn't open your browser.".to_owned(),
                    offer: Some(("Copy the link", Offer::Copy(url))),
                    error: true,
                    undoable: false,
                }));
            }
            _ => {}
        }
    }

    /// The account of a message that is shown.
    fn account_with(&self, id: MessageId) -> Option<AccountId> {
        let message = self.messages.iter().find(|one| one.id() == id);
        message.map(|one| one.read.message.account)
    }

    /// Whose calendar an invitation is about, at the start of a sentence.
    fn calendar_server(&self, id: MessageId) -> &'static str {
        let account = self.account_with(id);
        self.data.company(account.as_slice())
    }

    /// The message of a showing that is on screen.
    fn message(&mut self, pane: PaneId, id: MessageId) -> Option<&mut Message> {
        if self.shown != Some(pane) {
            return None;
        }
        self.messages.iter_mut().find(|message| message.id() == id)
    }

    fn show(&mut self, shown: Shown) {
        if self.shown != Some(shown.pane) {
            self.clear();
            self.shown = Some(shown.pane);
            self.effects.push(Effect::Reveal);
            // How a download went is news once.
            self.downloads
                .retain(|_, state| matches!(state, FileState::Downloading { .. }));
        }
        let mut before: HashMap<MessageId, Message> = std::mem::take(&mut self.messages)
            .into_iter()
            .map(|message| (message.id(), message))
            .collect();
        self.messages = shown
            .messages
            .into_iter()
            .map(|read| match before.remove(&read.message.id) {
                Some(message) => Message { read, ..message },
                None => Message::new(read),
            })
            .collect();
        self.lines = shown.folded;
        self.total = shown.total;
        self.unread = shown.unread;
        self.people = (shown.people, shown.more_people);
        // One message is never folded: when it is all that is left of a conversation, it opens.
        if let [only] = self.messages.as_slice()
            && self.single()
            && !only.read.open
            && self.folded.insert(only.id(), true) != Some(true)
        {
            let message = only.id();
            self.send(ReadingCommand::SetOpen {
                pane: shown.pane,
                message,
                open: true,
            });
        }
    }

    /// An answer was not sent, as people the user always encrypts to would get it readable. Whoever gave it is asked.
    fn ask_about_answer(&mut self, message: MessageId, given: Given, marked: Marked) {
        // Another view gave it, or the user has given another one since.
        if self.given.get(&message).is_none_or(|(_, of)| *of != given) {
            return;
        }
        let title = self
            .given
            .remove(&message)
            .map_or_else(String::new, |(title, _)| title);
        // Nothing is on its way.
        self.answered.remove(&message);
        let to_tell = self.to_tell.remove(&message);
        self.answer_questions.push_back(AnswerQuestion {
            message,
            title,
            given,
            marked,
            to_tell,
        });
        if self.answer_questions.len() == 1 {
            self.ask_next_answer();
        }
    }

    fn ask_next_answer(&mut self) {
        if let Some(question) = self.answer_questions.front() {
            let words = would_be_readable(&question.marked);
            self.effects.push(Effect::AskAnswer(words));
        }
    }

    /// What the user says to it: the answer goes readable, or nothing is sent.
    pub(crate) fn settle_answer(&mut self, goes: bool) {
        let Some(question) = self.answer_questions.pop_front() else {
            return;
        };
        if goes {
            let AnswerQuestion {
                message,
                title,
                given,
                marked,
                to_tell,
            } = question;
            self.to_tell.extend(to_tell.map(|text| (message, text)));
            if let Some(invitation) = self
                .messages
                .iter_mut()
                .find(|shown| shown.id() == message)
                .and_then(|shown| shown.invitation.as_mut())
            {
                invitation.answer = Some(given.0);
                invitation.proposed = given.1;
            }
            self.is_given(message, title, &given);
            let (answer, propose, comment) = given;
            self.send(ReadingCommand::AnswerReadably {
                message,
                answer,
                propose,
                comment,
                agreed: marked,
            });
        }
        self.ask_next_answer();
    }

    /// An answer of this view is on its way.
    fn is_given(&mut self, message: MessageId, title: String, given: &Given) {
        if !self.in_window {
            self.answered
                .insert(message, (title.clone(), AnswerProgress::None));
        }
        self.given.insert(message, (title, given.clone()));
    }

    fn invited(&mut self, message: MessageId, invitation: Invitation) {
        // How the mail with an answer goes is told where every mail is (`WritingDesk`).
        if is_mailed(&invitation) {
            self.answered.remove(&message);
        } else {
            self.tell_of_answer(message, &invitation);
        }
        // Where nothing can be taken back any more, the card alone says it.
        let calendar = invitation.calendar.as_ref();
        if calendar.is_some_and(|calendar| calendar.can_undo)
            && let Some(text) = self.to_tell.remove(&message)
        {
            self.effects.push(undoable(message, text));
        }
        if let Some(message) = self.messages.iter_mut().find(|shown| shown.id() == message) {
            message.invitation = Some(invitation);
        }
    }

    /// Says when an answer could not be sent.
    fn tell_of_answer(&mut self, message: MessageId, invitation: &Invitation) {
        let on_its_way = matches!(
            invitation.progress,
            AnswerProgress::Waiting { .. } | AnswerProgress::Sending
        );
        if on_its_way && !self.in_window {
            let known = (invitation.title.clone(), AnswerProgress::None);
            self.answered.entry(message).or_insert(known);
        }
        let whose = self.calendar_server(message);
        if let Some((title, before)) = self.answered.get_mut(&message) {
            let after = invitation.progress.clone();
            let changed = std::mem::replace(before, after.clone()) != after;
            let about = words::quoted(title);
            match after {
                AnswerProgress::Failed(problem) if changed => {
                    let text = format!(
                        "Couldn't send your answer{about}. {}",
                        words::reason(problem.reason, whose)
                    );
                    self.answered.remove(&message);
                    self.effects.push(Effect::Tell(Notice::error(text)));
                }
                AnswerProgress::Unknown if changed => {
                    let text = format!(
                        "my-mail isn't sure your answer{about} was sent. Look in your calendar, or \
                         answer again."
                    );
                    self.answered.remove(&message);
                    self.effects.push(Effect::Tell(Notice::error(text)));
                }
                _ => {}
            }
        }
    }

    fn file_told(&mut self, file: FileId, state: FileState) {
        if let FileState::Saved(path) = &state {
            let name = path.file_name().map(|name| name.to_string_lossy());
            let name = words::clean(&name.unwrap_or_default());
            self.effects.push(Effect::Announce(format!("Saved {name}")));
        }
        match state {
            FileState::Downloading { .. } | FileState::Failed(_) => {
                self.downloads.insert(file, state);
            }
            _ => {
                self.downloads.remove(&file);
                self.asked.remove(&file);
            }
        }
    }

    /// A link is not what it seems: the toast asks, and doing nothing opens nothing.
    fn ask_about(&mut self, pane: PaneId, message: MessageId, url: String, claims: Option<&str>) {
        let place = words::place(&url);
        let text = match claims {
            Some(claims) => format!(
                "This link says {} but goes to {place}.",
                words::clean(claims)
            ),
            None => format!("This link goes to {place}."),
        };
        // The window is the one the question is answered in: there is only one.
        let open = ReadingCommand::OpenLink {
            pane,
            message,
            url,
            confirmed: true,
            window: super::desktop::parent_window(),
        };
        self.effects.push(Effect::Tell(Notice {
            text,
            offer: Some(("Open anyway", Offer::Send(Command::Reading(open)))),
            error: true,
            undoable: false,
        }));
    }

    /// What the user did in the file chooser.
    pub(crate) fn chosen(&mut self, request: u64, chosen: Chosen) {
        let Some(purpose) = self.choosing.remove(&request) else {
            return;
        };
        match (chosen, purpose) {
            (Chosen::Path(to), Purpose::One(file)) => {
                self.asked.insert(file.clone(), Asked::Save(to.clone()));
                self.send(ReadingCommand::SaveAttachment { file, to });
            }
            (Chosen::Path(folder), Purpose::All(message)) => {
                self.send(ReadingCommand::SaveAllAttachments { message, folder });
            }
            // The files to attach are chosen for what is written, not here.
            (Chosen::Cancelled | Chosen::Files(_), _) => {}
            (Chosen::Failed, _) => {
                let text = "Couldn't open the file chooser. Nothing was saved.".to_owned();
                self.effects.push(Effect::Tell(Notice::error(text)));
            }
        }
    }

    // ----- What is signed or encrypted -----

    /// The accounts, which the user's keys are named after.
    pub(crate) fn set_accounts(&mut self, accounts: Vec<(String, String)>) {
        self.accounts = accounts;
    }

    /// The same accounts, without their folders: for whose server didn't answer.
    pub(crate) fn set_data(&mut self, data: MailData) {
        self.data = data;
    }

    /// A button that belongs to what is said of a message, or of one of its parts.
    pub(crate) fn act(&mut self, row: usize, part: &str, act: &str) {
        let Some(act) = Act::ALL.into_iter().find(|one| one.id() == act) else {
            return;
        };
        let Some((pane, shown)) = self.at(row) else {
            return;
        };
        let message = shown.id();
        let from = shown.read.message.from.clone();
        let account = shown.read.message.account;
        // Never what stands only inside: a file's name and a new mail are read by others.
        let subject = subject_outside(&shown.read.message).to_owned();
        match act {
            Act::Later => {
                if let Some(message) = self.message(pane, message) {
                    message.is_put_off = true;
                }
            }
            Act::UnlockKeyring => self.effects.push(Effect::Send(Command::UnlockKeyring)),
            Act::TryAgain => self.send(ReadingCommand::TryAgain { pane, message }),
            Act::BringIn => self.effects.push(Effect::BringIn),
            Act::Settings => self.effects.push(Effect::KeySettings),
            Act::FindKey => {
                if let Some(from) = from {
                    let name = words::clean(from.name.as_str());
                    let address = from.address.as_str().to_owned();
                    self.effects.push(Effect::FindKey(address, name));
                }
            }
            Act::Save => self.effects.push(Effect::SaveMessage(message, subject)),
            Act::AskAgain => {
                if let Some(from) = from {
                    let subject = answer_subject(&subject);
                    self.effects.push(Effect::Write(account, from, subject));
                }
            }
            Act::Junk => self
                .effects
                .push(Effect::Send(Command::Mail(MailCommand::Do(
                    ActionCommand::Act {
                        selection: my_mail_core::Selection::Messages(vec![message]),
                        action: MailAction::Junk,
                    },
                )))),
            // The view opens the panel by itself.
            Act::Explain => {}
            Act::LookUp => self.send(ReadingCommand::LookUp { pane, message }),
            Act::Compare | Act::ShowKey => {
                let key = signed_key(&shown.protection, &shown.read);
                let help = key.map(|key| match act {
                    Act::Compare => KeyHelp::Compare(key),
                    _ => KeyHelp::Show(key),
                });
                self.effects.extend(help.map(Effect::Key));
            }
            Act::ShowPerson => {
                let address = from.map(|from| from.address.as_str().to_owned());
                self.effects.extend(address.map(Effect::ShowPerson));
            }
            Act::AddKey => self.effects.push(Effect::Key(KeyHelp::AddFromFile)),
            Act::TrustCompany => self.effects.push(Effect::Key(KeyHelp::TrustCompany)),
            Act::OpenPart => self.send(ReadingCommand::OpenPart {
                pane,
                message,
                part: part.to_owned(),
            }),
        }
    }

    /// The passphrase for the key a message or one of its parts asks for.
    pub(crate) fn unlock(
        &mut self,
        row: usize,
        part: &str,
        passphrase: TypedPassword,
        until_closed: bool,
    ) {
        let is_busy = self
            .unlocking
            .as_ref()
            .is_some_and(|one| one.task.is_some());
        let Some((_, shown)) = self.at(row).filter(|_| !is_busy) else {
            return;
        };
        let wanted = shown.notices().find_map(|(its, notice)| match notice {
            ProtectionNotice::Unlock { key, .. } if its == part => Some(*key),
            _ => None,
        });
        let Some(key) = wanted else {
            return;
        };
        let message = shown.id();
        let task = KeysTask::next();
        self.uses = self.uses.wrapping_add(1);
        self.unlocking = Some(Unlocking {
            message,
            part: part.to_owned(),
            task: Some(task),
            problem: String::new(),
        });
        let unlock = KeysCommand::Unlock {
            key,
            passphrase,
            until_closed,
        };
        self.effects.push(Effect::Send(Command::Keys(task, unlock)));
    }

    /// What became of the passphrase.
    pub(crate) fn keys_told(&mut self, event: &KeysEvent) {
        let Some(unlocking) = &mut self.unlocking else {
            return;
        };
        match event {
            KeysEvent::Done {
                task,
                done: KeysDone::Unlocked(_),
            } if unlocking.task == Some(*task) => {
                let message = unlocking.message;
                self.unlocking = None;
                self.open_again(message);
            }
            KeysEvent::NotDone { task, why, .. } if unlocking.task == Some(*task) => {
                unlocking.task = None;
                unlocking.problem = trouble(why, keys_text::Asked::Key);
            }
            _ => {}
        }
    }

    /// The keyring was opened, or was to be: what waits for it opens by itself, once.
    pub(crate) fn keyring_told(&mut self, state: KeyringState) {
        let mut opened = Vec::new();
        for message in &mut self.messages {
            if !message.waits_for_the_keyring() {
                continue;
            }
            message.is_still_locked = state == KeyringState::StillLocked;
            if state == KeyringState::Open {
                opened.push(message.id());
            }
        }
        for message in opened {
            self.open_again(message);
        }
    }

    fn open_again(&mut self, message: MessageId) {
        if let Some(pane) = self.shown
            && self.message(pane, message).is_some()
        {
            self.send(ReadingCommand::TryAgain { pane, message });
        }
    }

    /// Tries one of the keys a message may be for.
    pub(crate) fn try_key(&mut self, row: usize, part: &str, choice: usize) {
        let Some((pane, shown)) = self.at(row) else {
            return;
        };
        let key = shown.notices().find_map(|(its, notice)| match notice {
            ProtectionNotice::WhichKey { choices, .. } if its == part => {
                Some(choices.get(choice)?.key)
            }
            _ => None,
        });
        let message = shown.id();
        if let Some(key) = key {
            self.send(ReadingCommand::TryKey {
                pane,
                message,
                part: part.to_owned(),
                key,
            });
        }
    }

    // ----- What the user does -----

    /// The showing and the message of a row.
    fn at(&self, row: usize) -> Option<(PaneId, &Message)> {
        match (self.shown?, self.lines().get(row).copied()?) {
            (pane, Line::Message(message)) => Some((pane, message)),
            (_, Line::More(_)) => None,
        }
    }

    /// Turns a long conversation round, and starts at its top.
    pub(crate) fn turn_round(&mut self) {
        if self.shown.is_none() || !self.long() {
            return;
        }
        self.reversed = !self.reversed;
        self.effects.push(Effect::Reveal);
        let text = words::turned(self.reversed).to_owned();
        self.effects.push(Effect::Announce(text));
    }

    /// Unfolds what a line stands for: the newest hundred of it.
    pub(crate) fn show_more(&mut self, row: usize) {
        let position = match self.lines().get(row) {
            Some(Line::More(folded)) => folded.position,
            _ => return,
        };
        if let Some(pane) = self.shown {
            self.send(ReadingCommand::ShowMore { pane, position });
        }
    }

    pub(crate) fn set_open(&mut self, row: usize, open: bool) {
        let Some((pane, message)) = self.at(row) else {
            return;
        };
        if self.single() || self.is_open(message) == open {
            return;
        }
        let message = message.id();
        self.folded.insert(message, open);
        self.send(ReadingCommand::SetOpen {
            pane,
            message,
            open,
        });
    }

    /// The setting. A new one counts for every message.
    pub(crate) fn set_dark_messages(&mut self, on: bool) {
        if self.darkening.usual != on {
            self.darkening = Darkening {
                usual: on,
                chosen: HashMap::new(),
            };
        }
    }

    pub(crate) const fn darkens_messages(&self) -> bool {
        self.darkening.usual
    }

    /// Shows this message darkened, or as it was sent, for as long as my-mail runs.
    pub(crate) fn set_darkened(&mut self, row: usize, on: bool) {
        if let Some((_, message)) = self.at(row) {
            let message = message.id();
            self.darkening.chosen.insert(message, on);
        }
    }

    pub(crate) fn try_again(&mut self, row: usize) {
        if let Some((pane, message)) = self.at(row) {
            if self.fetching == Some(pane) {
                self.effects.push(Effect::FetchAgain);
                return;
            }
            let message = message.id();
            self.send(ReadingCommand::TryAgain { pane, message });
        }
    }

    pub(crate) fn show_pictures(&mut self, row: usize) {
        if let Some((pane, message)) = self.at(row) {
            let message = message.id();
            self.send(ReadingCommand::ShowPictures { pane, message });
        }
    }

    pub(crate) fn always_show_pictures(&mut self, row: usize) {
        if let Some((pane, message)) = self.at(row)
            && message.read.can_always_show_pictures
        {
            let message = message.id();
            self.send(ReadingCommand::AlwaysShowPictures { pane, message });
        }
    }

    pub(crate) fn block_pictures(&mut self, index: usize) {
        let sender = self.allowed().nth(index).and_then(|(read, _)| {
            let from = read.message.from.as_ref()?;
            Some((read.message.account, from.address.clone()))
        });
        if let Some((account, sender)) = sender {
            self.send(ReadingCommand::BlockPictures { account, sender });
        }
    }

    /// The pictures of everybody shown stop loading by themselves.
    pub(crate) fn block_all_pictures(&mut self) {
        for index in (0..self.allowed().count()).rev() {
            self.block_pictures(index);
        }
    }

    /// What is read, and which of its messages an answer is to: the newest that was sent. `None`
    /// while that is not known yet.
    pub(crate) fn to_answer(&self) -> Option<(ReadingTarget, MessageId)> {
        if self.wanted != self.shown {
            return None;
        }
        let sent = |message: &&Message| message.read.folder_role != FolderRole::Drafts;
        let newest = self.messages.iter().find(sent)?;
        Some((self.target.clone()?, newest.id()))
    }

    /// The row of the invitation that can be answered, of the newest message that has one.
    pub(crate) fn invitation_row(&self) -> Option<usize> {
        let asks = |line: &Line<'_>| {
            let Line::Message(message) = line else {
                return false;
            };
            let invitation = message.invitation.as_ref();
            invitation.is_some_and(|invitation| invitation.can_answer)
        };
        let lines = self.lines();
        if self.reversed {
            lines.iter().rposition(asks)
        } else {
            lines.iter().position(asks)
        }
    }

    pub(crate) fn copy_address(&mut self, row: usize, person: usize) {
        let address = self
            .at(row)
            .and_then(|(_, message)| words::address_of(&message.read, person));
        if let Some(address) = address {
            self.effects.push(Effect::Copy(address));
        }
    }

    /// The account of the message at `row`.
    pub(crate) fn account_of(&self, row: usize) -> Option<AccountId> {
        self.at(row)
            .map(|(_, message)| message.read.message.account)
    }

    pub(crate) fn copy_error_details(&mut self, row: usize) {
        if let Some((_, message)) = self.at(row) {
            let (_, details) = words::body_error(&message.body, SERVER);
            if !details.is_empty() {
                self.effects.push(Effect::Copy(details));
            }
        }
    }

    fn file_kind(&self, row: usize, file: usize) -> Option<(FileId, FileKind)> {
        let file = self.at(row)?.1.files().nth(file)?;
        Some((file.id.clone(), file.kind))
    }

    pub(crate) fn open_attachment(&mut self, row: usize, file: usize, window: ParentWindow) {
        if let Some((file, FileKind::File | FileKind::CloudLink)) = self.file_kind(row, file) {
            self.asked.insert(file.clone(), Asked::Open);
            self.send(ReadingCommand::OpenAttachment { file, window });
        }
    }

    pub(crate) fn save_attachment(&mut self, row: usize, file: usize, window: ParentWindow) {
        let Some((id, FileKind::File | FileKind::Program)) = self.file_kind(row, file) else {
            return;
        };
        let name = self
            .at(row)
            .and_then(|(_, message)| Some(message.files().nth(file)?.name.clone()));
        if let Some(name) = name {
            self.choose(FileChoice::SaveAs(name), Purpose::One(id), window);
        }
    }

    pub(crate) fn save_all(&mut self, row: usize, window: ParentWindow) {
        if let Some((_, message)) = self.at(row)
            && message.files().next().is_some()
        {
            let purpose = Purpose::All(message.id());
            self.choose(FileChoice::SaveIn, purpose, window);
        }
    }

    /// One chooser at a time: a second one would open over the first.
    fn choose(&mut self, choice: FileChoice, purpose: Purpose, window: ParentWindow) {
        if !self.choosing.is_empty() {
            return;
        }
        self.requests += 1;
        self.choosing.insert(self.requests, purpose);
        self.effects.push(Effect::Send(Command::ChooseFile {
            request: self.requests,
            choice,
            window,
        }));
    }

    /// Does again what failed; when the files themselves are not known, asks for them.
    pub(crate) fn try_attachment_again(&mut self, row: usize, file: usize, window: ParentWindow) {
        let Some((id, _)) = self.file_kind(row, file) else {
            let unknown = self.at(row).is_some_and(|(_, message)| {
                message.attachments.problem.is_some() && file == message.files().count()
            });
            if unknown {
                self.try_again(row);
            }
            return;
        };
        match self.asked.get(&id).cloned() {
            Some(Asked::Save(to)) => self.send(ReadingCommand::SaveAttachment { file: id, to }),
            Some(Asked::Open) => self.open_attachment(row, file, window),
            // It failed with the others of "Save all", whose folder may be what was wrong.
            None => self.save_attachment(row, file, window),
        }
    }

    pub(crate) fn answer_invitation(&mut self, row: usize, answer: &str) {
        let answer = match answer {
            "accepted" => InvitationAnswer::Accepted,
            "tentative" => InvitationAnswer::Tentative,
            "declined" => InvitationAnswer::Declined,
            _ => return,
        };
        let shown = self
            .at(row)
            .map(|(pane, message)| (pane, message.id()))
            .and_then(|(pane, message)| self.message(pane, message))
            .and_then(|message| Some((message.id(), message.invitation.as_mut()?)));
        let Some((message, invitation)) = shown.filter(|(_, invitation)| invitation.can_answer)
        else {
            return;
        };
        // It shows at once; the core's own word follows.
        invitation.answer = Some(answer);
        invitation.proposed = None;
        let title = invitation.title.clone();
        let is_mailed = invitation.by_mail.is_some();
        let text = format!("{}{}", words::answer(answer), words::quoted(&title));
        let is_held = invitation_text::goes_to_calendar(invitation, answer);
        let text = self.said_at_once(message, text, is_held, is_mailed);
        self.send_answer(message, title, text, (answer, None, String::new()));
    }

    /// The meeting another time can be proposed for.
    pub(crate) fn to_propose(&self, row: usize) -> Option<About> {
        let (_, message) = self.at(row)?;
        let invitation = message.invitation.as_ref()?;
        match invitation.time? {
            InvitationTime::Timed { start, end } if invitation.can_propose => Some(About {
                message: message.id(),
                start,
                end,
                by_mail: invitation.by_mail.is_some(),
            }),
            _ => None,
        }
    }

    /// Sends the mail with the answer once more, which was not sent.
    pub(crate) fn send_answer_again(&mut self, row: usize) {
        let draft = self.at(row).and_then(|(_, message)| {
            let invitation = message.invitation.as_ref()?;
            words::can_send_again(invitation).then_some(invitation.by_mail.as_ref()?.draft?)
        });
        if let Some(draft) = draft {
            let again = WritingCommand::SendAgain { draft };
            self.effects.push(Effect::Send(Command::Writing(again)));
        }
    }

    /// Sends the answer with the time that was chosen; also when its message is not shown any more.
    pub(crate) fn propose(&mut self, proposal: Proposal) {
        let Proposal {
            message,
            answer,
            start,
            end,
            note,
            by_mail,
        } = proposal;
        let mut shown = self.messages.iter_mut();
        let shown = shown.find(|shown| shown.id() == message);
        let (mut title, mut is_held) = (String::new(), false);
        if let Some(invitation) = shown.and_then(|shown| shown.invitation.as_mut()) {
            invitation.answer = Some(answer);
            invitation.proposed = Some((start, end));
            title.clone_from(&invitation.title);
            is_held = invitation_text::goes_to_calendar(invitation, answer);
        }
        let about = match words::quoted(&title) {
            quoted if quoted.is_empty() => String::new(),
            quoted => format!(" for{quoted}"),
        };
        let text = format!("Proposed a new time{about}");
        let text = self.said_at_once(message, text, is_held, by_mail);
        self.send_answer(message, title, text, (answer, Some((start, end)), note));
    }

    /// What is said of an answer at once. One that is written into the calendar first is told once it is held, and one that is only a
    /// mail by the outbox.
    fn said_at_once(
        &mut self,
        message: MessageId,
        text: String,
        is_held: bool,
        is_mailed: bool,
    ) -> Option<String> {
        self.to_tell.remove(&message);
        if is_held {
            self.to_tell.insert(message, text);
            return None;
        }
        (!is_mailed).then_some(text)
    }

    /// `text` says that it is done, with Undo; an answer by mail has the toast of every mail.
    fn send_answer(
        &mut self,
        message: MessageId,
        title: String,
        text: Option<String>,
        given: Given,
    ) {
        self.is_given(message, title, &given);
        let (answer, propose, comment) = given;
        self.send(ReadingCommand::AnswerInvitation {
            message,
            answer,
            propose,
            comment,
        });
        self.effects
            .extend(text.map(|text| undoable(message, text)));
    }

    /// The card's own button: what the mail says goes into the calendar.
    pub(crate) fn take_into_calendar(&mut self, row: usize) {
        let pressed = self.at(row).and_then(|(_, message)| {
            let calendar = message.invitation.as_ref()?.calendar.as_ref()?;
            let guest = calendar.guest.as_ref().map(invitation_text::listed);
            invitation_text::can_take(calendar).then(|| (message.id(), guest))
        });
        let Some((message, guest)) = pressed else {
            return;
        };
        self.to_tell.remove(&message);
        self.to_tell.extend(guest.map(|text| (message, text)));
        self.send(ReadingCommand::TakeIntoCalendar { message });
    }

    /// Writes the answer into the calendar once more, which didn't take it.
    pub(crate) fn try_calendar_again(&mut self, row: usize) {
        let message = self.at(row).and_then(|(_, message)| {
            let invitation = message.invitation.as_ref()?;
            invitation_text::can_try_calendar(invitation).then(|| message.id())
        });
        if let Some(message) = message {
            self.send(ReadingCommand::TryCalendarAgain { message });
        }
    }

    /// Shows what the calendar has.
    pub(crate) fn show_in_calendar(&mut self, row: usize) {
        let there = self.at(row).and_then(|(_, message)| {
            let invitation = message.invitation.as_ref()?;
            let can_show = !invitation_text::show(invitation).is_empty();
            invitation.calendar.as_ref()?.event.filter(|_| can_show)
        });
        self.effects.extend(there.map(|there| {
            let key = Key::Stored {
                event: there.id,
                occurrence: there.occurrence,
            };
            Effect::ShowEvent(key, there.day)
        }));
    }

    pub(crate) fn remove_from_calendar(&mut self, row: usize) {
        let message = self.at(row).and_then(|(_, message)| {
            let state = message.invitation.as_ref()?.state;
            (state == InvitationState::Cancelled { in_calendar: true }).then(|| message.id())
        });
        if let Some(message) = message {
            self.send(ReadingCommand::RemoveFromCalendar { message });
        }
    }

    pub(crate) fn open_link(&mut self, row: usize, url: String, window: ParentWindow) {
        if let Some((pane, message)) = self.at(row) {
            let message = message.id();
            self.send(ReadingCommand::OpenLink {
                pane,
                message,
                url,
                confirmed: false,
                window,
            });
        }
    }
}

/// A toast with Undo, which takes back what the card of `message` did.
fn undoable(message: MessageId, text: String) -> Effect {
    let undo = Command::Reading(ReadingCommand::UndoAnswer { message });
    Effect::Tell(Notice {
        text,
        offer: Some(("Undo", Offer::Send(undo))),
        error: false,
        undoable: true,
    })
}

/// Whether the answer is a mail in the outbox.
fn is_mailed(invitation: &Invitation) -> bool {
    let by_mail = invitation.by_mail.as_ref();
    by_mail.is_some_and(|by_mail| by_mail.draft.is_some())
}

/// The subject of a mail that asks for one again: "Re: Minutes".
fn answer_subject(subject: &str) -> String {
    let subject = words::clean(subject);
    let is_answer = subject
        .get(..3)
        .is_some_and(|start| start.eq_ignore_ascii_case("re:"));
    match subject.as_str() {
        "" => String::new(),
        _ if is_answer => subject,
        _ => format!("Re: {subject}"),
    }
}

/// The word for the pictures a message is shown without, by what its view says and what never came to it.
fn missing(html: &HtmlBody, in_view: Missing) -> &'static str {
    match in_view {
        Missing::Askable => "askable",
        // Some of them are not among its files.
        Missing::TooMany => "full",
        Missing::Nothing if html.message.report().data_left_out => "full",
        Missing::Nothing if html.parts_left_out => "files",
        Missing::Nothing => "",
    }
}

/// The row in place of messages that are folded away.
fn more(pane: PaneId, folded: &Folded, calendar: &Calendar) -> Row {
    Row {
        id: (pane, RowId::More(folded.from)),
        more: words::more(folded, calendar),
        heading: String::new(),
        open: false,
        unread: false,
        sender: String::new(),
        address: String::new(),
        initials: String::new(),
        summary: String::new(),
        time: String::new(),
        preview: String::new(),
        spoken_name: String::new(),
        name_mismatch: false,
        pictures_blocked: false,
        pictures_missing: "",
        pictures_from: String::new(),
        body_state: "loading",
        body_text: "".into(),
        page: String::new(),
        paper: false,
        darkened: false,
        error_reason: String::new(),
        error_details: String::new(),
        pictures_never: false,
        protection: Protected::default(),
        invitations_text: String::new(),
        parts: Default::default(),
    }
}

#[cfg(test)]
#[path = "reading_view_tests.rs"]
pub(crate) mod tests;
