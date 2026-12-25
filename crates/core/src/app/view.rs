//! What the interface sends to and hears from the application hub (`docs/ARCHITECTURE.md` §9.11).

use std::fmt;
use std::path::PathBuf;

use my_mail_compose::{MailLink, Recipient};
use my_mail_model::{DraftId, MessageId, Timestamp};

use super::newest::NewVersion;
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

/// A page about my-mail itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppPage {
    /// The source code.
    Source,
    /// Where a problem is reported: an empty form.
    Report,
    /// The newest version, to be downloaded.
    Newest,
}

impl AppPage {
    /// Its address.
    #[must_use]
    pub const fn url(self) -> &'static str {
        match self {
            Self::Source => crate::REPOSITORY,
            Self::Report => concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new"),
            Self::Newest => concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest"),
        }
    }
}

/// What the interface tells the application hub.
#[derive(Clone, PartialEq, Eq)]
pub enum AppCommand {
    /// The interface can take events. Once, before its first window is shown. Answered with
    /// [`AppEvent::Started`], then with the links that wait.
    Ready,
    /// A link that the system gave the running application, as macOS does. It may come before
    /// [`AppCommand::Ready`], and is answered as one that another start handed over.
    LinkArrived {
        /// Its address, whatever it is.
        link: String,
    },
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
    /// The user wants to know whether there is a newer my-mail. The only command that has GitHub asked; answered with
    /// [`AppEvent::NewVersion`], once however often it is sent meanwhile.
    AskForNewVersion,
    /// Whoever shows how old this version is, is there: [`AppEvent::Old`] comes from now on, once a month.
    TellAge,
    /// The user does not want to know any more: no answer comes.
    StopAsking,
    /// Open a page about my-mail in the browser.
    OpenPage {
        /// Which.
        page: AppPage,
        /// The window it is opened for.
        window: ParentWindow,
    },
    /// Open a link of a mail being written: a web page in the browser, a mail address in a new
    /// mail. Anything else is refused with [`AppEvent::LinkFailed`].
    OpenLink {
        /// Its address.
        url: String,
        /// The window it is opened for.
        window: ParentWindow,
    },
}

impl fmt::Debug for AppCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Ready => "Ready",
            Self::LinkArrived { .. } => "LinkArrived",
            Self::WindowsOpen { .. } => "WindowsOpen",
            Self::TryMailLink { .. } => "TryMailLink",
            Self::MailLinksAnswered => "MailLinksAnswered",
            Self::ShortcutUsed(_) => "ShortcutUsed",
            Self::GotIt => "GotIt",
            Self::QueryDetails { .. } => "QueryDetails",
            Self::AskForNewVersion => "AskForNewVersion",
            Self::TellAge => "TellAge",
            Self::StopAsking => "StopAsking",
            Self::OpenPage { .. } => "OpenPage",
            Self::OpenLink { .. } => "OpenLink",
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

/// What a start of my-mail can ask for beside a mail to a link's address: the lines of its icon's menu in Windows' taskbar
/// (DESIGN §3.45).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    /// Write a new mail.
    NewMail,
    /// Look for a mail.
    Search,
}

impl Task {
    /// All of them, in their order in the menu.
    pub const ALL: [Self; 2] = [Self::NewMail, Self::Search];

    /// The option of the command line that asks for it. It also goes where the link does ([`AppConfig::link`]), on to the my-mail
    /// that runs: no link looks like it.
    ///
    /// [`AppConfig::link`]: crate::AppConfig::link
    #[must_use]
    pub const fn option(self) -> &'static str {
        match self {
            Self::NewMail => "--new-mail",
            Self::Search => "--search",
        }
    }

    /// The task that this asks for.
    #[must_use]
    pub fn of(option: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|task| task.option() == option)
    }
}

/// How this run starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Started {
    /// my-mail was started by a mail link, or to write a new mail, and there is an account: only the writing window opens.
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
    /// my-mail was given a file, which may hold a message: read it ([`ReadingCommand::TakeFile`](crate::ReadingCommand::TakeFile)).
    OpenFile {
        /// The file.
        path: PathBuf,
        /// The XDG activation token for its window.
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
    /// my-mail was started to do this. There is an account.
    Task {
        /// What.
        task: Task,
        /// The XDG activation token to raise a window with.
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
    /// Whether there is a newer my-mail.
    NewVersion(NewVersion),
    /// This version is so many months old: said once a month from the third on.
    Old {
        /// Whole months since it was released.
        months: u32,
    },
    /// The browser could not be opened for this page.
    PageFailed(AppPage),
    /// A link of a mail being written could not be opened.
    LinkFailed,
}

impl AppEvent {
    /// The event's name without its contents, for logs.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Started(_) => "App.Started",
            Self::Write { .. } => "App.Write",
            Self::OpenFile { .. } => "App.OpenFile",
            Self::LinkWaits { .. } => "App.LinkWaits",
            Self::BadLink { .. } => "App.BadLink",
            Self::Raise { .. } => "App.Raise",
            Self::Task { .. } => "App.Task",
            Self::AskAboutMailLinks => "App.AskAboutMailLinks",
            Self::TryMailLinkFailed => "App.TryMailLinkFailed",
            Self::KeysLearned => "App.KeysLearned",
            Self::Details(_) => "App.Details",
            Self::NewVersion(_) => "App.NewVersion",
            Self::Old { .. } => "App.Old",
            Self::PageFailed(_) => "App.PageFailed",
            Self::LinkFailed => "App.LinkFailed",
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
