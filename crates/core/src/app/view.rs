//! What the interface sends to and hears from the application hub (`docs/ARCHITECTURE.md` §9.11).

use std::fmt;

use my_mail_compose::{MailLink, Recipient};
use my_mail_model::{DraftId, MessageId, Timestamp};

use crate::ParentWindow;

/// A key the first days teach (DESIGN §3.23).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TaughtKey {
    /// Next and previous message: Up and Down.
    Move,
    /// Archive: Backspace.
    Archive,
    /// Reply: Ctrl+R.
    Reply,
    /// Search: Ctrl+E.
    Search,
    /// Do anything, by name: Ctrl+K.
    Palette,
}

impl TaughtKey {
    /// All of them, in the order they are drawn.
    pub const ALL: [Self; 5] = [
        Self::Move,
        Self::Archive,
        Self::Reply,
        Self::Search,
        Self::Palette,
    ];

    /// Its name in the state file.
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Archive => "archive",
            Self::Reply => "reply",
            Self::Search => "search",
            Self::Palette => "palette",
        }
    }
}

/// What the interface tells the application hub.
#[derive(Clone, PartialEq, Eq)]
pub enum AppCommand {
    /// The interface can take events. Once, before its first window is shown. Answered with
    /// [`AppEvent::Started`], then with the links that wait.
    Ready,
    /// The drafts and messages that have a window now, all of them, whenever that changes. They
    /// come back after a crash.
    WindowsOpen {
        /// The drafts.
        drafts: Vec<DraftId>,
        /// The messages.
        messages: Vec<MessageId>,
    },
    /// "Try a mail link": the desktop is asked to open one. When it opens them in my-mail,
    /// [`AppEvent::Write`] comes.
    TryMailLink {
        /// The window it is opened for.
        window: ParentWindow,
    },
    /// The question about mail links was answered or closed. It never comes again.
    MailLinksAnswered,
    /// One of the keys of the first days was used.
    ShortcutUsed(TaughtKey),
    /// "Got it".
    GotIt,
    /// The text of "Copy details"; answered with [`AppEvent::Details`].
    QueryDetails {
        /// Qt's version.
        qt: String,
        /// `Wayland` or `X11`.
        window_system: String,
    },
}

impl fmt::Debug for AppCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ready => "Ready",
            Self::WindowsOpen { .. } => "WindowsOpen",
            Self::TryMailLink { .. } => "TryMailLink",
            Self::MailLinksAnswered => "MailLinksAnswered",
            Self::ShortcutUsed(_) => "ShortcutUsed",
            Self::GotIt => "GotIt",
            Self::QueryDetails { .. } => "QueryDetails",
        })
    }
}

/// How the last run ended, when it did not end by itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    /// When. Without a signal, when it was last known to run.
    pub at: Timestamp,
    /// The signal that ended it, such as `SIGSEGV`; `None` when it was killed or the power went.
    pub signal: Option<&'static str>,
    /// The drafts that had a window.
    pub drafts: Vec<DraftId>,
    /// The messages that had a window.
    pub messages: Vec<MessageId>,
}

/// How this run starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Started {
    /// my-mail was started by a mail link and there is an account: only the writing window opens.
    pub only_writing: bool,
    /// The last run ended unexpectedly.
    pub stopped: Option<Stopped>,
    /// The empty reading pane teaches the five keys.
    pub teach_keys: bool,
}

/// What the application hub tells the interface.
#[derive(Clone, PartialEq, Eq)]
pub enum AppEvent {
    /// How this run starts; the answer to [`AppCommand::Ready`].
    Started(Started),
    /// Open the writing window with what a link asks for.
    Write {
        /// The link.
        link: Box<MailLink>,
        /// The XDG activation token to raise the window with, when the link came from another
        /// application.
        activation: Option<String>,
    },
    /// A link waits until there is an account; then [`AppEvent::Write`] comes.
    LinkWaits {
        /// Who it is to.
        to: Vec<Recipient>,
    },
    /// The link could not be read. The main window comes to the front, nothing else.
    BadLink {
        /// The XDG activation token to raise it with.
        activation: Option<String>,
    },
    /// my-mail was started a second time: its window comes to the front.
    Raise {
        /// The XDG activation token to raise it with.
        activation: Option<String>,
    },
    /// Ask whether mail links are to open in my-mail.
    AskAboutMailLinks,
    /// The desktop could not be asked to open a link.
    TryMailLinkFailed,
    /// The lesson goes: three of the five keys were used, or "Got it".
    KeysLearned,
    /// The text of "Copy details".
    Details(String),
}

impl AppEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Started(_) => "App.Started",
            Self::Write { .. } => "App.Write",
            Self::LinkWaits { .. } => "App.LinkWaits",
            Self::BadLink { .. } => "App.BadLink",
            Self::Raise { .. } => "App.Raise",
            Self::AskAboutMailLinks => "App.AskAboutMailLinks",
            Self::TryMailLinkFailed => "App.TryMailLinkFailed",
            Self::KeysLearned => "App.KeysLearned",
            Self::Details(_) => "App.Details",
        }
    }
}

impl fmt::Debug for AppEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Started(started) => f.debug_tuple(self.kind()).field(started).finish(),
            _ => f.write_str(self.kind()),
        }
    }
}
